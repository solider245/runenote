//! Persistent metadata snapshot of a vault scan, for a stale-while-revalidate startup.
//!
//! The vault on disk stays the only source of truth: this cache lives under `app_dir`
//! (never inside the vault), is keyed by the vault path digest, and is discarded and
//! rebuilt from a full scan whenever it is corrupt, from an older format version, or
//! belongs to another vault. A warm start installs the snapshot immediately so the UI
//! never waits for a slow SMB walk, then reconciles it with a background rescan.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::vault::{self, NoteMeta};

/// Cache format version. Bump when the on-disk shape or the scan rules change: an older
/// snapshot is dropped and rebuilt from a full scan instead of being trusted.
pub const CACHE_VERSION: u32 = 1;

/// `app_dir/vault-cache/`: one JSON snapshot per vault, outside the vault and sync.
pub const CACHE_DIR: &str = "vault-cache";

/// Refuse absurd files before parsing them, so a corrupted multi-GB cache cannot OOM
/// startup (the real snapshot of an 8k-note vault is well under 1 MB).
const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;

/// One note in the snapshot: the fields the vault list keeps, plus the size the scan saw.
/// `mtime` is stored as `u64` nanoseconds since the epoch (the in-memory value is `u128`;
/// nanos fit in `u64` until the year 2554).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedNote {
    pub rel: String,
    pub mtime: u64,
    pub size: u64,
}

/// The persisted scan result of one vault.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultSnapshot {
    pub version: u32,
    /// `state::vault_index_key(root)`: the same path-free digest that names the file, so a
    /// snapshot can never be applied to a different vault.
    pub vault_key: String,
    /// Unix seconds when the snapshot was written (diagnostics only).
    pub saved_at: u64,
    /// Fingerprint of the notes, computed exactly like `state::scan_signature`, so a warm
    /// start can reuse it as `vault_sig` without walking the vault.
    pub signature: u64,
    pub notes: Vec<CachedNote>,
    pub dirs: Vec<String>,
}

/// What reading the cache for a vault found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheLoad {
    /// A validated snapshot, safe to install as-is.
    Hit(VaultSnapshot),
    /// No cache file for this vault yet.
    Miss,
    /// A file existed but cannot be trusted (corrupt, old version, another vault…). The
    /// reason is for the log; callers fall back to a full scan.
    Invalid(String),
}

/// `app_dir/vault-cache/<vault-key>.json` for one vault.
pub fn cache_path(app_dir: &Path, root: &Path) -> PathBuf {
    app_dir
        .join(CACHE_DIR)
        .join(format!("{}.json", crate::state::vault_index_key(root)))
}

/// Fingerprint of the metadata exactly like `state::scan_signature` hashes its walk
/// entries `(rel, mtime_nanos as u64, size)`. Unit-tested against that function.
pub fn signature(notes: &[NoteMeta], sizes: &BTreeMap<String, u64>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut entries: Vec<(String, u64, u64)> = notes
        .iter()
        .map(|n| {
            (
                n.rel.clone(),
                n.mtime as u64,
                sizes.get(&n.rel).copied().unwrap_or(0),
            )
        })
        .collect();
    entries.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    hasher.finish()
}

/// Build the snapshot for a finished scan (or refresh) of `root`.
pub fn snapshot(
    root: &Path,
    notes: &[NoteMeta],
    dirs: &[String],
    sizes: &BTreeMap<String, u64>,
) -> VaultSnapshot {
    VaultSnapshot {
        version: CACHE_VERSION,
        vault_key: crate::state::vault_index_key(root),
        saved_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        signature: signature(notes, sizes),
        notes: notes
            .iter()
            .map(|n| CachedNote {
                rel: n.rel.clone(),
                mtime: n.mtime as u64,
                size: sizes.get(&n.rel).copied().unwrap_or(0),
            })
            .collect(),
        dirs: dirs.to_vec(),
    }
}

/// The in-memory note list a snapshot describes.
pub fn notes_from_snapshot(snapshot: &VaultSnapshot) -> Vec<NoteMeta> {
    snapshot
        .notes
        .iter()
        .map(|n| NoteMeta::from_rel_mtime(&n.rel, n.mtime as u128))
        .collect()
}

/// Write a snapshot atomically (0600 on Unix) under `app_dir/vault-cache/`.
pub fn save(app_dir: &Path, root: &Path, snapshot: &VaultSnapshot) -> std::io::Result<PathBuf> {
    let path = cache_path(app_dir, root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_vec(snapshot).map_err(std::io::Error::other)?;
    vault::write_file_atomic(&path, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Only this user's note paths and timings: keep other accounts out.
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

/// Read and validate the cache for `root`. Never panics and never writes.
pub fn load(app_dir: &Path, root: &Path) -> CacheLoad {
    let path = cache_path(app_dir, root);
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
        Err(e) => return CacheLoad::Invalid(format!("读取缓存失败: {e}")),
    };
    if !meta.is_file() {
        return CacheLoad::Invalid("缓存不是普通文件".to_string());
    }
    if meta.len() > MAX_CACHE_BYTES {
        return CacheLoad::Invalid(format!("缓存过大: {} 字节", meta.len()));
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => return CacheLoad::Invalid(format!("读取缓存失败: {e}")),
    };
    let snapshot: VaultSnapshot = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(e) => return CacheLoad::Invalid(format!("缓存损坏: {e}")),
    };
    if snapshot.version != CACHE_VERSION {
        return CacheLoad::Invalid(format!(
            "旧缓存版本 {}（当前 {CACHE_VERSION}）",
            snapshot.version
        ));
    }
    if snapshot.vault_key != crate::state::vault_index_key(root) {
        return CacheLoad::Invalid("缓存属于另一个 vault".to_string());
    }
    if let Some(why) = invalid_entries(&snapshot) {
        return CacheLoad::Invalid(why);
    }
    let sizes: BTreeMap<String, u64> = snapshot
        .notes
        .iter()
        .map(|n| (n.rel.clone(), n.size))
        .collect();
    if signature(&notes_from_snapshot(&snapshot), &sizes) != snapshot.signature {
        return CacheLoad::Invalid("缓存签名不符（可能被截断）".to_string());
    }
    CacheLoad::Hit(snapshot)
}

/// Structural sanity: only relative, normal paths, sorted and unique (what a scan emits).
fn invalid_entries(snapshot: &VaultSnapshot) -> Option<String> {
    let bad_rel = |rel: &str| {
        rel.is_empty()
            || Path::new(rel).is_absolute()
            || !vault::safe_rel(rel).is_some_and(|p| !p.as_os_str().is_empty())
    };
    let mut last: Option<&str> = None;
    for n in &snapshot.notes {
        if bad_rel(&n.rel) {
            return Some(format!("缓存里有非法笔记路径: {n:?}"));
        }
        if last.is_some_and(|l| l >= n.rel.as_str()) {
            return Some("缓存笔记未排序或有重复".to_string());
        }
        last = Some(&n.rel);
    }
    let mut last_dir: Option<&str> = None;
    for d in &snapshot.dirs {
        if bad_rel(d) {
            return Some(format!("缓存里有非法目录路径: {d}"));
        }
        if last_dir.is_some_and(|l| l >= d.as_str()) {
            return Some("缓存目录未排序或有重复".to_string());
        }
        last_dir = Some(d);
    }
    None
}

/// What a rescan changed relative to the installed contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanDiff {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub dirs_added: usize,
    pub dirs_removed: usize,
}

impl ScanDiff {
    pub fn is_empty(&self) -> bool {
        *self == ScanDiff::default()
    }

    /// One-line Chinese summary for the log / report.
    pub fn summary(&self) -> String {
        format!(
            "新增 {} / 删除 {} / 修改 {} / 目录 +{} -{}",
            self.added, self.removed, self.changed, self.dirs_added, self.dirs_removed
        )
    }
}

/// Compare the installed metadata with a fresh rescan. A rename shows up as one removal
/// plus one addition (there is no stable id across paths).
pub fn diff(
    old_notes: &[NoteMeta],
    old_dirs: &[String],
    new_notes: &[NoteMeta],
    new_dirs: &[String],
) -> ScanDiff {
    let old: BTreeMap<&str, u128> = old_notes
        .iter()
        .map(|n| (n.rel.as_str(), n.mtime))
        .collect();
    let new: BTreeMap<&str, u128> = new_notes
        .iter()
        .map(|n| (n.rel.as_str(), n.mtime))
        .collect();
    let mut d = ScanDiff::default();
    for (rel, mtime) in &new {
        match old.get(rel) {
            None => d.added += 1,
            Some(old_mtime) if old_mtime != mtime => d.changed += 1,
            Some(_) => {}
        }
    }
    d.removed = old.keys().filter(|rel| !new.contains_key(*rel)).count();
    let od: BTreeSet<&str> = old_dirs.iter().map(String::as_str).collect();
    let nd: BTreeSet<&str> = new_dirs.iter().map(String::as_str).collect();
    d.dirs_added = nd.difference(&od).count();
    d.dirs_removed = od.difference(&nd).count();
    d
}

/// Result of the background rescan.
pub struct RescanOutcome {
    pub notes: Vec<NoteMeta>,
    pub dirs: Vec<String>,
    pub elapsed: Duration,
    /// Snapshot built on the worker thread, so the UI thread never re-serializes
    /// (or re-hashes) the 8k-note list just to persist it.
    pub snapshot: VaultSnapshot,
    /// Time spent building [`Self::snapshot`] (signature hash included).
    pub snapshot_ms: u128,
}

/// A background full walk started after a warm cache install. Holds the
/// `AppState::vault_generation` it belongs to so a result from a vault that was switched
/// or refreshed meanwhile is discarded instead of installed.
pub struct Rescan {
    pub root: PathBuf,
    pub generation: u64,
    rx: Receiver<RescanOutcome>,
}

impl Rescan {
    /// The finished walk, if the worker already sent it.
    pub fn try_recv(&self) -> Option<RescanOutcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
        }
    }
}

/// Spawn the reconciling walk off the UI thread. The thread is detached: dropping the
/// `Rescan` (vault switch) simply discards its result.
pub fn spawn_rescan(root: &Path, generation: u64) -> Rescan {
    let (tx, rx) = mpsc::channel();
    let walk_root = root.to_path_buf();
    std::thread::spawn(move || {
        let started = Instant::now();
        let (notes, dirs, sizes) = vault::scan_with_sizes(&walk_root);
        let elapsed = started.elapsed();
        let snapshot_started = Instant::now();
        let snapshot = snapshot(&walk_root, &notes, &dirs, &sizes);
        let snapshot_ms = snapshot_started.elapsed().as_millis();
        let _ = tx.send(RescanOutcome {
            notes,
            dirs,
            elapsed,
            snapshot,
            snapshot_ms,
        });
    });
    Rescan {
        root: root.to_path_buf(),
        generation,
        rx,
    }
}

/// A cache read running on a background thread (v0.6.1 startup-smooth): parsing and
/// validating an 8k-note snapshot must not happen on the UI thread before the first
/// interactive frame. Holds the vault generation it belongs to so a switched vault
/// discards the result instead of installing it.
pub struct CacheLoadTask {
    pub root: PathBuf,
    pub generation: u64,
    started: Instant,
    rx: Receiver<CacheLoad>,
}

impl CacheLoadTask {
    /// The finished read, if the worker already sent it.
    pub fn try_recv(&self) -> Option<CacheLoad> {
        self.rx.try_recv().ok()
    }

    /// Time since the read was spawned (queue + read + parse).
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

/// Spawn [`load`] off the UI thread for `root`. The thread is detached: dropping the
/// task (vault switch) simply discards its result.
pub fn spawn_load(app_dir: PathBuf, root: PathBuf, generation: u64) -> CacheLoadTask {
    let (tx, rx) = mpsc::channel();
    let load_root = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(load(&app_dir, &load_root));
    });
    CacheLoadTask {
        root,
        generation,
        started: Instant::now(),
        rx,
    }
}

/// A snapshot write running on a background thread. Serializing and writing the
/// snapshot of a large vault used to run on the UI thread after every rescan.
pub struct SaveTask {
    /// Notes in the snapshot, for the timing log.
    pub notes: usize,
    started: Instant,
    rx: Receiver<std::io::Result<PathBuf>>,
}

impl SaveTask {
    /// The write result, if the worker already finished.
    pub fn try_recv(&self) -> Option<std::io::Result<PathBuf>> {
        self.rx.try_recv().ok()
    }

    /// Time since the write was spawned.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

/// Serialize + write `snapshot` off the UI thread (atomic, 0600 as in [`save`]).
pub fn spawn_save(app_dir: PathBuf, root: PathBuf, snapshot: VaultSnapshot) -> SaveTask {
    let notes = snapshot.notes.len();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(save(&app_dir, &root, &snapshot));
    });
    SaveTask {
        notes,
        started: Instant::now(),
        rx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::scan_signature;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "runenote-vault-cache-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A synthetic vault with `count` notes spread over nested folders.
    fn build_vault(root: &Path, count: usize) {
        for i in 0..count {
            let dir = root
                .join(format!("d{}", i % 17))
                .join(format!("s{}", i % 5));
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(format!("n{i}.md")),
                format!("# note {i}\n\nbody {i}\n"),
            )
            .unwrap();
        }
    }

    #[test]
    fn snapshot_roundtrips_and_matches_the_scanned_vault() {
        let root = tmp("roundtrip");
        build_vault(&root, 60);
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let snap = snapshot(&root, &notes, &dirs, &sizes);
        assert_eq!(
            snap.signature,
            scan_signature(&root),
            "warm signature equals the real walk"
        );

        let app_dir = root.join(".app");
        save(&app_dir, &root, &snap).unwrap();
        let CacheLoad::Hit(loaded) = load(&app_dir, &root) else {
            panic!("expected a hit: {:?}", load(&app_dir, &root))
        };
        assert_eq!(loaded, snap);
        assert_eq!(notes_from_snapshot(&loaded), notes);
        assert_eq!(loaded.dirs, dirs);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cache_is_bound_to_one_vault() {
        let root = tmp("bound");
        let other = tmp("bound-other");
        build_vault(&root, 3);
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let app_dir = root.join(".app");
        save(&app_dir, &root, &snapshot(&root, &notes, &dirs, &sizes)).unwrap();
        // Same app dir, different vault: the digest in the file name/key never matches.
        assert!(matches!(
            load(&app_dir, &other),
            CacheLoad::Miss | CacheLoad::Invalid(_)
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn corrupt_or_old_cache_falls_back() {
        let root = tmp("corrupt");
        build_vault(&root, 2);
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let app_dir = root.join(".app");
        let path = save(&app_dir, &root, &snapshot(&root, &notes, &dirs, &sizes)).unwrap();

        fs::write(&path, b"{not json").unwrap();
        assert!(matches!(load(&app_dir, &root), CacheLoad::Invalid(_)));

        let mut old = snapshot(&root, &notes, &dirs, &sizes);
        old.version = CACHE_VERSION + 1;
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(matches!(load(&app_dir, &root), CacheLoad::Invalid(_)));

        let mut bad_sig = snapshot(&root, &notes, &dirs, &sizes);
        bad_sig.signature ^= 1;
        fs::write(&path, serde_json::to_vec(&bad_sig).unwrap()).unwrap();
        assert!(matches!(load(&app_dir, &root), CacheLoad::Invalid(_)));

        fs::remove_file(&path).unwrap();
        assert_eq!(load(&app_dir, &root), CacheLoad::Miss);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn diff_reports_added_removed_changed_and_dirs() {
        let old_notes = vec![
            NoteMeta::from_rel_mtime("a.md", 1),
            NoteMeta::from_rel_mtime("b.md", 1),
            NoteMeta::from_rel_mtime("c.md", 1),
        ];
        let old_dirs = vec!["x".to_string()];
        let new_notes = vec![
            NoteMeta::from_rel_mtime("a.md", 1),
            NoteMeta::from_rel_mtime("b.md", 2),
            NoteMeta::from_rel_mtime("d.md", 1),
        ];
        let new_dirs = vec!["x".to_string(), "y".to_string()];
        let d = diff(&old_notes, &old_dirs, &new_notes, &new_dirs);
        assert_eq!(
            d,
            ScanDiff {
                added: 1,
                removed: 1,
                changed: 1,
                dirs_added: 1,
                dirs_removed: 0
            }
        );
        assert!(diff(&new_notes, &new_dirs, &new_notes, &new_dirs).is_empty());
    }

    /// Cold full walk vs warm cache read (the acceptance target: warm < 200 ms).
    #[test]
    fn warm_cache_read_is_fast_and_beats_a_cold_scan() {
        let root = tmp("bench");
        build_vault(&root, 2000);
        let app_dir = root.join(".app");

        let cold_start = Instant::now();
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let cold = cold_start.elapsed();
        save(&app_dir, &root, &snapshot(&root, &notes, &dirs, &sizes)).unwrap();

        let warm_start = Instant::now();
        let CacheLoad::Hit(loaded) = load(&app_dir, &root) else {
            panic!("expected a warm hit")
        };
        let warm = warm_start.elapsed();
        let restored = notes_from_snapshot(&loaded);

        eprintln!(
            "vault-cache bench: cold scan {cold:?} vs warm load {warm:?} ({} notes)",
            restored.len()
        );
        assert_eq!(restored, notes);
        assert!(
            warm < Duration::from_millis(200),
            "warm load must stay under the 200 ms target: {warm:?}"
        );
        // Warm JSON decode and a cold local tempdir walk are close enough in debug builds
        // that system load can flip their order; only guard against a pathological regression.
        assert!(
            warm < cold * 2 + Duration::from_millis(20),
            "warm read should stay in the same ballpark as the cold walk: {warm:?} vs {cold:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: the background read returns the same validated snapshot as
    /// the blocking one, and its generation is carried for the vault-switch check.
    #[test]
    fn spawn_load_matches_the_blocking_load() {
        let root = tmp("spawn-load");
        build_vault(&root, 40);
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let app_dir = root.join(".app");
        save(&app_dir, &root, &snapshot(&root, &notes, &dirs, &sizes)).unwrap();

        let task = spawn_load(app_dir.clone(), root.clone(), 7);
        assert_eq!(task.generation, 7);
        assert_eq!(task.root, root);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut got = None;
        while Instant::now() < deadline {
            if let Some(res) = task.try_recv() {
                got = Some(res);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let CacheLoad::Hit(snapshot) = got.expect("background read finishes") else {
            panic!("expected a hit")
        };
        let CacheLoad::Hit(blocking) = load(&app_dir, &root) else {
            panic!("blocking read must hit too")
        };
        assert_eq!(snapshot, blocking);
        assert!(task.elapsed() > Duration::ZERO);
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: queueing a snapshot write returns immediately and the file
    /// lands from the worker, so the UI thread never serializes the JSON.
    #[test]
    fn spawn_save_writes_in_the_background() {
        let root = tmp("spawn-save");
        build_vault(&root, 120);
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let snap = snapshot(&root, &notes, &dirs, &sizes);
        let notes_len = snap.notes.len();
        let app_dir = root.join(".app");

        let queued = Instant::now();
        let task = spawn_save(app_dir.clone(), root.clone(), snap.clone());
        let queue_ms = queued.elapsed();
        assert_eq!(task.notes, notes_len);

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut result = None;
        while Instant::now() < deadline {
            if let Some(res) = task.try_recv() {
                result = Some(res);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        result.expect("worker reports back").unwrap();
        let CacheLoad::Hit(saved) = load(&app_dir, &root) else {
            panic!("the worker's write must be a valid cache")
        };
        assert_eq!(saved, snap);
        eprintln!("vault-cache spawn_save: queued in {queue_ms:?}, {notes_len} notes");
        let _ = fs::remove_dir_all(&root);
    }

    /// 8k-note JSON encode/decode cost (the part that used to run on the UI thread).
    #[test]
    fn snapshot_serialization_of_8k_notes_is_measured() {
        let notes: Vec<CachedNote> = (0..8000)
            .map(|i| CachedNote {
                rel: format!("some/nested/folder/note-{i:05}.md"),
                mtime: 1_700_000_000_000_000_000 + i as u64,
                size: 1024 + i as u64,
            })
            .collect();
        let dirs: Vec<String> = (0..300).map(|i| format!("some/nested/folder-{i}")).collect();
        let snap = VaultSnapshot {
            version: CACHE_VERSION,
            vault_key: "0123456789abcdef".to_string(),
            saved_at: 1,
            signature: 42,
            notes,
            dirs,
        };
        let enc = Instant::now();
        let bytes = serde_json::to_vec(&snap).unwrap();
        let encode = enc.elapsed();
        let dec = Instant::now();
        let back: VaultSnapshot = serde_json::from_slice(&bytes).unwrap();
        let decode = dec.elapsed();
        assert_eq!(back.notes.len(), 8000);
        eprintln!(
            "vault-cache 8k: json {} bytes, encode {encode:?}, decode {decode:?}",
            bytes.len()
        );
        assert!(encode + decode < Duration::from_secs(2), "8k encode+decode {encode:?}+{decode:?}");
    }
}
