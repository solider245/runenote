//! Portable self-update: fetch a JSON manifest, download + sha256-verify the asset for this
//! platform into `<app_dir>/bin/runenote-<version>` and record pointers (`bin/current`,
//! `bin/previous`, `bin/ignored`) so a launcher (or About page) can switch/roll back freely.
//!
//! Nothing here installs anything: binaries live as plain files beside the app dir and the
//! running process never overwrites itself — "restart to update" spawns the new binary and
//! exits the old one.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::sync::sha256_hex;

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct UpdateAsset {
    pub url: String,
    pub sha256: String,
    /// Declared asset size in bytes (optional; the manifest may spell it `bytes`).
    /// Used for the pre-download disk-space check; when absent we fall back to a
    /// HEAD `Content-Length` and skip the check if that is unavailable too.
    #[serde(alias = "bytes")]
    pub size: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct UpdateRelease {
    pub version: String,
    pub notes: String,
    pub assets: BTreeMap<String, UpdateAsset>,
}

impl UpdateRelease {
    pub fn asset_for_platform(&self) -> Option<&UpdateAsset> {
        self.assets.get(platform_key())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct UpdateManifest {
    pub releases: Vec<UpdateRelease>,
}

impl UpdateManifest {
    /// Highest semver-looking version in the manifest.
    pub fn newest(&self) -> Option<&UpdateRelease> {
        self.releases
            .iter()
            .max_by(|a, b| compare_versions(&a.version, &b.version))
    }
    #[allow(dead_code)]
    pub fn find(&self, version: &str) -> Option<&UpdateRelease> {
        let v = normalize_version(version);
        self.releases.iter().find(|r| normalize_version(&r.version) == v)
    }
}

pub fn platform_key() -> &'static str {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "macos-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else {
        "unknown"
    }
}

pub fn normalize_version(v: &str) -> String {
    v.trim().trim_start_matches('v').to_string()
}

fn version_tuple(v: &str) -> (u64, u64, u64) {
    let v = normalize_version(v);
    let mut it = v.split(|c: char| c == '.' || c == '-' || c == '+');
    let num = |x: Option<&str>| {
        x.unwrap_or("")
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0)
    };
    (num(it.next()), num(it.next()), num(it.next()))
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    version_tuple(a).cmp(&version_tuple(b))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare_versions(candidate, current) == std::cmp::Ordering::Greater
}

fn url_allowed(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("https://")
        || u.starts_with("http://127.0.0.1")
        || u.starts_with("http://localhost")
}

/// Pause before the single retry of a transient update request.
const RETRY_DELAY: Duration = Duration::from_millis(250);

/// Whether a failed request is worth retrying once: server errors (5xx), timeouts
/// and connection failures. 4xx (bad URL, missing file, auth) are final.
fn retryable(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Status(code, _) => *code >= 500,
        ureq::Error::Transport(t) => matches!(
            t.kind(),
            ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io | ureq::ErrorKind::Dns
        ),
    }
}

/// Run `call` once, and once more after [`RETRY_DELAY`] if the first attempt failed
/// transiently. Keeps the original error when the retry fails too.
fn with_one_retry<F>(mut call: F) -> Result<ureq::Response, ureq::Error>
where
    F: FnMut() -> Result<ureq::Response, ureq::Error>,
{
    match call() {
        Ok(resp) => Ok(resp),
        Err(err) if retryable(&err) => {
            thread::sleep(RETRY_DELAY);
            call()
        }
        Err(err) => Err(err),
    }
}

pub fn fetch_manifest(url: &str) -> Result<UpdateManifest, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("未配置更新源 URL".into());
    }
    if !url_allowed(url) {
        return Err("更新源必须是 https://（本机测试可用 http://127.0.0.1）".into());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();
    let resp = with_one_retry(|| {
        agent
            .get(url)
            .set("User-Agent", "rune-note-updater")
            .call()
    })
    .map_err(|e| format!("更新检查失败: {e}"))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str::<UpdateManifest>(&text).map_err(|e| format!("更新清单解析失败: {e}"))
}

pub fn bin_dir(app_dir: &Path) -> PathBuf {
    app_dir.join("bin")
}

pub fn exe_suffix() -> &'static str {
    if cfg!(windows) { ".exe" } else { "" }
}

pub fn version_file_name(version: &str) -> String {
    format!("runenote-{}{}", normalize_version(version), exe_suffix())
}

pub fn version_path(app_dir: &Path, version: &str) -> PathBuf {
    bin_dir(app_dir).join(version_file_name(version))
}

/// Versions currently present in `app_dir/bin` (newest first).
pub fn installed_versions(app_dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(bin_dir(app_dir)) else { return Vec::new() };
    let mut out: Vec<String> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let stem = name
                .strip_prefix("runenote-")?
                .strip_suffix(exe_suffix())?;
            if stem.is_empty() || stem.contains('.') && !stem.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return None;
            }
            if stem.chars().all(|c| c.is_ascii_digit() || c == '.') { Some(stem.to_string()) } else { None }
        })
        .collect();
    out.sort_by(|a, b| compare_versions(b, a));
    out.dedup();
    out
}

/// Prune stale binaries from `bin/` so updates don't pile up forever.
///
/// Keeps the running version, whatever `current`/`previous` point at, and the two
/// newest downloaded versions; the `current`/`previous`/`ignored` pointer files are
/// never touched. Removal errors (e.g. a locked `.exe` on Windows) are ignored on
/// purpose: cleanup must never block an update. Returns the versions whose files
/// were actually removed.
pub fn cleanup_old_versions(app_dir: &Path, running_version: &str) -> Vec<String> {
    let pointer = load_pointer(app_dir);
    let versions = installed_versions(app_dir);
    let mut keep: Vec<String> = versions.iter().take(2).cloned().collect();
    for v in [Some(running_version.to_string()), pointer.current, pointer.previous]
        .into_iter()
        .flatten()
    {
        let v = normalize_version(&v);
        if !v.is_empty() && !keep.contains(&v) {
            keep.push(v);
        }
    }
    // Never delete the image this process is running from, even if it lives in bin/.
    let running_exe = std::env::current_exe()
        .ok()
        .and_then(|p| fs::canonicalize(p).ok());
    let mut removed = Vec::new();
    for version in versions {
        if keep.contains(&version) {
            continue;
        }
        let path = version_path(app_dir, &version);
        if let Some(run) = &running_exe {
            if fs::canonicalize(&path).ok().as_ref() == Some(run) {
                continue;
            }
        }
        if fs::remove_file(&path).is_ok() {
            removed.push(version);
        }
    }
    removed
}

/// Plain-text pointer files under `bin/` (launcher reads `bin/current` without JSON parsing).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pointer {
    pub current: Option<String>,
    pub previous: Option<String>,
    pub ignored: Option<String>,
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn load_pointer(app_dir: &Path) -> Pointer {
    let dir = bin_dir(app_dir);
    Pointer {
        current: read_text(&dir.join("current")),
        previous: read_text(&dir.join("previous")),
        ignored: read_text(&dir.join("ignored")),
    }
}

pub fn save_pointer(app_dir: &Path, p: &Pointer) -> Result<(), String> {
    let dir = bin_dir(app_dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let write = |name: &str, v: &Option<String>| -> Result<(), String> {
        let path = dir.join(name);
        match v {
            Some(val) if !val.trim().is_empty() => {
                fs::write(&path, format!("{}\n", normalize_version(val))).map_err(|e| e.to_string())
            }
            _ => {
                if path.exists() {
                    let _ = fs::remove_file(&path);
                }
                Ok(())
            }
        }
    };
    write("current", &p.current)?;
    write("previous", &p.previous)?;
    write("ignored", &p.ignored)?;
    Ok(())
}

/// Download `url` into `dest` (atomically via `<dest>.part`), verifying sha256 when given.
pub fn download_and_verify(url: &str, want_sha256: &str, dest: &Path) -> Result<PathBuf, String> {
    let url = url.trim();
    if !url_allowed(url) {
        return Err("更新包地址必须是 https://（本机测试可用 http://127.0.0.1）".into());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(180))
        .build();
    let resp = with_one_retry(|| {
        agent
            .get(url)
            .set("User-Agent", "rune-note-updater")
            .call()
    })
    .map_err(|e| format!("下载失败: {e}"))?;
    let mut data = Vec::new();
    resp.into_reader()
        .take(256 * 1024 * 1024)
        .read_to_end(&mut data)
        .map_err(|e| format!("下载失败: {e}"))?;
    if data.is_empty() {
        return Err("下载内容为空".into());
    }
    let got = sha256_hex(&data);
    let want = want_sha256.trim();
    if !want.is_empty() && !got.eq_ignore_ascii_case(want) {
        return Err(format!("sha256 不匹配（期望 {want}，实际 {got}）"));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let part = dest.with_file_name(format!(
        "{}.part",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("runenote")
    ));
    fs::write(&part, &data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&part, fs::Permissions::from_mode(0o755));
    }
    fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(dest.to_path_buf())
}

/// Space the updater wants free before downloading an asset of `asset_size`
/// bytes: the asset itself plus room for the `.part` staging copy.
pub fn required_space(asset_size: u64) -> u64 {
    asset_size.saturating_mul(2)
}

fn human_bytes(n: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let n = n as f64;
    if n >= GB {
        format!("{:.1} GB", n / GB)
    } else {
        format!("{:.1} MB", n / MB)
    }
}

/// Pure disk-space check, split out so tests can inject the free-space value.
fn check_space(required: u64, free: u64) -> Result<(), String> {
    if free < required {
        return Err(format!(
            "磁盘空间不足：更新至少需要 {}，当前可用 {}",
            human_bytes(required),
            human_bytes(free)
        ));
    }
    Ok(())
}

/// Free bytes on the filesystem holding `dir`, when the platform can report it
/// without unsafe code (`#![deny(unsafe_code)]` rules out `statvfs`).
/// Unix asks `df -kP`; other platforms return `None` so callers skip the check.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let out = std::process::Command::new("df")
            .arg("-kP")
            .arg(dir)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().filter(|l| !l.trim().is_empty()).last()?;
        // Filesystem 1024-blocks Used Available Capacity Mounted-on
        let avail_kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
        Some(avail_kb.saturating_mul(1024))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

fn existing_ancestor(dir: &Path) -> Option<&Path> {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        if p.exists() {
            return Some(p);
        }
        cur = p.parent();
    }
    None
}

/// `Content-Length` of `url` from a HEAD request, when the server reports one.
pub fn remote_content_length(url: &str) -> Option<u64> {
    let url = url.trim();
    if !url_allowed(url) {
        return None;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();
    let resp = agent
        .head(url)
        .set("User-Agent", "rune-note-updater")
        .call()
        .ok()?;
    resp.header("Content-Length")?.trim().parse().ok()
}

/// Refuse to start a download when `dir`'s filesystem has less than
/// [`required_space`] free. The asset size comes from the manifest
/// (`size`/`bytes`) or a HEAD `Content-Length`; when neither is trustworthy the
/// check is skipped rather than guessed.
pub fn ensure_space_for_download(dir: &Path, asset: &UpdateAsset) -> Result<(), String> {
    let Some(size) = asset
        .size
        .filter(|s| *s > 0)
        .or_else(|| remote_content_length(&asset.url))
    else {
        return Ok(());
    };
    let Some(probe_dir) = existing_ancestor(dir) else { return Ok(()) };
    let Some(free) = free_space(probe_dir) else { return Ok(()) };
    check_space(required_space(size), free)
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateEvent {
    UpToDate { version: String },
    Ready { release: UpdateRelease, path: PathBuf },
    Error(String),
}

/// Background check + download (latest release newer than `current` and not `ignored`).
pub fn spawn_check(
    app_dir: PathBuf,
    url: String,
    current_version: String,
    ignored: Option<String>,
) -> Arc<Mutex<Option<UpdateEvent>>> {
    let slot: Arc<Mutex<Option<UpdateEvent>>> = Arc::new(Mutex::new(None));
    let slot2 = Arc::clone(&slot);
    thread::spawn(move || {
        let ev = (|| -> UpdateEvent {
            let manifest = match fetch_manifest(&url) {
                Ok(m) => m,
                Err(e) => return UpdateEvent::Error(e),
            };
            let Some(latest) = manifest.newest().cloned() else {
                return UpdateEvent::Error("更新清单里没有 releases".into());
            };
            let latest_ver = normalize_version(&latest.version);
            if !is_newer(&latest_ver, &current_version) {
                return UpdateEvent::UpToDate { version: latest_ver };
            }
            if ignored.as_deref().map(normalize_version).as_deref() == Some(latest_ver.as_str()) {
                return UpdateEvent::UpToDate { version: latest_ver };
            }
            let Some(asset) = latest.asset_for_platform() else {
                return UpdateEvent::Error(format!("更新清单没有 {} 平台的包", platform_key()));
            };
            let dest = version_path(&app_dir, &latest_ver);
            let already = fs::read(&dest)
                .ok()
                .map(|b| sha256_hex(&b))
                .is_some_and(|sha| asset.sha256.trim().is_empty() || sha.eq_ignore_ascii_case(asset.sha256.trim()));
            if !already {
                // Free space held by stale binaries before checking the disk.
                let _ = cleanup_old_versions(&app_dir, &current_version);
                let space_dir = dest.parent().unwrap_or(&app_dir);
                if let Err(e) = ensure_space_for_download(space_dir, asset) {
                    return UpdateEvent::Error(e);
                }
                if let Err(e) = download_and_verify(&asset.url, &asset.sha256, &dest) {
                    return UpdateEvent::Error(e);
                }
                // And prune again: the new download may make an older one redundant.
                let _ = cleanup_old_versions(&app_dir, &current_version);
            }
            let mut rel = latest;
            rel.version = latest_ver;
            UpdateEvent::Ready { release: rel, path: dest }
        })();
        if let Ok(mut g) = slot2.lock() {
            *g = Some(ev);
        }
    });
    slot
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn serve_bytes(body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut s = stream;
                // Drain the request first; closing with unread bytes makes the kernel send RST.
                let mut req = [0u8; 4096];
                let _ = s.read(&mut req);
                let _ = s.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                );
                let _ = s.write_all(body);
                let _ = s.flush();
            }
        });
        format!("http://{addr}/x")
    }

    /// One scripted HTTP response: `(status, body, extra headers)`.
    type Reply = (u16, Vec<u8>, Vec<(&'static str, String)>);

    /// Serve exactly `script.len()` requests in order, then stop. HEAD requests get
    /// headers only. Lets tests make the first attempt fail and the retry succeed.
    fn serve_script(script: Vec<Reply>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for (status, body, headers) in script {
                let Ok((mut s, _)) = listener.accept() else { break };
                let mut req = [0u8; 4096];
                let n = s.read(&mut req).unwrap_or(0);
                let is_head = req[..n].starts_with(b"HEAD");
                let mut head = format!("HTTP/1.1 {status} X\r\n");
                let mut has_len = false;
                for (k, v) in &headers {
                    if k.eq_ignore_ascii_case("content-length") {
                        has_len = true;
                    }
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                if !has_len {
                    head.push_str(&format!("Content-Length: {}\r\n", body.len()));
                }
                head.push_str("Connection: close\r\n\r\n");
                let _ = s.write_all(head.as_bytes());
                if !is_head {
                    let _ = s.write_all(&body);
                }
                let _ = s.flush();
            }
        });
        format!("http://{addr}/x")
    }

    fn ok_reply(body: &[u8]) -> Reply {
        (200, body.to_vec(), Vec::new())
    }

    fn status_reply(status: u16) -> Reply {
        (status, b"error".to_vec(), Vec::new())
    }

    #[test]
    fn versions_compare_and_newest_lookup() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        let m = UpdateManifest {
            releases: vec![
                UpdateRelease { version: "0.1.0".into(), ..Default::default() },
                UpdateRelease { version: "0.2.0".into(), ..Default::default() },
                UpdateRelease { version: "0.1.5".into(), ..Default::default() },
            ],
        };
        assert_eq!(m.newest().unwrap().version, "0.2.0");
        assert_eq!(m.find("v0.1.5").unwrap().version, "0.1.5");
        assert_eq!(platform_key(), platform_key());
    }

    #[test]
    fn manifest_parses_and_selects_platform_asset() {
        let json = r#"{
          "releases": [
            {"version":"0.2.0","notes":"fix","assets":{"linux-x64":{"url":"https://e/x","sha256":"abc"}}},
            {"version":"0.1.0","notes":"","assets":{}}
          ]
        }"#;
        let m: UpdateManifest = serde_json::from_str(json).unwrap();
        let latest = m.newest().unwrap();
        assert_eq!(latest.version, "0.2.0");
        assert_eq!(latest.notes, "fix");
        assert_eq!(latest.assets.get("linux-x64").unwrap().sha256, "abc");
    }

    #[test]
    fn download_verifies_sha_and_rejects_mismatch() {
        static BODY: &[u8] = b"new-binary-bytes";
        let url = serve_bytes(BODY);
        let dir = tmp("dl");
        let dest = dir.join("bin").join("runenote-0.2.0");
        let sha = sha256_hex(BODY);
        let out = download_and_verify(&url, &sha, &dest).unwrap();
        assert_eq!(out, dest);
        assert_eq!(fs::read(&dest).unwrap(), BODY);
        assert!(!dir.join("bin").join("runenote-0.2.0.part").exists());

        let bad = dir.join("bin").join("runenote-0.2.1");
        let err = download_and_verify(&url, "deadbeef", &bad).unwrap_err();
        assert!(err.contains("sha256"));
        assert!(!bad.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pointer_files_roundtrip_and_installed_versions_scan() {
        let dir = tmp("ptr");
        fs::create_dir_all(bin_dir(&dir)).unwrap();
        fs::write(version_path(&dir, "0.1.0"), b"old").unwrap();
        fs::write(version_path(&dir, "0.2.0"), b"new").unwrap();
        fs::write(bin_dir(&dir).join("current"), "0.2.0\n").unwrap();
        fs::write(bin_dir(&dir).join("previous"), "0.1.0\n").unwrap();
        fs::write(bin_dir(&dir).join("notes.txt"), "ignore").unwrap();
        let p = load_pointer(&dir);
        assert_eq!(p.current.as_deref(), Some("0.2.0"));
        assert_eq!(p.previous.as_deref(), Some("0.1.0"));
        assert_eq!(p.ignored, None);
        assert_eq!(installed_versions(&dir), vec!["0.2.0".to_string(), "0.1.0".to_string()]);
        save_pointer(&dir, &Pointer { current: Some("0.1.0".into()), previous: Some("0.2.0".into()), ignored: Some("0.3.0".into()) }).unwrap();
        let p2 = load_pointer(&dir);
        assert_eq!(p2.current.as_deref(), Some("0.1.0"));
        assert_eq!(p2.ignored.as_deref(), Some("0.3.0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_check_downloads_latest_into_bin() {
        static ASSET: &[u8] = b"fake-binary-020";
        // Server responds with JSON manifest for any path; asset served from the same listener
        // would need path routing, so embed a second listener for the asset.
        let asset_url = serve_bytes(ASSET);
        let sha = sha256_hex(ASSET);
        let manifest = format!(
            r#"{{"releases":[{{"version":"0.2.0","notes":"n","assets":{{"{}":{{"url":"{}","sha256":"{}"}}}}}}]}}"#,
            platform_key(),
            asset_url,
            sha
        );
        let manifest_url = serve_bytes(Box::leak(manifest.into_boxed_str()).as_bytes());
        let app = tmp("spawn");
        let slot = spawn_check(app.clone(), manifest_url, "0.1.0".into(), None);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut ev = None;
        while std::time::Instant::now() < deadline {
            if let Some(e) = slot.lock().unwrap().take() {
                ev = Some(e);
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        match ev.expect("timeout waiting for update event") {
            UpdateEvent::Ready { release, path } => {
                assert_eq!(release.version, "0.2.0");
                assert_eq!(fs::read(&path).unwrap(), ASSET);
                assert_eq!(path, version_path(&app, "0.2.0"));
            }
            other => panic!("expected Ready, got {other:?}"),
        }
        // Ignored version is reported as up-to-date instead of downloading again.
        let app2 = tmp("spawn-ignored");
        let manifest_url2 = serve_bytes(Box::leak(format!(
            r#"{{"releases":[{{"version":"0.2.0","assets":{{"{}":{{"url":"{}","sha256":"{}"}}}}}}]}}"#,
            platform_key(), asset_url, sha
        ).into_boxed_str()).as_bytes());
        let slot2 = spawn_check(app2.clone(), manifest_url2, "0.1.0".into(), Some("0.2.0".into()));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(e) = slot2.lock().unwrap().take() {
                assert_eq!(e, UpdateEvent::UpToDate { version: "0.2.0".into() });
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timeout waiting for ignored event");
            thread::sleep(Duration::from_millis(30));
        }
        let _ = fs::remove_dir_all(&app);
        let _ = fs::remove_dir_all(&app2);
    }

    #[test]
    fn http_urls_are_rejected_except_localhost() {
        assert!(fetch_manifest("http://example.com/latest.json").is_err());
        assert!(download_and_verify("http://example.com/x", "", Path::new("/tmp/none")).is_err());
    }

    #[test]
    fn fetch_manifest_retries_once_after_5xx() {
        let body = br#"{"releases":[{"version":"0.2.0"}]}"#.to_vec();
        let url = serve_script(vec![status_reply(500), ok_reply(&body)]);
        let m = fetch_manifest(&url).unwrap();
        assert_eq!(m.newest().unwrap().version, "0.2.0");
    }

    #[test]
    fn fetch_manifest_does_not_retry_4xx() {
        // The second reply would succeed, so a retry would turn this into Ok.
        let body = br#"{"releases":[{"version":"0.2.0"}]}"#.to_vec();
        let url = serve_script(vec![status_reply(404), ok_reply(&body)]);
        let err = fetch_manifest(&url).unwrap_err();
        assert!(err.contains("更新检查失败"), "{err}");
    }

    #[test]
    fn download_retries_once_after_5xx() {
        static BODY: &[u8] = b"retry-binary";
        let sha = sha256_hex(BODY);
        let url = serve_script(vec![status_reply(503), ok_reply(BODY)]);
        let dir = tmp("retry-dl");
        let dest = dir.join("runenote-0.2.0");
        let out = download_and_verify(&url, &sha, &dest).unwrap();
        assert_eq!(fs::read(out).unwrap(), BODY);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_keeps_running_current_previous_and_newest_two() {
        let dir = tmp("cleanup");
        let bin = bin_dir(&dir);
        fs::create_dir_all(&bin).unwrap();
        for v in ["0.1.0", "0.2.0", "0.3.0", "0.4.0", "0.5.0"] {
            fs::write(version_path(&dir, v), v.as_bytes()).unwrap();
        }
        fs::write(bin.join("current"), "0.5.0\n").unwrap();
        fs::write(bin.join("previous"), "0.4.0\n").unwrap();
        fs::write(bin.join("ignored"), "0.2.0\n").unwrap();
        // Running 0.1.0 (not the `current` pointer) must survive too.
        let removed = cleanup_old_versions(&dir, "0.1.0");
        assert_eq!(removed, vec!["0.3.0".to_string(), "0.2.0".to_string()]);
        assert_eq!(
            installed_versions(&dir),
            vec!["0.5.0".to_string(), "0.4.0".to_string(), "0.1.0".to_string()]
        );
        for p in ["current", "previous", "ignored"] {
            assert!(bin.join(p).exists(), "{p} pointer must survive cleanup");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_ignores_removal_failures() {
        let dir = tmp("cleanup-fail");
        let bin = bin_dir(&dir);
        fs::create_dir_all(&bin).unwrap();
        for v in ["0.1.0", "0.2.0", "0.3.0"] {
            fs::write(version_path(&dir, v), v.as_bytes()).unwrap();
        }
        // A directory named like a version cannot be removed with remove_file.
        fs::create_dir_all(version_path(&dir, "0.0.1")).unwrap();
        let removed = cleanup_old_versions(&dir, "0.3.0");
        // 0.2.0 and 0.3.0 are kept as the two newest; 0.1.0 goes, the 0.0.1
        // directory silently survives because remove_file fails on it.
        assert_eq!(removed, vec!["0.1.0".to_string()]);
        assert!(version_path(&dir, "0.0.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn space_check_rejects_less_than_twice_the_asset() {
        assert_eq!(required_space(10), 20);
        assert_eq!(required_space(u64::MAX), u64::MAX);
        assert!(check_space(200, 200).is_ok());
        assert!(check_space(200, 400).is_ok());
        let err = check_space(200, 100).unwrap_err();
        assert!(err.contains("磁盘空间不足"), "{err}");
        assert!(check_space(u64::MAX, 1024).is_err());
    }

    #[test]
    fn manifest_asset_size_parses_with_bytes_alias() {
        let json = r#"{"releases":[{"version":"0.2.0","assets":{"linux-x64":{"url":"https://e/x","sha256":"abc","size":42}}}]}"#;
        let m: UpdateManifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.newest().unwrap().assets.get("linux-x64").unwrap().size, Some(42));
        let json = r#"{"releases":[{"version":"0.2.0","assets":{"linux-x64":{"url":"https://e/x","bytes":7}}}]}"#;
        let m: UpdateManifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.newest().unwrap().assets.get("linux-x64").unwrap().size, Some(7));
    }

    #[cfg(unix)]
    #[test]
    fn space_probe_head_length_and_graceful_skip() {
        let dir = tmp("space");
        assert!(free_space(&dir).unwrap() > 0);
        static BODY: &[u8] = b"0123456789";
        let url = serve_script(vec![ok_reply(BODY)]);
        assert_eq!(remote_content_length(&url), Some(BODY.len() as u64));

        // No declared size and no usable URL -> HEAD impossible -> check skipped.
        let unknown = UpdateAsset { url: String::new(), sha256: String::new(), size: None };
        assert!(ensure_space_for_download(&dir, &unknown).is_ok());
        // A declared size far beyond any disk is refused before downloading.
        let huge = UpdateAsset { url: String::new(), sha256: String::new(), size: Some(u64::MAX) };
        let err = ensure_space_for_download(&dir, &huge).unwrap_err();
        assert!(err.contains("磁盘空间不足"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_check_refuses_download_when_disk_is_full() {
        let manifest = format!(
            r#"{{"releases":[{{"version":"0.2.0","assets":{{"{}":{{"url":"http://127.0.0.1:9/x","size":{}}}}}}}]}}"#,
            platform_key(),
            u64::MAX
        );
        let manifest_url = serve_script(vec![ok_reply(manifest.as_bytes())]);
        let app = tmp("spawn-space");
        let slot = spawn_check(app.clone(), manifest_url, "0.1.0".into(), None);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut ev = None;
        while std::time::Instant::now() < deadline {
            if let Some(e) = slot.lock().unwrap().take() {
                ev = Some(e);
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        match ev.expect("timeout waiting for update event") {
            UpdateEvent::Error(e) => assert!(e.contains("磁盘空间不足"), "{e}"),
            other => panic!("expected Error, got {other:?}"),
        }
        assert!(installed_versions(&app).is_empty());
        let _ = fs::remove_dir_all(&app);
    }
}
