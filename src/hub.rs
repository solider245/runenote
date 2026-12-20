//! `runenote serve` — a minimal sync hub (VPS-friendly single-token HTTP + SSE server) and the
//! matching client side that syncs a local vault against it.
//!
//! Server (`runenote serve --bind 127.0.0.1:8787 --data <dir> --token <token>`,
//! or `--token-file <path>` to keep the token out of `ps`):
//!   * `GET /health`               — open, returns `{ok, seq, notes, service, version}`
//!   * `GET /api/notes?since=<seq>[&include_assets=1]` — `{seq, changes:[{seq, path, deleted, mtime, content?}]}`
//!   * `GET /api/note?path=<rel>`  — raw Markdown body, or image bytes for `assets/**` attachments
//!   * `PUT /api/note?path=<rel>`  — raw body (max 8 MiB) → atomic write, `seq+1`, history snapshot
//!   * `DELETE /api/note?path=`    — tombstone, `seq+1` (idempotent when already gone)
//!   * `GET /events?since=<seq>`   — SSE (`text/event-stream`, `retry: 3000`), one `change` event per change
//! Everything under `/api/*` and `/events` requires `Authorization: Bearer <token>`.
//!
//! Storage layout under the data directory: plain `.md` files and `assets/**` images at
//! `<data>/<rel>`, authoritative state at `<data>/.runenote/state.json` (seq + per-file
//! metadata/tombstones), rollback snapshots at `<data>/.runenote/history/<seq>/<rel>` (plus
//! `event.json`). `/api/notes` returns only `.md` unless the client passes `include_assets=1`
//! (old clients stay compatible); attachment bodies are fetched with `GET /api/note`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::state::SyncConfig;
use crate::sync::{self, SyncFile, SyncManifest, SyncReport};
use crate::vault;

pub const DEFAULT_BIND: &str = "127.0.0.1:8787";
/// Env fallback for `--token` and for the client's `sync.hub_token`.
pub const TOKEN_ENV: &str = "RUNENOTE_HUB_TOKEN";
/// Env fallback for the data directory.
pub const DATA_ENV: &str = "RUNENOTE_HUB_DATA";

const META_DIR: &str = ".runenote";
const STATE_FILE: &str = "state.json";
const JOURNAL_FILE: &str = "journal.log";
const HISTORY_DIR: &str = "history";
/// Only the newest `HISTORY_KEEP` history directories are retained.
const HISTORY_KEEP: u64 = 200;
/// Fold the append-only journal into `state.json` after this many records. Bounds both the
/// replay work at startup and the journal size; one snapshot is O(state), not O(note).
const SNAPSHOT_EVERY: u64 = 256;
const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_HEADERS: usize = 100;
const SSE_POLL_MS: u64 = 250;
const SSE_HEARTBEAT_SECS: u64 = 15;
/// Hard cap on a single SSE connection so abandoned connections cannot pile up forever.
const SSE_MAX_SECS: u64 = 60;
/// How many events one SSE connection may push before it asks the client to reconnect.
const SSE_MAX_EVENTS: usize = 2000;

// ---------------------------------------------------------------------------
// Path safety
// ---------------------------------------------------------------------------

/// Accept only safe vault-relative paths: `.md` notes anywhere, or whitelisted images under
/// `assets/**` (png/jpg/jpeg/gif/webp). Rejected: `..`, a leading `/`, dot-entries
/// (`.runenote`, `.obsidian`, `.trash`, `.hidden`), backslashes/NUL, and `*.conflict-*` copies
/// (those stay local, like in S3 sync). The 8 MiB cap is enforced by the PUT body limit.
pub fn safe_hub_rel(rel: &str) -> Option<String> {
    let rel = rel.trim();
    if rel.is_empty() || rel.len() > 1024 {
        return None;
    }
    if rel.starts_with('/') || rel.contains('\\') || rel.contains('\0') {
        return None;
    }
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return None;
        }
        if comp.starts_with('.') {
            return None;
        }
    }
    let name = rel.rsplit('/').next().unwrap_or("");
    if name == ".md" || name.contains(".conflict-") {
        return None;
    }
    // Keep the old `.md` rule byte-for-byte (lowercase suffix), then allow attachments.
    if rel.ends_with(".md") || sync::is_asset_rel(rel) {
        Some(rel.to_string())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

/// One entry of the hub change log. `content` is inline for non-deleted notes (so a client
/// only needs `GET /api/notes?since=` per round); `GET /api/note?path=` exists as well.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubChange {
    pub seq: u64,
    pub path: String,
    pub deleted: bool,
    pub mtime: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubDelta {
    pub seq: u64,
    pub changes: Vec<HubChange>,
}

/// Per-path metadata kept in `.runenote/state.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubFile {
    pub seq: u64,
    pub mtime: i64,
    pub deleted: bool,
    pub sha256: String,
    pub size: u64,
}

/// Authoritative hub state: the highest issued `seq` plus the latest record per path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubStore {
    pub seq: u64,
    pub files: BTreeMap<String, HubFile>,
}

// ---------------------------------------------------------------------------
// Filesystem helpers
// ---------------------------------------------------------------------------

pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    // Reuse the vault's short, basename-independent temp name so long note names never
    // overflow the filesystem's per-component limit (and cleanup recognises it).
    vault::write_file_atomic(path, data)
}

pub fn state_path(root: &Path) -> PathBuf {
    root.join(META_DIR).join(STATE_FILE)
}

pub fn history_dir(root: &Path, seq: u64) -> PathBuf {
    root.join(META_DIR).join(HISTORY_DIR).join(seq.to_string())
}

pub fn journal_path(root: &Path) -> PathBuf {
    root.join(META_DIR).join(JOURNAL_FILE)
}

/// One line of `.runenote/journal.log`. `Snapshot` is the baseline written whenever the
/// journal is folded into `state.json`; `Entry` records one PUT/DELETE after it. Replaying
/// the file in order rebuilds the same [`HubStore`] as the in-memory one, so an acknowledged
/// write survives a crash even when the periodic snapshot never ran.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum JournalRecord {
    Snapshot { store: HubStore },
    Entry { seq: u64, path: String, file: HubFile },
}

/// Open append handle plus the number of records written since the last snapshot.
struct Persist {
    file: Option<fs::File>,
    entries: u64,
    /// A failed append could not be truncated or snapshotted; no new record may be
    /// appended until a snapshot succeeds again.
    broken: bool,
}

/// Everything the server guards with one mutex: the authoritative map and its journal.
struct HubState {
    store: HubStore,
    persist: Persist,
}

fn save_store(root: &Path, s: &HubStore) -> Result<(), String> {
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    atomic_write(&state_path(root), text.as_bytes()).map_err(|e| format!("写入 state.json 失败: {e}"))
}

/// True when the data directory still holds note/attachment files (outside `.runenote`).
fn has_note_files(root: &Path) -> bool {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // file_type() does not follow symlinks, so a link loop cannot trap the walk.
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if name != META_DIR {
                    stack.push(path);
                }
                continue;
            }
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
            if name.ends_with(".md") || sync::is_asset_rel(&rel) {
                return true;
            }
        }
    }
    false
}

/// Load the last `state.json` snapshot, then replay `journal.log` on top. Records that are
/// already covered by the snapshot are skipped, so a crash between the snapshot and the
/// journal truncation is harmless. A torn final line (crash mid-append) is dropped: that
/// write was never acknowledged. If neither source gives a trustworthy baseline but notes
/// exist on disk, this errors instead of silently starting empty (which would orphan them);
/// a missing state and an empty journal in a fresh directory is a normal empty hub.
fn recover_store(root: &Path) -> Result<HubStore, String> {
    let snapshot = fs::read_to_string(state_path(root))
        .ok()
        .and_then(|text| serde_json::from_str::<HubStore>(&text).ok());
    let mut complete = snapshot.is_some();
    let mut store = snapshot.unwrap_or_default();
    let raw = fs::read(journal_path(root)).unwrap_or_default();
    let text = String::from_utf8_lossy(&raw);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for (i, line) in lines.iter().enumerate() {
        let last = i + 1 == lines.len();
        let rec: JournalRecord = match serde_json::from_str(line) {
            Ok(rec) => rec,
            Err(_) if last => break,
            Err(e) => return Err(format!("journal.log 第 {} 行损坏: {e}", i + 1)),
        };
        match rec {
            JournalRecord::Snapshot { store: snap } => {
                // A stale snapshot (older than state.json) must never rewind the store.
                if snap.seq >= store.seq {
                    store = snap;
                    complete = true;
                }
            }
            JournalRecord::Entry { seq, path, file } => {
                if seq <= store.seq {
                    continue;
                }
                if seq != store.seq + 1 {
                    if last {
                        break;
                    }
                    return Err(format!("journal.log 在 seq {seq} 处不连续（当前 {}）", store.seq));
                }
                store.seq = seq;
                store.files.insert(path, file);
                complete = true;
            }
        }
    }
    if !complete && has_note_files(root) {
        return Err(
            "state.json 与 journal.log 都无法恢复 Hub 状态，但数据目录里还有笔记；请从备份恢复 .runenote/state.json"
                .into(),
        );
    }
    Ok(store)
}

/// Full history prune, used on open to clean up anything an interrupted run or an older
/// version left behind.
fn prune_history_full(root: &Path, seq: u64) {
    let Some(cut) = seq.checked_sub(HISTORY_KEEP) else { return };
    if cut == 0 {
        return;
    }
    let dir = root.join(META_DIR).join(HISTORY_DIR);
    let Ok(read) = fs::read_dir(&dir) else { return };
    for entry in read.flatten() {
        if let Some(n) = entry.file_name().to_str().and_then(|s| s.parse::<u64>().ok()) {
            if n <= cut {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Steady-state prune: every mutation creates exactly one history directory, so dropping
/// the one that just left the retention window keeps the same 200 newest dirs without
/// re-reading the whole directory on every PUT.
fn prune_history_step(root: &Path, seq: u64) {
    let Some(old) = seq.checked_sub(HISTORY_KEEP) else { return };
    if old == 0 {
        return;
    }
    let _ = fs::remove_dir_all(history_dir(root, old));
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

pub struct HubServer {
    pub root: PathBuf,
    token: String,
    state: Mutex<HubState>,
    stop: AtomicBool,
    /// Address the accept loop blocks on; shutdown dials it once to wake the loop.
    wake_addr: OnceLock<String>,
    /// Full `state.json` snapshots written since this server opened (tests/perf).
    snapshots: AtomicU64,
}

impl HubServer {
    /// Open (or create) the data directory, replay `.runenote/journal.log` over
    /// `.runenote/state.json`, and establish a fresh journal baseline.
    pub fn open(root: &Path, token: &str) -> Result<Arc<Self>, String> {
        let token = token.trim();
        if token.is_empty() {
            return Err("serve 需要 --token（或环境变量 RUNENOTE_HUB_TOKEN）".into());
        }
        fs::create_dir_all(root).map_err(|e| format!("创建数据目录失败: {e}"))?;
        let store = recover_store(root)?;
        let seq = store.seq;
        let journal_exists = fs::metadata(journal_path(root)).map(|m| m.len() > 0).unwrap_or(false);
        let server = Arc::new(Self {
            root: root.to_path_buf(),
            token: token.to_string(),
            state: Mutex::new(HubState {
                store,
                persist: Persist { file: None, entries: 0, broken: false },
            }),
            stop: AtomicBool::new(false),
            wake_addr: OnceLock::new(),
            snapshots: AtomicU64::new(0),
        });
        // Fold anything replayed above into a snapshot so the journal always starts with a
        // complete baseline. A brand-new empty hub writes nothing.
        if journal_exists || seq > 0 {
            let mut state = server.state.lock().map_err(|_| "state lock poisoned".to_string())?;
            server.compact_locked(&mut state)?;
        }
        prune_history_full(root, seq);
        Ok(server)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// `(seq, live notes)` read under one lock so `/health` cannot report a torn pair.
    pub fn stats(&self) -> (u64, usize) {
        match self.state.lock() {
            Ok(s) => (s.store.seq, s.store.files.values().filter(|f| !f.deleted).count()),
            Err(_) => (0, 0),
        }
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking accept loop with one throwaway connection.
        if let Some(addr) = self.wake_addr.get() {
            let _ = TcpStream::connect(addr);
        }
        self.flush();
    }

    /// Number of full `state.json` snapshots written so far (tests/perf diagnostics).
    #[cfg(test)]
    pub fn snapshot_count(&self) -> u64 {
        self.snapshots.load(Ordering::Relaxed)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Write `rel` with `bytes`, bump the seq, snapshot history, append to the journal.
    pub fn put_note(&self, rel: &str, bytes: &[u8]) -> Result<u64, String> {
        if bytes.len() > MAX_BODY {
            return Err("正文过大".into());
        }
        let mut state = self.state.lock().map_err(|_| "state lock poisoned".to_string())?;
        self.ensure_writable(&mut state)?;
        let path = self.root.join(rel);
        atomic_write(&path, bytes).map_err(|e| format!("写入 {rel} 失败: {e}"))?;
        let seq = state.store.seq + 1;
        let file = HubFile {
            seq,
            mtime: sync::now_secs(),
            deleted: false,
            sha256: sync::sha256_hex(bytes),
            size: bytes.len() as u64,
        };
        // History first: a failure must not leave a seq gap that the journal cannot replay.
        self.record_history(seq, rel, Some(bytes), false)?;
        let previous = state.store.files.insert(rel.to_string(), file.clone());
        state.store.seq = seq;
        if let Err(e) = self.append_locked(&mut state, seq, rel, file) {
            // The record never became durable: undo the in-memory bump so the next
            // attempt reuses the same seq (no journal gap).
            state.store.seq = seq - 1;
            match previous {
                Some(f) => {
                    state.store.files.insert(rel.to_string(), f);
                }
                None => {
                    state.store.files.remove(rel);
                }
            }
            return Err(e);
        }
        prune_history_step(&self.root, seq);
        Ok(seq)
    }

    /// Tombstone `rel`. Idempotent: if the path is unknown and already absent nothing bumps.
    pub fn delete_note(&self, rel: &str) -> Result<u64, String> {
        let mut state = self.state.lock().map_err(|_| "state lock poisoned".to_string())?;
        self.ensure_writable(&mut state)?;
        let path = self.root.join(rel);
        let existing = fs::read(&path).ok();
        let live = state.store.files.get(rel).map(|f| !f.deleted).unwrap_or(false);
        if existing.is_none() && !live {
            return Ok(state.store.seq);
        }
        let seq = state.store.seq + 1;
        let file =
            HubFile { seq, mtime: sync::now_secs(), deleted: true, sha256: String::new(), size: 0 };
        self.record_history(seq, rel, existing.as_deref(), true)?;
        let previous = state.store.files.insert(rel.to_string(), file.clone());
        state.store.seq = seq;
        if let Err(e) = self.append_locked(&mut state, seq, rel, file) {
            state.store.seq = seq - 1;
            match previous {
                Some(f) => {
                    state.store.files.insert(rel.to_string(), f);
                }
                None => {
                    state.store.files.remove(rel);
                }
            }
            return Err(e);
        }
        // Only remove the file once the tombstone is durable: a crash in between leaves an
        // extra file (hidden by the tombstone), never a live entry with a missing file.
        if existing.is_some() {
            let _ = fs::remove_file(&path);
        }
        prune_history_step(&self.root, seq);
        Ok(seq)
    }

    /// Changes with `seq > since`, oldest first, with Markdown content inlined. Attachments
    /// are only included when `include_assets` is set (old clients keep seeing `.md` only),
    /// and their `content` stays `None`: binary bodies go through `GET /api/note`.
    pub fn changes_since(&self, since: u64, include_assets: bool) -> (u64, Vec<HubChange>) {
        let Ok(state) = self.state.lock() else { return (0, Vec::new()) };
        let mut items: Vec<(String, HubFile)> = state
            .store
            .files
            .iter()
            .filter(|(p, f)| f.seq > since && (include_assets || !sync::is_asset_rel(p)))
            .map(|(p, f)| (p.clone(), f.clone()))
            .collect();
        let seq = state.store.seq;
        drop(state);
        items.sort_by(|a, b| a.1.seq.cmp(&b.1.seq).then_with(|| a.0.cmp(&b.0)));
        let changes = items
            .into_iter()
            .map(|(path, f)| {
                let content = if f.deleted || sync::is_asset_rel(&path) {
                    None
                } else {
                    fs::read_to_string(self.root.join(&path)).ok()
                };
                HubChange { seq: f.seq, path, deleted: f.deleted, mtime: f.mtime, content }
            })
            .collect();
        (seq, changes)
    }

    /// Current bytes of a live note or attachment.
    pub fn note_bytes(&self, rel: &str) -> Option<Vec<u8>> {
        let state = self.state.lock().ok()?;
        if state.store.files.get(rel).map(|f| f.deleted).unwrap_or(true) {
            return None;
        }
        drop(state);
        fs::read(self.root.join(rel)).ok()
    }

    fn record_history(&self, seq: u64, rel: &str, content: Option<&[u8]>, deleted: bool) -> Result<(), String> {
        let dir = history_dir(&self.root, seq);
        fs::create_dir_all(&dir).map_err(|e| format!("创建历史目录失败: {e}"))?;
        if let Some(bytes) = content {
            atomic_write(&dir.join(rel), bytes).map_err(|e| format!("写入历史失败: {e}"))?;
        }
        let event = json!({
            "seq": seq,
            "path": rel,
            "deleted": deleted,
            "mtime": sync::now_secs(),
        });
        atomic_write(&dir.join("event.json"), event.to_string().as_bytes())
            .map_err(|e| format!("写入历史事件失败: {e}"))
    }

    /// Refuse to append after an unrecoverable journal error until a snapshot succeeds.
    fn ensure_writable(&self, state: &mut HubState) -> Result<(), String> {
        if state.persist.broken {
            self.compact_locked(state)?;
        }
        Ok(())
    }

    /// Append one mutation to `journal.log`, snapshotting instead when the journal grew
    /// enough (or when the append itself failed and a snapshot is the safe fallback).
    fn append_locked(&self, state: &mut HubState, seq: u64, rel: &str, file: HubFile) -> Result<(), String> {
        let record = JournalRecord::Entry { seq, path: rel.to_string(), file };
        let mut line = serde_json::to_string(&record).map_err(|e| e.to_string())?;
        line.push('\n');
        if state.persist.file.is_none() {
            state.persist.file = Some(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(journal_path(&self.root))
                    .map_err(|e| format!("打开 journal.log 失败: {e}"))?,
            );
        }
        let before = state
            .persist
            .file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let written = state
            .persist
            .file
            .as_mut()
            .map(|f| f.write_all(line.as_bytes()).and_then(|()| f.flush()))
            .unwrap_or_else(|| Err(std::io::Error::other("journal.log 未打开")));
        match written {
            Ok(()) => {
                state.persist.entries += 1;
                if state.persist.entries >= SNAPSHOT_EVERY {
                    // The entry is already durable in the journal; a failed compaction only
                    // means we retry on the next write.
                    let _ = self.compact_locked(state);
                }
                Ok(())
            }
            Err(e) => {
                // Drop a torn tail before anything can be appended after it.
                let clean =
                    state.persist.file.as_mut().map(|f| f.set_len(before).is_ok()).unwrap_or(false);
                // A snapshot also makes this record durable, so the caller may still ack.
                match self.compact_locked(state) {
                    Ok(()) => Ok(()),
                    Err(e2) => {
                        if !clean {
                            state.persist.broken = true;
                        }
                        Err(format!("journal 追加失败: {e}; 快照失败: {e2}"))
                    }
                }
            }
        }
    }

    /// Write `state.json` and restart the journal with a snapshot baseline. Called
    /// periodically, on open and on a clean shutdown; a crash skips it and the journal is
    /// replayed instead.
    fn compact_locked(&self, state: &mut HubState) -> Result<(), String> {
        let snapshot = JournalRecord::Snapshot { store: state.store.clone() };
        let mut text = serde_json::to_string(&snapshot).map_err(|e| e.to_string())?;
        text.push('\n');
        save_store(&self.root, &state.store)?;
        // Close the append handle first: Windows refuses to replace an open file.
        state.persist.file = None;
        let path = journal_path(&self.root);
        if let Err(e) = atomic_write(&path, text.as_bytes()) {
            state.persist.file = fs::OpenOptions::new().append(true).open(&path).ok();
            return Err(format!("写入 journal.log 失败: {e}"));
        }
        state.persist.file = Some(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| format!("重新打开 journal.log 失败: {e}"))?,
        );
        state.persist.entries = 0;
        state.persist.broken = false;
        self.snapshots.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Fold pending journal records into `state.json` (clean shutdown / drop only).
    fn flush(&self) {
        if let Ok(mut state) = self.state.lock() {
            if state.persist.entries > 0 {
                let _ = self.compact_locked(&mut state);
            }
        }
    }
}

impl Drop for HubServer {
    fn drop(&mut self) {
        self.flush();
    }
}

/// A running hub: `stop()` shuts the accept loop down and releases the port (used by tests).
pub struct ServerHandle {
    pub addr: String,
    /// Ephemeral bind port, kept for tests and diagnostics.
    #[allow(dead_code)]
    pub port: u16,
    pub server: Arc<HubServer>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    /// Bind `bind` (e.g. `127.0.0.1:8787`, `127.0.0.1:0` for an ephemeral port) and start serving.
    pub fn start(bind: &str, root: &Path, token: &str) -> Result<Self, String> {
        let server = HubServer::open(root, token)?;
        let listener = TcpListener::bind(bind).map_err(|e| format!("绑定 {bind} 失败: {e}"))?;
        let local = listener.local_addr().map_err(|e| e.to_string())?;
        // A wildcard bind cannot be dialed directly; wake through loopback instead.
        let wake = if !local.ip().is_unspecified() {
            local.to_string()
        } else if local.is_ipv4() {
            format!("127.0.0.1:{}", local.port())
        } else {
            format!("[::1]:{}", local.port())
        };
        let _ = server.wake_addr.set(wake);
        let srv = Arc::clone(&server);
        let join = std::thread::spawn(move || accept_loop(listener, srv));
        Ok(Self {
            addr: local.to_string(),
            port: local.port(),
            server,
            join: Some(join),
        })
    }

    /// Base URL of the running hub (`http://<addr>`).
    #[allow(dead_code)]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn stop(&mut self) {
        self.server.shutdown();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, srv: Arc<HubServer>) {
    // Blocking accept: an HTTP client waits for the handshake, so polling every 20 ms
    // added up to that much latency per request. `shutdown()` dials the listener once
    // to wake this loop instead.
    loop {
        if srv.stopped() {
            break;
        }
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = stream.set_nonblocking(false);
                if srv.stopped() {
                    break;
                }
                let srv = Arc::clone(&srv);
                std::thread::spawn(move || handle_conn(stream, srv));
            }
            Err(_) => break,
        }
    }
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn authorized(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let Some(raw) = self.header("authorization") else { return false };
        let given = raw
            .strip_prefix("Bearer ")
            .or_else(|| raw.strip_prefix("bearer "))
            .unwrap_or("")
            .trim();
        token_matches(token, given)
    }
}

/// Constant-time bearer-token check. Both sides are hashed to a fixed 32-byte SHA-256 digest
/// first, so the comparison never short-circuits on the first differing byte and does not
/// expose the token length; an empty expected or presented token is always rejected.
fn token_matches(expected: &str, given: &str) -> bool {
    if expected.is_empty() || given.is_empty() {
        return false;
    }
    let want = Sha256::digest(expected.as_bytes());
    let got = Sha256::digest(given.as_bytes());
    let mut diff = 0u8;
    for (a, b) in want.iter().zip(got.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

enum Parsed {
    Ok(Request),
    TooBig,
    Bad,
}

fn read_request<R: BufRead>(reader: &mut R) -> Parsed {
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) | Err(_) => return Parsed::Bad,
        Ok(_) => {}
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else { return Parsed::Bad };
    let method = method.to_ascii_uppercase();
    let target = target.to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let mut h = String::new();
        match reader.read_line(&mut h) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = h.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            break;
        }
        if let Some((k, v)) = text.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
        if headers.len() > MAX_HEADERS {
            break;
        }
    }
    let body = match read_body(reader, &headers) {
        Ok(body) => body,
        Err(BodyError::TooBig) => return Parsed::TooBig,
        Err(BodyError::Bad) => return Parsed::Bad,
    };
    Parsed::Ok(Request { method, target, headers, body })
}

#[derive(Debug)]
enum BodyError {
    TooBig,
    Bad,
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Read a request body while never buffering more than [`MAX_BODY`] bytes. Covers both
/// `Content-Length` (rejected up front when the declared size is too large) and chunked
/// streaming (`Transfer-Encoding: chunked`, decoded chunk by chunk with the same cap).
fn read_body<R: BufRead>(reader: &mut R, headers: &[(String, String)]) -> Result<Vec<u8>, BodyError> {
    let chunked = header_value(headers, "transfer-encoding")
        .map(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("chunked")))
        .unwrap_or(false);
    if chunked {
        return read_chunked_body(reader, MAX_BODY);
    }
    let len = match header_value(headers, "content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| BodyError::Bad)?,
        None => 0,
    };
    if len > MAX_BODY {
        return Err(BodyError::TooBig);
    }
    let mut body = vec![0u8; len];
    if len > 0 && reader.read_exact(&mut body).is_err() {
        return Err(BodyError::Bad);
    }
    Ok(body)
}

/// Decode an HTTP/1.1 chunked body, refusing as soon as `max` bytes would be exceeded.
fn read_chunked_body<R: BufRead>(reader: &mut R, max: usize) -> Result<Vec<u8>, BodyError> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(|_| BodyError::Bad)? == 0 {
            return Err(BodyError::Bad);
        }
        let size_text = line.trim().split(';').next().unwrap_or("");
        let size = usize::from_str_radix(size_text, 16).map_err(|_| BodyError::Bad)?;
        if size == 0 {
            // Consume optional trailers up to the terminating empty line.
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer).map_err(|_| BodyError::Bad)? == 0 {
                    return Err(BodyError::Bad);
                }
                if trailer.trim().is_empty() {
                    return Ok(body);
                }
            }
        }
        if body.len().saturating_add(size) > max {
            return Err(BodyError::TooBig);
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..]).map_err(|_| BodyError::Bad)?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).map_err(|_| BodyError::Bad)?;
        if crlf != *b"\r\n" {
            return Err(BodyError::Bad);
        }
    }
}

fn split_target(target: &str) -> (String, Vec<(String, String)>) {
    let (path, raw) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let mut query = Vec::new();
    for part in raw.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = match part.split_once('=') {
            Some((k, v)) => (k, v),
            None => (part, ""),
        };
        query.push((url_decode(k), url_decode(v)));
    }
    (if path.is_empty() { "/".into() } else { path.to_string() }, query)
}

fn query_get(query: &[(String, String)], key: &str) -> Option<String> {
    query.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

/// Boolean query flag: `1`/`true`/`yes` count as on, anything else (including absence) off.
fn query_flag(query: &[(String, String)], key: &str) -> bool {
    matches!(query_get(query, key).as_deref(), Some("1" | "true" | "yes"))
}

/// Percent-decode a query component. `+` stays a literal `+` (callers encode spaces as `%20`).
pub fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn respond_bytes(stream: &mut TcpStream, status: u16, reason: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn respond_json(stream: &mut TcpStream, status: u16, reason: &str, body: &serde_json::Value) -> std::io::Result<()> {
    let text = serde_json::to_string(body).unwrap_or_else(|_| "{}".into());
    respond_bytes(stream, status, reason, "application/json; charset=utf-8", text.as_bytes())
}

fn handle_conn(stream: TcpStream, srv: Arc<HubServer>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let req = match read_request(&mut reader) {
        Parsed::Ok(r) => r,
        Parsed::TooBig => {
            let _ = respond_json(&mut out, 413, "Payload Too Large", &json!({"error": "body too large"}));
            return;
        }
        Parsed::Bad => {
            let _ = respond_json(&mut out, 400, "Bad Request", &json!({"error": "bad request"}));
            return;
        }
    };
    let (path, query) = split_target(&req.target);

    if path == "/health" && req.method == "GET" {
        let (seq, notes) = srv.stats();
        let body = json!({
            "ok": true,
            "seq": seq,
            "notes": notes,
            "service": "runenote-hub",
            "version": crate::state::APP_VERSION,
        });
        let _ = respond_json(&mut out, 200, "OK", &body);
        return;
    }

    if path.starts_with("/api/") || path == "/events" {
        if !req.authorized(srv.token()) {
            let _ = respond_json(&mut out, 401, "Unauthorized", &json!({"error": "unauthorized"}));
            return;
        }
    }

    match (req.method.as_str(), path.as_str()) {
        ("GET", "/api/notes") => {
            let since = query_get(&query, "since").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let (seq, changes) = srv.changes_since(since, query_flag(&query, "include_assets"));
            let body = json!(HubDelta { seq, changes });
            let _ = respond_json(&mut out, 200, "OK", &body);
        }
        ("GET", "/api/note") => {
            let Some(rel) = query_get(&query, "path").and_then(|p| safe_hub_rel(&p)) else {
                let _ = respond_json(&mut out, 400, "Bad Request", &json!({"error": "bad path"}));
                return;
            };
            match srv.note_bytes(&rel) {
                Some(bytes) => {
                    let _ = respond_bytes(&mut out, 200, "OK", sync::content_type_for(&rel), &bytes);
                }
                None => {
                    let _ = respond_json(&mut out, 404, "Not Found", &json!({"error": "not found"}));
                }
            }
        }
        ("PUT", "/api/note") => {
            let Some(rel) = query_get(&query, "path").and_then(|p| safe_hub_rel(&p)) else {
                let _ = respond_json(&mut out, 400, "Bad Request", &json!({"error": "bad path"}));
                return;
            };
            if req.body.len() > MAX_BODY {
                let _ = respond_json(&mut out, 413, "Payload Too Large", &json!({"error": "body too large"}));
                return;
            }
            // Markdown stays UTF-8; attachment bodies are arbitrary binary.
            if !sync::is_asset_rel(&rel) && std::str::from_utf8(&req.body).is_err() {
                let _ = respond_json(&mut out, 400, "Bad Request", &json!({"error": "body must be UTF-8"}));
                return;
            }
            match srv.put_note(&rel, &req.body) {
                Ok(seq) => {
                    let body = json!({
                        "seq": seq,
                        "path": rel,
                        "sha256": sync::sha256_hex(&req.body),
                        "size": req.body.len(),
                    });
                    let _ = respond_json(&mut out, 200, "OK", &body);
                }
                Err(e) => {
                    let _ = respond_json(&mut out, 500, "Internal Server Error", &json!({"error": e}));
                }
            }
        }
        ("DELETE", "/api/note") => {
            let Some(rel) = query_get(&query, "path").and_then(|p| safe_hub_rel(&p)) else {
                let _ = respond_json(&mut out, 400, "Bad Request", &json!({"error": "bad path"}));
                return;
            };
            match srv.delete_note(&rel) {
                Ok(seq) => {
                    let _ = respond_json(&mut out, 200, "OK", &json!({"seq": seq, "path": rel, "deleted": true}));
                }
                Err(e) => {
                    let _ = respond_json(&mut out, 500, "Internal Server Error", &json!({"error": e}));
                }
            }
        }
        ("GET", "/events") => {
            let since = query_get(&query, "since").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            handle_sse(out, srv, since, query_flag(&query, "include_assets"));
        }
        _ => {
            let _ = respond_json(&mut out, 404, "Not Found", &json!({"error": "not found"}));
        }
    }
}

/// Server-sent events: replay everything after `since`, then keep the stream open with
/// heartbeats until the peer disconnects (write error), the event cap, or `SSE_MAX_SECS`.
fn handle_sse(mut out: TcpStream, srv: Arc<HubServer>, since: u64, include_assets: bool) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\
Connection: close\r\nX-Accel-Buffering: no\r\n\r\n";
    // `retry:` is an SSE field (blank line terminated): tell clients to reconnect after 3s.
    if out.write_all(head.as_bytes()).is_err()
        || out.write_all(b"retry: 3000\n\n").is_err()
        || out.flush().is_err()
    {
        return;
    }
    let mut cursor = since;
    let started = Instant::now();
    let mut last_beat = Instant::now();
    let mut sent = 0usize;
    while !srv.stopped() {
        let (_, changes) = srv.changes_since(cursor, include_assets);
        if !changes.is_empty() {
            for c in &changes {
                let payload = serde_json::to_string(c).unwrap_or_else(|_| "{}".into());
                if writeln!(out, "event: change\ndata: {payload}\n").is_err() {
                    return;
                }
                cursor = cursor.max(c.seq);
                sent += 1;
            }
            if out.flush().is_err() {
                return;
            }
            last_beat = Instant::now();
        }
        if sent >= SSE_MAX_EVENTS || started.elapsed() >= Duration::from_secs(SSE_MAX_SECS) {
            return;
        }
        if last_beat.elapsed() >= Duration::from_secs(SSE_HEARTBEAT_SECS) {
            if out.write_all(b": keepalive\n\n").is_err() || out.flush().is_err() {
                return;
            }
            last_beat = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(SSE_POLL_MS));
    }
}

// ---------------------------------------------------------------------------
// Server CLI
// ---------------------------------------------------------------------------

pub fn serve_help() -> String {
    format!(
        "RuneNote serve — sync hub (HTTP + SSE)\n\n\
USAGE:\n  runenote serve [--bind <addr>] [--data <dir>] [--token <token> | --token-file <path>]\n\n\
OPTIONS:\n  --bind <addr>      listen address (default {DEFAULT_BIND})\n  \
--data <dir>       data directory: notes + .runenote/state.json + history\n  \
--token <token>    bearer token required by /api/* and /events\n  \
--token-file <p>   read the bearer token from a file (trimmed; keeps it out of ps/logs)\n  \
-h, --help         print this help and exit\n\n\
TOKEN:\n  --token / --token-file (mutually exclusive) override the {TOKEN_ENV} env var.\n\n\
API:\n  GET    /health              (open)  -> {{ok, seq, notes, service, version}}\n  \
GET    /api/notes?since=<n>          -> {{seq, changes:[{{seq,path,deleted,mtime,content?}}]}} (.md only)\n  \
GET    /api/notes?since=<n>&include_assets=1 -> same, plus assets/** images\n  \
GET    /api/note?path=<rel>          -> raw markdown body or image bytes\n  \
PUT    /api/note?path=<rel>          -> write body (max 8 MiB; .md must be UTF-8), seq+1 -> {{seq}}\n  \
DELETE /api/note?path=<rel>          -> tombstone, seq+1 -> {{seq}}\n  \
GET    /events?since=<n>             -> text/event-stream of changes (retry: 3000)\n"
    )
}

/// Parsed `serve` flags, before token/env resolution.
#[derive(Debug, Default, PartialEq, Eq)]
struct ServeArgs {
    bind: String,
    data: Option<String>,
    token: Option<String>,
    token_file: Option<String>,
}

/// Parse `serve` flags. Unknown flags are reported without echoing their value, so an
/// accidentally misplaced token never reaches stderr.
fn parse_serve_args(args: &[String]) -> Result<ServeArgs, String> {
    let mut parsed = ServeArgs { bind: DEFAULT_BIND.to_string(), ..Default::default() };
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if !matches!(flag, "--bind" | "--data" | "--token" | "--token-file") {
            return Err(if flag.starts_with('-') {
                format!("未知参数: {flag}")
            } else {
                "未知参数（已省略值）".to_string()
            });
        }
        let Some(value) = args.get(i + 1).cloned() else {
            return Err(format!("{flag} 需要一个值"));
        };
        match flag {
            "--bind" => parsed.bind = value,
            "--data" => parsed.data = Some(value),
            "--token" => parsed.token = Some(value),
            _ => parsed.token_file = Some(value),
        }
        i += 2;
    }
    Ok(parsed)
}

/// Read the bearer token from `path`, trimming surrounding whitespace. Errors mention only
/// the path, never the file content.
fn read_token_file(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("无法读取 --token-file {}: {e}", path.display()))?;
    let token = text.trim();
    if token.is_empty() {
        return Err(format!("--token-file {} 内容为空", path.display()));
    }
    Ok(token.to_string())
}

/// Resolve the bearer token. Precedence: `--token` / `--token-file` (mutually exclusive)
/// override `RUNENOTE_HUB_TOKEN`. Empty values count as unset.
fn resolve_serve_token(
    token: Option<String>,
    token_file: Option<String>,
    env_token: Option<String>,
) -> Result<Option<String>, String> {
    let token = token.filter(|t| !t.trim().is_empty());
    let token_file = token_file.filter(|p| !p.trim().is_empty());
    if token.is_some() && token_file.is_some() {
        return Err("--token 与 --token-file 只能二选一".into());
    }
    let chosen = match (token, token_file) {
        (Some(t), _) => Some(t),
        (_, Some(path)) => Some(read_token_file(Path::new(&path))?),
        _ => env_token,
    };
    Ok(chosen.filter(|t| !t.trim().is_empty()))
}

/// Parse `serve` arguments, run the server and never return (except on error/--help).
/// Returns a process exit code; 0 means the server exited cleanly.
pub fn cli_serve(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", serve_help());
        return 0;
    }
    let parsed = match parse_serve_args(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("错误: {e}\n\n{}", serve_help());
            return 2;
        }
    };
    let token = match resolve_serve_token(parsed.token, parsed.token_file, std::env::var(TOKEN_ENV).ok()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("错误: {e}");
            return 2;
        }
    };
    let Some(token) = token else {
        eprintln!("错误: 需要 --token <token>、--token-file <path> 或环境变量 {TOKEN_ENV}");
        return 2;
    };
    let data = parsed
        .data
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var(DATA_ENV).ok().filter(|d| !d.trim().is_empty()).map(PathBuf::from))
        .unwrap_or_else(|| crate::state::app_dir().join("hub"));
    let bind = parsed.bind;
    let handle = match ServerHandle::start(&bind, &data, &token) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("错误: {e}");
            return 1;
        }
    };
    println!("RuneNote serve {} listening on http://{}", crate::state::APP_VERSION, handle.addr);
    println!("data: {}", handle.server.root.display());
    println!("auth: Authorization: Bearer <token>（/api/* 与 /events）；/health 开放");
    // The accept loop runs on its own thread; keep the handle alive so it is never dropped.
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

pub struct HubClient {
    pub base: String,
    pub token: String,
    pub agent: ureq::Agent,
}

fn http_err(what: &str) -> impl Fn(ureq::Error) -> String + '_ {
    move |e| match e {
        ureq::Error::Status(code, _) => format!("{what}: HTTP {code}"),
        ureq::Error::Transport(t) => format!("{what}: {t}"),
    }
}

impl HubClient {
    pub fn from_config(cfg: &SyncConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .timeout_write(Duration::from_secs(60))
            .build();
        let raw = cfg.hub_url.trim().trim_end_matches('/').to_string();
        let base = if raw.contains("://") { raw } else { format!("http://{raw}") };
        Self { base, token: cfg.effective_hub_token().trim().to_string(), agent }
    }

    fn auth(&self, req: ureq::Request) -> ureq::Request {
        if self.token.is_empty() {
            req
        } else {
            req.set("Authorization", &format!("Bearer {}", self.token))
        }
    }

    pub fn health_seq(&self) -> Result<u64, String> {
        let url = format!("{}/health", self.base);
        let resp = self.agent.get(&url).call().map_err(http_err("/health"))?;
        let text = resp.into_string().map_err(|e| format!("/health 读取失败: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("/health 解析失败: {e}"))?;
        Ok(v["seq"].as_u64().unwrap_or(0))
    }

    pub fn delta(&self, since: u64) -> Result<HubDelta, String> {
        // `include_assets=1` is the new-client protocol: old hubs ignore the extra parameter
        // and simply keep returning `.md` changes.
        let url = format!("{}/api/notes?since={since}&include_assets=1", self.base);
        let resp = self.auth(self.agent.get(&url)).call().map_err(http_err("/api/notes"))?;
        // `into_string()` refuses bodies over 10 MiB; a large vault's delta inlines every
        // changed note and can exceed that, so read the stream instead.
        let mut buf = Vec::new();
        use std::io::Read;
        resp.into_reader().read_to_end(&mut buf).map_err(|e| format!("/api/notes 读取失败: {e}"))?;
        serde_json::from_slice(&buf).map_err(|e| format!("/api/notes 解析失败: {e}"))
    }

    /// Fetch a single note body (`GET /api/note`); the delta already inlines Markdown content.
    #[allow(dead_code)]
    pub fn fetch_note(&self, rel: &str) -> Result<String, String> {
        let bytes = self.fetch_bytes(rel)?;
        String::from_utf8(bytes).map_err(|e| format!("/api/note 不是 UTF-8: {e}"))
    }

    /// Fetch raw bytes (`GET /api/note`) for notes and binary attachments alike.
    pub fn fetch_bytes(&self, rel: &str) -> Result<Vec<u8>, String> {
        let url = format!("{}/api/note?path={}", self.base, sync::uri_encode(rel, true));
        let resp = self.auth(self.agent.get(&url)).call().map_err(http_err("/api/note"))?;
        let mut buf = Vec::new();
        use std::io::Read;
        resp.into_reader().read_to_end(&mut buf).map_err(|e| format!("/api/note 读取失败: {e}"))?;
        Ok(buf)
    }

    /// Text convenience wrapper used by tests; the sync itself goes through [`Self::put_bytes`].
    #[allow(dead_code)]
    pub fn put_note(&self, rel: &str, body: &str) -> Result<u64, String> {
        self.put_bytes(rel, body.as_bytes())
    }

    /// Write raw bytes (`PUT /api/note`) with the matching Content-Type; used for both
    /// UTF-8 Markdown and binary attachments.
    pub fn put_bytes(&self, rel: &str, bytes: &[u8]) -> Result<u64, String> {
        let url = format!("{}/api/note?path={}", self.base, sync::uri_encode(rel, true));
        let resp = self
            .auth(self.agent.put(&url))
            .set("Content-Type", sync::content_type_for(rel))
            .send_bytes(bytes)
            .map_err(http_err("PUT /api/note"))?;
        let text = resp.into_string().map_err(|e| format!("PUT 读取失败: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("PUT 解析失败: {e}"))?;
        Ok(v["seq"].as_u64().unwrap_or(0))
    }

    pub fn delete_note(&self, rel: &str) -> Result<u64, String> {
        let url = format!("{}/api/note?path={}", self.base, sync::uri_encode(rel, true));
        let resp = self.auth(self.agent.request("DELETE", &url)).call().map_err(http_err("DELETE /api/note"))?;
        let text = resp.into_string().map_err(|e| format!("DELETE 读取失败: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("DELETE 解析失败: {e}"))?;
        Ok(v["seq"].as_u64().unwrap_or(0))
    }

    /// SSE endpoint for `since` (`GET /events`), used by tools/tests to follow changes live.
    #[allow(dead_code)]
    pub fn events_url(&self, since: u64) -> String {
        format!("{}/events?since={since}", self.base)
    }

    /// Connection test: `/health` (open) + one authorized delta read.
    pub fn test(&self) -> Result<usize, String> {
        let seq = self.health_seq()?;
        let d = self.delta(seq)?;
        Ok(d.changes.len())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HubAction {
    /// The local copy is untouched since the last sync → take the hub version.
    ApplyRemote,
    /// Both sides moved since the last sync → keep local, park the hub copy.
    Conflict,
}

/// Decide what to do with a path that changed remotely since `last_seq` and still exists
/// locally with a different sha: only a local sha change since the last sync conflicts.
fn decide_hub(local_changed: bool) -> HubAction {
    if local_changed { HubAction::Conflict } else { HubAction::ApplyRemote }
}

/// Everything `apply_changes` needs besides the manifest/report.
struct ApplyCtx<'a> {
    root: &'a Path,
    /// Used to fetch attachment bytes: `/api/notes` inlines only Markdown content.
    client: &'a HubClient,
    /// Deletions are applied only when the user opted in (`sync.hub_delete`).
    delete_enabled: bool,
    stamp: &'a str,
    /// Paths this round already pushed: a differing hub copy becomes a conflict copy instead
    /// of silently overwriting the content we just uploaded.
    pushed: &'a BTreeSet<String>,
    /// `sync.ignore` globs, applied to the local scan and to every remote change (pull,
    /// conflict and delete decisions alike).
    ignore: &'a [String],
}

fn local_map(root: &Path, ignore: &[String]) -> BTreeMap<String, (String, i64)> {
    sync::local_files_with(root, ignore).into_iter().map(|(n, sha, mt)| (n.rel, (sha, mt))).collect()
}

/// Apply one hub delta to the local vault. Returns the set of syncable paths the delta covered.
fn apply_changes(
    ctx: &ApplyCtx,
    manifest: &mut SyncManifest,
    changes: &[HubChange],
    report: &mut SyncReport,
) -> BTreeSet<String> {
    let local = local_map(ctx.root, ctx.ignore);
    let mut settled: BTreeSet<String> = BTreeSet::new();
    for ch in changes {
        let rel = ch.path.as_str();
        // Same ignore helper as the S3 path: an ignored note is never pulled, conflict-copied
        // or deleted, and does not count as settled for the push phase.
        if !sync::syncable_rel_with(rel, ctx.ignore) || safe_hub_rel(rel).is_none() {
            continue;
        }
        settled.insert(ch.path.clone());
        let Some(path) = vault::note_path(ctx.root, rel) else {
            report.errors.push(format!("非法路径: {rel}"));
            continue;
        };
        if ch.deleted {
            match local.get(rel) {
                Some(_) if ctx.delete_enabled => match fs::remove_file(&path) {
                    Ok(()) => {
                        report.downloaded += 1;
                        manifest.files.remove(rel);
                    }
                    Err(e) => report.errors.push(format!("删除 {rel} 失败: {e}")),
                },
                Some(_) => report.skipped += 1,
                None => {
                    report.skipped += 1;
                    manifest.files.remove(rel);
                }
            }
            continue;
        }
        // Markdown arrives inline; attachments are binary and fetched with GET /api/note.
        let bytes = match &ch.content {
            Some(text) => text.as_bytes().to_vec(),
            None => match ctx.client.fetch_bytes(rel) {
                Ok(bytes) => bytes,
                Err(e) => {
                    report.errors.push(e);
                    continue;
                }
            },
        };
        let rsha = sync::sha256_hex(&bytes);
        match local.get(rel) {
            Some((lsha, _)) if *lsha == rsha => {
                report.skipped += 1;
                manifest.files.insert(ch.path.clone(), SyncFile { sha256: rsha, last_synced_mtime: ch.mtime });
            }
            None => match atomic_write(&path, &bytes) {
                Ok(()) => {
                    report.downloaded += 1;
                    manifest.files.insert(ch.path.clone(), SyncFile { sha256: rsha, last_synced_mtime: ch.mtime });
                }
                Err(e) => report.errors.push(format!("写入 {rel} 失败: {e}")),
            },
            Some((lsha, _)) => {
                let local_changed = ctx.pushed.contains(rel)
                    || manifest.files.get(rel).map(|f| f.sha256 != *lsha).unwrap_or(true);
                match decide_hub(local_changed) {
                    // Manifest still matches → the local copy is untouched, take the hub version.
                    HubAction::ApplyRemote => match atomic_write(&path, &bytes) {
                        Ok(()) => {
                            report.downloaded += 1;
                            manifest.files.insert(ch.path.clone(), SyncFile { sha256: rsha, last_synced_mtime: ch.mtime });
                        }
                        Err(e) => report.errors.push(format!("写入 {rel} 失败: {e}")),
                    },
                    // Both sides moved: keep the local file, park the hub copy as *.conflict-*.
                    HubAction::Conflict => match vault::note_path(ctx.root, &sync::conflict_rel(rel, ctx.stamp)) {
                        Some(cpath) => match atomic_write(&cpath, &bytes) {
                            Ok(()) => report.conflicts += 1,
                            Err(e) => report.errors.push(format!("写入冲突副本失败: {e}")),
                        },
                        None => report.errors.push(format!("冲突副本路径非法: {rel}")),
                    },
                }
            }
        }
    }
    settled
}

/// Two-way sync of `.md` notes and `assets/**` image attachments against a hub. `seq`-based
/// delta pull (attachments via `include_assets=1` + `GET /api/note`), sha-based push, conflict
/// copies for paths touched on both sides (extension preserved, never uploaded), deletions
/// only when `hub_delete` is on. `sync.ignore` globs are applied to the local scan and to
/// every remote change, so ignored files are never pushed, pulled or deleted in either
/// direction.
///
/// Two delta reads per round: the first drives what we apply, the second (taken *after* our
/// own pushes) advances `hub_seq` without skipping anything another client pushed in
/// between — our own writes simply come back as sha-identical `skipped` entries.
pub fn sync_hub_vault(
    root: &Path,
    cfg: &SyncConfig,
    manifest: &mut SyncManifest,
    stamp: &str,
) -> Result<SyncReport, String> {
    let client = HubClient::from_config(cfg);
    let ignore = cfg.ignore.as_slice();
    // Manifest entries for now-ignored paths are dropped so un-ignoring later re-syncs the
    // note (a stale sha would otherwise look "already synced" forever).
    manifest.files.retain(|r, _| !sync::is_sync_ignored(r, ignore));
    let mut report = SyncReport::default();
    let known: Vec<String> = manifest
        .files
        .keys()
        .filter(|r| sync::syncable_rel_with(r, ignore) && safe_hub_rel(r).is_some())
        .cloned()
        .collect();

    // 1. Apply the hub delta accumulated since the last round.
    let delta = client.delta(manifest.hub_seq)?;
    let none: BTreeSet<String> = BTreeSet::new();
    let ctx = ApplyCtx { root, client: &client, delete_enabled: cfg.hub_delete, stamp, pushed: &none, ignore };
    let settled = apply_changes(&ctx, manifest, &delta.changes, &mut report);

    // 2. Push local additions/modifications the delta did not cover.
    let local = local_map(root, ignore);
    let mut pushed: BTreeSet<String> = BTreeSet::new();
    for (rel, (lsha, lmt)) in &local {
        if settled.contains(rel) {
            continue;
        }
        if manifest.files.get(rel).map(|f| f.sha256 == *lsha).unwrap_or(false) {
            report.skipped += 1;
            continue;
        }
        let bytes = fs::read(root.join(rel)).unwrap_or_default();
        if sync::is_asset_rel(rel) {
            if bytes.len() as u64 > sync::MAX_ASSET_BYTES {
                report.errors.push(format!("{rel} 超过 8 MiB，跳过"));
                continue;
            }
        } else if std::str::from_utf8(&bytes).is_err() {
            report.errors.push(format!("{rel} 不是合法的 UTF-8 文本，跳过"));
            continue;
        }
        match client.put_bytes(rel, &bytes) {
            Ok(_) => {
                report.uploaded += 1;
                manifest.files.insert(rel.clone(), SyncFile { sha256: lsha.clone(), last_synced_mtime: *lmt });
                pushed.insert(rel.clone());
            }
            Err(e) => report.errors.push(e),
        }
    }

    // 3. Propagate local deletions only when explicitly enabled (default: conservative).
    if cfg.hub_delete {
        for rel in &known {
            if local.contains_key(rel) || settled.contains(rel) || !manifest.files.contains_key(rel) {
                continue;
            }
            match client.delete_note(rel) {
                Ok(_) => {
                    report.uploaded += 1;
                    manifest.files.remove(rel);
                    pushed.insert(rel.clone());
                }
                Err(e) => report.errors.push(e),
            }
        }
    }

    // 4. Second delta read: everything that landed while we were pushing (our own writes and
    //    any concurrent push) is applied and the cursor advances past it.
    let tail = client.delta(delta.seq)?;
    let ctx2 = ApplyCtx { root, client: &client, delete_enabled: cfg.hub_delete, stamp, pushed: &pushed, ignore };
    apply_changes(&ctx2, manifest, &tail.changes, &mut report);
    manifest.hub_seq = tail.seq;
    manifest.last_sync = sync::now_secs();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::sync::atomic::AtomicUsize;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn tmp_dir(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("runenote-hub-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const TOKEN: &str = "hub-test-token";

    struct Hub {
        handle: ServerHandle,
        root: PathBuf,
        data: PathBuf,
    }

    impl Hub {
        fn start(name: &str) -> Self {
            let root = tmp_dir(name);
            let data = root.join("data");
            let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
            Self { handle, root, data }
        }
        fn url(&self) -> String {
            self.handle.url()
        }
        fn cfg(&self) -> SyncConfig {
            let mut c = SyncConfig::default();
            c.enabled = true;
            c.hub_url = self.url();
            c.hub_token = TOKEN.to_string();
            c
        }
        fn client(&self) -> HubClient {
            HubClient::from_config(&self.cfg())
        }
    }

    impl Drop for Hub {
        fn drop(&mut self) {
            self.handle.stop();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn raw_get(url: &str, token: Option<&str>) -> Result<String, String> {
        let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(5)).build();
        let mut req = agent.get(url);
        if let Some(t) = token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        match req.call() {
            Ok(r) => r.into_string().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code}")),
            Err(e) => Err(e.to_string()),
        }
    }

    /// GET raw bytes plus the response Content-Type (attachments are binary).
    fn raw_get_bytes(url: &str, token: &str) -> Result<(String, Vec<u8>), String> {
        let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(5)).build();
        match agent.get(url).set("Authorization", &format!("Bearer {token}")).call() {
            Ok(resp) => {
                let ctype = resp.header("content-type").unwrap_or("").to_string();
                let mut body = Vec::new();
                use std::io::Read;
                resp.into_reader().read_to_end(&mut body).map_err(|e| e.to_string())?;
                Ok((ctype, body))
            }
            Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code}")),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Send a raw HTTP/1.1 request and return the whole response (server closes the socket).
    fn raw_http(addr: &str, request: &[u8]) -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(request).unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        String::from_utf8_lossy(&out).to_string()
    }

    fn raw_put(url: &str, token: &str, body: &str) -> Result<String, String> {
        let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(5)).build();
        match agent
            .put(url)
            .set("Authorization", &format!("Bearer {token}"))
            .send_bytes(body.as_bytes())
        {
            Ok(r) => r.into_string().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code}")),
            Err(e) => Err(e.to_string()),
        }
    }

    #[test]
    fn safe_hub_rel_accepts_vault_relative_md_only() {
        assert_eq!(safe_hub_rel("a.md").as_deref(), Some("a.md"));
        assert_eq!(safe_hub_rel("sub/dir/b.md").as_deref(), Some("sub/dir/b.md"));
        assert_eq!(safe_hub_rel("欢迎.md").as_deref(), Some("欢迎.md"));
        for bad in [
            "",
            "   ",
            "/abs/a.md",
            "../a.md",
            "sub/../../a.md",
            "sub/../a.md",
            "./a.md",
            ".obsidian/a.md",
            ".trash/a.md",
            ".runenote/a.md",
            "a.txt",
            "noext",
            "a\\b.md",
            "b.conflict-20261218-120000.md",
            "sub/a.conflict-20260101-000000.md",
        ] {
            assert!(safe_hub_rel(bad).is_none(), "should reject {bad:?}");
        }
    }

    /// A tiny binary payload with the PNG signature and invalid UTF-8 bytes.
    fn png_bytes() -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00, 0x80, 0x01]
    }

    #[test]
    fn safe_hub_rel_accepts_assets_images_and_rejects_everything_else() {
        for ok in ["assets/pic.png", "assets/sub/photo.JPG", "assets/a/b/c.jpeg", "assets/x.gif", "assets/y.webp"] {
            assert_eq!(safe_hub_rel(ok).as_deref(), Some(ok), "should accept {ok:?}");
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
            "assets/./pic.png",
            "assets/.hidden/pic.png",
            "assets/pic.conflict-20261218-120000.png",
            ".obsidian/pic.png",
            ".runenote/pic.png",
            ".trash/pic.png",
            "assets\\pic.png",
            "/assets/pic.png",
        ] {
            assert!(safe_hub_rel(bad).is_none(), "should reject {bad:?}");
        }
    }

    #[test]
    fn url_decode_handles_percent_and_keeps_plus() {
        assert_eq!(url_decode("a%2Fb.md"), "a/b.md");
        assert_eq!(url_decode("%E6%AC%A2%E8%BF%8E.md"), "欢迎.md");
        assert_eq!(url_decode("a%20b.md"), "a b.md");
        assert_eq!(url_decode("a+b.md"), "a+b.md");
        assert_eq!(url_decode("%zz%2"), "%zz%2");
        assert_eq!(url_decode("plain.md"), "plain.md");
    }

    #[test]
    fn health_is_open_and_tracks_seq() {
        let hub = Hub::start("health");
        let body = raw_get(&format!("{}/health", hub.url()), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["seq"], 0);
        assert_eq!(v["notes"], 0);
        assert_eq!(v["service"], "runenote-hub");
        assert_eq!(v["version"], crate::state::APP_VERSION);

        let seq = hub.client().put_note("a.md", "A\n").unwrap();
        assert_eq!(seq, 1);
        hub.client().put_note("b.md", "B\n").unwrap();
        let body = raw_get(&format!("{}/health", hub.url()), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["seq"], 2);
        assert_eq!(v["notes"], 2, "two live notes");

        // A tombstone bumps seq but not the live-note count.
        hub.client().delete_note("a.md").unwrap();
        let body = raw_get(&format!("{}/health", hub.url()), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["seq"], 3);
        assert_eq!(v["notes"], 1);
    }

    #[test]
    fn api_and_events_require_bearer_token() {
        let hub = Hub::start("auth");
        let base = hub.url();
        assert_eq!(raw_get(&format!("{base}/api/notes?since=0"), None), Err("HTTP 401".into()));
        assert_eq!(
            raw_get(&format!("{base}/api/notes?since=0"), Some("wrong-token")),
            Err("HTTP 401".into())
        );
        assert!(raw_get(&format!("{base}/api/notes?since=0"), Some(TOKEN)).is_ok());
        assert_eq!(raw_get(&format!("{base}/events?since=0"), None), Err("HTTP 401".into()));
        assert_eq!(
            raw_get(&format!("{base}/api/note?path=a.md"), Some("nope")),
            Err("HTTP 401".into())
        );
        // /health stays open.
        assert!(raw_get(&format!("{base}/health"), None).is_ok());
    }

    #[test]
    fn token_comparison_accepts_only_the_exact_token() {
        assert!(token_matches(TOKEN, TOKEN));
        assert!(!token_matches(TOKEN, "hub-test-toke"), "prefix must not match");
        assert!(!token_matches(TOKEN, "hub-test-tokenX"), "different length must not match");
        assert!(!token_matches(TOKEN, ""));
        assert!(!token_matches("", TOKEN));
        assert!(!token_matches("", ""));
    }

    #[test]
    fn failed_auth_does_not_echo_the_presented_token() {
        let hub = Hub::start("auth-leak");
        let secret = "super-secret-wrong-token";
        let request = format!(
            "GET /api/notes?since=0 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {secret}\r\n\r\n"
        );
        let resp = raw_http(&hub.handle.addr, request.as_bytes());
        assert!(resp.starts_with("HTTP/1.1 401"), "{resp}");
        assert!(!resp.contains(secret), "401 response leaked the token: {resp}");
    }

    #[test]
    fn body_reading_caps_content_length_and_chunked_streams() {
        assert_eq!(MAX_BODY, 8 * 1024 * 1024, "documented PUT cap");

        // Content-Length above the cap is rejected before any body is read.
        let headers = vec![("content-length".to_string(), (MAX_BODY + 1).to_string())];
        let mut empty = BufReader::new(&b""[..]);
        assert!(matches!(read_body(&mut empty, &headers), Err(BodyError::TooBig)));

        let chunked = "5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let headers = vec![("transfer-encoding".to_string(), "chunked".to_string())];
        let mut reader = BufReader::new(chunked.as_bytes());
        assert_eq!(read_body(&mut reader, &headers).unwrap(), b"hello world".to_vec());

        // Streaming bodies are capped too: 11 bytes do not fit under a 10-byte limit.
        let mut over = BufReader::new(chunked.as_bytes());
        assert!(matches!(read_chunked_body(&mut over, 10), Err(BodyError::TooBig)));
    }

    #[test]
    fn oversized_content_length_gets_413_and_leaves_state_untouched() {
        let hub = Hub::start("too-big-cl");
        let request = format!(
            "PUT /api/note?path=a.md HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        let resp = raw_http(&hub.handle.addr, request.as_bytes());
        assert!(resp.starts_with("HTTP/1.1 413"), "{resp}");
        assert_eq!(hub.handle.server.stats().0, 0);
        assert!(!hub.data.join("a.md").exists());
        assert!(!state_path(&hub.data).exists(), "state must not be written");
    }

    #[test]
    fn chunked_put_is_decoded_and_stored() {
        let hub = Hub::start("chunked-put");
        let request = format!(
            "PUT /api/note?path=a.md HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
        );
        let resp = raw_http(&hub.handle.addr, request.as_bytes());
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(hub.handle.server.stats().0, 1);
        assert_eq!(fs::read_to_string(hub.data.join("a.md")).unwrap(), "hello world");
    }

    #[test]
    fn put_note_rejects_an_oversized_body_without_touching_state() {
        let hub = Hub::start("too-big-direct");
        let big = vec![b'a'; MAX_BODY + 1];
        assert!(hub.handle.server.put_note("big.md", &big).is_err());
        assert_eq!(hub.handle.server.stats().0, 0);
        assert!(!hub.data.join("big.md").exists());
        assert!(!state_path(&hub.data).exists());
    }

    #[test]
    fn put_get_notes_and_seq_increments() {
        let hub = Hub::start("put");
        let client = hub.client();
        assert_eq!(client.put_note("a.md", "A-v1\n").unwrap(), 1);
        assert_eq!(client.put_note("sub/b.md", "B-v1\n").unwrap(), 2);
        assert_eq!(fs::read_to_string(hub.data.join("a.md")).unwrap(), "A-v1\n");
        assert_eq!(fs::read_to_string(hub.data.join("sub/b.md")).unwrap(), "B-v1\n");
        assert_eq!(client.fetch_note("sub/b.md").unwrap(), "B-v1\n");

        let d = client.delta(0).unwrap();
        assert_eq!(d.seq, 2);
        assert_eq!(d.changes.len(), 2);
        assert_eq!(d.changes[0].path, "a.md");
        assert_eq!(d.changes[0].seq, 1);
        assert_eq!(d.changes[0].content.as_deref(), Some("A-v1\n"));
        assert_eq!(d.changes[1].path, "sub/b.md");

        // Rewrite bumps the seq and replaces the single change for that path.
        assert_eq!(client.put_note("a.md", "A-v2\n").unwrap(), 3);
        let d = client.delta(0).unwrap();
        assert_eq!(d.seq, 3);
        assert_eq!(d.changes.len(), 2);
        assert_eq!(d.changes[0].path, "sub/b.md");
        assert_eq!(d.changes[1].path, "a.md");
        assert_eq!(d.changes[1].seq, 3);
        assert_eq!(d.changes[1].content.as_deref(), Some("A-v2\n"));
        assert_eq!(hub.handle.server.stats().0, 3);
    }

    #[test]
    fn put_get_delete_attachment_roundtrips_binary_bytes() {
        let hub = Hub::start("asset-io");
        let client = hub.client();
        let bytes = png_bytes();

        // Binary bodies are accepted for attachments (and history keeps an exact copy).
        assert_eq!(client.put_bytes("assets/pic.png", &bytes).unwrap(), 1);
        assert_eq!(fs::read(hub.data.join("assets/pic.png")).unwrap(), bytes);
        assert_eq!(fs::read(history_dir(&hub.data, 1).join("assets/pic.png")).unwrap(), bytes);
        let (ctype, got) =
            raw_get_bytes(&format!("{}/api/note?path=assets%2Fpic.png", hub.url()), TOKEN).unwrap();
        assert_eq!(got, bytes);
        assert_eq!(ctype, "image/png");
        assert_eq!(client.fetch_bytes("assets/pic.png").unwrap(), bytes);

        // Markdown keeps the UTF-8 rule: invalid bytes stay a 400.
        let err = client.put_bytes("bad.md", &[0xff, 0xfe]).unwrap_err();
        assert!(err.contains("400"), "{err}");
        assert!(!hub.data.join("bad.md").exists());

        // DELETE tombstones an attachment like a note and is idempotent.
        assert_eq!(client.delete_note("assets/pic.png").unwrap(), 2);
        assert!(!hub.data.join("assets/pic.png").exists());
        assert_eq!(client.delete_note("assets/pic.png").unwrap(), 2);
        assert!(client.fetch_bytes("assets/pic.png").unwrap_err().contains("404"));
    }

    #[test]
    fn notes_endpoint_returns_only_markdown_by_default() {
        let hub = Hub::start("asset-delta");
        let client = hub.client();
        client.put_note("a.md", "A\n").unwrap();
        client.put_bytes("assets/pic.png", &png_bytes()).unwrap();

        let base = hub.url();
        let default: HubDelta =
            serde_json::from_str(&raw_get(&format!("{base}/api/notes?since=0"), Some(TOKEN)).unwrap()).unwrap();
        assert_eq!(default.seq, 2);
        assert_eq!(default.changes.len(), 1, "old clients see .md only: {default:?}");
        assert_eq!(default.changes[0].path, "a.md");

        let all: HubDelta = serde_json::from_str(
            &raw_get(&format!("{base}/api/notes?since=0&include_assets=1"), Some(TOKEN)).unwrap(),
        )
        .unwrap();
        assert_eq!(all.changes.len(), 2);
        let asset = all.changes.iter().find(|c| c.path == "assets/pic.png").unwrap();
        assert!(asset.content.is_none(), "binary content is not inlined: {asset:?}");
        assert_eq!(all.changes.iter().find(|c| c.path == "a.md").unwrap().content.as_deref(), Some("A\n"));

        // The new client always asks for assets.
        assert_eq!(client.delta(0).unwrap().changes.len(), 2);

        // A tombstone is hidden by default too.
        client.delete_note("assets/pic.png").unwrap();
        let default: HubDelta =
            serde_json::from_str(&raw_get(&format!("{base}/api/notes?since=2"), Some(TOKEN)).unwrap()).unwrap();
        assert!(default.changes.is_empty(), "{default:?}");
        let all: HubDelta = serde_json::from_str(
            &raw_get(&format!("{base}/api/notes?since=2&include_assets=1"), Some(TOKEN)).unwrap(),
        )
        .unwrap();
        assert_eq!(all.changes.len(), 1);
        assert!(all.changes[0].deleted);
    }

    #[test]
    fn delete_creates_tombstone_and_bumps_seq_once() {
        let hub = Hub::start("delete");
        let client = hub.client();
        assert_eq!(client.put_note("a.md", "A\n").unwrap(), 1);
        assert_eq!(client.delete_note("a.md").unwrap(), 2);
        assert!(!hub.data.join("a.md").exists(), "file should be removed from disk");
        let d = client.delta(1).unwrap();
        assert_eq!(d.changes.len(), 1);
        assert!(d.changes[0].deleted);
        assert!(d.changes[0].content.is_none());
        // Idempotent: deleting an already-tombstoned path does not bump the seq.
        assert_eq!(client.delete_note("a.md").unwrap(), 2);
        // Deleting something that never existed is a no-op too.
        assert_eq!(client.delete_note("ghost.md").unwrap(), 2);
        assert_eq!(client.fetch_note("a.md").unwrap_err().contains("404"), true);
    }

    #[test]
    fn traversal_and_bad_paths_are_rejected() {
        let hub = Hub::start("paths");
        let base = hub.url();
        for bad in ["../evil.md", "sub/../../evil.md", "/etc/passwd", "", "a.txt", ".hidden/a.md"] {
            let url = format!("{base}/api/note?path={}", sync::uri_encode(bad, true));
            let put = raw_put(&url, TOKEN, "x").unwrap_err();
            assert!(put.contains("400"), "PUT {bad:?} -> {put}");
            let get = raw_get(&url, Some(TOKEN)).unwrap_err();
            assert!(get.contains("400"), "GET {bad:?} -> {get}");
        }
        // Untouched filesystem outside the data dir.
        assert!(!hub.root.join("evil.md").exists());
        assert!(!hub.root.parent().unwrap().join("evil.md").exists());
        assert_eq!(hub.handle.server.stats().0, 0);
        // A valid nested path still works.
        assert_eq!(hub.client().put_note("sub/ok.md", "ok\n").unwrap(), 1);
    }

    #[test]
    fn since_returns_only_newer_changes() {
        let hub = Hub::start("since");
        let client = hub.client();
        client.put_note("a.md", "A\n").unwrap();
        client.put_note("b.md", "B\n").unwrap();
        client.put_note("c.md", "C\n").unwrap();
        let d = client.delta(2).unwrap();
        assert_eq!(d.seq, 3);
        assert_eq!(d.changes.len(), 1);
        assert_eq!(d.changes[0].path, "c.md");
        assert!(client.delta(3).unwrap().changes.is_empty());
        assert_eq!(client.delta(0).unwrap().changes.len(), 3);
    }

    #[test]
    fn history_snapshot_is_written_per_seq() {
        let hub = Hub::start("history");
        let client = hub.client();
        client.put_note("a.md", "A-v1\n").unwrap();
        client.put_note("a.md", "A-v2\n").unwrap();
        client.delete_note("a.md").unwrap();
        assert_eq!(fs::read_to_string(history_dir(&hub.data, 1).join("a.md")).unwrap(), "A-v1\n");
        assert_eq!(fs::read_to_string(history_dir(&hub.data, 2).join("a.md")).unwrap(), "A-v2\n");
        // The delete snapshot keeps the last content so the removal can be rolled back.
        assert_eq!(fs::read_to_string(history_dir(&hub.data, 3).join("a.md")).unwrap(), "A-v2\n");
        let event: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(history_dir(&hub.data, 3).join("event.json")).unwrap()).unwrap();
        assert_eq!(event["seq"], 3);
        assert_eq!(event["path"], "a.md");
        assert_eq!(event["deleted"], true);
    }

    #[test]
    fn store_survives_a_server_restart() {
        let root = tmp_dir("restart");
        let data = root.join("data");
        {
            let mut handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
            let mut cfg = SyncConfig::default();
            cfg.hub_url = handle.url();
            cfg.hub_token = TOKEN.into();
            let client = HubClient::from_config(&cfg);
            client.put_note("a.md", "A\n").unwrap();
            client.put_note("nested/b.md", "B\n").unwrap();
            assert_eq!(client.delta(0).unwrap().seq, 2);
            handle.stop();
            // State file is on disk in the documented place.
            let raw = fs::read_to_string(state_path(&data)).unwrap();
            let store: HubStore = serde_json::from_str(&raw).unwrap();
            assert_eq!(store.seq, 2);
            assert!(store.files.contains_key("a.md"));
        }
        // Second process/boot on the same data dir keeps seq, metadata and contents.
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        let mut cfg = SyncConfig::default();
        cfg.hub_url = handle.url();
        cfg.hub_token = TOKEN.into();
        let client = HubClient::from_config(&cfg);
        let d = client.delta(0).unwrap();
        assert_eq!(d.seq, 2);
        assert_eq!(d.changes.len(), 2);
        assert_eq!(d.changes[0].content.as_deref(), Some("A\n"));
        assert_eq!(client.fetch_note("nested/b.md").unwrap(), "B\n");
        assert_eq!(client.put_note("c.md", "C\n").unwrap(), 3);
        drop(handle);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sse_streams_changes_after_since() {
        let hub = Hub::start("sse");
        let client = hub.client();
        client.put_note("a.md", "A\n").unwrap();
        let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(5)).build();
        let resp = agent
            .get(&client.events_url(0))
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .call()
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.header("content-type").unwrap_or("").starts_with("text/event-stream"));
        let mut reader = BufReader::new(resp.into_reader());
        let mut seen = String::new();
        let mut found = false;
        for _ in 0..40 {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap_or(0);
            if n == 0 {
                break;
            }
            seen.push_str(&line);
            if line.starts_with("data:") && line.contains("a.md") {
                found = true;
                break;
            }
        }
        assert!(found, "no change event received; saw:\n{seen}");
        assert!(seen.contains("retry: 3000\n"), "missing SSE retry hint; saw:\n{seen}");
        assert!(seen.contains("event: change"), "missing event name; saw:\n{seen}");
        assert!(seen.contains("\"seq\":1"), "missing seq; saw:\n{seen}");
    }

    // ---- client side -------------------------------------------------------

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn read(dir: &Path, rel: &str) -> Option<String> {
        fs::read_to_string(dir.join(rel)).ok()
    }

    fn write_bytes(dir: &Path, rel: &str, bytes: &[u8]) {
        let path = dir.join(rel);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn read_bytes(dir: &Path, rel: &str) -> Option<Vec<u8>> {
        fs::read(dir.join(rel)).ok()
    }

    #[test]
    fn hub_sync_pushes_local_notes_and_persists_last_seq() {
        let hub = Hub::start("push");
        let root = tmp_dir("push-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write(&vault, "a.md", "A\n");
        write(&vault, "sub/b.md", "B\n");
        write(&vault, "b.conflict-20261218-000000.md", "local only\n");

        let mut manifest = SyncManifest::default();
        let r = sync_hub_vault(&vault, &hub.cfg(), &mut manifest, "20261218-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        // The two pushes come back in the tail delta as sha-identical `skipped` entries.
        assert_eq!((r.uploaded, r.downloaded, r.skipped, r.conflicts), (2, 0, 2, 0), "{r:?}");
        assert_eq!(manifest.hub_seq, 2);
        assert!(!manifest.files.contains_key("b.conflict-20261218-000000.md"));

        let d = hub.client().delta(0).unwrap();
        assert_eq!(d.seq, 2);
        assert_eq!(d.changes.len(), 2);
        assert_eq!(d.changes[0].path, "a.md");

        // last_seq + per-file metadata survive a manifest round-trip (sync-state.json).
        let state = root.join("sync-state.json");
        sync::save_manifest(&state, &manifest).unwrap();
        let reloaded = sync::load_manifest(&state);
        assert_eq!(reloaded.hub_seq, 2);
        assert!(reloaded.files.contains_key("sub/b.md"));

        // A second round with no changes uploads nothing (own writes come back as skips).
        let mut m2 = reloaded;
        let r2 = sync_hub_vault(&vault, &hub.cfg(), &mut m2, "20261218-100100").unwrap();
        assert_eq!((r2.uploaded, r2.downloaded, r2.conflicts), (0, 0, 0), "{r2:?}");
        assert_eq!(r2.skipped, 2);
        assert_eq!(m2.hub_seq, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_pulls_remote_additions_and_modifications() {
        let hub = Hub::start("pull");
        let root = tmp_dir("pull-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        write(&a, "a.md", "A-v1\n");
        write(&a, "b.md", "B-v1\n");

        let mut ma = SyncManifest::default();
        sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100000").unwrap();

        // Fresh client: downloads both notes.
        let mut mb = SyncManifest::default();
        let rb = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100100").unwrap();
        assert_eq!((rb.uploaded, rb.downloaded), (0, 2), "{rb:?}");
        assert_eq!(read(&b, "a.md").as_deref(), Some("A-v1\n"));
        assert_eq!(read(&b, "sub/none").as_deref(), None);
        assert_eq!(mb.hub_seq, 2);

        // A modifies a.md; B picks it up, leaving b.md untouched.
        write(&a, "a.md", "A-v2\n");
        let ra = sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100200").unwrap();
        assert_eq!(ra.uploaded, 1, "{ra:?}");
        let rb2 = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100300").unwrap();
        assert_eq!((rb2.uploaded, rb2.downloaded, rb2.skipped), (0, 1, 1), "{rb2:?}");
        assert_eq!(read(&b, "a.md").as_deref(), Some("A-v2\n"));
        assert_eq!(read(&b, "b.md").as_deref(), Some("B-v1\n"));
        assert_eq!(mb.hub_seq, 3);
        assert!(rb2.errors.is_empty(), "{rb2:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_atomic_write_handles_a_long_chinese_basename() {
        let root = tmp_dir("atomic-longname");
        // 80 Chinese chars = 240 bytes, plus ".md" = 243 bytes.
        let file = format!("{}.md", "笔记".repeat(40));
        assert_eq!(file.len(), 243);
        let path = root.join(&file);
        atomic_write(&path, "一".as_bytes()).unwrap();
        atomic_write(&path, "二".as_bytes()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "二");
        let names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![file], "no temp file may be left behind");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_roundtrips_a_long_chinese_note_put_get_delete() {
        let hub = Hub::start("longname");
        let root = tmp_dir("longname-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let rel = format!("真实笔记/{}.md", "笔记".repeat(40));
        assert_eq!(Path::new(&rel).file_name().unwrap().len(), 243);
        assert!(rel.len() <= 1024);
        write(&a, &rel, "长名内容 v1\n");

        let mut cfg = hub.cfg();
        cfg.hub_delete = true;
        let mut ma = SyncManifest::default();
        let mut mb = SyncManifest::default();

        // PUT: local push writes the note and its history snapshot through the hub.
        let ra = sync_hub_vault(&a, &cfg, &mut ma, "20261219-100000").unwrap();
        assert!(ra.errors.is_empty(), "{ra:?}");
        assert_eq!(ra.uploaded, 1, "{ra:?}");
        assert_eq!(hub.client().fetch_note(&rel).unwrap(), "长名内容 v1\n");

        // GET: a fresh vault pulls the same long-named note.
        let rb = sync_hub_vault(&b, &cfg, &mut mb, "20261219-100100").unwrap();
        assert!(rb.errors.is_empty(), "{rb:?}");
        assert_eq!(rb.downloaded, 1, "{rb:?}");
        assert_eq!(read(&b, &rel).as_deref(), Some("长名内容 v1\n"));

        // DELETE: the tombstone round-trips and removes the file on both sides.
        fs::remove_file(a.join(&rel)).unwrap();
        let ra2 = sync_hub_vault(&a, &cfg, &mut ma, "20261219-100200").unwrap();
        assert!(ra2.errors.is_empty(), "{ra2:?}");
        assert_eq!(ra2.uploaded, 1, "{ra2:?}");
        assert!(!hub.data.join(&rel).exists(), "hub removed the long-name note");
        let rb2 = sync_hub_vault(&b, &cfg, &mut mb, "20261219-100300").unwrap();
        assert!(rb2.errors.is_empty(), "{rb2:?}");
        assert_eq!(read(&b, &rel), None, "peer deleted the long-name note");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_conflict_writes_conflict_copy_and_keeps_local() {
        let hub = Hub::start("conflict");
        let root = tmp_dir("conflict-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        write(&a, "note.md", "base\n");
        let mut ma = SyncManifest::default();
        let mut mb = SyncManifest::default();
        sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100000").unwrap();
        sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100000").unwrap();
        assert_eq!(read(&b, "note.md").as_deref(), Some("base\n"));

        // Both sides edit: hub has "remote", local has "local".
        write(&a, "note.md", "remote\n");
        sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-101000").unwrap();
        write(&b, "note.md", "local\n");
        let rb = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-102000").unwrap();
        assert_eq!(rb.conflicts, 1, "{rb:?}");
        assert_eq!(rb.uploaded, 0, "conflict must not overwrite the hub: {rb:?}");
        assert_eq!(read(&b, "note.md").as_deref(), Some("local\n"));
        let copy = read(&b, "note.conflict-20261218-102000.md");
        assert_eq!(copy.as_deref(), Some("remote\n"));
        // The hub keeps the remote version; the conflict copy is not pushed.
        assert_eq!(hub.client().fetch_note("note.md").unwrap(), "remote\n");
        assert!(!manifest_has(&mb, "note.conflict-20261218-102000.md"));
        let _ = fs::remove_dir_all(&root);
    }

    fn manifest_has(m: &SyncManifest, rel: &str) -> bool {
        m.files.contains_key(rel)
    }

    #[test]
    fn hub_sync_roundtrips_and_conflicts_attachments() {
        let hub = Hub::start("asset-sync");
        let root = tmp_dir("asset-sync-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let v1 = png_bytes();
        let v2 = [png_bytes(), vec![2]].concat();
        let v3 = [png_bytes(), vec![3]].concat();
        write_bytes(&a, "assets/pic.png", &v1);
        write(&a, "note.md", "N\n");

        // A uploads the note and the image; the hub stores the exact bytes.
        let mut ma = SyncManifest::default();
        let ra = sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100000").unwrap();
        assert!(ra.errors.is_empty(), "{ra:?}");
        assert_eq!(ra.uploaded, 2, "{ra:?}");
        assert_eq!(fs::read(hub.data.join("assets/pic.png")).unwrap(), v1);

        // B pulls both: Markdown inline, attachment through GET /api/note.
        let mut mb = SyncManifest::default();
        let rb = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100000").unwrap();
        assert!(rb.errors.is_empty(), "{rb:?}");
        assert_eq!(rb.downloaded, 2, "{rb:?}");
        assert_eq!(read_bytes(&b, "assets/pic.png").as_deref(), Some(v1.as_slice()));
        assert_eq!(read(&b, "note.md").as_deref(), Some("N\n"));

        // A pushes a newer image, B edits its own copy: both moved → conflict copy.
        write_bytes(&a, "assets/pic.png", &v2);
        let ra2 = sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-101000").unwrap();
        assert_eq!(ra2.uploaded, 1, "{ra2:?}");
        write_bytes(&b, "assets/pic.png", &v3);
        let rb2 = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-102000").unwrap();
        assert!(rb2.errors.is_empty(), "{rb2:?}");
        assert_eq!(rb2.conflicts, 1, "{rb2:?}");
        assert_eq!(rb2.uploaded, 0, "a conflict never overwrites the hub: {rb2:?}");
        assert_eq!(read_bytes(&b, "assets/pic.png").as_deref(), Some(v3.as_slice()));
        let copy = "assets/pic.conflict-20261218-102000.png";
        assert_eq!(read_bytes(&b, copy).as_deref(), Some(v2.as_slice()), "extension preserved");
        assert!(!manifest_has(&mb, copy));
        assert_eq!(hub.client().fetch_bytes("assets/pic.png").unwrap(), v2);

        // The conflict copy is never uploaded; the next round pushes B's own version.
        let rb3 = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-103000").unwrap();
        assert!(rb3.errors.is_empty(), "{rb3:?}");
        assert_eq!(rb3.uploaded, 1, "{rb3:?}");
        let paths: Vec<String> =
            hub.client().delta(0).unwrap().changes.into_iter().map(|c| c.path).collect();
        assert!(!paths.iter().any(|p| p.contains(".conflict-")), "{paths:?}");
        assert_eq!(hub.client().fetch_bytes("assets/pic.png").unwrap(), v3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_keeps_attachment_deletions_local_by_default() {
        let hub = Hub::start("asset-del");
        let root = tmp_dir("asset-del-vault");
        let a = root.join("a");
        let b = root.join("b");
        let c = root.join("c");
        for dir in [&a, &b, &c] {
            fs::create_dir_all(dir).unwrap();
        }
        let bytes = png_bytes();
        write_bytes(&a, "assets/pic.png", &bytes);
        let mut ma = SyncManifest::default();
        sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100000").unwrap();
        let mut mb = SyncManifest::default();
        let mut mc = SyncManifest::default();
        sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100000").unwrap();
        sync_hub_vault(&c, &hub.cfg(), &mut mc, "20261218-100000").unwrap();
        assert_eq!(read_bytes(&b, "assets/pic.png").as_deref(), Some(bytes.as_slice()));

        // The hub removes the attachment; the default client keeps its local copy.
        hub.client().delete_note("assets/pic.png").unwrap();
        let rb = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-101000").unwrap();
        assert!(rb.errors.is_empty(), "{rb:?}");
        assert_eq!(rb.downloaded, 0, "{rb:?}");
        assert_eq!(read_bytes(&b, "assets/pic.png").as_deref(), Some(bytes.as_slice()));

        // With hub_delete = true the same tombstone is applied.
        let mut cfg = hub.cfg();
        cfg.hub_delete = true;
        let rc = sync_hub_vault(&c, &cfg, &mut mc, "20261218-102000").unwrap();
        assert!(rc.errors.is_empty(), "{rc:?}");
        assert_eq!(rc.downloaded, 1, "{rc:?}");
        assert_eq!(read_bytes(&c, "assets/pic.png"), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_ignore_applies_to_attachments() {
        let hub = Hub::start("asset-ignore");
        let root = tmp_dir("asset-ignore-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write_bytes(&vault, "assets/keep.png", &png_bytes());
        write_bytes(&vault, "assets/private/secret.png", &png_bytes());
        let mut cfg = hub.cfg();
        cfg.ignore = vec!["assets/private/**".into()];
        let mut manifest = SyncManifest::default();
        let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 1, "only assets/keep.png is pushed: {r:?}");
        assert!(!manifest.files.contains_key("assets/private/secret.png"));
        let paths: Vec<String> = hub.client().delta(0).unwrap().changes.into_iter().map(|c| c.path).collect();
        assert_eq!(paths, vec!["assets/keep.png".to_string()]);
        assert!(vault.join("assets/private/secret.png").exists(), "ignored local file stays on disk");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_keeps_deletions_local_by_default() {
        let hub = Hub::start("del-off");
        let root = tmp_dir("del-off-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        write(&a, "a.md", "A\n");
        write(&a, "keep.md", "K\n");
        let mut ma = SyncManifest::default();
        let mut mb = SyncManifest::default();
        sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-100000").unwrap();
        sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-100000").unwrap();

        // Local delete on A does not reach the hub (default hub_delete = false).
        fs::remove_file(a.join("a.md")).unwrap();
        let ra = sync_hub_vault(&a, &hub.cfg(), &mut ma, "20261218-101000").unwrap();
        assert!(ra.errors.is_empty(), "{ra:?}");
        assert_eq!(ra.uploaded, 0, "{ra:?}");
        let d = hub.client().delta(0).unwrap();
        assert_eq!(d.changes.len(), 2, "{d:?}");
        assert!(d.changes.iter().all(|c| !c.deleted));
        assert!(a.join("a.md").is_file() == false);

        // Remote delete is not applied locally either.
        hub.client().delete_note("a.md").unwrap();
        let rb = sync_hub_vault(&b, &hub.cfg(), &mut mb, "20261218-102000").unwrap();
        assert!(rb.errors.is_empty(), "{rb:?}");
        assert_eq!(read(&b, "a.md").as_deref(), Some("A\n"), "conservative mode keeps the local file");
        assert!(rb.skipped >= 1, "{rb:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_propagates_deletions_when_enabled() {
        let hub = Hub::start("del-on");
        let root = tmp_dir("del-on-vault");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        write(&a, "a.md", "A\n");
        write(&a, "keep.md", "K\n");
        let mut cfg = hub.cfg();
        cfg.hub_delete = true;
        let mut ma = SyncManifest::default();
        let mut mb = SyncManifest::default();
        sync_hub_vault(&a, &cfg, &mut ma, "20261218-100000").unwrap();
        sync_hub_vault(&b, &cfg, &mut mb, "20261218-100000").unwrap();

        fs::remove_file(a.join("a.md")).unwrap();
        let ra = sync_hub_vault(&a, &cfg, &mut ma, "20261218-101000").unwrap();
        assert!(ra.errors.is_empty(), "{ra:?}");
        assert_eq!(ra.uploaded, 1, "deletion push is reported as an upload: {ra:?}");
        assert!(!hub.data.join("a.md").exists(), "hub removed the note");
        let d = hub.client().delta(0).unwrap();
        let a_change = d.changes.iter().find(|c| c.path == "a.md").unwrap();
        assert!(a_change.deleted);

        let rb = sync_hub_vault(&b, &cfg, &mut mb, "20261218-102000").unwrap();
        assert!(rb.errors.is_empty(), "{rb:?}");
        assert_eq!(read(&b, "a.md"), None, "B deleted the note to match the hub");
        assert_eq!(read(&b, "keep.md").as_deref(), Some("K\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_ignore_skips_local_pushes() {
        let hub = Hub::start("ignore-push");
        let root = tmp_dir("ignore-push-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write(&vault, "keep.md", "K\n");
        write(&vault, "drafts/a.md", "D\n");
        let mut cfg = hub.cfg();
        cfg.ignore = vec!["drafts/**".into()];
        let mut manifest = SyncManifest::default();
        let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 1, "only keep.md is pushed: {r:?}");
        assert!(!manifest.files.contains_key("drafts/a.md"));
        let paths: Vec<String> = hub.client().delta(0).unwrap().changes.into_iter().map(|c| c.path).collect();
        assert_eq!(paths, vec!["keep.md".to_string()]);
        assert_eq!(read(&vault, "drafts/a.md").as_deref(), Some("D\n"), "ignored local note stays on disk");

        // A later round does not push it either.
        let r2 = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100100").unwrap();
        assert_eq!(r2.uploaded, 0, "{r2:?}");
        assert_eq!(hub.client().delta(0).unwrap().changes.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_ignore_skips_remote_pulls() {
        let hub = Hub::start("ignore-pull");
        hub.client().put_note("keep.md", "K\n").unwrap();
        hub.client().put_note("secret/a.md", "S\n").unwrap();
        let root = tmp_dir("ignore-pull-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut cfg = hub.cfg();
        cfg.ignore = vec!["secret/**".into()];
        let mut manifest = SyncManifest::default();
        let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.downloaded, 1, "only keep.md is pulled: {r:?}");
        assert_eq!(read(&vault, "keep.md").as_deref(), Some("K\n"));
        assert_eq!(read(&vault, "secret/a.md"), None, "ignored remote note is never pulled");
        assert!(!manifest.files.contains_key("secret/a.md"));

        // Remote edits of an ignored note are not pulled either.
        hub.client().put_note("secret/a.md", "S2\n").unwrap();
        let r2 = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100100").unwrap();
        assert_eq!(r2.downloaded, 0, "{r2:?}");
        assert_eq!(read(&vault, "secret/a.md"), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_ignore_skips_delete_propagation() {
        let hub = Hub::start("ignore-del");
        let root = tmp_dir("ignore-del-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write(&vault, "keep.md", "K\n");
        write(&vault, "drafts/a.md", "D\n");
        let mut cfg = hub.cfg();
        cfg.hub_delete = true;
        let mut manifest = SyncManifest::default();
        sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100000").unwrap();
        assert_eq!(hub.client().delta(0).unwrap().changes.len(), 2);

        // Ignore the path, then delete it locally: the hub copy must survive untouched.
        cfg.ignore = vec!["drafts/**".into()];
        fs::remove_file(vault.join("drafts/a.md")).unwrap();
        let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100100").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 0, "no delete push for an ignored path: {r:?}");
        assert_eq!(hub.client().fetch_note("drafts/a.md").unwrap(), "D\n");
        assert!(hub.client().delta(2).unwrap().changes.iter().all(|c| !c.deleted), "no tombstone");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_sync_ignore_skips_remote_tombstones() {
        let hub = Hub::start("ignore-tombstone");
        hub.client().put_note("drafts/a.md", "D\n").unwrap();
        let root = tmp_dir("ignore-tombstone-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write(&vault, "drafts/a.md", "D\n");
        let mut cfg = hub.cfg();
        cfg.hub_delete = true;
        cfg.ignore = vec!["drafts/**".into()];
        let mut manifest = SyncManifest::default();
        sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100000").unwrap();

        // The hub deletes the note, but an ignored path is not deleted locally.
        hub.client().delete_note("drafts/a.md").unwrap();
        let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261219-100100").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.downloaded, 0, "{r:?}");
        assert_eq!(read(&vault, "drafts/a.md").as_deref(), Some("D\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_config_selects_hub_mode_only_when_configured() {
        let mut cfg = SyncConfig::default();
        assert!(!cfg.hub_mode());
        assert!(!cfg.configured());

        cfg.endpoint = "http://127.0.0.1:9000".into();
        cfg.bucket = "b".into();
        cfg.access_key = "k".into();
        cfg.secret_key = "s".into();
        assert!(cfg.configured(), "S3 config still works");
        assert!(!cfg.hub_mode());

        cfg.hub_url = "http://127.0.0.1:8787".into();
        assert!(cfg.hub_mode());
        assert!(!cfg.configured(), "hub mode needs a token");
        cfg.hub_token = "t".into();
        assert!(cfg.configured());
        assert!(SyncConfig::default().hub_url.is_empty());
        assert!(!SyncConfig::default().hub_delete);
    }

    #[test]
    fn client_base_url_gets_a_scheme_and_strips_trailing_slash() {
        let mut cfg = SyncConfig::default();
        cfg.hub_url = "127.0.0.1:8787/".into();
        cfg.hub_token = "t".into();
        let c = HubClient::from_config(&cfg);
        assert_eq!(c.base, "http://127.0.0.1:8787");
        assert_eq!(c.events_url(7), "http://127.0.0.1:8787/events?since=7");
    }

    #[test]
    fn spawn_sync_runs_a_hub_round_in_the_background() {
        let hub = Hub::start("spawn");
        let root = tmp_dir("spawn-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        write(&vault, "a.md", "A\n");
        let state = root.join("sync-state.json");
        // `spawn_sync` is the production entry point (S3 vs Hub is picked from `hub_url`).
        let slot = sync::spawn_sync(vault.clone(), hub.cfg(), state.clone(), std::sync::Arc::new(sync::SyncProgress::default()));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut result = None;
        while Instant::now() < deadline {
            if let Some(r) = slot.lock().unwrap().take() {
                result = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let report = result.expect("hub sync thread did not finish").unwrap();
        assert_eq!(report.uploaded, 1, "{report:?}");
        let manifest = sync::load_manifest(&state);
        assert_eq!(manifest.hub_seq, 1);
        assert!(manifest.files.contains_key("a.md"));
        assert_eq!(hub.client().fetch_note("a.md").unwrap(), "A\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn spawn_test_connection_uses_the_hub_when_hub_url_is_set() {
        let hub = Hub::start("test-conn-spawn");
        let slot = sync::spawn_test_connection(hub.cfg());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut result = None;
        while Instant::now() < deadline {
            if let Some(r) = slot.lock().unwrap().take() {
                result = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(result.expect("connection test did not finish"), Ok(0));
        let mut cfg = hub.cfg();
        cfg.hub_token = String::new();
        assert!(!cfg.configured(), "hub mode without a token is unconfigured");
    }

    #[test]
    fn hub_connection_test_reports_reachable_and_authorized() {
        let hub = Hub::start("test-conn");
        hub.client().put_note("a.md", "A\n").unwrap();
        assert_eq!(hub.client().test().unwrap(), 0, "delta from the current seq is empty");

        let mut bad = hub.cfg();
        bad.hub_token = "wrong".into();
        let err = HubClient::from_config(&bad).test().unwrap_err();
        assert!(err.contains("401"), "{err}");
    }

    #[test]
    fn serve_args_parse_and_resolve_token_sources() {
        let args: Vec<String> =
            ["--bind", "127.0.0.1:9000", "--data", "/tmp/x", "--token", "abc"].iter().map(|s| s.to_string()).collect();
        let p = parse_serve_args(&args).unwrap();
        assert_eq!(p.bind, "127.0.0.1:9000");
        assert_eq!(p.data.as_deref(), Some("/tmp/x"));
        assert_eq!(p.token.as_deref(), Some("abc"));
        assert_eq!(p.token_file, None);
        assert_eq!(parse_serve_args(&[]).unwrap().bind, DEFAULT_BIND);

        // Explicit flags override the env var; empty values count as unset.
        assert_eq!(resolve_serve_token(Some("flag".into()), None, Some("env".into())).unwrap().as_deref(), Some("flag"));
        assert_eq!(resolve_serve_token(None, None, Some("env".into())).unwrap().as_deref(), Some("env"));
        assert_eq!(resolve_serve_token(Some(" ".into()), None, Some("env".into())).unwrap().as_deref(), Some("env"));
        assert_eq!(resolve_serve_token(None, None, Some(" ".into())).unwrap(), None);
        assert!(resolve_serve_token(Some("a".into()), Some("f".into()), None).is_err(), "--token and --token-file are exclusive");

        // Token file content is trimmed; errors mention the path only, never the content.
        let dir = tmp_dir("token-file");
        let path = dir.join("token");
        fs::write(&path, "  file-token\n").unwrap();
        let resolved = resolve_serve_token(None, Some(path.display().to_string()), Some("env".into())).unwrap();
        assert_eq!(resolved.as_deref(), Some("file-token"));
        fs::write(&path, "   \n").unwrap();
        let err = resolve_serve_token(None, Some(path.display().to_string()), None).unwrap_err();
        assert!(err.contains("内容为空"), "{err}");
        assert!(!err.contains("file-token"), "{err}");
        let err = resolve_serve_token(None, Some(dir.join("missing").display().to_string()), None).unwrap_err();
        assert!(err.contains("无法读取"), "{err}");
        let _ = fs::remove_dir_all(&dir);

        // Unknown arguments never echo their value (it could be a misplaced token).
        let bad: Vec<String> = vec!["secret-looking-value".into()];
        let err = parse_serve_args(&bad).unwrap_err();
        assert!(!err.contains("secret-looking-value"), "{err}");
    }

    // ---- scaling, durability and recovery --------------------------------

    fn copy_dir_all(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap().flatten() {
            let from = entry.path();
            let to = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir_all(&from, &to);
            } else {
                fs::copy(&from, &to).unwrap();
            }
        }
    }

    /// Copy the hub data dir while the server is idle. That copy is what a crash leaves
    /// behind: notes + journal up to the last ack, but no final clean snapshot.
    fn crash_copy(hub: &Hub, name: &str) -> PathBuf {
        let root = tmp_dir(name);
        copy_dir_all(&hub.data, &root.join("data"));
        root
    }

    fn journal_records(data: &Path) -> Vec<serde_json::Value> {
        fs::read_to_string(journal_path(data))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn acknowledged_puts_are_journaled_and_replay_after_a_crash() {
        let hub = Hub::start("crash-replay");
        let server = &hub.handle.server;
        // Cross one snapshot boundary so the copy has both a snapshot and later entries.
        let n = SNAPSHOT_EVERY + 7;
        for i in 0..n {
            assert_eq!(server.put_note(&format!("n/{i:04}.md"), format!("body {i}\n").as_bytes()).unwrap(), i + 1);
        }
        assert_eq!(server.stats(), (n, n as usize));
        // The last ack is on disk in the journal, not only in memory.
        let last_seq = journal_records(&hub.data).iter().filter_map(|v| v["seq"].as_u64()).max().unwrap();
        assert_eq!(last_seq, n);
        assert!(server.snapshot_count() >= 1, "the periodic snapshot must have run");

        let copy = crash_copy(&hub, "crash-replay-copy");
        // No clean shutdown on the copy: its state.json is the last periodic snapshot.
        let handle = ServerHandle::start("127.0.0.1:0", &copy.join("data"), TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (n, n as usize));
        let (seq, changes) = handle.server.changes_since(0, true);
        assert_eq!(seq, n);
        assert_eq!(changes.len() as u64, n);
        // Seq continues after recovery without a gap.
        assert_eq!(handle.server.put_note("after.md", b"after\n").unwrap(), n + 1);
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn corrupt_or_missing_state_recovers_from_the_journal() {
        let hub = Hub::start("state-recovery");
        let n = SNAPSHOT_EVERY + 3;
        for i in 0..n {
            hub.handle.server.put_note(&format!("n{i}.md"), format!("v{i}\n").as_bytes()).unwrap();
        }

        // (a) Corrupt state.json: the journal snapshot is still a complete baseline.
        let copy = crash_copy(&hub, "state-corrupt-copy");
        let data = copy.join("data");
        fs::write(state_path(&data), b"{ this is not json").unwrap();
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (n, n as usize));
        assert_eq!(handle.server.note_bytes("n0.md").as_deref(), Some(&b"v0\n"[..]));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);

        // (b) Missing state.json: same replay from the journal snapshot.
        let copy = crash_copy(&hub, "state-missing-copy");
        let data = copy.join("data");
        fs::remove_file(state_path(&data)).unwrap();
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (n, n as usize));
        let last = n - 1;
        let expected = format!("v{last}\n");
        assert_eq!(handle.server.note_bytes(&format!("n{last}.md")).as_deref(), Some(expected.as_bytes()));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn unrecoverable_metadata_is_a_safe_error_not_silent_data_loss() {
        let root = tmp_dir("unrecoverable");
        let data = root.join("data");
        fs::create_dir_all(data.join(META_DIR)).unwrap();
        fs::write(data.join("keep.md"), "K\n").unwrap();
        fs::write(state_path(&data), "{ broken").unwrap();
        let err = ServerHandle::start("127.0.0.1:0", &data, TOKEN).err().unwrap();
        assert!(err.contains("无法恢复"), "{err}");
        assert_eq!(fs::read_to_string(data.join("keep.md")).unwrap(), "K\n", "notes are never deleted");

        // An empty directory with the same broken state can start empty: nothing to lose.
        let empty = root.join("empty");
        fs::create_dir_all(empty.join(META_DIR)).unwrap();
        fs::write(state_path(&empty), "{ broken").unwrap();
        let handle = ServerHandle::start("127.0.0.1:0", &empty, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (0, 0));
        drop(handle);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_torn_journal_tail_is_ignored_but_a_corrupt_middle_is_rejected() {
        let hub = Hub::start("torn-journal");
        for i in 0..5 {
            hub.handle.server.put_note(&format!("n{i}.md"), b"x").unwrap();
        }

        // A crash mid-append leaves a partial last line; that write was never acknowledged.
        let copy = crash_copy(&hub, "torn-tail-copy");
        let data = copy.join("data");
        let mut raw = fs::read(journal_path(&data)).unwrap();
        raw.extend_from_slice(b"{\"kind\":\"entry\",\"seq\":6,\"path\":\"torn");
        fs::write(journal_path(&data), raw).unwrap();
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (5, 5));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);

        // A corrupt line followed by a valid one is not a torn tail: refuse to guess.
        let copy = crash_copy(&hub, "corrupt-middle-copy");
        let data = copy.join("data");
        let mut raw = fs::read_to_string(journal_path(&data)).unwrap();
        raw.push_str("not json\n");
        raw.push_str("{\"kind\":\"entry\",\"seq\":6,\"path\":\"x.md\",\"file\":{\"seq\":6}}\n");
        fs::write(journal_path(&data), raw).unwrap();
        let err = ServerHandle::start("127.0.0.1:0", &data, TOKEN).err().unwrap();
        assert!(err.contains("损坏"), "{err}");
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn a_clean_shutdown_folds_the_journal_into_state_json() {
        let root = tmp_dir("clean-shutdown");
        let data = root.join("data");
        {
            let mut handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
            handle.server.put_note("a.md", b"A\n").unwrap();
            handle.server.put_note("b.md", b"B\n").unwrap();
            handle.stop();
        }
        let store: HubStore = serde_json::from_str(&fs::read_to_string(state_path(&data)).unwrap()).unwrap();
        assert_eq!(store.seq, 2);
        assert!(store.files.contains_key("a.md"));
        let records = journal_records(&data);
        assert_eq!(records.len(), 1, "one baseline snapshot: {records:?}");
        assert_eq!(records[0]["kind"], "snapshot");
        assert_eq!(records[0]["store"]["seq"], 2);
        // Reopening replays nothing and keeps seq/notes.
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (2, 2));
        drop(handle);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn journal_replay_preserves_tombstones_attachments_and_history() {
        let hub = Hub::start("tombstone-replay");
        let server = &hub.handle.server;
        let bytes = png_bytes();
        server.put_note("a.md", b"A\n").unwrap();
        server.put_note("assets/pic.png", &bytes).unwrap();
        server.delete_note("a.md").unwrap();
        assert_eq!(server.stats(), (3, 1));

        let copy = crash_copy(&hub, "tombstone-copy");
        let data = copy.join("data");
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (3, 1));
        let (_, changes) = handle.server.changes_since(0, true);
        let a = changes.iter().find(|c| c.path == "a.md").unwrap();
        assert!(a.deleted);
        assert!(a.content.is_none());
        assert_eq!(handle.server.note_bytes("a.md"), None);
        assert_eq!(handle.server.note_bytes("assets/pic.png").as_deref(), Some(bytes.as_slice()));
        // The delete snapshot keeps the pre-delete content for rollback.
        assert_eq!(fs::read(history_dir(&data, 3).join("a.md")).unwrap(), b"A\n");
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn state_and_note_files_can_diverge_without_losing_data() {
        let hub = Hub::start("diverged");
        hub.handle.server.put_note("a.md", b"A\n").unwrap();
        hub.handle.server.put_note("b.md", b"B\n").unwrap();
        let copy = crash_copy(&hub, "diverged-copy");
        let data = copy.join("data");
        // A tracked note vanished from disk; an untracked note appeared.
        fs::remove_file(data.join("b.md")).unwrap();
        fs::write(data.join("stray.md"), "S\n").unwrap();
        let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
        // The server never panics and never deletes or adopts files on its own.
        assert_eq!(handle.server.note_bytes("a.md").as_deref(), Some(&b"A\n"[..]));
        assert_eq!(handle.server.note_bytes("b.md"), None);
        assert_eq!(fs::read_to_string(data.join("stray.md")).unwrap(), "S\n");
        let (_, changes) = handle.server.changes_since(0, true);
        assert!(changes.iter().all(|c| c.path != "stray.md"));
        // The path can be rewritten; seq keeps moving forward.
        assert_eq!(handle.server.put_note("b.md", b"B2\n").unwrap(), 3);
        assert_eq!(handle.server.note_bytes("b.md").as_deref(), Some(&b"B2\n"[..]));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn history_prune_keeps_exactly_the_newest_window() {
        let hub = Hub::start("history-prune");
        let n = HISTORY_KEEP + 5;
        for i in 0..n {
            hub.handle.server.put_note(&format!("h{i}.md"), b"x").unwrap();
        }
        let mut dirs: Vec<u64> = fs::read_dir(hub.data.join(META_DIR).join(HISTORY_DIR))
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok()))
            .collect();
        dirs.sort_unstable();
        assert_eq!(dirs.len() as u64, HISTORY_KEEP);
        assert_eq!(dirs.first().copied(), Some(6), "205 - 200 + 1");
        assert_eq!(dirs.last().copied(), Some(n));
        // The dropped snapshot is really gone; a kept one still has event + content.
        assert!(!history_dir(&hub.data, 5).exists());
        assert!(history_dir(&hub.data, 6).join("event.json").exists());
        assert!(history_dir(&hub.data, 6).join("h5.md").exists());
    }

    #[test]
    fn concurrent_puts_get_unique_seqs_and_replay_exactly() {
        let hub = Hub::start("concurrent");
        let server = Arc::clone(&hub.handle.server);
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let server = Arc::clone(&server);
                std::thread::spawn(move || {
                    (0..25)
                        .map(|i| {
                            server.put_note(&format!("t{t}/n{i:02}.md"), format!("t{t}-{i}\n").as_bytes()).unwrap()
                        })
                        .collect::<Vec<u64>>()
                })
            })
            .collect();
        let mut all: Vec<u64> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        all.sort_unstable();
        assert_eq!(all, (1..=200).collect::<Vec<_>>());
        assert_eq!(hub.handle.server.stats(), (200, 200));

        let copy = crash_copy(&hub, "concurrent-copy");
        let handle = ServerHandle::start("127.0.0.1:0", &copy.join("data"), TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (200, 200));
        let (seq, changes) = handle.server.changes_since(0, true);
        assert_eq!(seq, 200);
        assert_eq!(changes.len(), 200);
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    #[test]
    fn first_push_of_500_notes_is_correct_and_snapshot_bounded() {
        let hub = Hub::start("bulk-500");
        let root = tmp_dir("bulk-500-vault");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        for i in 0..500 {
            write(&vault, &format!("notes/{i:04}.md"), &format!("# {i}\n\nbody {i}\n"));
        }
        let mut manifest = SyncManifest::default();
        let r = sync_hub_vault(&vault, &hub.cfg(), &mut manifest, "20261220-000000").unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, 500, "{r:?}");
        assert_eq!(r.skipped, 500, "own writes come back as skips: {r:?}");
        assert_eq!(manifest.hub_seq, 500);
        assert_eq!(hub.handle.server.stats(), (500, 500));
        // The whole point: state is not rewritten once per note (500 / 256 = 1).
        let snaps = hub.handle.server.snapshot_count();
        assert!(snaps <= 2, "too many full state snapshots: {snaps}");

        let d = hub.client().delta(0).unwrap();
        assert_eq!(d.seq, 500);
        assert_eq!(d.changes.len(), 500);
        assert_eq!(d.changes[0].path, "notes/0000.md");
        assert_eq!(d.changes[0].content.as_deref(), Some("# 0\n\nbody 0\n"));
        assert_eq!(d.changes[499].seq, 500);

        let copy = crash_copy(&hub, "bulk-500-copy");
        let handle = ServerHandle::start("127.0.0.1:0", &copy.join("data"), TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (500, 500));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanity_2000_direct_puts_and_restart() {
        let hub = Hub::start("bulk-2000");
        let server = &hub.handle.server;
        for i in 0..2000u64 {
            assert_eq!(server.put_note(&format!("n/{i:04}.md"), format!("n{i}\n").as_bytes()).unwrap(), i + 1);
        }
        assert_eq!(server.stats(), (2000, 2000));
        let snaps = server.snapshot_count();
        assert!(snaps <= 2000 / SNAPSHOT_EVERY + 2, "too many full state snapshots: {snaps}");
        let (seq, changes) = server.changes_since(0, true);
        assert_eq!(seq, 2000);
        assert_eq!(changes.len(), 2000);
        assert_eq!((changes[0].seq, changes[1999].seq), (1, 2000));

        let copy = crash_copy(&hub, "bulk-2000-copy");
        let handle = ServerHandle::start("127.0.0.1:0", &copy.join("data"), TOKEN).unwrap();
        assert_eq!(handle.server.stats(), (2000, 2000));
        drop(handle);
        let _ = fs::remove_dir_all(&copy);
    }

    /// Timing harness for `docs/PERF-v0.3.5-hub.md` (not a correctness gate):
    /// `cargo test --bin runenote bench_hub_first_push -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_hub_first_push() {
        for n in [500usize, 2000] {
            let root = tmp_dir(&format!("bench-hub-{n}"));
            let vault = root.join("vault");
            fs::create_dir_all(&vault).unwrap();
            for i in 0..n {
                write(&vault, &format!("notes/{i:04}.md"), &format!("# {i}\n\n{}", "x".repeat(200)));
            }
            let data = root.join("data");
            let handle = ServerHandle::start("127.0.0.1:0", &data, TOKEN).unwrap();
            let mut cfg = SyncConfig::default();
            cfg.enabled = true;
            cfg.hub_url = handle.url();
            cfg.hub_token = TOKEN.into();
            let mut manifest = SyncManifest::default();
            let started = Instant::now();
            let r = sync_hub_vault(&vault, &cfg, &mut manifest, "20261220-000000").unwrap();
            let ms = started.elapsed().as_millis();
            eprintln!(
                "hub-first-push notes={n} ms={ms} uploaded={} skipped={} snapshots={}",
                r.uploaded,
                r.skipped,
                handle.server.snapshot_count()
            );
            assert_eq!(r.uploaded, n);
            assert!(r.errors.is_empty(), "{r:?}");
            drop(handle);
            let _ = fs::remove_dir_all(&root);
        }
    }
}
