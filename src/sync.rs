//! S3 SigV4 signing, ListObjectsV2/PUT/GET and two-way `.md` synchronization.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::state::SyncConfig;
use crate::vault::{self, NoteMeta};

type HmacSha256 = Hmac<Sha256>;

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// AWS URI-encode. `encode_slash` false keeps `/` (for canonical paths).
pub fn uri_encode(s: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        let c = *b as char;
        let unreserved = c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~');
        if unreserved || (!encode_slash && c == '/') {
            out.push(c);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{:02X}", b);
        }
    }
    out
}

/// Canonical query string: percent-encoded, sorted by key then value.
pub fn canonical_query(pairs: &[(String, String)]) -> String {
    let mut enc: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (uri_encode(k, true), uri_encode(v, true)))
        .collect();
    enc.sort();
    enc.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

pub struct SignInput<'a> {
    pub method: &'a str,
    pub canonical_uri: &'a str,
    pub canonical_query: &'a str,
    pub headers: BTreeMap<String, String>,
    pub payload: &'a [u8],
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub region: &'a str,
    pub service: &'a str,
    pub amz_date: &'a str,
}

pub struct Signed {
    pub authorization: String,
    /// Intermediates kept for tests and debugging (`cargo test` asserts on them).
    #[allow(dead_code)]
    pub canonical_request: String,
    #[allow(dead_code)]
    pub string_to_sign: String,
    #[allow(dead_code)]
    pub signature: String,
    #[allow(dead_code)]
    pub signed_headers: String,
    #[allow(dead_code)]
    pub payload_hash: String,
}

pub fn sign_v4(input: &SignInput) -> Signed {
    let payload_hash = sha256_hex(input.payload);
    let mut headers = input.headers.clone();
    headers.entry("host".into()).or_default();
    let mut names: Vec<String> = headers.keys().map(|k| k.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    let canonical_headers: String = names
        .iter()
        .map(|n| {
            let v = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            format!("{n}:{v}\n")
        })
        .collect();
    let signed_headers = names.join(";");
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        input.method, input.canonical_uri, input.canonical_query, canonical_headers, signed_headers, payload_hash
    );
    let date = &input.amz_date[..8.min(input.amz_date.len())];
    let scope = format!("{date}/{}/{}/aws4_request", input.region, input.service);
    let hashed_cr = sha256_hex(canonical_request.as_bytes());
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{}\n{}\n{}", input.amz_date, scope, hashed_cr);
    let k_date = hmac(format!("AWS4{}", input.secret_key).as_bytes(), date.as_bytes());
    let k_region = hmac(&k_date, input.region.as_bytes());
    let k_service = hmac(&k_region, input.service.as_bytes());
    let k_signing = hmac(&k_service, b"aws4_request");
    let signature = hex(&hmac(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        input.access_key, scope, signed_headers, signature
    );
    Signed { authorization, canonical_request, string_to_sign, signature, signed_headers, payload_hash }
}

/// Parse a small subset of URLs (`scheme://authority/path?query`).
pub fn split_url(url: &str) -> (String, String, String) {
    let no_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let (authority, rest) = match no_scheme.find('/') {
        Some(i) => (&no_scheme[..i], &no_scheme[i..]),
        None => (no_scheme, "/"),
    };
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, q),
        None => (rest, ""),
    };
    (authority.to_string(), if path.is_empty() { "/".into() } else { path.to_string() }, query.to_string())
}

pub fn now_amz_date() -> String {
    Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

pub struct S3Client {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
    pub agent: ureq::Agent,
}

pub struct RemoteObject {
    /// Full object key; kept for tests and diagnostics (sync works on `rel`).
    #[allow(dead_code)]
    pub key: String,
    pub rel: String,
    pub last_modified: i64,
}

impl S3Client {
    pub fn from_config(cfg: &SyncConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout_read(std::time::Duration::from_secs(60))
            .timeout_write(std::time::Duration::from_secs(60))
            .build();
        Self {
            endpoint: cfg.effective_endpoint().trim_end_matches('/').to_string(),
            region: if cfg.region.trim().is_empty() { "auto".into() } else { cfg.region.trim().to_string() },
            bucket: cfg.bucket.trim().to_string(),
            prefix: cfg.prefix.trim().to_string(),
            access_key: cfg.access_key.trim().to_string(),
            secret_key: cfg.secret_key.trim().to_string(),
            agent,
        }
    }

    fn object_url(&self, rel: &str) -> String {
        let key = format!("{}{}", self.prefix, rel);
        let encoded: Vec<String> = key.split('/').map(|seg| uri_encode(seg, true)).collect();
        format!("{}/{}/{}", self.endpoint, uri_encode(&self.bucket, true), encoded.join("/"))
    }

    fn signed_request(
        &self,
        method: &str,
        url: &str,
        extra_headers: BTreeMap<String, String>,
        payload: &[u8],
    ) -> Result<ureq::Request, String> {
        let (host, path, query_raw) = split_url(url);
        let canonical_uri = if path.is_empty() { "/".into() } else { path.clone() };
        let mut qpairs: Vec<(String, String)> = Vec::new();
        if !query_raw.is_empty() {
            for part in query_raw.split('&') {
                let (k, v) = part.split_once('=').unwrap_or((part, ""));
                qpairs.push((decode_component(k), decode_component(v)));
            }
        }
        let cq = canonical_query(&qpairs);
        let amz_date = now_amz_date();
        let payload_hash = sha256_hex(payload);
        let mut headers = extra_headers.clone();
        headers.insert("host".into(), host);
        headers.insert("x-amz-content-sha256".into(), payload_hash);
        headers.insert("x-amz-date".into(), amz_date.clone());
        let signed = sign_v4(&SignInput {
            method,
            canonical_uri: &canonical_uri,
            canonical_query: &cq,
            headers: headers.clone(),
            payload,
            access_key: &self.access_key,
            secret_key: &self.secret_key,
            region: &self.region,
            service: "s3",
            amz_date: &amz_date,
        });
        let mut req = self.agent.request(method, url);
        for (k, v) in headers.iter() {
            if k == "host" {
                continue;
            }
            req = req.set(k, v);
        }
        req = req.set("Authorization", &signed.authorization);
        Ok(req)
    }

    /// List all objects under `prefix` (paging via continuation-token, max-keys=1000).
    pub fn list_objects(&self, max_keys: usize) -> Result<Vec<RemoteObject>, String> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..1000 {
            let mut pairs: Vec<(String, String)> = vec![
                ("list-type".into(), "2".into()),
                ("max-keys".into(), max_keys.to_string()),
            ];
            if !self.prefix.is_empty() {
                pairs.push(("prefix".into(), self.prefix.clone()));
            }
            if let Some(t) = &token {
                pairs.push(("continuation-token".into(), t.clone()));
            }
            let query = canonical_query(&pairs);
            let url = format!("{}/{}?{}", self.endpoint, uri_encode(&self.bucket, true), query);
            let req = self.signed_request("GET", &url, BTreeMap::new(), b"")?;
            let resp = req.call().map_err(|e| format!("ListObjectsV2 失败: {e}"))?;
            let body = resp.into_string().map_err(|e| format!("ListObjectsV2 读取失败: {e}"))?;
            let page = parse_list_xml(&body, &self.prefix)?;
            out.extend(page.objects);
            if !page.is_truncated {
                break;
            }
            match page.next_token {
                Some(t) if !t.is_empty() => token = Some(t),
                _ => break,
            }
        }
        Ok(out)
    }

    pub fn put_object(&self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let url = self.object_url(rel);
        let mut extra = BTreeMap::new();
        extra.insert("content-type".into(), "text/markdown; charset=utf-8".into());
        let req = self.signed_request("PUT", &url, extra, bytes)?;
        let resp = req.send_bytes(bytes).map_err(|e| format!("PUT 失败: {e}"))?;
        let status = resp.status();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!("PUT HTTP {status}"))
        }
    }

    pub fn get_object(&self, rel: &str) -> Result<Vec<u8>, String> {
        let url = self.object_url(rel);
        let req = self.signed_request("GET", &url, BTreeMap::new(), b"")?;
        let resp = req.call().map_err(|e| format!("GET 失败: {e}"))?;
        let mut buf = Vec::new();
        use std::io::Read;
        resp.into_reader().read_to_end(&mut buf).map_err(|e| format!("GET 读取失败: {e}"))?;
        Ok(buf)
    }

    pub fn test_connection(&self) -> Result<usize, String> {
        let objs = self.list_objects(1)?;
        Ok(objs.len())
    }
}

fn decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 && i + 2 <= bytes.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[derive(Default)]
pub struct ListPage {
    pub objects: Vec<RemoteObject>,
    pub is_truncated: bool,
    pub next_token: Option<String>,
}

fn xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    Some(block[start..end].to_string())
}

/// Parse ListBucketResult XML (Contents, Key, LastModified, IsTruncated, NextContinuationToken).
/// Filters to `.md` objects under prefix and skips `.obsidian/`, `.trash/`, `.runenote/`.
pub fn parse_list_xml(xml: &str, prefix: &str) -> Result<ListPage, String> {
    let mut page = ListPage::default();
    page.is_truncated = xml_tag(xml, "IsTruncated").map(|v| v.trim() == "true").unwrap_or(false);
    page.next_token = xml_tag(xml, "NextContinuationToken");
    let mut rest = xml;
    while let Some(start) = rest.find("<Contents>") {
        let after = &rest[start + "<Contents>".len()..];
        let Some(end) = after.find("</Contents>") else { break };
        let block = &after[..end];
        rest = &after[end + "</Contents>".len()..];
        let Some(key) = xml_tag(block, "Key") else { continue };
        let rel = key.strip_prefix(prefix).unwrap_or(&key).trim_start_matches('/').to_string();
        if rel.is_empty() || !rel.ends_with(".md") || !syncable_rel(&rel) {
            continue;
        }
        let lm = xml_tag(block, "LastModified")
            .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        page.objects.push(RemoteObject { key, rel, last_modified: lm });
    }
    Ok(page)
}

pub fn syncable_rel(rel: &str) -> bool {
    let comps: Vec<&str> = rel.split('/').collect();
    if comps
        .iter()
        .any(|c| *c == ".obsidian" || *c == ".trash" || *c == ".runenote" || c.starts_with('.'))
    {
        return false;
    }
    // Conflict copies stay local; uploading them would make them fight across devices.
    let Some(name) = comps.last() else { return false };
    !name.contains(".conflict-")
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SyncFile {
    pub sha256: String,
    pub last_synced_mtime: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SyncManifest {
    pub last_sync: i64,
    pub files: BTreeMap<String, SyncFile>,
    /// Last hub `seq` this vault has seen (Hub mode only; `0` until the first hub round).
    pub hub_seq: u64,
}

pub fn load_manifest(path: &Path) -> SyncManifest {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_manifest(path: &Path, m: &SyncManifest) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, serde_json::to_string_pretty(m).unwrap_or_default()).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncAction {
    Upload,
    Download,
    Skip,
    Conflict,
}

/// Decide what to do when the file exists on both sides with different content.
/// `delta` is |local mtime - remote last_modified| in seconds.
pub fn decide_sync(
    local_sha: &str,
    local_mtime: i64,
    remote_sha: &str,
    remote_mtime: i64,
    last_synced: Option<&SyncFile>,
) -> SyncAction {
    if local_sha == remote_sha {
        return SyncAction::Skip;
    }
    let both_changed = last_synced
        .map(|l| l.sha256 != local_sha && l.sha256 != remote_sha)
        .unwrap_or(false);
    let delta = (local_mtime - remote_mtime).abs();
    if both_changed || delta <= 60 {
        return SyncAction::Conflict;
    }
    if local_mtime > remote_mtime { SyncAction::Upload } else { SyncAction::Download }
}

/// `dir/stem.conflict-YYYYMMDD-HHMMSS.md`
pub fn conflict_rel(rel: &str, stamp: &str) -> String {
    let path = Path::new(rel);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(rel);
    let name = format!("{stem}.conflict-{stamp}.md");
    match path.parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()) {
        Some(parent) => format!("{parent}/{name}"),
        None => name,
    }
}

pub fn mtime_secs(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn local_files(root: &Path) -> Vec<(NoteMeta, String, i64)> {
    let (notes, _) = vault::scan(root);
    notes
        .into_iter()
        .filter(|n| syncable_rel(&n.rel))
        .map(|n| {
            let path = root.join(&n.rel);
            let bytes = fs::read(&path).unwrap_or_default();
            let sha = sha256_hex(&bytes);
            let mtime = mtime_secs(&path);
            (n, sha, mtime)
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub conflicts: usize,
    pub errors: Vec<String>,
}

impl SyncReport {
    pub fn summary(&self) -> String {
        if self.errors.is_empty() {
            format!("同步: ↑{} ↓{} ~{} ⚠{}", self.uploaded, self.downloaded, self.skipped, self.conflicts)
        } else {
            format!(
                "同步失败: {}（↑{} ↓{} ~{} ⚠{}）",
                self.errors.first().map(String::as_str).unwrap_or("错误"),
                self.uploaded,
                self.downloaded,
                self.skipped,
                self.conflicts
            )
        }
    }
    pub fn status_short(&self) -> String {
        format!("云: ↑{} ↓{}", self.uploaded, self.downloaded)
    }
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Two-way sync of `.md` files. Never propagates deletions.
pub fn sync_vault(root: &Path, client: &S3Client, manifest: &mut SyncManifest, stamp: &str) -> Result<SyncReport, String> {
    let remote_list = client.list_objects(1000)?;
    let mut remote: BTreeMap<String, RemoteObject> = BTreeMap::new();
    for o in remote_list {
        remote.insert(o.rel.clone(), o);
    }
    let local: BTreeMap<String, (NoteMeta, String, i64)> = local_files(root)
        .into_iter()
        .map(|(n, sha, mt)| (n.rel.clone(), (n, sha, mt)))
        .collect();
    let rels: BTreeSet<String> = remote.keys().chain(local.keys()).cloned().collect();
    let mut report = SyncReport::default();

    for rel in rels {
        match (local.get(&rel), remote.get(&rel)) {
            (Some((_, lsha, lmt)), None) => {
                let bytes = fs::read(root.join(&rel)).unwrap_or_default();
                match client.put_object(&rel, &bytes) {
                    Ok(()) => {
                        report.uploaded += 1;
                        manifest.files.insert(rel.clone(), SyncFile { sha256: lsha.clone(), last_synced_mtime: *lmt });
                    }
                    Err(e) => report.errors.push(e),
                }
            }
            (None, Some(robj)) => match client.get_object(&rel) {
                Ok(bytes) => {
                    if let Some(path) = vault::note_path(root, &rel) {
                        if let Some(parent) = path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if fs::write(&path, &bytes).is_ok() {
                            report.downloaded += 1;
                            let sha = sha256_hex(&bytes);
                            manifest.files.insert(
                                rel.clone(),
                                SyncFile { sha256: sha, last_synced_mtime: robj.last_modified },
                            );
                        }
                    }
                }
                Err(e) => report.errors.push(e),
            },
            (Some((_, lsha, lmt)), Some(robj)) => {
                let remote_bytes = match client.get_object(&rel) {
                    Ok(b) => b,
                    Err(e) => {
                        report.errors.push(e);
                        continue;
                    }
                };
                let rsha = sha256_hex(&remote_bytes);
                let action = decide_sync(lsha, *lmt, &rsha, robj.last_modified, manifest.files.get(&rel));
                match action {
                    SyncAction::Skip => {
                        report.skipped += 1;
                        manifest.files.insert(rel.clone(), SyncFile { sha256: lsha.clone(), last_synced_mtime: *lmt });
                    }
                    SyncAction::Upload => {
                        let bytes = fs::read(root.join(&rel)).unwrap_or_default();
                        match client.put_object(&rel, &bytes) {
                            Ok(()) => {
                                report.uploaded += 1;
                                manifest.files.insert(rel.clone(), SyncFile { sha256: lsha.clone(), last_synced_mtime: *lmt });
                            }
                            Err(e) => report.errors.push(e),
                        }
                    }
                    SyncAction::Download => {
                        if let Some(path) = vault::note_path(root, &rel) {
                            if fs::write(&path, &remote_bytes).is_ok() {
                                report.downloaded += 1;
                                manifest.files.insert(
                                    rel.clone(),
                                    SyncFile { sha256: rsha, last_synced_mtime: robj.last_modified },
                                );
                            }
                        }
                    }
                    SyncAction::Conflict => {
                        let crel = conflict_rel(&rel, stamp);
                        if let Some(path) = vault::note_path(root, &crel) {
                            if let Some(parent) = path.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            if fs::write(&path, &remote_bytes).is_ok() {
                                report.conflicts += 1;
                            }
                        }
                    }
                }
            }
            (None, None) => {}
        }
    }
    manifest.last_sync = now_secs();
    Ok(report)
}

/// Run sync in a background thread; returns the thread handle and updates shared result slot.
pub type SyncSlot = Arc<std::sync::Mutex<Option<Result<SyncReport, String>>>>;

pub fn spawn_sync(root: std::path::PathBuf, cfg: SyncConfig, state_path: std::path::PathBuf) -> SyncSlot {
    let slot: SyncSlot = Arc::new(std::sync::Mutex::new(None));
    let slot2 = Arc::clone(&slot);
    std::thread::spawn(move || {
        if !cfg.configured() {
            if let Ok(mut s) = slot2.lock() {
                *s = Some(Err("同步未配置（endpoint / bucket / 密钥，或 hub_url / hub_token）".into()));
            }
            return;
        }
        // Hub mode (sync.hub_url filled) replaces S3 completely; S3 stays untouched otherwise.
        if cfg.hub_mode() {
            let mut manifest = load_manifest(&state_path);
            let result = crate::hub::sync_hub_vault(&root, &cfg, &mut manifest, &now_stamp());
            if result.is_ok() {
                let _ = save_manifest(&state_path, &manifest);
            }
            if let Ok(mut s) = slot2.lock() {
                *s = Some(result);
            }
            return;
        }
        let client = S3Client::from_config(&cfg);
        let mut manifest = load_manifest(&state_path);
        let result = sync_vault(&root, &client, &mut manifest, &now_stamp());
        if result.is_ok() {
            let _ = save_manifest(&state_path, &manifest);
        }
        if let Ok(mut s) = slot2.lock() {
            *s = Some(result);
        }
    });
    slot
}

/// Test a connection in a background thread.
pub fn spawn_test_connection(cfg: SyncConfig) -> Arc<std::sync::Mutex<Option<Result<usize, String>>>> {
    let slot = Arc::new(std::sync::Mutex::new(None));
    let slot2 = Arc::clone(&slot);
    std::thread::spawn(move || {
        if cfg.hub_mode() {
            let res = crate::hub::HubClient::from_config(&cfg).test();
            if let Ok(mut s) = slot2.lock() {
                *s = Some(res);
            }
            return;
        }
        let client = S3Client::from_config(&cfg);
        let res = if cfg.bucket.trim().is_empty() || cfg.effective_endpoint().trim().is_empty() {
            Err("请填写 endpoint 与 bucket".into())
        } else {
            client.test_connection()
        };
        if let Ok(mut s) = slot2.lock() {
            *s = Some(res);
        }
    });
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    const AK: &str = "AKIAIOSFODNN7EXAMPLE";
    const SK: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

    #[test]
    fn sigv4_get_object_aws_known_vector() {
        let mut headers = BTreeMap::new();
        headers.insert("host".into(), "examplebucket.s3.amazonaws.com".into());
        headers.insert("range".into(), "bytes=0-9".into());
        headers.insert("x-amz-content-sha256".into(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into());
        headers.insert("x-amz-date".into(), "20130524T000000Z".into());
        let signed = sign_v4(&SignInput {
            method: "GET",
            canonical_uri: "/test.txt",
            canonical_query: "",
            headers,
            payload: b"",
            access_key: AK,
            secret_key: SK,
            region: "us-east-1",
            service: "s3",
            amz_date: "20130524T000000Z",
        });
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert_eq!(signed.signature, "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41");
        assert!(signed.canonical_request.contains("host;range;x-amz-content-sha256;x-amz-date"));
    }

    #[test]
    fn sigv4_put_object_aws_known_vector() {
        let body = b"Welcome to Amazon S3.";
        let payload_hash = sha256_hex(body);
        assert_eq!(payload_hash, "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072");
        let mut headers = BTreeMap::new();
        headers.insert("date".into(), "Fri, 24 May 2013 00:00:00 GMT".into());
        headers.insert("host".into(), "examplebucket.s3.amazonaws.com".into());
        headers.insert("x-amz-content-sha256".into(), payload_hash.clone());
        headers.insert("x-amz-date".into(), "20130524T000000Z".into());
        headers.insert("x-amz-storage-class".into(), "REDUCED_REDUNDANCY".into());
        let signed = sign_v4(&SignInput {
            method: "PUT",
            canonical_uri: "/test%24file.text",
            canonical_query: "",
            headers,
            payload: body,
            access_key: AK,
            secret_key: SK,
            region: "us-east-1",
            service: "s3",
            amz_date: "20130524T000000Z",
        });
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class, Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
        assert_eq!(signed.signature, "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd");
    }

    #[test]
    fn uri_encode_rules() {
        assert_eq!(uri_encode("test$file.text", true), "test%24file.text");
        assert_eq!(uri_encode("a/b.md", false), "a/b.md");
        assert_eq!(uri_encode("欢迎.md", true), "%E6%AC%A2%E8%BF%8E.md");
        assert_eq!(uri_encode("a b~_-", true), "a%20b~_-");
    }

    #[test]
    fn canonical_query_sorts_and_encodes() {
        let q = canonical_query(&[
            ("prefix".into(), "runenote/".into()),
            ("list-type".into(), "2".into()),
            ("max-keys".into(), "1000".into()),
        ]);
        assert_eq!(q, "list-type=2&max-keys=1000&prefix=runenote%2F");
    }

    #[test]
    fn decide_sync_newer_side_wins_outside_window() {
        let old = SyncFile { sha256: "old-local".into(), last_synced_mtime: 0 };
        assert_eq!(decide_sync("old-local", 2000, "old-remote", 1000, Some(&old)), SyncAction::Upload);
        assert_eq!(decide_sync("old-local", 1000, "new-remote", 2000, Some(&old)), SyncAction::Download);
    }

    #[test]
    fn decide_sync_within_60s_is_conflict() {
        assert_eq!(decide_sync("a", 1000, "b", 1059, None), SyncAction::Conflict);
        assert_eq!(decide_sync("a", 1061, "b", 1000, None), SyncAction::Upload);
        assert_eq!(decide_sync("a", 1000, "b", 1061, None), SyncAction::Download);
    }

    #[test]
    fn decide_sync_same_sha_skips() {
        assert_eq!(decide_sync("same", 1000, "same", 9999, None), SyncAction::Skip);
    }

    #[test]
    fn decide_sync_both_changed_since_last_sync_conflicts_even_if_far() {
        let last = SyncFile { sha256: "base".into(), last_synced_mtime: 100 };
        assert_eq!(decide_sync("L", 5000, "R", 100, Some(&last)), SyncAction::Conflict);
        assert_eq!(decide_sync("base", 5000, "R", 100, Some(&last)), SyncAction::Upload);
    }

    #[test]
    fn conflict_rel_is_sibling_with_timestamp() {
        assert_eq!(conflict_rel("欢迎.md", "20261218-101500"), "欢迎.conflict-20261218-101500.md");
        assert_eq!(conflict_rel("dir/a.md", "20261218-101500"), "dir/a.conflict-20261218-101500.md");
    }

    #[test]
    fn list_xml_parses_objects_and_pagination() {
        let xml = r#"<?xml version="1.0"?><ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>tok2</NextContinuationToken>
        <Contents><Key>runenote/a.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        <Contents><Key>runenote/dir/b.md</Key><LastModified>2026-12-18T00:00:05.000Z</LastModified></Contents>
        <Contents><Key>runenote/.obsidian/x.md</Key><LastModified>2026-12-18T00:00:05.000Z</LastModified></Contents>
        <Contents><Key>runenote/pic.png</Key><LastModified>2026-12-18T00:00:05.000Z</LastModified></Contents>
        </ListBucketResult>"#;
        let page = parse_list_xml(xml, "runenote/").unwrap();
        assert!(page.is_truncated);
        assert_eq!(page.next_token.as_deref(), Some("tok2"));
        assert_eq!(page.objects.len(), 2);
        assert_eq!(page.objects[0].rel, "a.md");
        assert_eq!(page.objects[1].rel, "dir/b.md");
        assert_eq!(page.objects[0].last_modified, 1797552000);
    }

    #[test]
    fn manifest_roundtrip() {
        let dir = std::env::temp_dir().join(format!("runenote-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("sync-state.json");
        let mut m = SyncManifest::default();
        m.files.insert("a.md".into(), SyncFile { sha256: "abc".into(), last_synced_mtime: 123 });
        save_manifest(&path, &m).unwrap();
        assert_eq!(load_manifest(&path), m);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_summary_format_matches_brief() {
        let r = SyncReport { uploaded: 3, downloaded: 1, skipped: 5, conflicts: 0, errors: vec![] };
        assert_eq!(r.summary(), "同步: ↑3 ↓1 ~5 ⚠0");
        assert_eq!(r.status_short(), "云: ↑3 ↓1");
    }

    #[test]
    fn split_url_handles_port_and_port() {
        let (host, path, query) = split_url("http://127.0.0.1:9000/bucket/a%20b.md?x=1");
        assert_eq!(host, "127.0.0.1:9000");
        assert_eq!(path, "/bucket/a%20b.md");
        assert_eq!(query, "x=1");
    }

    #[test]
    fn conflict_copies_are_not_syncable() {
        assert!(syncable_rel("notes/hello.md"));
        assert!(!syncable_rel("b.conflict-20261218-123456.md"));
        assert!(!syncable_rel("sub/a.conflict-20260101-000000.md"));
        assert!(!syncable_rel(".obsidian/x.md"));
        assert!(!syncable_rel(".trash/x.md"));
    }
}
