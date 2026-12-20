//! S3 SigV4 signing, ListObjectsV2/PUT/GET and two-way `.md` synchronization.
//! Image attachments under `assets/**` (png/jpg/jpeg/gif/webp, ≤ 8 MiB) sync alongside notes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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

/// Normalize an S3 key prefix: drop leading slashes, collapse empty segments and make sure a
/// non-empty prefix ends with exactly one `/`. `""` stays `""` (bucket root).
pub fn normalize_prefix(prefix: &str) -> String {
    let parts: Vec<&str> = prefix.trim().split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}/", parts.join("/"))
    }
}

/// Match `text` against a glob with `*` (any run of characters except `/`), `**` (any run
/// including `/`) and `?` (exactly one character except `/`). The matcher is total: malformed
/// or empty patterns simply never panic, they just fail (or match as literals).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = text.chars().collect();
    // dp[j] = the pattern prefix seen so far matches text[..j]. A small DP (patterns and
    // paths are short) keeps full backtracking, including revisiting an earlier `**`.
    let mut dp = vec![false; s.len() + 1];
    dp[0] = true;
    let mut i = 0;
    while i < pat.len() {
        let mut next = vec![false; s.len() + 1];
        match pat[i] {
            '*' => {
                let double = pat.get(i + 1) == Some(&'*');
                next[0] = dp[0];
                for j in 1..=s.len() {
                    let can_consume = double || s[j - 1] != '/';
                    next[j] = dp[j] || (next[j - 1] && can_consume);
                }
                i += if double { 2 } else { 1 };
            }
            '?' => {
                for j in 1..=s.len() {
                    next[j] = dp[j - 1] && s[j - 1] != '/';
                }
                i += 1;
            }
            c => {
                for j in 1..=s.len() {
                    next[j] = dp[j - 1] && s[j - 1] == c;
                }
                i += 1;
            }
        }
        dp = next;
    }
    dp[s.len()]
}

/// True when a vault-relative path matches one of the `sync.ignore` patterns. Semantics
/// follow gitignore loosely: patterns without `/` match any path component (`*.tmp`,
/// `.trash/`), patterns with `/` match the whole relative path (`drafts/**`), a trailing `/`
/// marks a directory and blank/`#` lines are skipped. Never panics.
pub fn is_sync_ignored(rel: &str, patterns: &[String]) -> bool {
    let rel = rel.replace('\\', "/");
    let rel = rel.trim_start_matches("./").trim_start_matches('/');
    if rel.is_empty() {
        return false;
    }
    for raw in patterns {
        let pat = raw.trim();
        if pat.is_empty() || pat.starts_with('#') {
            continue;
        }
        let dir_only = pat.ends_with('/');
        let pat = pat.trim_end_matches('/');
        if pat.is_empty() {
            continue;
        }
        let hit = if pat.contains('/') {
            glob_match(pat, rel) || (dir_only && rel.starts_with(&format!("{pat}/")))
        } else {
            rel.split('/').any(|comp| glob_match(pat, comp))
        };
        if hit {
            return true;
        }
    }
    false
}

/// Split the settings text into ignore patterns: one per line or comma/semicolon separated.
/// Blank entries are dropped; duplicates keep their first occurrence.
pub fn parse_ignore_patterns(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split(['\n', '\r', ',', ';']) {
        let p = part.trim();
        if !p.is_empty() && !out.iter().any(|e| e == p) {
            out.push(p.to_string());
        }
    }
    out
}

/// `sync.interval_minutes` from the settings text; `0` (manual only) on junk.
pub fn parse_interval_minutes(text: &str) -> u32 {
    text.trim().parse::<u32>().unwrap_or(0).min(1440)
}

pub struct S3Client {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
    /// `sync.ignore` globs applied to both the local scan and the remote listing.
    pub ignore: Vec<String>,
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
            prefix: normalize_prefix(&cfg.prefix),
            access_key: cfg.access_key.trim().to_string(),
            secret_key: cfg.secret_key.trim().to_string(),
            ignore: cfg.ignore.clone(),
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

    /// One ListObjectsV2 request (a single page), filtered by prefix and `sync.ignore`.
    pub fn list_page(&self, max_keys: usize, token: Option<&str>) -> Result<ListPage, String> {
        let mut pairs: Vec<(String, String)> = vec![
            ("list-type".into(), "2".into()),
            ("max-keys".into(), max_keys.to_string()),
        ];
        if !self.prefix.is_empty() {
            pairs.push(("prefix".into(), self.prefix.clone()));
        }
        if let Some(t) = token {
            pairs.push(("continuation-token".into(), t.to_string()));
        }
        let query = canonical_query(&pairs);
        let url = format!("{}/{}?{}", self.endpoint, uri_encode(&self.bucket, true), query);
        retry_once(|| {
            let req = self.signed_request("GET", &url, BTreeMap::new(), b"")?;
            let resp = req.call().map_err(|e| format!("ListObjectsV2 失败: {e}"))?;
            let body = resp.into_string().map_err(|e| format!("ListObjectsV2 读取失败: {e}"))?;
            parse_list_xml_with(&body, &self.prefix, &self.ignore)
        })
    }

    /// List all objects under `prefix` (paging via continuation-token).
    pub fn list_objects(&self, max_keys: usize) -> Result<Vec<RemoteObject>, String> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..1000 {
            let page = self.list_page(max_keys, token.as_deref())?;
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
        extra.insert("content-type".into(), content_type_for(rel).to_string());
        retry_once(|| {
            let req = self.signed_request("PUT", &url, extra.clone(), bytes)?;
            let resp = req.send_bytes(bytes).map_err(|e| format!("PUT 失败: {e}"))?;
            let status = resp.status();
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(format!("PUT HTTP {status}"))
            }
        })
    }

    pub fn get_object(&self, rel: &str) -> Result<Vec<u8>, String> {
        let url = self.object_url(rel);
        retry_once(|| {
            let req = self.signed_request("GET", &url, BTreeMap::new(), b"")?;
            let resp = req.call().map_err(|e| format!("GET 失败: {e}"))?;
            let mut buf = Vec::new();
            use std::io::Read;
            resp.into_reader().read_to_end(&mut buf).map_err(|e| format!("GET 读取失败: {e}"))?;
            Ok(buf)
        })
    }

    /// DELETE an object (only used when "propagate deletions" is switched on). A missing key
    /// (404) counts as success — the desired state is "gone".
    pub fn delete_object(&self, rel: &str) -> Result<(), String> {
        let url = self.object_url(rel);
        retry_once(|| {
            let req = self.signed_request("DELETE", &url, BTreeMap::new(), b"")?;
            match req.call() {
                Ok(resp) if (200..300).contains(&resp.status()) => Ok(()),
                Ok(resp) => Err(format!("DELETE HTTP {}", resp.status())),
                Err(ureq::Error::Status(404, _)) => Ok(()),
                Err(e) => Err(format!("DELETE 失败: {e}")),
            }
        })
    }

    /// Plain count kept for hub/tests; the settings page uses [`Self::test_connection_info`].
    #[allow(dead_code)]
    pub fn test_connection(&self) -> Result<usize, String> {
        Ok(self.test_connection_info()?.objects)
    }

    /// First listing page, summarized for the settings "测试连接" line: object count, first
    /// key and whether the bucket has more. A permission failure gets a clear hint instead
    /// of a bare 403; credentials are never echoed.
    pub fn test_connection_info(&self) -> Result<ConnectionInfo, String> {
        let page = self.list_page(1000, None).map_err(describe_list_error)?;
        Ok(ConnectionInfo {
            objects: page.objects.len(),
            first_key: page.objects.first().map(|o| o.key.clone()),
            truncated: page.is_truncated,
        })
    }
}

/// What the S3 connection test can say without extra permissions: how many syncable
/// objects the first listing page returned, the first key, and whether there are more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub objects: usize,
    pub first_key: Option<String>,
    pub truncated: bool,
}

impl ConnectionInfo {
    pub fn summary(&self) -> String {
        if self.objects == 0 {
            return "空桶（0 个对象）".into();
        }
        let mut s = format!("{} 个对象", self.objects);
        if self.truncated {
            s.push_str("（首页，可能还有更多）");
        }
        if let Some(key) = &self.first_key {
            s.push_str(&format!("，首 key: {key}"));
        }
        s
    }
}

/// Turn a ListObjectsV2 failure into a readable hint. 403/AccessDenied usually means the
/// key may read objects but not list the bucket; other errors pass through unchanged.
pub fn describe_list_error(err: String) -> String {
    let l = err.to_ascii_lowercase();
    if l.contains("403") || l.contains("accessdenied") || l.contains("access denied") {
        format!("无法列出对象（可能缺少 ListBucket 权限）: {err}")
    } else {
        err
    }
}

/// Backoff before the single retry.
pub const RETRY_BACKOFF_MS: u64 = 250;

/// Failures worth one retry: HTTP 5xx and transport/timeout errors. A 4xx (bad credentials,
/// missing bucket) is the caller's problem and is reported as-is.
pub fn is_retryable(err: &str) -> bool {
    let l = err.to_ascii_lowercase();
    if l.contains("status code 5") || l.contains("http 5") {
        return true;
    }
    l.contains("timed out")
        || l.contains("timeout")
        || l.contains("connection reset")
        || l.contains("broken pipe")
        || l.contains("temporarily")
        || l.contains("try again")
}

/// Run `op`, retrying exactly once after a short backoff when the error looks transient.
pub fn retry_once<T>(op: impl Fn() -> Result<T, String>) -> Result<T, String> {
    match op() {
        Ok(v) => Ok(v),
        Err(e) if is_retryable(&e) => {
            std::thread::sleep(std::time::Duration::from_millis(RETRY_BACKOFF_MS));
            op()
        }
        Err(e) => Err(e),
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
    Some(xml_unescape(&block[start..end]))
}

/// Decode the XML entities S3 puts in keys and continuation tokens (`&amp;`, `&lt;`, `&gt;`,
/// `&quot;`, `&apos;` plus numeric `&#NN;` / `&#xHH;`). Unknown entities stay literal.
pub fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let mut adv = 0usize;
        let decoded = match tail.find(';') {
            Some(j) if j > 1 && j <= 12 => {
                let ent = &tail[1..j];
                let d = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => {
                        let code = ent.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok(),
                            None => n.parse::<u32>().ok(),
                        });
                        code.and_then(char::from_u32)
                    }
                };
                if d.is_some() {
                    adv = j + 1;
                }
                d
            }
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[adv..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parse ListBucketResult XML (Contents, Key, LastModified, IsTruncated, NextContinuationToken).
/// Filters to `.md` notes and `assets/**` images under prefix, skipping `.obsidian/`,
/// `.trash/`, `.runenote/`, conflict copies, ignored globs and oversized attachments.
#[allow(dead_code)]
pub fn parse_list_xml(xml: &str, prefix: &str) -> Result<ListPage, String> {
    parse_list_xml_with(xml, prefix, &[])
}

/// [`parse_list_xml`] that also drops paths matching the `sync.ignore` globs, so ignored
/// notes are never downloaded, compared or deleted remotely.
pub fn parse_list_xml_with(xml: &str, prefix: &str, ignore: &[String]) -> Result<ListPage, String> {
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
        if rel.is_empty() || !syncable_rel_with(&rel, ignore) {
            continue;
        }
        // Attachments over the cap are skipped like any other non-syncable object; the size
        // element is optional, so a listing without it stays permissive (checked on GET).
        if is_asset_rel(&rel) {
            let size = xml_tag(block, "Size").and_then(|s| s.trim().parse::<u64>().ok());
            if size.map(|s| s > MAX_ASSET_BYTES).unwrap_or(false) {
                continue;
            }
        }
        let lm = xml_tag(block, "LastModified")
            .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        page.objects.push(RemoteObject { key, rel, last_modified: lm });
    }
    Ok(page)
}

/// `.md` suffix matched case-insensitively, so `笔记.MD` is treated as a note everywhere.
pub fn has_md_ext(rel: &str) -> bool {
    match rel.rsplit_once('.') {
        Some((_, ext)) => ext.eq_ignore_ascii_case("md"),
        None => false,
    }
}

/// Largest attachment either sync engine carries (matches the hub's 8 MiB request cap).
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
/// Image extensions accepted under `assets/**` (matched case-insensitively).
pub const ASSET_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// True for a whitelisted image attachment under the vault's top-level `assets/` directory.
/// Rejects hidden components, `..`, empty components, backslashes and conflict copies, so a
/// path accepted here is safe to join onto a vault root.
pub fn is_asset_rel(rel: &str) -> bool {
    if rel.contains('\\') {
        return false;
    }
    // `assets` itself is a directory, never a file: require the `assets/` prefix.
    let Some(rest) = rel.strip_prefix("assets/") else { return false };
    if rest.is_empty() {
        return false;
    }
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." || comp.starts_with('.') {
            return false;
        }
    }
    let name = rest.rsplit('/').next().unwrap_or("");
    if name.contains(".conflict-") {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, ext)) => ASSET_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)),
        None => false,
    }
}

/// Any path sync may carry: Markdown notes plus `assets/**` image attachments.
pub fn is_sync_file_rel(rel: &str) -> bool {
    has_md_ext(rel) || is_asset_rel(rel)
}

/// Content-Type for a synced file: Markdown for notes, the image type for attachments.
pub fn content_type_for(rel: &str) -> &'static str {
    let ext = rel.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if ext.eq_ignore_ascii_case("png") {
        "image/png"
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        "image/jpeg"
    } else if ext.eq_ignore_ascii_case("gif") {
        "image/gif"
    } else if ext.eq_ignore_ascii_case("webp") {
        "image/webp"
    } else {
        "text/markdown; charset=utf-8"
    }
}

/// True for a path sync should see at all: a Markdown note or an `assets/**` image, with no
/// dot-directories and no conflict copies.
pub fn syncable_rel(rel: &str) -> bool {
    if !is_sync_file_rel(rel) {
        return false;
    }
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

/// [`syncable_rel`] plus the user's `sync.ignore` globs. Used for the local scan, the remote
/// listing and therefore also for delete propagation (an ignored path is simply never seen).
pub fn syncable_rel_with(rel: &str, ignore: &[String]) -> bool {
    syncable_rel(rel) && !is_sync_ignored(rel, ignore)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SyncFile {
    pub sha256: String,
    pub last_synced_mtime: i64,
}

/// Stat-keyed hash cache for one local file: `sha256` may be reused only while the file's
/// size and nanosecond mtime still match exactly. Missing/zero fields never match, so an
/// old or hand-edited manifest degrades to a full read + hash.
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct CachedFileMeta {
    pub sha256: String,
    pub size: u64,
    pub mtime_ns: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SyncManifest {
    pub last_sync: i64,
    pub files: BTreeMap<String, SyncFile>,
    /// Last hub `seq` this vault has seen (Hub mode only; `0` until the first hub round).
    pub hub_seq: u64,
    /// Local sha cache used to skip re-reading unchanged files. Entries are advisory: a
    /// mismatch (or a missing entry) always falls back to hashing the file.
    pub local_cache: BTreeMap<String, CachedFileMeta>,
}

pub fn load_manifest(path: &Path) -> SyncManifest {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Backup kept next to the manifest before an overwrite: `sync-state.json.bak`.
pub fn manifest_backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".bak");
    path.with_file_name(name)
}

/// Persist the manifest atomically: the previous file is kept as `.bak`, then the new JSON
/// goes to a sibling temp file that is renamed over `path`. A failed write leaves the old
/// state untouched and removes the temp file.
pub fn save_manifest(path: &Path, m: &SyncManifest) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    if path.exists() {
        fs::copy(path, manifest_backup_path(path)).map_err(|e| format!("备份同步状态失败: {e}"))?;
    }
    crate::state::write_private_file(path, text.as_bytes()).map_err(|e| e.to_string())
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

/// `dir/stem.conflict-YYYYMMDD-HHMMSS.<ext>`; the original extension is kept so an image
/// attachment stays a readable image (`.md` notes keep `.md`).
pub fn conflict_rel(rel: &str, stamp: &str) -> String {
    let path = Path::new(rel);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(rel);
    let ext = path.extension().and_then(|s| s.to_str()).filter(|e| !e.is_empty());
    let name = match ext {
        Some(ext) => format!("{stem}.conflict-{stamp}.{ext}"),
        None => format!("{stem}.conflict-{stamp}.md"),
    };
    match path.parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()) {
        Some(parent) => format!("{parent}/{name}"),
        None => name,
    }
}

/// Identity of a local file at one instant: byte length plus nanosecond mtime. `mtime_ns`
/// is signed and must be positive, so pre-epoch timestamps (or platforms/filesystems that
/// report 0) can never be mistaken for a valid cache key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    mtime_ns: i64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos()
        .try_into()
        .ok()?;
    if mtime_ns <= 0 {
        return None;
    }
    Some(FileStamp { size: meta.len(), mtime_ns })
}

fn stamp_secs(stamp: FileStamp) -> i64 {
    stamp.mtime_ns / 1_000_000_000
}

/// Per-run stat cache installed around a sync so the shared local scanner can reuse
/// manifest hashes. Thread-scoped (one sync run is synchronous) and always removed by the
/// guard; nested installs are not used.
#[derive(Default)]
struct LocalShaCache {
    entries: BTreeMap<String, CachedFileMeta>,
    /// Files whose sha was actually recomputed this run (unique paths).
    hashed: BTreeSet<String>,
    /// Files whose sha came from the manifest cache at least once and were never hashed.
    skipped: BTreeSet<String>,
    hashed_bytes: u64,
}

impl LocalShaCache {
    fn record_skip(&mut self, rel: &str) {
        if !self.hashed.contains(rel) {
            self.skipped.insert(rel.to_string());
        }
    }

    fn record_hash(&mut self, rel: &str, stamp: FileStamp, sha: &str, bytes: u64) {
        if self.hashed.insert(rel.to_string()) {
            self.hashed_bytes += bytes;
        }
        self.skipped.remove(rel);
        self.entries.insert(
            rel.to_string(),
            CachedFileMeta { sha256: sha.to_string(), size: stamp.size, mtime_ns: stamp.mtime_ns },
        );
    }
}

thread_local! {
    static LOCAL_SHA_CACHE: std::cell::RefCell<Option<LocalShaCache>> = const { std::cell::RefCell::new(None) };
}

/// Installs a [`LocalShaCache`] for the current thread and clears it on drop.
struct LocalShaCacheGuard;

impl LocalShaCacheGuard {
    /// Entries are only admitted when their sha is still the manifest's last-synced sha;
    /// anything else is ignored and will be hashed normally.
    fn install(manifest: &SyncManifest) -> Self {
        let entries = manifest
            .local_cache
            .iter()
            .filter(|(rel, cached)| manifest.files.get(*rel).map(|f| f.sha256 == cached.sha256).unwrap_or(false))
            .map(|(rel, cached)| (rel.clone(), cached.clone()))
            .collect();
        LOCAL_SHA_CACHE.with(|cell| *cell.borrow_mut() = Some(LocalShaCache { entries, ..Default::default() }));
        Self
    }

    /// `(hashed, skipped_hash, hashed_bytes)` for the run so far.
    fn stats(&self) -> (usize, usize, u64) {
        LOCAL_SHA_CACHE.with(|cell| {
            let cell = cell.borrow();
            match cell.as_ref() {
                Some(c) => (c.hashed.len(), c.skipped.len(), c.hashed_bytes),
                None => (0, 0, 0),
            }
        })
    }

    fn entries(&self) -> BTreeMap<String, CachedFileMeta> {
        LOCAL_SHA_CACHE.with(|cell| cell.borrow().as_ref().map(|c| c.entries.clone()).unwrap_or_default())
    }
}

impl Drop for LocalShaCacheGuard {
    fn drop(&mut self) {
        LOCAL_SHA_CACHE.with(|cell| *cell.borrow_mut() = None);
    }
}

/// Reuse a manifest sha only when the file still stats exactly as recorded.
fn cached_sha(rel: &str, stamp: FileStamp) -> Option<String> {
    LOCAL_SHA_CACHE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let cache = cell.as_mut()?;
        let entry = cache.entries.get(rel)?;
        if entry.sha256.is_empty() || entry.size != stamp.size || entry.mtime_ns != stamp.mtime_ns {
            return None;
        }
        let sha = entry.sha256.clone();
        cache.record_skip(rel);
        Some(sha)
    })
}

/// Remember a hash only when the metadata did not move across the read that produced it.
fn remember_hash(rel: &str, stamp: FileStamp, sha: &str, bytes: u64) {
    LOCAL_SHA_CACHE.with(|cell| {
        if let Some(cache) = cell.borrow_mut().as_mut() {
            cache.record_hash(rel, stamp, sha, bytes);
        }
    });
}

/// One local file from the scanner. `stamp` is set only when `sha` was verified against
/// exactly that stat (a cache hit, or a read bracketed by identical metadata).
struct ScannedFile {
    meta: NoteMeta,
    sha: String,
    mtime: i64,
    stamp: Option<FileStamp>,
    /// The sha was reused from the manifest cache instead of reading the file.
    cached: bool,
}

fn scan_local_file(root: &Path, rel: &str) -> ScannedFile {
    let path = root.join(rel);
    let meta = NoteMeta::from_rel(rel);
    let before = file_stamp(&path);
    if let Some(stamp) = before {
        if let Some(sha) = cached_sha(rel, stamp) {
            return ScannedFile { meta, sha, mtime: stamp_secs(stamp), stamp: Some(stamp), cached: true };
        }
    }
    let bytes = fs::read(&path).unwrap_or_default();
    let after = file_stamp(&path);
    let sha = sha256_hex(&bytes);
    let stamp = match (before, after) {
        (Some(b), Some(a)) if b == a && a.size == bytes.len() as u64 => Some(a),
        _ => None,
    };
    if let Some(st) = stamp {
        remember_hash(rel, st, &sha, bytes.len() as u64);
    }
    ScannedFile {
        meta,
        sha,
        mtime: after.or(before).map(stamp_secs).unwrap_or(0),
        stamp,
        cached: false,
    }
}

/// Walk the vault and hash every syncable file, reusing cached hashes when the scoped cache
/// allows it. This is the only local scanner, shared by the S3 and Hub engines.
fn scan_local_files(root: &Path, ignore: &[String]) -> Vec<ScannedFile> {
    let mut rels = Vec::new();
    walk_syncable(root, ignore, &mut rels);
    rels.sort();
    rels.dedup();
    rels.iter().map(|rel| scan_local_file(root, rel)).collect()
}

/// Convenience wrapper for an empty ignore list (kept for tests and callers with no config).
#[allow(dead_code)]
pub fn local_files(root: &Path) -> Vec<(NoteMeta, String, i64)> {
    local_files_with(root, &[])
}

/// [`local_files`] with `sync.ignore` applied to every collected path. Both sync engines go
/// through this one scanner, so S3 and Hub see the same set of local notes and attachments.
/// When a [`LocalShaCacheGuard`] is installed (sync runs do that from the manifest), files
/// whose size and nanosecond mtime are unchanged keep their previous sha without being read.
pub fn local_files_with(root: &Path, ignore: &[String]) -> Vec<(NoteMeta, String, i64)> {
    scan_local_files(root, ignore).into_iter().map(|f| (f.meta, f.sha, f.mtime)).collect()
}

/// Collect local syncable paths: `.md` notes anywhere (case-insensitive suffix, so `笔记.MD`
/// syncs too) plus whitelisted images under `assets/**` no larger than [`MAX_ASSET_BYTES`].
///
/// Symlinks follow the same rules as the vault scan (#85): only links resolving inside the
/// canonical root are followed, broken links and links escaping the root are skipped, and
/// canonical directories are visited once so cycles or a second link to a walked directory
/// never duplicate or loop. Files keep their link-relative path (`alias.md`, `alias/a.md`),
/// so `sync.ignore` keeps matching on the path sync would actually upload.
fn walk_syncable(root: &Path, ignore: &[String], out: &mut Vec<String>) {
    let root_canon = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut visited = BTreeSet::new();
    visited.insert(root_canon.clone());
    walk_syncable_dir(root, &root_canon, root, ignore, &mut visited, out);
}

/// One directory level of [`walk_syncable`]. `dir` is the path as reached (possibly through
/// an internal symlink), `visited` holds canonical directories already entered.
fn walk_syncable_dir(
    root: &Path,
    root_canon: &Path,
    dir: &Path,
    ignore: &[String],
    visited: &mut BTreeSet<PathBuf>,
    out: &mut Vec<String>,
) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        if vault::is_ignored_component(name) {
            continue;
        }
        // `symlink_metadata` never follows the link, so a link to a directory is handled
        // here instead of silently being recursed into by the read_dir branch.
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            // Broken links (`canonicalize` fails) and links escaping the vault are skipped
            // without reading their target.
            let Ok(canon) = fs::canonicalize(&path) else { continue };
            if !canon.starts_with(root_canon) {
                continue;
            }
            let Ok(target) = fs::metadata(&path) else { continue };
            if target.is_dir() {
                if !visited.insert(canon) {
                    continue;
                }
                walk_syncable_dir(root, root_canon, &path, ignore, visited, out);
            } else if target.is_file() {
                push_syncable_file(root, &path, ignore, out);
            }
        } else if meta.is_dir() {
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !visited.insert(canon) {
                continue;
            }
            walk_syncable_dir(root, root_canon, &path, ignore, visited, out);
        } else if meta.is_file() {
            push_syncable_file(root, &path, ignore, out);
        }
    }
}

/// Apply the existing `.md`/`assets` whitelist, size cap and `sync.ignore` to one file path
/// (regular file or followed symlink), keyed by its path relative to the vault root.
fn push_syncable_file(root: &Path, path: &Path, ignore: &[String], out: &mut Vec<String>) {
    let Ok(rel) = path.strip_prefix(root) else { return };
    let rel = rel.to_string_lossy().replace('\\', "/");
    if !syncable_rel_with(&rel, ignore) {
        return;
    }
    if is_asset_rel(&rel) {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if size > MAX_ASSET_BYTES {
            return;
        }
    }
    out.push(rel);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub conflicts: usize,
    /// Remote objects removed because the local note was deleted and "propagate deletions" is on.
    pub deleted_remote: usize,
    /// Stale manifest entries dropped because the file vanished on both sides.
    pub pruned: usize,
    /// Files considered in this run (the denominator of the progress counter).
    pub total: usize,
    /// Files actually handled (only smaller than `total` when the run was cancelled).
    pub processed: usize,
    /// Stopped early because the user pressed cancel.
    pub cancelled: bool,
    /// Wall-clock duration of the run in milliseconds (`0` when not measured, e.g. tests).
    pub duration_ms: u64,
    /// Payload bytes actually PUT to the bucket.
    pub uploaded_bytes: u64,
    /// Payload bytes actually GET from the bucket (downloads and conflict copies).
    pub downloaded_bytes: u64,
    /// Local files whose sha256 was recomputed this run (unique paths; Hub rounds scan twice
    /// but a path counts once).
    pub hashed: usize,
    /// Local files whose sha256 came from the manifest stat cache without reading the file
    /// (unique paths, and never also counted in `hashed`).
    pub skipped_hash: usize,
    /// Bytes read from disk to compute the `hashed` files.
    pub hashed_bytes: u64,
    pub errors: Vec<String>,
}

impl SyncReport {
    pub fn summary(&self) -> String {
        let mut text = if self.errors.is_empty() {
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
        };
        if self.deleted_remote > 0 {
            text.push_str(&format!(" 🗑{}", self.deleted_remote));
        }
        if self.duration_ms > 0 {
            text.push_str(" · ");
            text.push_str(&format_speed(self.duration_ms, self.uploaded_bytes + self.downloaded_bytes));
        }
        if self.cancelled {
            text.push_str("（已取消）");
        }
        text
    }
    pub fn status_short(&self) -> String {
        format!("云: ↑{} ↓{}", self.uploaded, self.downloaded)
    }
    /// `已处理/总数` for the settings page and status line.
    pub fn progress_label(&self) -> String {
        format!("{}/{}", self.processed, self.total)
    }
}

/// Compact duration for the sync summary: `3.2s`, `12s`, `1m5s`.
pub fn format_secs(duration_ms: u64) -> String {
    let secs = duration_ms as f64 / 1000.0;
    if secs < 10.0 {
        format!("{secs:.1}s")
    } else if secs < 60.0 {
        format!("{secs:.0}s")
    } else {
        format!("{}m{}s", (secs / 60.0) as u64, (secs % 60.0) as u64)
    }
}

/// Human byte size (`0B`, `120KB`, `1.5MB`), binary units.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes}B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0}KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// `3.2s · 120KB/s` for the summary. A zero duration (not measured) reports `0B/s` instead
/// of dividing by zero.
pub fn format_speed(duration_ms: u64, bytes: u64) -> String {
    let rate = if duration_ms == 0 {
        0
    } else {
        ((bytes as u128 * 1000) / duration_ms as u128) as u64
    };
    format!("{} · {}/s", format_secs(duration_ms), format_bytes(rate))
}

/// Error text carried by a sync summary (`同步失败: …`), or `None` when the last run was clean.
/// Both the hard-error path and a run with per-file errors store their message there.
pub fn summary_error(summary: &str) -> Option<&str> {
    let rest = summary.strip_prefix("同步失败")?;
    let rest = rest.trim_start_matches([':', '：']).trim();
    if rest.is_empty() { None } else { Some(rest) }
}

/// One-line, length-capped rendering of an error for the settings banner: newlines and
/// whitespace runs collapse to single spaces, and text longer than `limit` chars ends with `…`.
pub fn truncate_error(err: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let flat = err.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        return flat;
    }
    let end = flat.char_indices().nth(limit - 1).map(|(i, _)| i).unwrap_or(flat.len());
    format!("{}…", &flat[..end])
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// "3 分钟前" style age for a unix timestamp (used by the settings page).
pub fn humanize_ago(now: i64, then: i64) -> String {
    let d = (now - then).max(0);
    match d {
        0..=9 => "刚刚".into(),
        10..=59 => format!("{d} 秒前"),
        60..=3599 => format!("{} 分钟前", d / 60),
        3600..=86399 => format!("{} 小时前", d / 3600),
        _ => format!("{} 天前", d / 86400),
    }
}

/// Live progress for a running sync: how many files are done out of the total, plus the
/// cancel flag the settings page sets.
#[derive(Debug, Default)]
pub struct SyncProgress {
    pub total: AtomicUsize,
    pub processed: AtomicUsize,
    pub cancelled: AtomicBool,
    pub active: AtomicBool,
}

impl SyncProgress {
    /// Fresh run: clear the counters *and* a cancel flag left over from a previous run.
    pub fn start(&self) {
        self.cancelled.store(false, Ordering::SeqCst);
        self.begin();
    }
    /// Start counting for a run without touching the cancel flag, so a cancel requested
    /// before the run began is honoured.
    pub fn begin(&self) {
        self.total.store(0, Ordering::SeqCst);
        self.processed.store(0, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
    }
    pub fn finish(&self) {
        self.active.store(false, Ordering::SeqCst);
    }
    pub fn set_total(&self, n: usize) {
        self.total.store(n, Ordering::SeqCst);
    }
    pub fn inc(&self) {
        self.processed.fetch_add(1, Ordering::SeqCst);
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    /// `(processed, total)`, clamped so a racing counter never shows more than the total.
    pub fn snapshot(&self) -> (usize, usize) {
        let total = self.total.load(Ordering::SeqCst);
        let done = self.processed.load(Ordering::SeqCst).min(total);
        (done, total)
    }
    pub fn label(&self) -> String {
        let (done, total) = self.snapshot();
        if self.is_cancelled() {
            format!("正在取消… {done}/{total}")
        } else {
            format!("同步中… {done}/{total}")
        }
    }
}

/// Per-run knobs. `delete_remote` is off by default, so a local delete never touches the bucket.
#[derive(Clone, Debug, Default)]
pub struct SyncOptions {
    pub delete_remote: bool,
}

/// Number of concurrent workers used for uploads/downloads.
pub const SYNC_WORKERS: usize = 4;

/// Drop manifest entries whose file no longer exists locally or remotely. Returns how many
/// entries were removed.
pub fn prune_manifest(manifest: &mut SyncManifest, live: &BTreeSet<String>) -> usize {
    let before = manifest.files.len();
    manifest.files.retain(|rel, _| live.contains(rel));
    // The stat cache must never outlive the file entry it belongs to.
    let files = &manifest.files;
    manifest.local_cache.retain(|rel, _| files.contains_key(rel));
    before - manifest.files.len()
}

/// What a worker did for one file. Applies to the manifest on the main thread afterwards, so
/// the manifest stays deterministic no matter which worker finishes first.
enum RelOutcome {
    Uploaded { rel: String, sha: String, mtime: i64, bytes: u64, stamp: Option<FileStamp> },
    Downloaded { rel: String, sha: String, mtime: i64, bytes: u64, stamp: Option<FileStamp> },
    Skipped { rel: String, sha: String, mtime: i64, stamp: Option<FileStamp> },
    Conflict { bytes: u64 },
    DeletedRemote { rel: String },
    Error(String),
}

/// Local side of one syncable path as seen by the scanner.
struct LocalEntry {
    sha: String,
    mtime: i64,
    stamp: Option<FileStamp>,
    cached: bool,
}

/// File bytes together with the sha and (when metadata was stable across the read) the exact
/// stat they correspond to. Only such verified reads may feed the manifest cache.
struct VerifiedRead {
    bytes: Vec<u8>,
    sha: String,
    stamp: Option<FileStamp>,
}

fn read_verified(path: &Path) -> Result<VerifiedRead, String> {
    let before = file_stamp(path);
    let bytes = fs::read(path).map_err(|e| format!("读取失败 {}: {e}", path.display()))?;
    let after = file_stamp(path);
    let sha = sha256_hex(&bytes);
    let stamp = match (before, after) {
        (Some(b), Some(a)) if b == a && a.size == bytes.len() as u64 => Some(a),
        _ => None,
    };
    Ok(VerifiedRead { bytes, sha, stamp })
}

/// Rebuild `manifest.local_cache` from the final manifest: an entry survives only when its
/// sha is still the manifest sha and the file's current size + mtime_ns match exactly.
/// `fresh` holds stamps verified during this run and wins over the previous entry.
fn refresh_local_cache(
    root: &Path,
    manifest: &mut SyncManifest,
    previous: &BTreeMap<String, CachedFileMeta>,
    fresh: &BTreeMap<String, CachedFileMeta>,
) {
    let mut next = BTreeMap::new();
    for (rel, file) in &manifest.files {
        let Some(stamp) = file_stamp(&root.join(rel)) else { continue };
        let Some(candidate) = fresh.get(rel).or_else(|| previous.get(rel)) else { continue };
        if candidate.sha256 == file.sha256 && candidate.size == stamp.size && candidate.mtime_ns == stamp.mtime_ns {
            next.insert(rel.clone(), candidate.clone());
        }
    }
    manifest.local_cache = next;
}

/// Two-way sync of `.md` files. Deletions stay local unless `opts.delete_remote` is set.
/// (The app itself goes through [`spawn_sync`]; this entry point is what tests call.)
#[allow(dead_code)]
pub fn sync_vault(
    root: &Path,
    client: &S3Client,
    manifest: &mut SyncManifest,
    stamp: &str,
) -> Result<SyncReport, String> {
    sync_vault_with(root, client, manifest, stamp, &SyncOptions::default(), None)
}

/// [`sync_vault`] with options, live progress and cancellation. Files are handled by
/// [`SYNC_WORKERS`] threads (`std::thread::scope`), each grabbing the next unclaimed file.
pub fn sync_vault_with(
    root: &Path,
    client: &S3Client,
    manifest: &mut SyncManifest,
    stamp: &str,
    opts: &SyncOptions,
    progress: Option<&SyncProgress>,
) -> Result<SyncReport, String> {
    let started = Instant::now();
    if let Some(p) = progress {
        p.begin();
    }
    let remote_list = match client.list_objects(1000) {
        Ok(l) => l,
        Err(e) => {
            if let Some(p) = progress {
                p.finish();
            }
            return Err(e);
        }
    };
    let mut remote: BTreeMap<String, RemoteObject> = BTreeMap::new();
    for o in remote_list {
        remote.insert(o.rel.clone(), o);
    }
    let previous_cache = manifest.local_cache.clone();
    let (scanned, hash_stats) = {
        let guard = LocalShaCacheGuard::install(manifest);
        let scanned = scan_local_files(root, &client.ignore);
        (scanned, guard.stats())
    };
    let local: BTreeMap<String, LocalEntry> = scanned
        .into_iter()
        .map(|f| (f.meta.rel.clone(), LocalEntry { sha: f.sha, mtime: f.mtime, stamp: f.stamp, cached: f.cached }))
        .collect();
    let rels: Vec<String> = remote.keys().chain(local.keys()).cloned().collect::<BTreeSet<String>>().into_iter().collect();
    let total = rels.len();
    if let Some(p) = progress {
        p.set_total(total);
    }

    let next = AtomicUsize::new(0);
    let outcomes: std::sync::Mutex<Vec<(usize, RelOutcome)>> = std::sync::Mutex::new(Vec::new());
    let workers = SYNC_WORKERS.min(total.max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if progress.map(|p| p.is_cancelled()).unwrap_or(false) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(rel) = rels.get(i) else { break };
                let outcome = process_rel(
                    rel,
                    root,
                    client,
                    local.get(rel),
                    remote.get(rel),
                    manifest,
                    stamp,
                    opts,
                );
                if let Some(p) = progress {
                    p.inc();
                }
                if let Ok(mut guard) = outcomes.lock() {
                    guard.push((i, outcome));
                }
            });
        }
    });

    let mut report = SyncReport { total, hashed: hash_stats.0, skipped_hash: hash_stats.1, hashed_bytes: hash_stats.2, ..Default::default() };
    let mut fresh_cache: BTreeMap<String, CachedFileMeta> = BTreeMap::new();
    if let Ok(mut guard) = outcomes.into_inner() {
        guard.sort_by_key(|(i, _)| *i);
        for (_, outcome) in guard.drain(..) {
            report.processed += 1;
            match outcome {
                RelOutcome::Uploaded { rel, sha, mtime, bytes, stamp } => {
                    report.uploaded += 1;
                    report.uploaded_bytes += bytes;
                    if let Some(st) = stamp {
                        fresh_cache.insert(rel.clone(), CachedFileMeta { sha256: sha.clone(), size: st.size, mtime_ns: st.mtime_ns });
                    }
                    manifest.files.insert(rel, SyncFile { sha256: sha, last_synced_mtime: mtime });
                }
                RelOutcome::Downloaded { rel, sha, mtime, bytes, stamp } => {
                    report.downloaded += 1;
                    report.downloaded_bytes += bytes;
                    if let Some(st) = stamp {
                        fresh_cache.insert(rel.clone(), CachedFileMeta { sha256: sha.clone(), size: st.size, mtime_ns: st.mtime_ns });
                    }
                    manifest.files.insert(rel, SyncFile { sha256: sha, last_synced_mtime: mtime });
                }
                RelOutcome::Skipped { rel, sha, mtime, stamp } => {
                    report.skipped += 1;
                    if let Some(st) = stamp {
                        fresh_cache.insert(rel.clone(), CachedFileMeta { sha256: sha.clone(), size: st.size, mtime_ns: st.mtime_ns });
                    }
                    manifest.files.insert(rel, SyncFile { sha256: sha, last_synced_mtime: mtime });
                }
                RelOutcome::Conflict { bytes } => {
                    report.conflicts += 1;
                    report.downloaded_bytes += bytes;
                }
                RelOutcome::DeletedRemote { rel } => {
                    report.deleted_remote += 1;
                    manifest.files.remove(&rel);
                }
                RelOutcome::Error(e) => report.errors.push(e),
            }
        }
    }
    report.cancelled = progress.map(|p| p.is_cancelled()).unwrap_or(false);

    // #58: forget manifest entries whose note is gone from both sides.
    let live: BTreeSet<String> = local.keys().chain(remote.keys()).cloned().collect();
    report.pruned = prune_manifest(manifest, &live);
    refresh_local_cache(root, manifest, &previous_cache, &fresh_cache);

    manifest.last_sync = now_secs();
    report.duration_ms = started.elapsed().as_millis() as u64;
    if let Some(p) = progress {
        p.finish();
    }
    Ok(report)
}

/// Attachments over the documented cap are refused on both sides (the hub enforces it on
/// PUT as well). Notes are never size-limited here.
fn asset_too_big(rel: &str, len: usize) -> bool {
    is_asset_rel(rel) && len as u64 > MAX_ASSET_BYTES
}

/// One file, start to finish. Reads the manifest but never writes it (see [`sync_vault_with`]).
#[allow(clippy::too_many_arguments)]
fn process_rel(
    rel: &str,
    root: &Path,
    client: &S3Client,
    local: Option<&LocalEntry>,
    remote: Option<&RemoteObject>,
    manifest: &SyncManifest,
    stamp: &str,
    opts: &SyncOptions,
) -> RelOutcome {
    match (local, remote) {
        (Some(local), None) => {
            // Always read before uploading: the scan sha may be stale and the bytes are needed.
            let read = match read_verified(&root.join(rel)) {
                Ok(read) => read,
                Err(e) => return RelOutcome::Error(e),
            };
            match client.put_object(rel, &read.bytes) {
                Ok(()) => RelOutcome::Uploaded {
                    rel: rel.to_string(),
                    sha: read.sha,
                    mtime: read.stamp.map(stamp_secs).unwrap_or(local.mtime),
                    bytes: read.bytes.len() as u64,
                    stamp: read.stamp,
                },
                Err(e) => RelOutcome::Error(e),
            }
        }
        (None, Some(robj)) => {
            // The note was synced before and is gone locally: with the toggle on, mirror that
            // deletion to the bucket; otherwise restore it from the bucket.
            if opts.delete_remote && manifest.files.contains_key(rel) {
                return match client.delete_object(rel) {
                    Ok(()) => RelOutcome::DeletedRemote { rel: rel.to_string() },
                    Err(e) => RelOutcome::Error(e),
                };
            }
            let bytes = match client.get_object(rel) {
                Ok(b) => b,
                Err(e) => return RelOutcome::Error(e),
            };
            if asset_too_big(rel, bytes.len()) {
                return RelOutcome::Error(format!("附件超过 8 MiB: {rel}"));
            }
            let Some(path) = vault::note_path(root, rel) else {
                return RelOutcome::Error(format!("非法路径: {rel}"));
            };
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, &bytes) {
                Ok(()) => RelOutcome::Downloaded {
                    rel: rel.to_string(),
                    sha: sha256_hex(&bytes),
                    mtime: robj.last_modified,
                    bytes: bytes.len() as u64,
                    stamp: file_stamp(&path),
                },
                Err(e) => RelOutcome::Error(format!("写入失败 {rel}: {e}")),
            }
        }
        (Some(local), Some(robj)) => {
            let remote_bytes = match client.get_object(rel) {
                Ok(b) => b,
                Err(e) => return RelOutcome::Error(e),
            };
            if asset_too_big(rel, remote_bytes.len()) {
                return RelOutcome::Error(format!("附件超过 8 MiB: {rel}"));
            }
            let rsha = sha256_hex(&remote_bytes);
            let mut lsha = local.sha.clone();
            let mut lmt = local.mtime;
            // A cached sha is only a hint. If the remote disagrees, re-read the local file
            // before deciding, so a stale cache can never upload the wrong bytes or record a
            // sha that does not match what was sent.
            let mut verified: Option<VerifiedRead> = None;
            if local.cached && lsha != rsha {
                match read_verified(&root.join(rel)) {
                    Ok(read) => {
                        lsha = read.sha.clone();
                        lmt = read.stamp.map(stamp_secs).unwrap_or(lmt);
                        verified = Some(read);
                    }
                    Err(e) => return RelOutcome::Error(e),
                }
            }
            let action = decide_sync(&lsha, lmt, &rsha, robj.last_modified, manifest.files.get(rel));
            match action {
                SyncAction::Skip => RelOutcome::Skipped {
                    rel: rel.to_string(),
                    sha: lsha,
                    mtime: lmt,
                    stamp: verified.as_ref().and_then(|r| r.stamp).or(local.stamp),
                },
                SyncAction::Upload => {
                    let read = match verified {
                        Some(read) => read,
                        None => match read_verified(&root.join(rel)) {
                            Ok(read) => read,
                            Err(e) => return RelOutcome::Error(e),
                        },
                    };
                    match client.put_object(rel, &read.bytes) {
                        Ok(()) => RelOutcome::Uploaded {
                            rel: rel.to_string(),
                            sha: read.sha,
                            mtime: read.stamp.map(stamp_secs).unwrap_or(lmt),
                            bytes: read.bytes.len() as u64,
                            stamp: read.stamp,
                        },
                        Err(e) => RelOutcome::Error(e),
                    }
                }
                SyncAction::Download => {
                    let Some(path) = vault::note_path(root, rel) else {
                        return RelOutcome::Error(format!("非法路径: {rel}"));
                    };
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    match fs::write(&path, &remote_bytes) {
                        Ok(()) => RelOutcome::Downloaded {
                            rel: rel.to_string(),
                            sha: rsha,
                            mtime: robj.last_modified,
                            bytes: remote_bytes.len() as u64,
                            stamp: file_stamp(&path),
                        },
                        Err(e) => RelOutcome::Error(format!("写入失败 {rel}: {e}")),
                    }
                }
                SyncAction::Conflict => {
                    let crel = conflict_rel(rel, stamp);
                    let Some(path) = vault::note_path(root, &crel) else {
                        return RelOutcome::Error(format!("非法路径: {crel}"));
                    };
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    match fs::write(&path, &remote_bytes) {
                        Ok(()) => RelOutcome::Conflict { bytes: remote_bytes.len() as u64 },
                        Err(e) => RelOutcome::Error(format!("冲突副本写入失败 {crel}: {e}")),
                    }
                }
            }
        }
        (None, None) => RelOutcome::Error(format!("文件状态异常: {rel}")),
    }
}

/// One Hub round with the manifest stat cache scoped around it. `hub.rs` calls the shared
/// scanner without manifest access, so the cache is installed thread-locally for the call
/// (the Hub engine runs synchronously on this thread). On success the cache is rebuilt from
/// the final manifest; on failure the previous entries are left untouched.
fn sync_hub_cached(
    root: &Path,
    cfg: &SyncConfig,
    manifest: &mut SyncManifest,
    stamp: &str,
) -> Result<SyncReport, String> {
    let previous = manifest.local_cache.clone();
    let guard = LocalShaCacheGuard::install(manifest);
    let mut result = crate::hub::sync_hub_vault(root, cfg, manifest, stamp);
    let stats = guard.stats();
    let fresh = guard.entries();
    drop(guard);
    if let Ok(report) = &mut result {
        report.hashed = stats.0;
        report.skipped_hash = stats.1;
        report.hashed_bytes = stats.2;
    }
    if result.is_ok() {
        refresh_local_cache(root, manifest, &previous, &fresh);
    }
    result
}

/// Run sync in a background thread; returns the thread handle and updates shared result slot.
pub type SyncSlot = Arc<std::sync::Mutex<Option<Result<SyncReport, String>>>>;

pub fn spawn_sync(
    root: std::path::PathBuf,
    cfg: SyncConfig,
    state_path: std::path::PathBuf,
    progress: Arc<SyncProgress>,
) -> SyncSlot {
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
            let started = Instant::now();
            let result = sync_hub_cached(&root, &cfg, &mut manifest, &now_stamp())
                .map(|mut r| {
                    r.duration_ms = started.elapsed().as_millis() as u64;
                    r
                });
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
        let opts = SyncOptions { delete_remote: cfg.delete_remote };
        let result = sync_vault_with(&root, &client, &mut manifest, &now_stamp(), &opts, Some(&progress));
        if result.is_ok() {
            let _ = save_manifest(&state_path, &manifest);
        }
        if let Ok(mut s) = slot2.lock() {
            *s = Some(result);
        }
    });
    slot
}

/// `runenote sync` options (`--json` only changes the CLI rendering, so it is not stored).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SyncCliOptions {
    vault: Option<PathBuf>,
}

/// Outcome of one headless sync, also the `--json` payload. `ok` is false when the run
/// produced per-file errors (the process then exits non-zero). The counters are file totals:
/// `assets/**` image attachments count exactly like notes.
#[derive(Clone, Debug, Default, Serialize)]
pub struct SyncCliOutput {
    pub ok: bool,
    /// `"hub"` or `"s3"`.
    pub backend: String,
    pub vault: String,
    pub uploaded: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub conflicts: usize,
    pub deleted_remote: usize,
    pub pruned: usize,
    pub errors: Vec<String>,
    pub summary: String,
    pub duration_ms: u64,
    /// Hub cursor after the run (`sync-state.json` `hub_seq`); omitted for S3.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

fn sync_cli_help() -> String {
    format!(
        "用法：runenote sync [--vault <path>] [--json]\n\n\
对已配置的 vault 执行一次同步（无窗口，不开 GUI，不抢单实例锁）：\n\
  - Hub：sync.hub_url 非空且有口令（sync.hub_token 或 RUNENOTE_HUB_TOKEN）\n\
  - S3：sync.endpoint / bucket / access_key / secret_key 齐全\n\
同步 .md 笔记与 assets/ 下的图片附件（png/jpg/jpeg/gif/webp，≤ 8 MiB）；\n\
输出计数是文件总数（附件与笔记一样各算一个文件）。\n\
显式运行不受 sync.enabled 影响；游标与 GUI 共用 app_dir/sync-state.json。\n\n\
选项：\n\
  --vault <path>   指定 vault（优先于 config.json 的 vault_path）\n\
  --json           输出机器可读 JSON（失败时为 {{\"ok\":false,\"error\":\"...\"}}）\n\
  -h, --help       显示本帮助\n\n\
配置目录：RUNENOTE_APP_DIR（默认 {}）\n",
        crate::state::app_dir().display()
    )
}

fn parse_sync_cli_args(args: &[String]) -> Result<SyncCliOptions, String> {
    let mut options = SyncCliOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            i += 1;
        } else if arg == "--vault" {
            match args.get(i + 1) {
                Some(value) if !value.trim().is_empty() => {
                    options.vault = Some(PathBuf::from(value));
                    i += 2;
                }
                _ => return Err("--vault 需要一个路径".to_string()),
            }
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            if value.trim().is_empty() {
                return Err("--vault 需要一个路径".to_string());
            }
            options.vault = Some(PathBuf::from(value));
            i += 1;
        } else {
            return Err(format!("未知参数: {arg}"));
        }
    }
    Ok(options)
}

/// Pure entry point behind `runenote sync`: resolve vault + backend from `app_dir/config.json`,
/// run the existing Hub/S3 implementation once and persist `sync-state.json`.
///
/// An explicit CLI run executes whenever the backend is fully configured, even with
/// `sync.enabled = false`. A missing vault, an unconfigured backend or a transport error is an
/// `Err` (the CLI exits non-zero); per-file errors stay in [`SyncCliOutput::errors`].
pub fn run_sync_cli(app_dir: &Path, args: &[String]) -> Result<SyncCliOutput, String> {
    let options = parse_sync_cli_args(args)?;
    let config = crate::state::load_config(app_dir);
    let vault = options
        .vault
        .or_else(|| config.vault_path.as_ref().map(PathBuf::from))
        .ok_or_else(|| "没有可用的 vault：请传 --vault <dir> 或在 config.json 设置 vault_path".to_string())?;
    if !vault.is_dir() {
        return Err(format!("vault 不可用（不存在或不是目录）: {}", vault.display()));
    }
    let cfg = config.sync;
    if !cfg.configured() {
        let reason = if cfg.hub_mode() {
            "Hub 同步未配置：需要 sync.hub_url 与 sync.hub_token（或 RUNENOTE_HUB_TOKEN）"
        } else {
            "S3 同步未配置：需要 sync.endpoint / bucket / access_key / secret_key"
        };
        return Err(reason.to_string());
    }
    let backend = if cfg.hub_mode() { "hub" } else { "s3" };
    let state_path = crate::state::sync_state_path(app_dir);
    let mut manifest = load_manifest(&state_path);
    let started = Instant::now();
    let report = if cfg.hub_mode() {
        sync_hub_cached(&vault, &cfg, &mut manifest, &now_stamp())?
    } else {
        let client = S3Client::from_config(&cfg);
        let opts = SyncOptions { delete_remote: cfg.delete_remote };
        sync_vault_with(&vault, &client, &mut manifest, &now_stamp(), &opts, None)?
    };
    // Same cursor/summary file as the GUI: a later GUI or CLI run resumes from here.
    save_manifest(&state_path, &manifest)?;
    let summary = report.summary();
    Ok(SyncCliOutput {
        ok: report.errors.is_empty(),
        backend: backend.to_string(),
        vault: vault.display().to_string(),
        uploaded: report.uploaded,
        downloaded: report.downloaded,
        skipped: report.skipped,
        conflicts: report.conflicts,
        deleted_remote: report.deleted_remote,
        pruned: report.pruned,
        errors: report.errors,
        summary,
        duration_ms: started.elapsed().as_millis() as u64,
        seq: if cfg.hub_mode() { Some(manifest.hub_seq) } else { None },
    })
}

/// `runenote sync` entry point: prints the human summary or JSON and returns the exit code.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_writer(args, app_dir, &mut std::io::stdout())
}

fn cli_with_writer(args: &[String], app_dir: &Path, out: &mut dyn std::io::Write) -> i32 {
    let json = args.iter().any(|arg| arg == "--json");
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        let _ = writeln!(out, "{}", sync_cli_help());
        return 0;
    }
    match run_sync_cli(app_dir, args) {
        Ok(output) => {
            if json {
                match serde_json::to_string_pretty(&output) {
                    Ok(text) => {
                        let _ = writeln!(out, "{text}");
                    }
                    Err(error) => {
                        let _ = writeln!(out, "{}", serde_json::json!({"ok": false, "error": format!("序列化失败: {error}")}));
                        return 1;
                    }
                }
            } else {
                let _ = writeln!(out, "同步结果（{}）: {}", output.backend, output.summary);
                let _ = writeln!(out, "  vault: {}", output.vault);
                if let Some(seq) = output.seq {
                    let _ = writeln!(out, "  hub seq: {seq}");
                }
                let _ = writeln!(out, "  耗时: {}ms", output.duration_ms);
                for error in &output.errors {
                    let _ = writeln!(out, "  错误: {error}");
                }
            }
            if output.ok { 0 } else { 1 }
        }
        Err(error) => {
            if json {
                let _ = writeln!(out, "{}", serde_json::json!({"ok": false, "error": error}));
            } else {
                let _ = writeln!(out, "错误: {error}");
            }
            1
        }
    }
}

pub type TestSlot = Arc<std::sync::Mutex<Option<Result<usize, String>>>>;
/// Rich S3 test result (object count / first key) for the settings page.
pub type TestDetailSlot = Arc<std::sync::Mutex<Option<Result<ConnectionInfo, String>>>>;

/// Test a connection in a background thread (kept for hub/tests; settings uses the
/// detail-carrying variant).
#[allow(dead_code)]
pub fn spawn_test_connection(cfg: SyncConfig) -> TestSlot {
    spawn_test_connection_with_detail(cfg, Arc::new(std::sync::Mutex::new(None)))
}

/// [`spawn_test_connection`] that also fills `detail` with the bucket summary. The plain
/// `usize` slot is kept because the poll loop already consumes it.
pub fn spawn_test_connection_with_detail(cfg: SyncConfig, detail: TestDetailSlot) -> TestSlot {
    let slot: TestSlot = Arc::new(std::sync::Mutex::new(None));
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
        let info = if cfg.bucket.trim().is_empty() || cfg.effective_endpoint().trim().is_empty() {
            Err("请填写 endpoint 与 bucket".into())
        } else {
            client.test_connection_info()
        };
        let res = match &info {
            Ok(i) => Ok(i.objects),
            Err(e) => Err(e.clone()),
        };
        if let Ok(mut d) = detail.lock() {
            *d = Some(info);
        }
        if let Ok(mut s) = slot2.lock() {
            *s = Some(res);
        }
    });
    slot
}

/// True when the interval auto-sync should start: an interval is set, no run is in flight,
/// and the last attempt is at least `interval_minutes` old (no timestamp counts as due).
pub fn auto_sync_due(now: i64, last_attempt: Option<i64>, interval_minutes: u32, running: bool) -> bool {
    if running || interval_minutes == 0 {
        return false;
    }
    let interval = i64::from(interval_minutes) * 60;
    match last_attempt {
        Some(t) => now.saturating_sub(t) >= interval,
        None => true,
    }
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
    fn manifest_save_is_atomic_keeps_a_backup_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("runenote-sync-atomic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("sync-state.json");
        let mut old = SyncManifest::default();
        old.files.insert("a.md".into(), SyncFile { sha256: "old".into(), last_synced_mtime: 1 });
        save_manifest(&path, &old).unwrap();
        assert!(!manifest_backup_path(&path).exists(), "first save has nothing to back up");

        let mut new = old.clone();
        new.last_sync = 42;
        new.files.insert("b.md".into(), SyncFile { sha256: "new".into(), last_synced_mtime: 2 });
        save_manifest(&path, &new).unwrap();
        assert_eq!(load_manifest(&path), new);
        assert_eq!(load_manifest(&manifest_backup_path(&path)), old, "previous state kept in .bak");
        assert_eq!(manifest_backup_path(&path), dir.join("sync-state.json.bak"));
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_save_failure_keeps_the_old_state() {
        let dir = std::env::temp_dir().join(format!("runenote-sync-atomic-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("sync-state.json");
        let mut old = SyncManifest::default();
        old.files.insert("a.md".into(), SyncFile { sha256: "old".into(), last_synced_mtime: 1 });
        save_manifest(&path, &old).unwrap();
        // A directory where the backup file should go makes the backup copy fail.
        fs::create_dir(manifest_backup_path(&path)).unwrap();
        let mut new = old.clone();
        new.last_sync = 99;
        assert!(save_manifest(&path, &new).is_err());
        assert_eq!(load_manifest(&path), old, "failed save must not touch the old manifest");
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- incremental local hash cache ---------------------------------------

    fn cache_tmp(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("runenote-sync-cache-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cache_write(root: &Path, rel: &str, bytes: &[u8]) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn cache_entry(root: &Path, rel: &str, sha: &str) -> CachedFileMeta {
        let stamp = file_stamp(&root.join(rel)).unwrap();
        CachedFileMeta { sha256: sha.into(), size: stamp.size, mtime_ns: stamp.mtime_ns }
    }

    /// Write every `(rel, bytes)` and build a manifest whose file entry and cache entry both
    /// match the file as written.
    fn cache_manifest(root: &Path, files: &[(&str, &[u8])]) -> SyncManifest {
        let mut m = SyncManifest::default();
        m.last_sync = now_secs();
        for (rel, bytes) in files {
            cache_write(root, rel, bytes);
            let sha = sha256_hex(bytes);
            let stamp = file_stamp(&root.join(rel)).unwrap();
            m.files.insert((*rel).into(), SyncFile { sha256: sha.clone(), last_synced_mtime: stamp_secs(stamp) });
            m.local_cache.insert(
                (*rel).into(),
                CachedFileMeta { sha256: sha, size: stamp.size, mtime_ns: stamp.mtime_ns },
            );
        }
        m
    }

    fn cache_scan(root: &Path, m: &SyncManifest) -> (Vec<ScannedFile>, (usize, usize, u64)) {
        let guard = LocalShaCacheGuard::install(m);
        let files = scan_local_files(root, &[]);
        let stats = guard.stats();
        (files, stats)
    }

    fn set_mtime(path: &Path, time: SystemTime) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn manifest_roundtrip_preserves_local_cache() {
        let dir = cache_tmp("manifest-cache");
        let path = dir.join("sync-state.json");
        let mut m = SyncManifest::default();
        m.files.insert("a.md".into(), SyncFile { sha256: "abc".into(), last_synced_mtime: 3 });
        m.local_cache.insert("a.md".into(), CachedFileMeta { sha256: "abc".into(), size: 12, mtime_ns: 42 });
        save_manifest(&path, &m).unwrap();
        assert_eq!(load_manifest(&path), m);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_manifest_without_cache_fields_loads_with_empty_cache() {
        let dir = cache_tmp("old-manifest");
        let path = dir.join("sync-state.json");
        fs::write(
            &path,
            r#"{"last_sync":7,"files":{"a.md":{"sha256":"abc","last_synced_mtime":3}},"hub_seq":9}"#,
        )
        .unwrap();
        let m = load_manifest(&path);
        assert_eq!(m.last_sync, 7);
        assert_eq!(m.hub_seq, 9);
        assert_eq!(m.files["a.md"].sha256, "abc");
        assert!(m.local_cache.is_empty(), "old manifest has no cache, never a fake hit");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_manifest_falls_back_to_default_and_bak_is_a_manual_fallback() {
        let dir = cache_tmp("manifest-corrupt");
        let path = dir.join("sync-state.json");
        let mut first = SyncManifest::default();
        first.files.insert("a.md".into(), SyncFile { sha256: "one".into(), last_synced_mtime: 1 });
        first.local_cache.insert("a.md".into(), CachedFileMeta { sha256: "one".into(), size: 1, mtime_ns: 2 });
        save_manifest(&path, &first).unwrap();
        let mut second = first.clone();
        second.last_sync = 2;
        save_manifest(&path, &second).unwrap(); // .bak now holds `first`

        fs::write(&path, "{not json").unwrap();
        assert_eq!(load_manifest(&path), SyncManifest::default(), "corrupt main manifest is ignored");
        assert_eq!(load_manifest(&manifest_backup_path(&path)), first, ".bak stays readable");

        fs::write(manifest_backup_path(&path), "also broken").unwrap();
        assert_eq!(load_manifest(&manifest_backup_path(&path)), SyncManifest::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_reuses_unchanged_file_hash_without_reading() {
        let root = cache_tmp("hit");
        let m = cache_manifest(&root, &[("a.md", b"A\n")]);
        cache_write(&root, "b.md", b"B\n");
        let (files, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 1), "a.md from cache, b.md hashed");
        let a = files.iter().find(|f| f.meta.rel == "a.md").unwrap();
        assert_eq!(a.sha, sha256_hex(b"A\n"));
        assert!(a.cached);
        let b = files.iter().find(|f| f.meta.rel == "b.md").unwrap();
        assert!(!b.cached);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_misses_on_same_size_content_change_with_new_mtime() {
        let root = cache_tmp("same-size-new-mtime");
        let m = cache_manifest(&root, &[("a.md", b"AAAA")]);
        cache_write(&root, "a.md", b"BBBB");
        set_mtime(&root.join("a.md"), SystemTime::now() + std::time::Duration::from_secs(5));
        let (files, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 0), "changed mtime must force a hash");
        assert_eq!(files[0].sha, sha256_hex(b"BBBB"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_misses_when_mtime_is_preserved_but_size_changes() {
        let root = cache_tmp("mtime-preserved");
        let m = cache_manifest(&root, &[("a.md", b"AAAA")]);
        let original = fs::metadata(root.join("a.md")).unwrap().modified().unwrap();
        cache_write(&root, "a.md", b"AAAAAA");
        set_mtime(&root.join("a.md"), original);
        let (_, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 0), "size change must force a hash even with the old mtime");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_misses_when_mtime_rolls_back_after_rewrite() {
        let root = cache_tmp("mtime-rollback");
        let m = cache_manifest(&root, &[("a.md", b"AAAA")]);
        let original = fs::metadata(root.join("a.md")).unwrap().modified().unwrap();
        cache_write(&root, "a.md", b"BBBB");
        set_mtime(&root.join("a.md"), original.checked_sub(std::time::Duration::from_secs(10)).unwrap());
        let (_, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 0), "a backwards mtime is a mismatch, not a hit");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_ignores_entries_that_disagree_with_the_manifest_sha() {
        let root = cache_tmp("sha-disagree");
        cache_write(&root, "a.md", b"A\n");
        let sha = sha256_hex(b"A\n");
        let mut m = SyncManifest::default();
        m.files.insert("a.md".into(), SyncFile { sha256: "manifest-sha".into(), last_synced_mtime: 1 });
        m.local_cache.insert("a.md".into(), cache_entry(&root, "a.md", &sha));
        let (_, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 0), "cache sha must agree with the manifest sha");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_never_matches_empty_or_zero_fields() {
        let root = cache_tmp("empty-fields");
        cache_write(&root, "a.md", b"A\n");
        let sha = sha256_hex(b"A\n");
        let stamp = file_stamp(&root.join("a.md")).unwrap();
        let mut m = SyncManifest::default();
        m.files.insert("a.md".into(), SyncFile { sha256: sha.clone(), last_synced_mtime: 1 });

        m.local_cache.insert("a.md".into(), CachedFileMeta { sha256: String::new(), size: stamp.size, mtime_ns: stamp.mtime_ns });
        let (_, (hashed, _, _)) = cache_scan(&root, &m);
        assert_eq!(hashed, 1, "empty sha never hits");

        m.local_cache.insert("a.md".into(), CachedFileMeta { sha256: sha, size: stamp.size, mtime_ns: 0 });
        let (_, (hashed, _, _)) = cache_scan(&root, &m);
        assert_eq!(hashed, 1, "zero mtime never hits");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_handles_new_deleted_and_renamed_files() {
        let root = cache_tmp("rename");
        let m = cache_manifest(&root, &[("a.md", b"A\n"), ("b.md", b"B\n")]);
        fs::rename(root.join("a.md"), root.join("c.md")).unwrap();
        fs::remove_file(root.join("b.md")).unwrap();
        cache_write(&root, "d.md", b"D\n");
        let (files, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (2, 0), "renamed + new are hashed, deleted is gone");
        let rels: Vec<&str> = files.iter().map(|f| f.meta.rel.as_str()).collect();
        assert_eq!(rels, vec!["c.md", "d.md"]);

        let mut pruned = m;
        let live: BTreeSet<String> = ["c.md".to_string(), "d.md".to_string()].into_iter().collect();
        assert_eq!(prune_manifest(&mut pruned, &live), 2);
        assert!(pruned.files.is_empty() && pruned.local_cache.is_empty(), "cache entries die with their file entries");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_covers_image_attachments() {
        let root = cache_tmp("asset");
        let png = tiny_png();
        let m = cache_manifest(&root, &[("assets/pic.png", &png)]);
        assert_eq!(cache_scan(&root, &m).1, (0, 1, 0));

        let mut changed = png.clone();
        changed[10] ^= 0xff;
        cache_write(&root, "assets/pic.png", &changed);
        set_mtime(&root.join("assets/pic.png"), SystemTime::now() + std::time::Duration::from_secs(5));
        let (files, (hashed, skipped, _)) = cache_scan(&root, &m);
        assert_eq!((hashed, skipped), (1, 0));
        assert_eq!(files[0].sha, sha256_hex(&changed));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn s3_mock_second_round_reuses_cache_and_still_uploads_changes() {
        let mock = MockS3::start();
        let root = cache_tmp("s3-cache");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        cache_write(&vault, "a.md", b"A\n");
        cache_write(&vault, "b.md", b"B\n");
        cache_write(&vault, "assets/pic.png", &tiny_png());

        let client = S3Client::from_config(&s3_cfg(&mock.url()));
        let mut manifest = SyncManifest::default();
        let state = root.join("sync-state.json");
        let r1 = sync_vault(&vault, &client, &mut manifest, "20261220-100000").unwrap();
        assert!(r1.errors.is_empty(), "{r1:?}");
        assert_eq!(r1.uploaded, 3);
        assert_eq!((r1.hashed, r1.skipped_hash), (3, 0));
        assert_eq!(manifest.local_cache.len(), 3);
        save_manifest(&state, &manifest).unwrap();

        let mut manifest = load_manifest(&state);
        let r2 = sync_vault(&vault, &client, &mut manifest, "20261220-100100").unwrap();
        assert_eq!((r2.uploaded, r2.downloaded, r2.skipped), (0, 0, 3));
        assert_eq!((r2.hashed, r2.skipped_hash), (0, 3), "second round is stat-only");

        cache_write(&vault, "a.md", b"Z\n"); // same size as "A\n"
        set_mtime(&vault.join("a.md"), SystemTime::now() + std::time::Duration::from_secs(5));
        let r3 = sync_vault(&vault, &client, &mut manifest, "20261220-100200").unwrap();
        assert_eq!(r3.uploaded, 1, "same-size change with a new mtime still uploads: {r3:?}");
        assert_eq!((r3.hashed, r3.skipped_hash), (1, 2));
        assert_eq!(mock.get("runenote/a.md").unwrap(), b"Z\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hub_rounds_reuse_persisted_cache_and_keep_content_in_sync() {
        let (mut hub, hub_root) = cli_hub("cache-hub");
        let vault_a = cli_tmp("cache-hub-a");
        let vault_b = cli_tmp("cache-hub-b");
        cli_write(&vault_a, "a.md", "AAAA\n");
        cli_write(&vault_a, "b.md", "BBBB\n");
        let cfg = SyncConfig {
            enabled: true,
            hub_url: hub.url(),
            hub_token: "cli-test-token".into(),
            ..Default::default()
        };
        let state_dir = cli_tmp("cache-hub-state");
        let state = crate::state::sync_state_path(&state_dir);

        let mut m = SyncManifest::default();
        let r1 = sync_hub_cached(&vault_a, &cfg, &mut m, "20261220-100000").unwrap();
        assert_eq!(r1.uploaded, 2);
        save_manifest(&state, &m).unwrap();

        // Round 2 loads the cache from disk: no file is read or hashed.
        let mut m = load_manifest(&state);
        let r2 = sync_hub_cached(&vault_a, &cfg, &mut m, "20261220-100100").unwrap();
        assert_eq!((r2.uploaded, r2.downloaded, r2.skipped), (0, 0, 2));
        assert_eq!(r2.hashed, 0);
        assert!(r2.skipped_hash >= 2, "at least one cache hit per file: {r2:?}");
        save_manifest(&state, &m).unwrap();

        // Round 3: one same-size local edit with a new mtime is uploaded, the rest cached.
        cache_write(&vault_a, "a.md", b"ZZZZ\n");
        set_mtime(&vault_a.join("a.md"), SystemTime::now() + std::time::Duration::from_secs(5));
        let mut m = load_manifest(&state);
        let r3 = sync_hub_cached(&vault_a, &cfg, &mut m, "20261220-100200").unwrap();
        assert_eq!(r3.uploaded, 1);
        assert_eq!(r3.hashed, 1);

        // A fresh client pulls both notes and gets byte-identical content.
        let mut mb = SyncManifest::default();
        let r4 = sync_hub_cached(&vault_b, &cfg, &mut mb, "20261220-100300").unwrap();
        assert_eq!(r4.downloaded, 2);
        assert_eq!(fs::read_to_string(vault_b.join("a.md")).unwrap(), "ZZZZ\n");
        assert_eq!(fs::read_to_string(vault_b.join("b.md")).unwrap(), "BBBB\n");
        assert_eq!(fs::read(&vault_a.join("a.md")).unwrap(), fs::read(&vault_b.join("a.md")).unwrap());

        hub.stop();
        for dir in [hub_root, vault_a, vault_b, state_dir] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn hub_remote_change_is_applied_even_with_a_cached_local_sha() {
        let (mut hub, hub_root) = cli_hub("cache-remote");
        let vault = cli_tmp("cache-remote-vault");
        cli_write(&vault, "a.md", "local\n");
        let cfg = SyncConfig {
            enabled: true,
            hub_url: hub.url(),
            hub_token: "cli-test-token".into(),
            ..Default::default()
        };
        let mut m = SyncManifest::default();
        sync_hub_cached(&vault, &cfg, &mut m, "20261220-110000").unwrap();

        // Another client changes the hub copy; this vault's file is unchanged (cache hit).
        crate::hub::HubClient::from_config(&cfg).put_bytes("a.md", b"remote\n").unwrap();
        let r = sync_hub_cached(&vault, &cfg, &mut m, "20261220-110100").unwrap();
        assert_eq!(r.downloaded, 1);
        assert_eq!(fs::read_to_string(vault.join("a.md")).unwrap(), "remote\n");

        hub.stop();
        for dir in [hub_root, vault] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn hub_conflict_with_a_locally_changed_file_keeps_the_local_copy() {
        let (mut hub, hub_root) = cli_hub("cache-conflict");
        let vault_a = cli_tmp("cache-conflict-a");
        let vault_b = cli_tmp("cache-conflict-b");
        cli_write(&vault_a, "a.md", "base\n");
        let cfg = SyncConfig {
            enabled: true,
            hub_url: hub.url(),
            hub_token: "cli-test-token".into(),
            ..Default::default()
        };
        let mut ma = SyncManifest::default();
        sync_hub_cached(&vault_a, &cfg, &mut ma, "20261220-120000").unwrap();
        let mut mb = SyncManifest::default();
        sync_hub_cached(&vault_b, &cfg, &mut mb, "20261220-120100").unwrap();

        cache_write(&vault_a, "a.md", b"AAAA\n");
        cache_write(&vault_b, "a.md", b"BBBB\n");
        set_mtime(&vault_a.join("a.md"), SystemTime::now() + std::time::Duration::from_secs(5));
        set_mtime(&vault_b.join("a.md"), SystemTime::now() + std::time::Duration::from_secs(5));
        sync_hub_cached(&vault_a, &cfg, &mut ma, "20261220-120200").unwrap();
        let r = sync_hub_cached(&vault_b, &cfg, &mut mb, "20261220-120300").unwrap();
        assert_eq!(r.conflicts, 1);
        assert_eq!(fs::read_to_string(vault_b.join("a.md")).unwrap(), "BBBB\n", "local edit is never overwritten");
        let copies: Vec<String> = fs::read_dir(&vault_b)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".conflict-"))
            .collect();
        assert_eq!(copies.len(), 1, "{copies:?}");

        hub.stop();
        for dir in [hub_root, vault_a, vault_b] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn summary_error_reads_only_failed_runs() {
        assert_eq!(summary_error("同步失败: GET 失败: 403"), Some("GET 失败: 403"));
        assert_eq!(summary_error("同步失败：网络错误（↑0 ↓0 ~0 ⚠0）"), Some("网络错误（↑0 ↓0 ~0 ⚠0）"));
        assert_eq!(summary_error("同步失败"), None);
        assert_eq!(summary_error("同步失败: "), None);
        assert_eq!(summary_error("同步: ↑1 ↓0 ~0 ⚠0"), None);
        assert_eq!(summary_error(""), None);
    }

    #[test]
    fn truncate_error_collapses_whitespace_and_caps_length() {
        assert_eq!(truncate_error("a\n b   c", 80), "a b c");
        let long = "x".repeat(50);
        let cut = truncate_error(&long, 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'), "{cut}");
        assert_eq!(truncate_error(&long, 50), long);
        assert_eq!(truncate_error("abc", 0), "");
    }

    #[test]
    fn report_summary_format_matches_brief() {
        let r = SyncReport { uploaded: 3, downloaded: 1, skipped: 5, conflicts: 0, errors: vec![], ..Default::default() };
        assert_eq!(r.summary(), "同步: ↑3 ↓1 ~5 ⚠0");
        assert_eq!(r.status_short(), "云: ↑3 ↓1");
    }

    #[test]
    fn report_summary_shows_deletes_cancel_and_progress() {
        let r = SyncReport {
            uploaded: 1,
            deleted_remote: 2,
            total: 7,
            processed: 4,
            cancelled: true,
            ..Default::default()
        };
        assert_eq!(r.summary(), "同步: ↑1 ↓0 ~0 ⚠0 🗑2（已取消）");
        assert_eq!(r.progress_label(), "4/7");
    }

    #[test]
    fn prefix_is_normalized_with_trailing_slash_and_no_leading_slash() {
        assert_eq!(normalize_prefix("runenote"), "runenote/");
        assert_eq!(normalize_prefix("runenote/"), "runenote/");
        assert_eq!(normalize_prefix("/runenote/"), "runenote/");
        assert_eq!(normalize_prefix("  //a//b  "), "a/b/");
        assert_eq!(normalize_prefix(""), "");
        assert_eq!(normalize_prefix("/"), "");
        let cfg = SyncConfig { prefix: "/runenote".into(), ..Default::default() };
        assert_eq!(S3Client::from_config(&cfg).prefix, "runenote/");
    }

    #[test]
    fn xml_entities_in_keys_and_tokens_are_decoded() {
        assert_eq!(xml_unescape("a&amp;b.md"), "a&b.md");
        assert_eq!(xml_unescape("&lt;1&gt; &quot;q&quot; &apos;s&apos;"), "<1> \"q\" 's'");
        assert_eq!(xml_unescape("&#65;&#x42;"), "AB");
        assert_eq!(xml_unescape("100% & 0"), "100% & 0");
        assert_eq!(xml_unescape("&unknown; &amp"), "&unknown; &amp");

        let xml = r#"<ListBucketResult><IsTruncated>false</IsTruncated>
        <Contents><Key>runenote/a&amp;b.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        <Contents><Key>runenote/plain.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        </ListBucketResult>"#;
        let page = parse_list_xml(xml, "runenote/").unwrap();
        assert_eq!(page.objects[0].rel, "a&b.md");
        assert_eq!(page.objects[0].key, "runenote/a&b.md");
        assert_eq!(page.objects[1].rel, "plain.md");
    }

    #[test]
    fn uppercase_md_suffix_is_recognized() {
        assert!(has_md_ext("笔记.MD"));
        assert!(has_md_ext("a/b.Md"));
        assert!(has_md_ext("a.md"));
        assert!(!has_md_ext("a.markdown"));
        assert!(!has_md_ext("md"));
        let xml = r#"<ListBucketResult><Contents><Key>runenote/BIG.MD</Key>
        <LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents></ListBucketResult>"#;
        let page = parse_list_xml(xml, "runenote/").unwrap();
        assert_eq!(page.objects.len(), 1, "uppercase .MD must not be dropped");
        assert_eq!(page.objects[0].rel, "BIG.MD");
    }

    #[test]
    fn local_files_picks_up_uppercase_md() {
        let root = std::env::temp_dir().join(format!("runenote-upper-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("note.MD"), "upper\n").unwrap();
        fs::write(root.join("sub/lower.md"), "lower\n").unwrap();
        fs::write(root.join("ignored.txt"), "text\n").unwrap();
        let rels: Vec<String> = local_files(&root).into_iter().map(|(n, _, _)| n.rel).collect();
        assert_eq!(rels, vec!["note.MD".to_string(), "sub/lower.md".to_string()]);
        assert_eq!(local_files(&root)[0].0.title, "note");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn retry_once_retries_transient_errors_only_once() {
        assert!(is_retryable("PUT 失败: http://x/y: status code 503"));
        assert!(is_retryable("GET 失败: timed out reading response"));
        assert!(is_retryable("PUT HTTP 500"));
        assert!(!is_retryable("GET 失败: status code 403"));
        assert!(!is_retryable("PUT HTTP 403"));

        let calls = std::cell::Cell::new(0);
        let res: Result<(), String> = retry_once(|| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err("GET 失败: status code 500".into())
            } else {
                Ok(())
            }
        });
        assert!(res.is_ok());
        assert_eq!(calls.get(), 2, "one retry, then success");

        let calls2 = std::cell::Cell::new(0);
        let res2: Result<(), String> = retry_once(|| {
            calls2.set(calls2.get() + 1);
            Err("GET 失败: status code 500".into())
        });
        assert!(res2.is_err());
        assert_eq!(calls2.get(), 2, "transient failure is retried exactly once");

        let calls3 = std::cell::Cell::new(0);
        let res3: Result<(), String> = retry_once(|| {
            calls3.set(calls3.get() + 1);
            Err("GET 失败: status code 403".into())
        });
        assert!(res3.is_err());
        assert_eq!(calls3.get(), 1, "4xx is not retried");
    }

    #[test]
    fn progress_tracks_processed_out_of_total() {
        let p = SyncProgress::default();
        p.start();
        p.set_total(3);
        assert_eq!(p.snapshot(), (0, 3));
        assert_eq!(p.label(), "同步中… 0/3");
        p.inc();
        p.inc();
        assert_eq!(p.snapshot(), (2, 3));
        p.cancel();
        assert!(p.is_cancelled());
        assert_eq!(p.label(), "正在取消… 2/3");
        p.inc();
        p.inc();
        assert_eq!(p.snapshot(), (3, 3), "never reports more than the total");
        p.finish();
        // A new run clears the cancel flag, but `begin` (used by the sync itself) does not,
        // so a cancel requested before the run starts is honoured.
        assert!(p.is_cancelled());
        p.begin();
        assert!(p.is_cancelled(), "begin keeps a pending cancel");
        assert_eq!(p.snapshot(), (0, 0));
        p.start();
        assert!(!p.is_cancelled());
    }

    #[test]
    fn prune_manifest_drops_entries_gone_from_both_sides() {
        let mut m = SyncManifest::default();
        for rel in ["a.md", "b.md", "c.md"] {
            m.files.insert(rel.into(), SyncFile { sha256: "x".into(), last_synced_mtime: 1 });
        }
        let live: BTreeSet<String> = ["a.md".to_string()].into_iter().collect();
        assert_eq!(prune_manifest(&mut m, &live), 2);
        assert_eq!(m.files.keys().cloned().collect::<Vec<_>>(), vec!["a.md".to_string()]);
        assert_eq!(prune_manifest(&mut m, &live), 0);
    }

    #[test]
    fn humanize_ago_reads_naturally() {
        assert_eq!(humanize_ago(1000, 1000), "刚刚");
        assert_eq!(humanize_ago(1005, 1000), "刚刚");
        assert_eq!(humanize_ago(1030, 1000), "30 秒前");
        assert_eq!(humanize_ago(1000 + 180, 1000), "3 分钟前");
        assert_eq!(humanize_ago(1000 + 7200, 1000), "2 小时前");
        assert_eq!(humanize_ago(1000 + 3 * 86400, 1000), "3 天前");
        assert_eq!(humanize_ago(900, 1000), "刚刚", "clock skew stays quiet");
    }

    #[test]
    fn four_workers_are_used_for_a_sync_run() {
        assert_eq!(SYNC_WORKERS, 4);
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

    #[test]
    fn glob_match_supports_star_double_star_and_question() {
        assert!(glob_match("*.tmp", "a.tmp"));
        assert!(!glob_match("*.tmp", "sub/a.tmp"), "single * never crosses /");
        assert!(glob_match("drafts/**", "drafts/a/b.md"));
        assert!(glob_match("drafts/**", "drafts/x.md"));
        assert!(glob_match("**/*.md", "a/b/c.md"));
        assert!(glob_match("a?c.md", "abc.md"));
        assert!(!glob_match("a?c.md", "a/c.md"), "? never matches /");
        assert!(glob_match("", ""));
        assert!(!glob_match("", "a"));
        assert!(!glob_match("[", "a"), "malformed patterns must not panic");
        assert!(!glob_match("*", "/"), "a single * never crosses /");
        assert!(glob_match("**", "/"), "only ** may cross /");
    }

    #[test]
    fn sync_ignore_matches_components_directories_and_paths() {
        let pats = vec!["*.tmp".to_string(), ".trash/".to_string(), "drafts/**".to_string()];
        assert!(is_sync_ignored("sub/a.tmp", &pats));
        assert!(is_sync_ignored(".trash/old.md", &pats));
        assert!(is_sync_ignored("drafts/2026/a.md", &pats));
        assert!(!is_sync_ignored("keep.md", &pats));
        // Blank lines, comments and junk patterns are skipped, never panic.
        let junk = vec![String::new(), "  # comment".into(), "[".into(), "!keep.md".into()];
        assert!(!is_sync_ignored("keep.md", &junk));
        assert!(!is_sync_ignored("", &pats));
    }

    #[test]
    fn ignore_patterns_filter_the_local_scan_and_the_remote_listing() {
        let root = std::env::temp_dir().join(format!("runenote-sync-ignore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("drafts/2026")).unwrap();
        fs::create_dir_all(root.join("archive")).unwrap();
        fs::write(root.join("keep.md"), "keep\n").unwrap();
        fs::write(root.join("drafts/2026/a.md"), "draft\n").unwrap();
        fs::write(root.join("archive/old.md"), "old\n").unwrap();
        let ignore = vec!["drafts/**".to_string(), "archive/".to_string()];
        let rels: Vec<String> = local_files_with(&root, &ignore).into_iter().map(|(n, _, _)| n.rel).collect();
        assert_eq!(rels, vec!["keep.md".to_string()]);

        let xml = r#"<ListBucketResult><IsTruncated>false</IsTruncated>
        <Contents><Key>runenote/drafts/2026/a.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        <Contents><Key>runenote/archive/old.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        <Contents><Key>runenote/keep.md</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified></Contents>
        </ListBucketResult>"#;
        let page = parse_list_xml_with(xml, "runenote/", &ignore).unwrap();
        assert_eq!(page.objects.len(), 1, "ignored objects never reach the remote map");
        assert_eq!(page.objects[0].rel, "keep.md");
        assert_eq!(parse_list_xml(xml, "runenote/").unwrap().objects.len(), 3, "empty ignore keeps all");
        let _ = fs::remove_dir_all(&root);
    }

    // ---- symlink containment, dedupe and cycle safety (same rules as vault.rs #85) ----

    fn local_rels(root: &Path, ignore: &[String]) -> Vec<String> {
        local_files_with(root, ignore).into_iter().map(|(n, _, _)| n.rel).collect()
    }

    #[cfg(unix)]
    fn symlink_tmp(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base =
            std::env::temp_dir().join(format!("runenote-sync-symlink-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let vault = base.join("vault");
        let outside = base.join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();
        (base, vault, outside)
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_dir_outside_the_vault_is_not_scanned() {
        use std::os::unix::fs::symlink;
        let (base, vault, outside) = symlink_tmp("outside-dir");
        fs::create_dir_all(outside.join("sub")).unwrap();
        fs::create_dir_all(outside.join("assets")).unwrap();
        fs::write(outside.join("secret.md"), "secret").unwrap();
        fs::write(outside.join("sub/deep.md"), "deep").unwrap();
        fs::write(outside.join("assets/pic.png"), tiny_png()).unwrap();
        fs::write(vault.join("inside.md"), "inside").unwrap();
        symlink(&outside, vault.join("外目录")).unwrap();

        let rels = local_rels(&vault, &[]);
        assert_eq!(rels, vec!["inside.md".to_string()], "outside symlink must not leak files: {rels:?}");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_outside_or_broken_are_skipped() {
        use std::os::unix::fs::symlink;
        let (base, vault, outside) = symlink_tmp("outside-file");
        fs::create_dir_all(outside.join("assets")).unwrap();
        fs::write(outside.join("secret.md"), "secret").unwrap();
        fs::write(outside.join("pic.png"), tiny_png()).unwrap();
        fs::write(outside.join("assets/pic.png"), tiny_png()).unwrap();
        fs::write(vault.join("keep.md"), "keep").unwrap();
        symlink(outside.join("secret.md"), vault.join("外链.md")).unwrap();
        symlink(outside.join("pic.png"), vault.join("asset.png")).unwrap();
        symlink(outside.join("assets"), vault.join("assets")).unwrap();
        symlink(vault.join("missing.md"), vault.join("坏链.md")).unwrap();
        symlink(vault.join("missing-dir"), vault.join("坏目录")).unwrap();

        let rels = local_rels(&vault, &[]);
        assert_eq!(rels, vec!["keep.md".to_string()], "outside/broken links never sync: {rels:?}");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_dir_inside_the_vault_is_followed_once() {
        use std::os::unix::fs::symlink;
        let (base, vault, _outside) = symlink_tmp("inside-dir");
        fs::create_dir_all(vault.join("real/sub")).unwrap();
        fs::write(vault.join("real/a.md"), "a").unwrap();
        fs::write(vault.join("real/sub/b.md"), "b").unwrap();
        symlink(vault.join("real"), vault.join("alias")).unwrap();

        let rels = local_rels(&vault, &[]);
        assert_eq!(rels.len(), 2, "a symlinked dir must not duplicate files: {rels:?}");
        for name in ["a.md", "b.md"] {
            assert_eq!(rels.iter().filter(|r| r.ends_with(name)).count(), 1, "{rels:?}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_cycles_inside_the_vault_terminate() {
        use std::os::unix::fs::symlink;
        let (base, vault, _outside) = symlink_tmp("cycle");
        fs::create_dir_all(vault.join("a/b")).unwrap();
        fs::write(vault.join("a/b/note.md"), "n").unwrap();
        symlink(vault.join("a"), vault.join("a/b/loop")).unwrap();
        symlink(&vault, vault.join("a/root-loop")).unwrap();
        symlink(vault.join("a"), vault.join("a/self")).unwrap();

        let rels = local_rels(&vault, &[]);
        assert_eq!(rels, vec!["a/b/note.md".to_string()], "cycles must not recurse forever: {rels:?}");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_md_file_inside_the_vault_syncs_under_its_link_path() {
        use std::os::unix::fs::symlink;
        let (base, vault, _outside) = symlink_tmp("inside-file");
        fs::create_dir_all(vault.join("real")).unwrap();
        fs::write(vault.join("real/note.md"), "note").unwrap();
        symlink(vault.join("real/note.md"), vault.join("alias.md")).unwrap();
        symlink(vault.join("real/note.md"), vault.join("alias.txt")).unwrap();

        assert_eq!(
            local_rels(&vault, &[]),
            vec!["alias.md".to_string(), "real/note.md".to_string()],
            "only the .md link name syncs, content is read through the link"
        );
        let files = local_files_with(&vault, &[]);
        let alias = files.iter().find(|(n, _, _)| n.rel == "alias.md").unwrap();
        assert_eq!(alias.1, sha256_hex(b"note"));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn sync_ignore_still_matches_symlink_paths() {
        use std::os::unix::fs::symlink;
        let (base, vault, _outside) = symlink_tmp("ignore");
        fs::create_dir_all(vault.join("real")).unwrap();
        fs::write(vault.join("real/note.md"), "note").unwrap();
        symlink(vault.join("real/note.md"), vault.join("alias.md")).unwrap();

        let ignore = vec!["alias.md".to_string()];
        assert_eq!(local_rels(&vault, &ignore), vec!["real/note.md".to_string()]);
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn normal_md_and_assets_still_sync_next_to_symlinks() {
        use std::os::unix::fs::symlink;
        let (base, vault, outside) = symlink_tmp("normal");
        fs::create_dir_all(vault.join("assets")).unwrap();
        fs::write(vault.join("note.md"), "n").unwrap();
        fs::write(vault.join("assets/pic.png"), tiny_png()).unwrap();
        fs::write(outside.join("secret.md"), "s").unwrap();
        symlink(outside.join("secret.md"), vault.join("外链.md")).unwrap();

        assert_eq!(local_rels(&vault, &[]), vec!["assets/pic.png".to_string(), "note.md".to_string()]);
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn s3_mock_does_not_upload_files_reached_through_outside_symlinks() {
        use std::os::unix::fs::symlink;
        let mock = MockS3::start();
        let root = std::env::temp_dir().join(format!("runenote-s3-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let outside = root.join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(vault.join("keep.md"), "keep\n").unwrap();
        fs::write(outside.join("secret.md"), "secret\n").unwrap();
        symlink(&outside, vault.join("leak")).unwrap();

        let client = S3Client::from_config(&s3_cfg(&mock.url()));
        let mut manifest = SyncManifest::default();
        let r = sync_vault(&vault, &client, &mut manifest, "20261220-120000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 1, "only the real note is uploaded: {r:?}");
        assert_eq!(mock.keys(), vec!["runenote/keep.md".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_ignore_patterns_splits_lines_commas_and_dedupes() {
        assert_eq!(
            parse_ignore_patterns("*.tmp, .trash/\ndrafts/**\n\n*.tmp; !keep.md"),
            vec!["*.tmp", ".trash/", "drafts/**", "!keep.md"]
        );
        assert!(parse_ignore_patterns(" , ;\n").is_empty());
    }

    #[test]
    fn parse_interval_minutes_clamps_to_one_day() {
        assert_eq!(parse_interval_minutes("30"), 30);
        assert_eq!(parse_interval_minutes(" 0 "), 0);
        assert_eq!(parse_interval_minutes("9999"), 1440);
        assert_eq!(parse_interval_minutes("abc"), 0);
        assert_eq!(parse_interval_minutes("-5"), 0);
    }

    #[test]
    fn auto_sync_due_respects_interval_running_and_clock_skew() {
        assert!(!auto_sync_due(10_000, None, 0, false), "0 disables");
        assert!(!auto_sync_due(10_000, Some(9_999), 5, true), "never overlaps a run");
        assert!(auto_sync_due(10_000, None, 5, false));
        assert!(auto_sync_due(10_000, Some(10_000 - 300), 5, false), "exactly one interval");
        assert!(!auto_sync_due(10_000, Some(10_000 - 299), 5, false));
        assert!(!auto_sync_due(100, Some(200), 5, false), "clock skew waits instead of firing");
    }

    #[test]
    fn speed_formatting_handles_zero_units_and_divide_by_zero() {
        assert_eq!(format_secs(0), "0.0s");
        assert_eq!(format_secs(3200), "3.2s");
        assert_eq!(format_secs(12_000), "12s");
        assert_eq!(format_secs(65_000), "1m5s");
        assert_eq!(format_bytes(512), "512B");
        assert_eq!(format_bytes(120 * 1024), "120KB");
        assert_eq!(format_bytes(1536 * 1024), "1.5MB");
        assert_eq!(format_speed(0, 1000), "0.0s · 0B/s", "zero duration must not divide by zero");
        assert_eq!(format_speed(3200, 384_000), "3.2s · 117KB/s");
        assert_eq!(format_speed(1000, 0), "1.0s · 0B/s");
    }

    #[test]
    fn summary_appends_speed_only_when_the_run_was_timed() {
        let untimed = SyncReport { uploaded: 3, downloaded: 1, skipped: 5, conflicts: 0, ..Default::default() };
        assert_eq!(untimed.summary(), "同步: ↑3 ↓1 ~5 ⚠0", "old format preserved");
        let timed = SyncReport {
            uploaded: 2,
            downloaded: 1,
            duration_ms: 3200,
            uploaded_bytes: 200_000,
            downloaded_bytes: 184_000,
            ..Default::default()
        };
        assert_eq!(timed.summary(), "同步: ↑2 ↓1 ~0 ⚠0 · 3.2s · 117KB/s");
    }

    #[test]
    fn connection_info_summary_covers_empty_truncated_and_first_key() {
        assert_eq!(ConnectionInfo::default().summary(), "空桶（0 个对象）");
        let full = ConnectionInfo { objects: 3, first_key: Some("runenote/a.md".into()), truncated: false };
        assert_eq!(full.summary(), "3 个对象，首 key: runenote/a.md");
        let more = ConnectionInfo { objects: 1000, first_key: Some("x.md".into()), truncated: true };
        assert!(more.summary().contains("可能还有更多"), "{}", more.summary());
        assert!(describe_list_error("ListObjectsV2 失败: status code 403".into()).contains("ListBucket"));
        assert_eq!(describe_list_error("timeout".into()), "timeout");
    }

    // ---- headless `runenote sync` CLI ---------------------------------------

    fn cli_tmp(name: &str) -> PathBuf {
        static CLI_COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = CLI_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("runenote-sync-cli-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cli_write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    /// Persist a config for `app_dir`; `hub_url` also fills the token. `sync.enabled` stays
    /// false on purpose so the tests prove an explicit CLI run ignores it.
    fn cli_config(app_dir: &Path, vault: &Path, hub_url: Option<&str>) -> crate::state::Config {
        let mut config = crate::state::Config::default();
        config.vault_path = Some(vault.to_string_lossy().to_string());
        if let Some(url) = hub_url {
            config.sync.hub_url = url.to_string();
            config.sync.hub_token = "cli-test-token".into();
            config.sync.enabled = false;
        }
        crate::state::save_config(app_dir, &config).unwrap();
        config
    }

    fn cli_hub(name: &str) -> (crate::hub::ServerHandle, PathBuf) {
        let root = cli_tmp(name);
        let handle = crate::hub::ServerHandle::start("127.0.0.1:0", &root.join("data"), "cli-test-token").unwrap();
        (handle, root)
    }

    #[test]
    fn sync_cli_hub_roundtrip_uploads_then_downloads() {
        let (mut hub, hub_root) = cli_hub("roundtrip-hub");
        let vault_a = cli_tmp("roundtrip-vault-a");
        let vault_b = cli_tmp("roundtrip-vault-b");
        let app_a = cli_tmp("roundtrip-app-a");
        let app_b = cli_tmp("roundtrip-app-b");
        cli_write(&vault_a, "note.md", "hello\n");
        cli_config(&app_a, &vault_a, Some(&hub.url()));
        cli_config(&app_b, &vault_b, Some(&hub.url()));

        let a = run_sync_cli(&app_a, &[]).unwrap();
        assert!(a.ok, "{a:?}");
        assert_eq!(a.backend, "hub");
        assert_eq!(a.uploaded, 1, "{a:?}");
        assert_eq!(a.seq, Some(1));

        let b = run_sync_cli(&app_b, &[]).unwrap();
        assert!(b.ok, "{b:?}");
        assert_eq!(b.downloaded, 1, "{b:?}");
        assert_eq!(fs::read_to_string(vault_b.join("note.md")).unwrap(), "hello\n");
        assert_eq!(b.seq, Some(1));

        hub.stop();
        for dir in [hub_root, vault_a, vault_b, app_a, app_b] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn sync_cli_errors_when_backend_not_configured() {
        let vault = cli_tmp("unconfigured-vault");
        let app = cli_tmp("unconfigured-app");
        let config = cli_config(&app, &vault, None);
        assert!(!config.sync.configured());
        let error = run_sync_cli(&app, &[]).unwrap_err();
        assert!(error.contains("未配置"), "{error}");

        // hub_url without a token is still "Hub not configured" (no silent S3 fallback).
        let mut hub_only = crate::state::Config::default();
        hub_only.vault_path = Some(vault.to_string_lossy().to_string());
        hub_only.sync.hub_url = "http://127.0.0.1:1".into();
        crate::state::save_config(&app, &hub_only).unwrap();
        let error = run_sync_cli(&app, &[]).unwrap_err();
        assert!(error.contains("Hub"), "{error}");

        let _ = fs::remove_dir_all(vault);
        let _ = fs::remove_dir_all(app);
    }

    #[test]
    fn sync_cli_errors_when_vault_missing() {
        let app = cli_tmp("missing-vault-app");
        crate::state::save_config(&app, &crate::state::Config::default()).unwrap();
        let error = run_sync_cli(&app, &[]).unwrap_err();
        assert!(error.contains("vault"), "{error}");

        // A configured but nonexistent vault is rejected too (the GUI would create only the
        // default vault; the CLI never creates one implicitly).
        let mut config = crate::state::Config::default();
        config.vault_path = Some(app.join("does-not-exist").to_string_lossy().to_string());
        crate::state::save_config(&app, &config).unwrap();
        let error = run_sync_cli(&app, &[]).unwrap_err();
        assert!(error.contains("vault"), "{error}");

        let _ = fs::remove_dir_all(app);
    }

    #[test]
    fn sync_cli_persists_hub_seq_and_second_run_skips() {
        let (mut hub, hub_root) = cli_hub("persist-hub");
        let vault = cli_tmp("persist-vault");
        let app = cli_tmp("persist-app");
        cli_write(&vault, "a.md", "A\n");
        cli_config(&app, &vault, Some(&hub.url()));

        let first = run_sync_cli(&app, &[]).unwrap();
        assert!(first.ok, "{first:?}");
        assert_eq!(first.uploaded, 1);
        let state_path = crate::state::sync_state_path(&app);
        assert_eq!(load_manifest(&state_path).hub_seq, 1);

        // The cursor came from sync-state.json: nothing to move on the second run.
        let second = run_sync_cli(&app, &[]).unwrap();
        assert!(second.ok, "{second:?}");
        assert_eq!((second.uploaded, second.downloaded, second.conflicts), (0, 0, 0), "{second:?}");
        assert_eq!(second.skipped, 1);
        assert_eq!(second.seq, Some(1));
        assert_eq!(load_manifest(&state_path).hub_seq, 1);

        hub.stop();
        for dir in [hub_root, vault, app] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn sync_cli_json_errors_are_machine_readable_and_help_is_discoverable() {
        let app = cli_tmp("json-app");
        crate::state::save_config(&app, &crate::state::Config::default()).unwrap();

        let mut buf: Vec<u8> = Vec::new();
        let code = cli_with_writer(&["--json".to_string()], &app, &mut buf);
        assert_eq!(code, 1);
        let value: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("vault"), "{value}");

        let mut buf: Vec<u8> = Vec::new();
        let code = cli_with_writer(&["--help".to_string()], &app, &mut buf);
        assert_eq!(code, 0);
        let help = String::from_utf8(buf).unwrap();
        assert!(help.contains("--vault"), "{help}");
        assert!(help.contains("--json"), "{help}");
        assert!(help.contains("assets/"), "help should mention attachments: {help}");

        let _ = fs::remove_dir_all(app);
    }

    // ---- attachment path rules and an in-process S3 mock --------------------

    fn tiny_png() -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00, 0x80, 0x01]
    }

    #[test]
    fn asset_paths_are_whitelisted_under_assets_only() {
        for ok in ["assets/pic.png", "assets/sub/photo.JPG", "assets/a/b/c.jpeg", "assets/x.gif", "assets/y.webp"] {
            assert!(is_asset_rel(ok), "should accept {ok:?}");
            assert!(syncable_rel(ok), "should sync {ok:?}");
        }
        for bad in [
            "pic.png",
            "other/pic.png",
            "assets/pic.svg",
            "assets/pic.txt",
            "assets/",
            "assets",
            "assets//pic.png",
            "assets/../pic.png",
            "assets/.hidden/pic.png",
            "assets/pic.conflict-20261218-120000.png",
            ".obsidian/pic.png",
            "assets\\pic.png",
        ] {
            assert!(!is_asset_rel(bad), "should reject {bad:?}");
            assert!(!syncable_rel(bad), "should not sync {bad:?}");
        }
        assert!(syncable_rel("notes/hello.md"));
        assert!(!syncable_rel("notes/hello.txt"), "only .md and assets images sync");
        assert_eq!(conflict_rel("assets/pic.png", "20261218-101500"), "assets/pic.conflict-20261218-101500.png");
        assert_eq!(conflict_rel("assets/a/photo.JPG", "20261218-101500"), "assets/a/photo.conflict-20261218-101500.JPG");
    }

    /// Minimal in-process S3 (ListObjectsV2 / GET / PUT / DELETE, path-style, no auth checks)
    /// so attachment upload/download runs through the real `S3Client` signing + HTTP path.
    struct MockS3 {
        addr: String,
        objects: Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>,
        stop: Arc<AtomicBool>,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl MockS3 {
        fn start() -> Self {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            let objects = Arc::new(std::sync::Mutex::new(BTreeMap::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let objects2 = Arc::clone(&objects);
            let stop2 = Arc::clone(&stop);
            let join = std::thread::spawn(move || {
                while !stop2.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let objects = Arc::clone(&objects2);
                            std::thread::spawn(move || mock_s3_conn(stream, objects));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5))
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { addr, objects, stop, join: Some(join) }
        }
        fn url(&self) -> String {
            format!("http://{}", self.addr)
        }
        fn keys(&self) -> Vec<String> {
            self.objects.lock().unwrap().keys().cloned().collect()
        }
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.objects.lock().unwrap().get(key).cloned()
        }
        fn put(&self, key: &str, bytes: &[u8]) {
            self.objects.lock().unwrap().insert(key.to_string(), bytes.to_vec());
        }
    }

    impl Drop for MockS3 {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    fn mock_s3_conn(stream: std::net::TcpStream, objects: Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let _ = stream.set_nonblocking(false);
        let mut writer = match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        };
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("/").to_string();
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).unwrap_or(0) == 0 {
                break;
            }
            let h = h.trim_end_matches(['\r', '\n']);
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; len];
        if len > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }
        let (raw_path, _query) = target.split_once('?').unwrap_or((target.as_str(), ""));
        let path = decode_component(raw_path);
        let trimmed = path.trim_start_matches('/');
        let (_bucket, key) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        let (status, payload, ctype) = if method == "GET" && key.is_empty() {
            let map = objects.lock().unwrap();
            let mut xml = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult><IsTruncated>false</IsTruncated>",
            );
            for (k, v) in map.iter() {
                xml.push_str(&format!(
                    "<Contents><Key>{}</Key><LastModified>2026-12-18T00:00:00.000Z</LastModified><Size>{}</Size></Contents>",
                    k.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
                    v.len()
                ));
            }
            xml.push_str("</ListBucketResult>");
            ("200 OK", xml.into_bytes(), "application/xml")
        } else if method == "GET" {
            match objects.lock().unwrap().get(key) {
                Some(v) => ("200 OK", v.clone(), "application/octet-stream"),
                None => ("404 Not Found", b"<Error><Code>NoSuchKey</Code></Error>".to_vec(), "application/xml"),
            }
        } else if method == "PUT" {
            objects.lock().unwrap().insert(key.to_string(), body);
            ("200 OK", Vec::new(), "application/octet-stream")
        } else if method == "DELETE" {
            objects.lock().unwrap().remove(key);
            ("204 No Content", Vec::new(), "application/octet-stream")
        } else {
            ("405 Method Not Allowed", Vec::new(), "text/plain")
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        let _ = writer.write_all(head.as_bytes());
        let _ = writer.write_all(&payload);
        let _ = writer.flush();
    }

    fn s3_cfg(endpoint: &str) -> SyncConfig {
        SyncConfig {
            endpoint: endpoint.to_string(),
            region: "us-east-1".into(),
            bucket: "runenote-test".into(),
            prefix: "runenote/".into(),
            access_key: "fixture-access-key".into(),
            secret_key: "fixture-secret-key".into(),
            ..Default::default()
        }
    }

    #[test]
    fn s3_mock_syncs_assets_images_and_excludes_other_pngs() {
        let mock = MockS3::start();
        let root = std::env::temp_dir().join(format!("runenote-s3-assets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(vault.join("assets/sub")).unwrap();
        fs::create_dir_all(vault.join("other")).unwrap();
        let png = tiny_png();
        fs::write(vault.join("assets/sub/pic.png"), &png).unwrap();
        fs::write(vault.join("other/pic.png"), &png).unwrap();
        fs::write(vault.join("pic.png"), &png).unwrap();
        fs::write(vault.join("a.md"), "A\n").unwrap();

        let client = S3Client::from_config(&s3_cfg(&mock.url()));
        let mut manifest = SyncManifest::default();
        let r = sync_vault(&vault, &client, &mut manifest, "20261218-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 2, "a.md + assets/sub/pic.png: {r:?}");
        assert_eq!(mock.keys(), vec!["runenote/a.md".to_string(), "runenote/assets/sub/pic.png".to_string()]);
        assert_eq!(mock.get("runenote/assets/sub/pic.png").unwrap(), png);

        // A fresh vault downloads both, image included.
        let vault2 = root.join("vault2");
        fs::create_dir_all(&vault2).unwrap();
        let mut m2 = SyncManifest::default();
        let r2 = sync_vault(&vault2, &client, &mut m2, "20261218-100100").unwrap();
        assert!(r2.errors.is_empty(), "{r2:?}");
        assert_eq!(r2.downloaded, 2, "{r2:?}");
        assert_eq!(fs::read(vault2.join("assets/sub/pic.png")).unwrap(), png);
        assert_eq!(fs::read_to_string(vault2.join("a.md")).unwrap(), "A\n");
        assert!(!vault2.join("pic.png").exists());
        assert!(!vault2.join("other/pic.png").exists());

        // Nothing changed: everything is a skip.
        let r3 = sync_vault(&vault2, &client, &mut m2, "20261218-100200").unwrap();
        assert_eq!(r3.skipped, 2, "{r3:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn s3_mock_ignore_filters_assets_in_the_listing_and_local_scan() {
        let mock = MockS3::start();
        let png = tiny_png();
        mock.put("runenote/assets/keep.png", &png);
        mock.put("runenote/assets/private/secret.png", &png);
        mock.put("runenote/other/pic.png", &png);
        mock.put("runenote/pic.png", &png);
        mock.put("runenote/n.md", b"N\n");

        let root = std::env::temp_dir().join(format!("runenote-s3-ignore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut cfg = s3_cfg(&mock.url());
        cfg.ignore = vec!["assets/private/**".into()];
        let client = S3Client::from_config(&cfg);
        let mut manifest = SyncManifest::default();
        let r = sync_vault(&vault, &client, &mut manifest, "20261218-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.downloaded, 2, "n.md + assets/keep.png: {r:?}");
        assert!(vault.join("assets/keep.png").is_file());
        assert!(!vault.join("assets/private/secret.png").exists());
        assert!(!vault.join("other/pic.png").exists());
        assert!(!vault.join("pic.png").exists());

        // A locally ignored attachment is not uploaded either.
        fs::create_dir_all(vault.join("assets/private")).unwrap();
        fs::write(vault.join("assets/private/local.png"), &png).unwrap();
        let r2 = sync_vault(&vault, &client, &mut manifest, "20261218-100100").unwrap();
        assert_eq!(r2.uploaded, 0, "{r2:?}");
        assert!(mock.get("runenote/assets/private/local.png").is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
