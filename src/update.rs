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
    let resp = agent
        .get(url)
        .set("User-Agent", "rune-note-updater")
        .call()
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
    let resp = agent
        .get(url)
        .set("User-Agent", "rune-note-updater")
        .call()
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
                if let Err(e) = download_and_verify(&asset.url, &asset.sha256, &dest) {
                    return UpdateEvent::Error(e);
                }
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
}
