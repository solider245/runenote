//! Local, derived embedding index for semantic note ranking, plus an optional
//! OpenAI-compatible `/embeddings` client.
//!
//! The index is a cache, never a source of truth: it lives outside the vault in
//! `app_dir/ai-index/<vault-key>/` and can always be rebuilt from the notes.
//! Nothing here touches [`crate::state::AppState`] or `ai_config`; the endpoint,
//! model and key are passed in by the caller.
//!
//! # Disk format (version 1)
//!
//! Two files in the index directory, both written atomically (temp file + rename,
//! mode `0600` on Unix):
//!
//! * `manifest.json`:
//!   ```json
//!   {
//!     "version": 1,
//!     "model": "qwen3-embedding-8b",
//!     "dim": 4096,
//!     "generation": 8123456789012345678,
//!     "entries": [
//!       { "rel": "notes/a.md", "sha256": "…", "offset": 0, "updated": 1766000000 }
//!     ]
//!   }
//!   ```
//!   `offset` is the element offset of the vector inside `vectors.bin`
//!   (`entry i` starts at `i * dim`), `updated` is seconds since the Unix epoch.
//! * `vectors.bin`: a 32-byte header followed by `count * dim` little-endian
//!   `f32` values:
//!   ```
//!   0..8   magic "RNEMB01\n"
//!   8..12  u32 version
//!   12..20 u64 generation
//!   20..24 u32 dim
//!   24..32 u64 count
//!   32..    count * dim * 4 bytes of f32 LE
//!   ```
//!
//! The shared `generation` pairs the two files: if a crash leaves a new
//! `vectors.bin` next to an old `manifest.json` (or vice versa), loading detects
//! the mismatch, reports it in [`IndexStatus::Damaged`] and falls back to an
//! empty index instead of returning wrong vectors. Truncated files, bad JSON,
//! unknown versions and inconsistent dimensions are handled the same way; no
//! corrupt input can panic the loader.

// Wave 1: the state/UI integration lands in Wave 2, so outside tests this
// module's API has no caller yet. Tests exercise all of it; drop this once it
// is wired up.
#![cfg_attr(not(test), allow(dead_code))]

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::ai::{agent_with_timeouts, truncate_chars};

/// Manifest/vector-file format version understood by this module.
pub const INDEX_VERSION: u32 = 1;
/// File name of the JSON manifest inside the index directory.
pub const MANIFEST_FILE: &str = "manifest.json";
/// File name of the packed vectors inside the index directory.
pub const VECTORS_FILE: &str = "vectors.bin";
/// Default number of semantic hits returned by [`EmbedIndex::search`].
pub const DEFAULT_TOP_K: usize = 5;
/// Header length of `vectors.bin` (see the module docs).
pub const VECTOR_HEADER_LEN: usize = 32;
/// Magic bytes at the start of `vectors.bin`.
const VECTOR_MAGIC: &[u8; 8] = b"RNEMB01\n";

/// Connect timeout for embedding requests.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Read timeout for embedding requests (a batch can take a while).
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// Write timeout for embedding requests.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// One indexed note: its vault-relative path, the text hash it was embedded
/// from, the vector dimension and the vector itself.
#[derive(Clone, Debug, PartialEq)]
pub struct EmbedEntry {
    pub rel: String,
    pub sha256: String,
    pub dim: usize,
    pub vector: Vec<f32>,
}

/// One semantic hit: the note path and its cosine similarity to the query.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub rel: String,
    pub score: f32,
}

/// What loading the index directory found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    /// No index on disk yet (fresh vault or cleared cache).
    Missing,
    /// Both files loaded and validated.
    Loaded,
    /// The files were unusable; the in-memory index is empty and `0` is the
    /// human-readable (Chinese) explanation. Saving overwrites the bad files.
    Damaged(String),
}

/// A note offered to an incremental update. `sha256` is the caller's hash of
/// `text`; unchanged hashes are skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteText {
    pub rel: String,
    pub sha256: String,
    pub text: String,
}

impl NoteText {
    pub fn new(rel: impl Into<String>, sha256: impl Into<String>, text: impl Into<String>) -> Self {
        Self { rel: rel.into(), sha256: sha256.into(), text: text.into() }
    }
}

/// One note that could not be embedded. The rest of the batch still runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedFailure {
    pub rel: String,
    pub error: String,
}

/// Outcome of one incremental update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateReport {
    /// Notes that had no entry before.
    pub added: usize,
    /// Notes whose hash changed and were re-embedded.
    pub updated: usize,
    /// Notes whose hash matched the existing entry (no request made).
    pub unchanged: usize,
    /// Entries dropped because their note is no longer in the input.
    pub removed: usize,
    /// Successful embedding requests.
    pub embedded: usize,
    /// Per-note failures; the affected note keeps its old vector when it had one.
    pub failures: Vec<EmbedFailure>,
}

impl UpdateReport {
    /// Requests actually sent to the embedder (successes + failures).
    pub fn requested(&self) -> usize {
        self.embedded + self.failures.len()
    }

    /// One-line Chinese summary for a toast/log line.
    pub fn summary(&self) -> String {
        let mut line = format!(
            "embedding 索引更新：新增 {}，更新 {}，未变 {}，删除 {}，请求 {}",
            self.added,
            self.updated,
            self.unchanged,
            self.removed,
            self.requested()
        );
        if !self.failures.is_empty() {
            line.push_str(&format!("，失败 {}", self.failures.len()));
        }
        line
    }
}

/// Outcome of [`EmbedIndex::update_capped`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CappedUpdate {
    /// Added / updated / unchanged / failures and the requests they took.
    pub report: UpdateReport,
    /// A checkpoint or final save failed; the loop stopped there.
    pub save_error: Option<String>,
    /// The request limit stopped the run while notes were still pending.
    pub limit_reached: bool,
    /// Too many failures in a row stopped the run.
    pub stopped_after_failures: bool,
}

// ---------------------------------------------------------------------------
// EmbedIndex: the on-disk index
// ---------------------------------------------------------------------------

/// A loaded embedding index. Construct with [`EmbedIndex::open`] (reads the
/// directory; never fails) and persist with [`EmbedIndex::save`].
pub struct EmbedIndex {
    dir: PathBuf,
    model: String,
    dim: usize,
    entries: Vec<EmbedEntry>,
    /// `rel` -> position in `entries`, so [`EmbedIndex::entry`] is O(1) even on
    /// an 8k-note index. Kept in sync on every mutation of `entries`.
    by_rel: HashMap<String, usize>,
    /// Per-entry `updated` timestamps preserved across unchanged entries.
    updated: HashMap<String, u64>,
    status: IndexStatus,
}

impl EmbedIndex {
    /// Open `dir` (normally `app_dir/ai-index/<vault-key>/`). A missing
    /// directory yields an empty index with [`IndexStatus::Missing`]; corrupt
    /// files yield an empty index with [`IndexStatus::Damaged`] instead of an
    /// error or a panic.
    pub fn open(dir: impl Into<PathBuf>) -> Self {
        let mut index = Self {
            dir: dir.into(),
            model: String::new(),
            dim: 0,
            entries: Vec::new(),
            by_rel: HashMap::new(),
            updated: HashMap::new(),
            status: IndexStatus::Missing,
        };
        index.load_from_disk();
        index
    }

    fn load_from_disk(&mut self) {
        self.entries.clear();
        self.by_rel.clear();
        self.updated.clear();
        self.dim = 0;
        let manifest_path = self.dir.join(MANIFEST_FILE);
        let vectors_path = self.dir.join(VECTORS_FILE);
        if !manifest_path.exists() && !vectors_path.exists() {
            self.status = IndexStatus::Missing;
            return;
        }
        let manifest_bytes = match fs::read(&manifest_path) {
            Ok(bytes) => bytes,
            Err(e) => return self.damage(format!("无法读取 manifest.json：{e}")),
        };
        let manifest: Manifest = match serde_json::from_slice(&manifest_bytes) {
            Ok(m) => m,
            Err(e) => return self.damage(format!("manifest.json 解析失败：{e}")),
        };
        self.model = manifest.model.clone();
        if manifest.version != INDEX_VERSION {
            return self.damage(format!(
                "版本不符：manifest 版本 {}，当前支持 {}",
                manifest.version, INDEX_VERSION
            ));
        }
        let vector_bytes = match fs::read(&vectors_path) {
            Ok(bytes) => bytes,
            Err(e) => return self.damage(format!("无法读取 vectors.bin：{e}")),
        };
        let vectors = match decode_vectors(&vector_bytes) {
            Ok(v) => v,
            Err(e) => return self.damage(e),
        };
        if manifest.dim != vectors.dim {
            return self.damage(format!(
                "manifest 维度 {} 与 vectors.bin 维度 {} 不一致",
                manifest.dim, vectors.dim
            ));
        }
        if manifest.generation != vectors.generation {
            return self.damage(
                "manifest 与 vectors.bin 的 generation 不一致（上次写入可能中断）".to_string(),
            );
        }
        if manifest.entries.len() != vectors.count {
            return self.damage(format!(
                "manifest 条目数 {} 与 vectors.bin 条目数 {} 不一致",
                manifest.entries.len(),
                vectors.count
            ));
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut entries = Vec::with_capacity(manifest.entries.len());
        let mut by_rel = HashMap::with_capacity(manifest.entries.len());
        let mut updated = HashMap::with_capacity(manifest.entries.len());
        for (i, item) in manifest.entries.into_iter().enumerate() {
            if !seen.insert(item.rel.clone()) {
                return self.damage(format!("manifest 含重复条目：{}", item.rel));
            }
            let expected_offset = match i.checked_mul(vectors.dim) {
                Some(offset) => offset,
                None => return self.damage("向量偏移溢出".to_string()),
            };
            if item.offset != expected_offset {
                return self.damage(format!(
                    "条目 {} 的向量偏移 {} 不连续（期望 {}）",
                    item.rel, item.offset, expected_offset
                ));
            }
            let end = match item.offset.checked_add(vectors.dim) {
                Some(end) => end,
                None => return self.damage("向量偏移溢出".to_string()),
            };
            let vector = match vectors.data.get(item.offset..end) {
                Some(v) => v.to_vec(),
                None => return self.damage(format!("条目 {} 的向量越界", item.rel)),
            };
            updated.insert(item.rel.clone(), item.updated);
            by_rel.insert(item.rel.clone(), entries.len());
            entries.push(EmbedEntry { rel: item.rel, sha256: item.sha256, dim: vectors.dim, vector });
        }
        self.dim = vectors.dim;
        self.entries = entries;
        self.by_rel = by_rel;
        self.updated = updated;
        self.status = IndexStatus::Loaded;
    }

    /// Mark the index as damaged: empty it and keep the Chinese explanation.
    fn damage(&mut self, message: impl Into<String>) {
        self.entries.clear();
        self.by_rel.clear();
        self.updated.clear();
        self.dim = 0;
        self.status =
            IndexStatus::Damaged(format!("embedding 索引损坏：{}，已安全回退为空索引", message.into()));
    }

    /// Index directory (the caller-supplied `app_dir/ai-index/<vault-key>/`).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Result of the last load (or the last successful save).
    pub fn status(&self) -> &IndexStatus {
        &self.status
    }

    /// Embedding model recorded in the manifest (empty when unknown).
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Vector dimension of the current entries (0 for an empty index).
    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[EmbedEntry] {
        &self.entries
    }

    /// The entry for `rel`, if indexed (O(1) through the `by_rel` index).
    pub fn entry(&self, rel: &str) -> Option<&EmbedEntry> {
        self.by_rel.get(rel).and_then(|&idx| self.entries.get(idx))
    }

    /// Adopt `model`, clearing the index when it changes an already known one:
    /// vectors from different models are not comparable. Returns whether the
    /// index was reset. An empty model is ignored; an unknown (empty) model is
    /// adopted without discarding data.
    pub fn ensure_model(&mut self, model: &str) -> bool {
        let model = model.trim();
        if model.is_empty() || self.model == model {
            return false;
        }
        let reset = !self.model.is_empty();
        self.model = model.to_string();
        if reset {
            self.entries.clear();
            self.by_rel.clear();
            self.updated.clear();
            self.dim = 0;
        }
        reset
    }

    /// Drop all in-memory entries (the model name is kept). The files on disk
    /// change only on the next [`EmbedIndex::save`].
    pub fn reset(&mut self) {
        self.entries.clear();
        self.by_rel.clear();
        self.updated.clear();
        self.dim = 0;
    }

    /// Atomically rewrite `manifest.json` + `vectors.bin` (0600 on Unix).
    pub fn save(&mut self) -> Result<(), String> {
        let generation = new_generation();
        let vector_bytes = encode_vectors(generation, self.dim, &self.entries)?;
        let now = now_epoch();
        let manifest = Manifest {
            version: INDEX_VERSION,
            model: self.model.clone(),
            dim: self.dim,
            generation,
            entries: self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| ManifestEntry {
                    rel: e.rel.clone(),
                    sha256: e.sha256.clone(),
                    // `encode_vectors` already proved `len * dim` fits in memory.
                    offset: i * self.dim,
                    updated: self.updated.get(&e.rel).copied().unwrap_or(now),
                })
                .collect(),
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("序列化 manifest 失败：{e}"))?;
        fs::create_dir_all(&self.dir).map_err(|e| format!("创建索引目录失败：{e}"))?;
        #[cfg(unix)]
        set_dir_mode(&self.dir);
        write_atomic(&self.dir.join(VECTORS_FILE), &vector_bytes)?;
        write_atomic(&self.dir.join(MANIFEST_FILE), &manifest_bytes)?;
        self.status = IndexStatus::Loaded;
        Ok(())
    }

    /// Incremental update against an embedder callback.
    ///
    /// * unchanged `(rel, sha256)` pairs are kept without a request;
    /// * new or changed hashes call `embed(text)`;
    /// * entries whose `rel` is absent from `notes` are removed;
    /// * a failed request is recorded in [`UpdateReport::failures`] and the
    ///   previous entry (if any) is kept so the index stays usable;
    /// * a returned vector must match the index dimension (the first success
    ///   fixes it), otherwise it is rejected as a failure.
    ///
    /// Duplicate `rel` values in `notes` keep the first occurrence.
    pub fn update(
        &mut self,
        notes: &[NoteText],
        embed: &mut dyn FnMut(&str) -> Result<Vec<f32>, String>,
    ) -> UpdateReport {
        let old_entries = std::mem::take(&mut self.entries);
        let old_updated = std::mem::take(&mut self.updated);
        let mut by_rel: HashMap<String, EmbedEntry> = HashMap::with_capacity(old_entries.len());
        for entry in old_entries {
            by_rel.insert(entry.rel.clone(), entry);
        }
        let mut seen: HashSet<String> = HashSet::with_capacity(notes.len());
        let mut entries = Vec::with_capacity(notes.len());
        let mut updated = HashMap::with_capacity(notes.len());
        let mut report = UpdateReport::default();
        let now = now_epoch();
        for note in notes {
            if !seen.insert(note.rel.clone()) {
                continue;
            }
            let old = by_rel.remove(&note.rel);
            let unchanged = old
                .as_ref()
                .is_some_and(|e| e.sha256 == note.sha256 && !e.vector.is_empty());
            if unchanged {
                report.unchanged += 1;
                if let Some(t) = old_updated.get(&note.rel) {
                    updated.insert(note.rel.clone(), *t);
                }
                if let Some(entry) = old {
                    entries.push(entry);
                }
                continue;
            }
            let was_update = old.is_some();
            let result = match embed(&note.text) {
                Ok(vector) if vector.is_empty() => Err("embedding 返回空向量".to_string()),
                Ok(vector) if self.dim != 0 && vector.len() != self.dim => Err(format!(
                    "embedding 维度不一致：索引为 {}，返回 {}",
                    self.dim,
                    vector.len()
                )),
                Ok(vector) => Ok(vector),
                Err(e) => Err(e),
            };
            match result {
                Ok(vector) => {
                    if self.dim == 0 {
                        self.dim = vector.len();
                    }
                    updated.insert(note.rel.clone(), now);
                    entries.push(EmbedEntry {
                        rel: note.rel.clone(),
                        sha256: note.sha256.clone(),
                        dim: vector.len(),
                        vector,
                    });
                    report.embedded += 1;
                    if was_update {
                        report.updated += 1;
                    } else {
                        report.added += 1;
                    }
                }
                Err(error) => {
                    report.failures.push(EmbedFailure { rel: note.rel.clone(), error });
                    if let Some(entry) = old {
                        if let Some(t) = old_updated.get(&note.rel) {
                            updated.insert(note.rel.clone(), *t);
                        }
                        entries.push(entry);
                    }
                }
            }
        }
        report.removed = by_rel.len();
        self.entries = entries;
        self.by_rel = self
            .entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| (entry.rel.clone(), idx))
            .collect();
        self.updated = updated;
        if self.entries.is_empty() {
            self.dim = 0;
        }
        report
    }

    /// Limited, checkpointed variant of [`EmbedIndex::update`] for the
    /// `embed-index` CLI.
    ///
    /// Differences from [`EmbedIndex::update`]:
    ///
    /// * at most `limit` requests are attempted (`None` = no cap); failures
    ///   count against the limit too;
    /// * entries whose note is absent from `notes` are **kept** (a partial run
    ///   must not drop the rest of the index);
    /// * the index is saved after every `checkpoint` successes and once more
    ///   for the tail, so an interrupted run keeps what it already paid for;
    /// * `max_consecutive_failures` failures in a row stop the run (`0`
    ///   disables), so a broken endpoint cannot burn the whole quota.
    ///
    /// Unchanged `(rel, sha256)` pairs never call `embed`.
    pub fn update_capped(
        &mut self,
        notes: &[NoteText],
        limit: Option<usize>,
        checkpoint: usize,
        max_consecutive_failures: usize,
        embed: &mut dyn FnMut(&str) -> Result<Vec<f32>, String>,
    ) -> CappedUpdate {
        let checkpoint = checkpoint.max(1);
        let mut out = CappedUpdate::default();
        let mut attempted = 0usize;
        let mut unsaved = 0usize;
        let mut failures_in_a_row = 0usize;
        let mut seen: HashSet<&str> = HashSet::with_capacity(notes.len());
        for note in notes {
            if !seen.insert(note.rel.as_str()) {
                continue;
            }
            let existing = self.entry(&note.rel);
            let unchanged = existing.is_some_and(|e| e.sha256 == note.sha256 && !e.vector.is_empty());
            let had_entry = existing.is_some();
            if unchanged {
                out.report.unchanged += 1;
                continue;
            }
            if limit.is_some_and(|limit| attempted >= limit) {
                out.limit_reached = true;
                break;
            }
            attempted += 1;
            let result = match embed(&note.text) {
                Ok(vector) if vector.is_empty() => Err("embedding 返回空向量".to_string()),
                Ok(vector) if self.dim != 0 && vector.len() != self.dim => Err(format!(
                    "embedding 维度不一致：索引为 {}，返回 {}",
                    self.dim,
                    vector.len()
                )),
                Ok(vector) => Ok(vector),
                Err(e) => Err(e),
            };
            match result {
                Ok(vector) => {
                    failures_in_a_row = 0;
                    if self.dim == 0 {
                        self.dim = vector.len();
                    }
                    self.upsert(EmbedEntry {
                        rel: note.rel.clone(),
                        sha256: note.sha256.clone(),
                        dim: vector.len(),
                        vector,
                    });
                    self.updated.insert(note.rel.clone(), now_epoch());
                    out.report.embedded += 1;
                    if had_entry {
                        out.report.updated += 1;
                    } else {
                        out.report.added += 1;
                    }
                    unsaved += 1;
                    if unsaved >= checkpoint {
                        if let Err(error) = self.save() {
                            out.save_error = Some(error);
                            break;
                        }
                        unsaved = 0;
                    }
                }
                Err(error) => {
                    failures_in_a_row += 1;
                    out.report.failures.push(EmbedFailure { rel: note.rel.clone(), error });
                    if max_consecutive_failures > 0
                        && failures_in_a_row >= max_consecutive_failures
                    {
                        out.stopped_after_failures = true;
                        break;
                    }
                }
            }
        }
        if out.save_error.is_none() && unsaved > 0
            && let Err(error) = self.save()
        {
            out.save_error = Some(error);
        }
        out
    }

    /// Replace the entry for `entry.rel` or append it, keeping `by_rel` in sync.
    fn upsert(&mut self, entry: EmbedEntry) {
        match self.by_rel.get(&entry.rel) {
            Some(&position) => self.entries[position] = entry,
            None => {
                self.by_rel.insert(entry.rel.clone(), self.entries.len());
                self.entries.push(entry);
            }
        }
    }

    /// [`EmbedIndex::update`] driven by the HTTP client. Changing the client's
    /// model (vs. the manifest) rebuilds the index from scratch.
    pub fn update_with_http(
        &mut self,
        notes: &[NoteText],
        client: &EmbeddingClient,
    ) -> UpdateReport {
        self.ensure_model(client.model());
        self.update(notes, &mut |text| client.embed(text))
    }

    /// Cosine top-k with [`DEFAULT_TOP_K`].
    pub fn search(&self, query: &[f32]) -> Vec<SearchHit> {
        self.search_top_k(query, DEFAULT_TOP_K)
    }

    /// Cosine top-k, best first (ties by `rel`). Entries whose dimension does
    /// not match the query, zero vectors and non-finite scores are skipped, so
    /// NaN input yields no hits instead of a panic.
    ///
    /// Keeps only the best `top_k` candidates in a bounded heap (O(N log k)),
    /// borrowing each `rel` while scanning and cloning it only for the hits
    /// that survive. The returned order is exactly the old full-sort order:
    /// score descending, then `rel` ascending.
    pub fn search_top_k(&self, query: &[f32], top_k: usize) -> Vec<SearchHit> {
        if top_k == 0 || query.is_empty() {
            return Vec::new();
        }
        // The query norm is the same for every entry: accumulate it once, in
        // the same order as the old per-entry loop, so scores stay bit-equal.
        let mut query_norm = 0.0f32;
        for &y in query {
            query_norm += y * y;
        }
        if !(query_norm > 0.0) {
            return Vec::new();
        }
        // Min-heap of the kept hits (via `Reverse`): its root is the current
        // worst kept hit, so a better candidate replaces it in O(log k).
        let mut heap: BinaryHeap<Reverse<Ranked<'_>>> =
            BinaryHeap::with_capacity(top_k.min(self.entries.len()) + 1);
        for entry in &self.entries {
            if entry.vector.len() != query.len() {
                continue;
            }
            let Some(score) = cosine_with_query_norm(&entry.vector, query, query_norm) else {
                continue;
            };
            let candidate = Ranked { score, rel: &entry.rel };
            if heap.len() < top_k {
                heap.push(Reverse(candidate));
            } else if let Some(Reverse(worst)) = heap.peek()
                && candidate > *worst
            {
                heap.pop();
                heap.push(Reverse(candidate));
            }
        }
        let mut hits: Vec<SearchHit> = heap
            .into_iter()
            .map(|Reverse(ranked)| SearchHit {
                rel: ranked.rel.to_string(),
                score: ranked.score,
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.rel.cmp(&b.rel))
        });
        hits
    }
}

/// A candidate ordered by rank: greater means better (higher score, then the
/// smaller `rel`), matching the final sort's tie-break.
#[derive(Clone, Copy, Debug)]
struct Ranked<'a> {
    score: f32,
    rel: &'a str,
}

impl PartialEq for Ranked<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for Ranked<'_> {}

impl PartialOrd for Ranked<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ranked<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Scores are finite (cosine filters non-finite), so `partial_cmp` is a
        // total order here; the fallback mirrors the old sort exactly.
        self.score
            .partial_cmp(&other.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| other.rel.cmp(self.rel))
    }
}

/// Cosine similarity with the query norm precomputed, `None` for
/// zero-length/zero-norm/non-finite input. The dot product and `a`'s norm are
/// accumulated in the same order as [`cosine`], so scores are bit-identical.
fn cosine_with_query_norm(a: &[f32], b: &[f32], norm_b: f32) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut dot = 0.0f32;
    let mut norm_a = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        norm_a += x * x;
    }
    if !(norm_a > 0.0) || !(norm_b > 0.0) {
        return None;
    }
    let score = dot / (norm_a.sqrt() * norm_b.sqrt());
    score.is_finite().then_some(score)
}

/// Cosine similarity, `None` for zero-length/zero-norm/non-finite input.
#[cfg(test)]
fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut norm_b = 0.0f32;
    for &y in b {
        norm_b += y * y;
    }
    cosine_with_query_norm(a, b, norm_b)
}

// ---------------------------------------------------------------------------
// Manifest / vector file encoding
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    #[serde(default)]
    model: String,
    #[serde(default)]
    dim: usize,
    #[serde(default)]
    generation: u64,
    #[serde(default)]
    entries: Vec<ManifestEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ManifestEntry {
    rel: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    updated: u64,
}

struct VectorFile {
    generation: u64,
    dim: usize,
    count: usize,
    data: Vec<f32>,
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    let slice = bytes
        .get(at..at + 4)
        .ok_or_else(|| "vectors.bin 头部被截断".to_string())?;
    let arr: [u8; 4] = slice.try_into().map_err(|_| "vectors.bin 头部被截断".to_string())?;
    Ok(u32::from_le_bytes(arr))
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, String> {
    let slice = bytes
        .get(at..at + 8)
        .ok_or_else(|| "vectors.bin 头部被截断".to_string())?;
    let arr: [u8; 8] = slice.try_into().map_err(|_| "vectors.bin 头部被截断".to_string())?;
    Ok(u64::from_le_bytes(arr))
}

fn decode_vectors(bytes: &[u8]) -> Result<VectorFile, String> {
    if bytes.len() < VECTOR_HEADER_LEN {
        return Err(format!(
            "vectors.bin 被截断：只有 {} 字节，头部需要 {VECTOR_HEADER_LEN} 字节",
            bytes.len()
        ));
    }
    if !bytes.starts_with(VECTOR_MAGIC) {
        return Err("vectors.bin 魔数不符（不是本程序的索引文件）".to_string());
    }
    let version = read_u32(bytes, 8)?;
    if version != INDEX_VERSION {
        return Err(format!("vectors.bin 版本不符：{version}，当前支持 {INDEX_VERSION}"));
    }
    let generation = read_u64(bytes, 12)?;
    let dim = read_u32(bytes, 20)? as usize;
    let count = read_u64(bytes, 24)?;
    let count = usize::try_from(count).map_err(|_| "vectors.bin 条目数超出平台范围".to_string())?;
    let elements = dim
        .checked_mul(count)
        .ok_or_else(|| "vectors.bin 头部数值溢出".to_string())?;
    let expected = elements
        .checked_mul(4)
        .and_then(|n| n.checked_add(VECTOR_HEADER_LEN))
        .ok_or_else(|| "vectors.bin 头部数值溢出".to_string())?;
    if bytes.len() != expected {
        return Err(format!(
            "vectors.bin 长度不符：期望 {expected} 字节，实际 {} 字节（截断或尾部多余）",
            bytes.len()
        ));
    }
    if count > 0 && dim == 0 {
        return Err("vectors.bin 有条目但维度为 0".to_string());
    }
    let mut data = Vec::with_capacity(elements);
    for chunk in bytes[VECTOR_HEADER_LEN..].chunks_exact(4) {
        let arr: [u8; 4] = chunk
            .try_into()
            .map_err(|_| "vectors.bin 向量数据被截断".to_string())?;
        data.push(f32::from_le_bytes(arr));
    }
    Ok(VectorFile { generation, dim, count, data })
}

fn encode_vectors(generation: u64, dim: usize, entries: &[EmbedEntry]) -> Result<Vec<u8>, String> {
    let dim_u32 = u32::try_from(dim).map_err(|_| format!("向量维度 {dim} 超出 u32 范围"))?;
    let total = dim
        .checked_mul(entries.len())
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(VECTOR_HEADER_LEN))
        .ok_or_else(|| "索引过大，长度溢出".to_string())?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(VECTOR_MAGIC);
    out.extend_from_slice(&INDEX_VERSION.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&dim_u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for entry in entries {
        if entry.vector.len() != dim {
            return Err(format!(
                "内部状态不一致：{} 的向量维度 {} != 索引维度 {dim}",
                entry.rel,
                entry.vector.len()
            ));
        }
        for value in &entry.vector {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Private atomic writes
// ---------------------------------------------------------------------------

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_epoch() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Unique-ish id written into both files so a half-finished save is detected.
fn new_generation() -> u64 {
    let nanos =
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let generation = nanos ^ (std::process::id() as u64).rotate_left(32);
    if generation == 0 { 1 } else { generation }
}

#[cfg(unix)]
fn set_dir_mode(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(dir) {
        let mut permissions = meta.permissions();
        if permissions.mode() & 0o777 != 0o700 {
            permissions.set_mode(0o700);
            let _ = fs::set_permissions(dir, permissions);
        }
    }
}

/// Temp file + rename, files created `0600` on Unix. Index data is derived and
/// rebuildable, so a failed write only loses the cache.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".embed-tmp-{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        if path.exists() {
            // Windows rename refuses an existing destination; the index is a
            // rebuildable cache, so a non-atomic replace is acceptable there.
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入 {} 失败：{e}", path.display()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// EmbeddingClient: optional OpenAI-compatible HTTP client
// ---------------------------------------------------------------------------

/// `POST {base_url}/embeddings` client. The API key is never logged: the
/// `Debug` impl only says whether one is configured.
pub struct EmbeddingClient {
    base_url: String,
    api_key: String,
    model: String,
    agent: ureq::Agent,
}

impl fmt::Debug for EmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = if self.api_key.is_empty() { "<未配置>" } else { "<已配置>" };
        f.debug_struct("EmbeddingClient")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &key)
            .finish()
    }
}

impl EmbeddingClient {
    /// Client with the module's default timeouts.
    pub fn new(base_url: &str, api_key: &str, model: &str) -> Self {
        Self::with_agent(
            base_url,
            api_key,
            model,
            agent_with_timeouts(CONNECT_TIMEOUT, READ_TIMEOUT, WRITE_TIMEOUT),
        )
    }

    /// [`EmbeddingClient::new`] with an explicit agent (tests inject timeouts).
    pub fn with_agent(base_url: &str, api_key: &str, model: &str, agent: ureq::Agent) -> Self {
        Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            api_key: api_key.trim().to_string(),
            model: model.trim().to_string(),
            agent,
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Embed one text. An empty key sends no `Authorization` header (local
    /// gateways often ignore auth); the key is never included in errors.
    pub fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        if self.base_url.is_empty() {
            return Err("未配置 Embedding Base URL：请先在设置里填写地址。".to_string());
        }
        if self.model.is_empty() {
            return Err("未配置 Embedding 模型名：请先在设置里填写模型。".to_string());
        }
        let url = format!("{}/embeddings", self.base_url);
        let payload = build_embedding_request(&self.model, text).to_string();
        let mut request = self
            .agent
            .post(&url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json");
        if !self.api_key.is_empty() {
            request = request.set("Authorization", &format!("Bearer {}", self.api_key));
        }
        let response = match request.send_string(&payload) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => {
                let body = response.into_string().unwrap_or_default();
                return Err(redact_key(&friendly_http_error(code, &body), &self.api_key));
            }
            Err(e) => return Err(friendly_transport_error(&e.to_string())),
        };
        let body = response
            .into_string()
            .map_err(|e| format!("读取 Embedding 响应失败：{e}"))?;
        parse_embedding_response(&body).map_err(|e| redact_key(&e, &self.api_key))
    }
}

/// Request body for `POST {base_url}/embeddings` (OpenAI-compatible).
pub fn build_embedding_request(model: &str, text: &str) -> serde_json::Value {
    serde_json::json!({ "model": model, "input": text })
}

/// Parse `{ "data": [ { "embedding": [ … ] } ] }`; rejects empty/non-numeric
/// vectors and surfaces an `error` object in Chinese.
pub fn parse_embedding_response(body: &str) -> Result<Vec<f32>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("Embedding 响应不是 JSON：{e}"))?;
    if let Some(error) = value.get("error") {
        let text = error
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string());
        return Err(format!("Embedding 服务返回错误：{}", truncate_chars(&text, 200)));
    }
    let data = value
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| "Embedding 响应缺少 data 数组".to_string())?;
    let first = data.first().ok_or_else(|| "Embedding 响应 data 为空".to_string())?;
    let embedding = first
        .get("embedding")
        .and_then(|e| e.as_array())
        .ok_or_else(|| "Embedding 响应缺少 data[0].embedding".to_string())?;
    if embedding.is_empty() {
        return Err("Embedding 响应返回空向量".to_string());
    }
    let mut out = Vec::with_capacity(embedding.len());
    for (i, value) in embedding.iter().enumerate() {
        let n = value
            .as_f64()
            .ok_or_else(|| format!("Embedding 向量第 {i} 个元素不是数字"))? as f32;
        if !n.is_finite() {
            return Err(format!("Embedding 向量第 {i} 个元素不是有限数"));
        }
        out.push(n);
    }
    Ok(out)
}

/// HTTP failure with an actionable Chinese hint and a truncated body.
pub fn friendly_http_error(code: u16, body: &str) -> String {
    let message = match code {
        401 | 403 => format!(
            "Embedding 鉴权失败（HTTP {code}）：请检查 Embedding 的 API Key 是否正确、是否有权限。"
        ),
        404 => "Embedding 接口不存在（HTTP 404）：请检查 Embedding 的 Base URL（通常以 /v1 结尾）与模型名。".to_string(),
        429 => "Embedding 请求被限流（HTTP 429）：额度用尽或请求过快，请稍后重试。".to_string(),
        500..=599 => format!("Embedding 服务端错误（HTTP {code}）：请稍后重试。"),
        _ => format!("Embedding 请求失败（HTTP {code}）：请检查 Base URL、模型名或稍后重试。"),
    };
    format!("{message}{}", error_detail(body))
}

/// Transport failure (timeout, refused connection, DNS, …) in Chinese.
pub fn friendly_transport_error(err: &str) -> String {
    let raw = err.trim();
    let lower = raw.to_ascii_lowercase();
    let message = if lower.contains("timeout") || lower.contains("timed out") || raw.contains("超时")
    {
        "Embedding 请求超时：请检查 Base URL、网络或代理后重试。"
    } else if lower.contains("connection")
        || lower.contains("refused")
        || lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("lookup")
    {
        "无法连接 Embedding 服务：请检查 Base URL、网络或本地网关是否启动。"
    } else {
        "Embedding 请求发送失败：请检查 Base URL 与网络。"
    };
    format!("{message}{}", error_detail(raw))
}

fn error_detail(body: &str) -> String {
    let body = body.trim();
    if body.is_empty() { String::new() } else { format!(" 详情: {}", truncate_chars(body, 200)) }
}

/// Hide the key if a server echoes it back in an error body.
fn redact_key(text: &str, key: &str) -> String {
    let key = key.trim();
    if key.is_empty() { text.to_string() } else { text.replace(key, "<已隐藏>") }
}

#[cfg(test)]
mod tests {
    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn tmp_dir(tag: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("runenote-embed-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        let _ = fs::remove_dir_all(dir);
    }

    fn note(rel: &str, sha: &str, text: &str) -> NoteText {
        NoteText::new(rel, sha, text)
    }

    /// A saved one-entry index, for corruption tests.
    fn seeded(tag: &str) -> PathBuf {
        let dir = tmp_dir(tag);
        let mut index = EmbedIndex::open(&dir);
        index.update(&[note("a.md", "h1", "alpha")], &mut |_| Ok(vec![1.0, 2.0, 3.0]));
        index.save().unwrap();
        dir
    }

    // ──────── 磁盘 roundtrip / 权限 / 损坏回退 ────────

    #[test]
    fn roundtrip_keeps_entries_model_and_dim() {
        let dir = tmp_dir("roundtrip");
        let index_dir = dir.join("ai-index").join("vault-key");
        let mut index = EmbedIndex::open(&index_dir);
        assert_eq!(index.status(), &IndexStatus::Missing);
        assert!(!index_dir.exists(), "opening must not create the directory");
        assert!(!index.ensure_model("model-a"));
        let report = index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |text| Ok(vec![text.len() as f32, 1.0, 2.0]),
        );
        assert_eq!(report.added, 2);
        assert_eq!(report.embedded, 2);
        assert!(report.failures.is_empty());
        index.save().unwrap();

        let loaded = EmbedIndex::open(&index_dir);
        assert_eq!(loaded.status(), &IndexStatus::Loaded);
        assert_eq!(loaded.model(), "model-a");
        assert_eq!(loaded.dim(), 3);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.entries(), index.entries());
        assert_eq!(loaded.entry("a.md").unwrap().sha256, "h1");
        // 检索在重新打开后照常工作
        let hits = loaded.search_top_k(&[1.0, 1.0, 1.0], 2);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].rel, "b.md"); // beta 的向量首元素更大
        cleanup(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn saved_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = seeded("perms");
        for name in [MANIFEST_FILE, VECTORS_FILE] {
            let mode = fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name} must be 0600");
        }
        cleanup(&dir);
    }

    #[test]
    fn malformed_manifest_falls_back_safely() {
        let dir = seeded("bad-manifest");
        fs::write(dir.join(MANIFEST_FILE), b"{ this is not json").unwrap();
        let index = EmbedIndex::open(&dir);
        match index.status() {
            IndexStatus::Damaged(msg) => assert!(msg.contains("manifest"), "{msg}"),
            other => panic!("expected damaged, got {other:?}"),
        }
        assert!(index.is_empty());
        assert_eq!(index.dim(), 0);
        // 损坏索引上的检索也不能 panic
        assert!(index.search(&[1.0, 2.0, 3.0]).is_empty());
        cleanup(&dir);
    }

    #[test]
    fn version_mismatch_falls_back_safely() {
        let dir = seeded("bad-version");
        let path = dir.join(MANIFEST_FILE);
        let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["version"] = serde_json::json!(99);
        fs::write(&path, value.to_string()).unwrap();
        let index = EmbedIndex::open(&dir);
        match index.status() {
            IndexStatus::Damaged(msg) => assert!(msg.contains("版本"), "{msg}"),
            other => panic!("expected damaged, got {other:?}"),
        }
        assert!(index.is_empty());
        cleanup(&dir);
    }

    #[test]
    fn truncated_vectors_fall_back_safely() {
        let dir = seeded("truncated");
        let path = dir.join(VECTORS_FILE);
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 4]).unwrap();
        let index = EmbedIndex::open(&dir);
        match index.status() {
            IndexStatus::Damaged(msg) => assert!(msg.contains("长度不符"), "{msg}"),
            other => panic!("expected damaged, got {other:?}"),
        }
        assert!(index.is_empty());
        cleanup(&dir);
    }

    #[test]
    fn generation_mismatch_falls_back_safely() {
        let dir = seeded("generation");
        let path = dir.join(VECTORS_FILE);
        let mut bytes = fs::read(&path).unwrap();
        bytes[12..20].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        let index = EmbedIndex::open(&dir);
        match index.status() {
            IndexStatus::Damaged(msg) => assert!(msg.contains("generation"), "{msg}"),
            other => panic!("expected damaged, got {other:?}"),
        }
        cleanup(&dir);
    }

    #[test]
    fn missing_vectors_file_falls_back_safely() {
        let dir = seeded("missing-vectors");
        fs::remove_file(dir.join(VECTORS_FILE)).unwrap();
        let index = EmbedIndex::open(&dir);
        assert!(matches!(index.status(), IndexStatus::Damaged(_)));
        assert!(index.is_empty());
        cleanup(&dir);
    }

    // ──────── 增量更新 ────────

    #[test]
    fn incremental_only_reembeds_changed_or_new_notes() {
        let dir = tmp_dir("incremental");
        let mut index = EmbedIndex::open(&dir);
        let mut calls: Vec<String> = Vec::new();
        let first = index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |text| {
                calls.push(text.to_string());
                Ok(vec![1.0; 3])
            },
        );
        assert_eq!((first.added, first.updated, first.unchanged), (2, 0, 0));
        assert_eq!(calls, vec!["alpha", "beta"]);

        calls.clear();
        let same = index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |text| {
                calls.push(text.to_string());
                Ok(vec![1.0; 3])
            },
        );
        assert_eq!((same.added, same.updated, same.unchanged), (0, 0, 2));
        assert!(calls.is_empty(), "unchanged hashes must not call the embedder");

        calls.clear();
        let changed = index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2b", "beta2"), note("c.md", "h3", "gamma")],
            &mut |text| {
                calls.push(text.to_string());
                Ok(vec![1.0; 3])
            },
        );
        assert_eq!((changed.added, changed.updated, changed.unchanged), (1, 1, 1));
        assert_eq!(calls, vec!["beta2", "gamma"]);
        cleanup(&dir);
    }

    #[test]
    fn stale_entries_are_removed() {
        let dir = tmp_dir("stale");
        let mut index = EmbedIndex::open(&dir);
        index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |_| Ok(vec![1.0; 3]),
        );
        let report = index.update(&[note("a.md", "h1", "alpha")], &mut |_| Ok(vec![1.0; 3]));
        assert_eq!(report.removed, 1);
        assert_eq!(index.len(), 1);
        assert!(index.entry("b.md").is_none());
        // 全部删除后维度归零，空索引检索为空
        let report = index.update(&[], &mut |_| Ok(vec![1.0; 3]));
        assert_eq!(report.removed, 1);
        assert!(index.is_empty());
        assert_eq!(index.dim(), 0);
        assert!(index.search(&[1.0; 3]).is_empty());
        cleanup(&dir);
    }

    #[test]
    fn failed_embedding_keeps_old_entry_and_continues() {
        let dir = tmp_dir("failure");
        let mut index = EmbedIndex::open(&dir);
        index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |_| Ok(vec![1.0; 3]),
        );
        let report = index.update(
            &[note("a.md", "h1x", "alpha2"), note("b.md", "h2x", "beta2")],
            &mut |text| {
                if text == "alpha2" {
                    Err("网关 500".to_string())
                } else {
                    Ok(vec![2.0; 3])
                }
            },
        );
        assert_eq!(report.embedded, 1);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].rel, "a.md");
        assert!(report.failures[0].error.contains("网关"));
        // 失败的那篇保留旧向量和旧 hash（下次会重试），另一篇已更新。
        assert_eq!(index.entry("a.md").unwrap().sha256, "h1");
        assert_eq!(index.entry("b.md").unwrap().sha256, "h2x");
        assert!(report.summary().contains("失败 1"));
        cleanup(&dir);
    }

    #[test]
    fn dimension_mismatch_is_rejected_without_changing_the_index() {
        let dir = tmp_dir("dim-mismatch");
        let mut index = EmbedIndex::open(&dir);
        index.update(&[note("a.md", "h1", "alpha")], &mut |_| Ok(vec![1.0, 2.0, 3.0]));
        let report = index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |_| Ok(vec![1.0, 2.0]),
        );
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].error.contains("维度"), "{:?}", report.failures[0]);
        assert!(index.entry("b.md").is_none());
        assert_eq!(index.dim(), 3);
        // 空向量同样拒绝
        let report = index.update(
            &[note("a.md", "h1", "alpha"), note("c.md", "h3", "gamma")],
            &mut |_| Ok(vec![]),
        );
        assert!(report.failures[0].error.contains("空向量"));
        cleanup(&dir);
    }

    #[test]
    fn ensure_model_adopts_unknown_and_resets_on_change() {
        let dir = tmp_dir("model");
        let mut index = EmbedIndex::open(&dir);
        index.update(&[note("a.md", "h1", "alpha")], &mut |_| Ok(vec![1.0, 2.0]));
        // 未知模型（manifest 为空）：直接采用，不丢数据。
        assert!(!index.ensure_model("m1"));
        assert_eq!(index.len(), 1);
        assert_eq!(index.model(), "m1");
        // 已知模型变化：清空重建。
        assert!(index.ensure_model("m2"));
        assert!(index.is_empty());
        assert_eq!(index.dim(), 0);
        assert!(!index.ensure_model("m2"));
        assert!(!index.ensure_model(""));
        cleanup(&dir);
    }

    // ──────── 限量 / 检查点（embed-index CLI） ────────

    #[test]
    fn capped_update_limits_requests_and_keeps_entries_outside_the_batch() {
        let dir = tmp_dir("capped-limit");
        let mut index = EmbedIndex::open(&dir);
        index.update(&[note("keep.md", "h0", "keep")], &mut |_| Ok(vec![1.0, 0.0]));
        let mut calls = 0;
        let out = index.update_capped(
            &[note("a.md", "h1", "a"), note("b.md", "h2", "b"), note("c.md", "h3", "c")],
            Some(2),
            100,
            3,
            &mut |_| {
                calls += 1;
                Ok(vec![1.0, 0.0])
            },
        );
        assert_eq!(calls, 2);
        assert_eq!(out.report.embedded, 2);
        assert!(out.limit_reached);
        assert!(out.save_error.is_none());
        // 部分更新不能删掉本次输入之外的旧条目，且已经落盘。
        assert!(index.entry("keep.md").is_some());
        let reopened = EmbedIndex::open(&dir);
        assert_eq!(reopened.len(), 3);
        cleanup(&dir);
    }

    #[test]
    fn capped_update_checkpoints_and_resumes() {
        let dir = tmp_dir("capped-resume");
        let mut calls = 0;
        {
            let mut index = EmbedIndex::open(&dir);
            let out = index.update_capped(
                &[note("a.md", "h1", "a"), note("b.md", "h2", "b")],
                None,
                1,
                3,
                &mut |_| {
                    calls += 1;
                    Ok(vec![1.0])
                },
            );
            assert!(out.save_error.is_none());
        }
        assert_eq!(calls, 2);
        // 检查点已落盘：重开后 2 条都在，再跑只补新的那篇。
        let mut reopened = EmbedIndex::open(&dir);
        assert_eq!(reopened.len(), 2);
        let out = reopened.update_capped(
            &[note("a.md", "h1", "a"), note("b.md", "h2", "b"), note("c.md", "h3", "c")],
            None,
            100,
            3,
            &mut |_| {
                calls += 1;
                Ok(vec![1.0])
            },
        );
        assert_eq!(calls, 3);
        assert_eq!(out.report.unchanged, 2);
        assert_eq!(out.report.added, 1);
        cleanup(&dir);
    }

    #[test]
    fn capped_update_stops_after_consecutive_failures() {
        let dir = tmp_dir("capped-fail");
        let mut index = EmbedIndex::open(&dir);
        let notes: Vec<NoteText> =
            (0..5).map(|i| note(&format!("n{i}.md"), &format!("h{i}"), "x")).collect();
        let mut calls = 0;
        let out = index.update_capped(&notes, None, 100, 3, &mut |_| {
            calls += 1;
            Err("boom".into())
        });
        assert_eq!(calls, 3);
        assert_eq!(out.report.failures.len(), 3);
        assert!(out.stopped_after_failures);
        assert!(index.is_empty());
        cleanup(&dir);
    }

    // ──────── 余弦检索 ────────

    #[test]
    fn cosine_top_k_ranks_skips_and_handles_empty() {
        let dir = tmp_dir("cosine");
        let mut index = EmbedIndex::open(&dir);
        assert!(index.search(&[1.0, 0.0]).is_empty(), "empty index has no hits");
        index.update(
            &[
                note("a.md", "1", "a"),
                note("b.md", "2", "b"),
                note("c.md", "3", "c"),
                note("zero.md", "4", "zero"),
            ],
            &mut |text| {
                Ok(match text {
                    "a" => vec![1.0, 0.0],
                    "b" => vec![0.0, 1.0],
                    "c" => vec![1.0, 1.0],
                    _ => vec![0.0, 0.0],
                })
            },
        );
        let hits = index.search_top_k(&[1.0, 0.0], 3);
        let rels: Vec<&str> = hits.iter().map(|h| h.rel.as_str()).collect();
        assert_eq!(rels, vec!["a.md", "c.md", "b.md"]);
        assert!((hits[0].score - 1.0).abs() < 1e-6);
        assert!(hits.iter().all(|h| h.rel != "zero.md"), "zero vector is skipped");
        assert_eq!(index.search_top_k(&[1.0, 0.0], 1).len(), 1);
        assert!(index.search_top_k(&[1.0, 0.0], 0).is_empty());
        assert_eq!(index.search_top_k(&[1.0, 0.0], 100).len(), 3);
        // 维度不一致的查询跳过所有条目
        assert!(index.search(&[1.0]).is_empty());
        // NaN 查询不 panic，也没有命中
        assert!(index.search(&[f32::NAN, 0.0]).is_empty());
        assert!(index.search(&[]).is_empty());
        cleanup(&dir);
    }

    #[test]
    fn nan_vectors_never_panic_search() {
        let dir = tmp_dir("nan");
        let mut index = EmbedIndex::open(&dir);
        index.update(&[note("nan.md", "1", "nan")], &mut |_| Ok(vec![f32::NAN, 1.0]));
        assert!(index.search(&[1.0, 0.0]).is_empty());
        assert!(index.search(&[f32::NAN, 0.0]).is_empty());
        cleanup(&dir);
    }

    // ──────── 请求构造 / 响应解析 ────────

    #[test]
    fn builds_request_and_parses_openai_embedding_response() {
        let body = build_embedding_request("m1", "hello");
        assert_eq!(body["model"], "m1");
        assert_eq!(body["input"], "hello");

        let vector = parse_embedding_response(
            r#"{"data":[{"embedding":[0.5,-1.0,2]}],"model":"m1"}"#,
        )
        .unwrap();
        assert_eq!(vector, vec![0.5, -1.0, 2.0]);

        assert!(parse_embedding_response("not json").is_err());
        assert!(parse_embedding_response(r#"{"data":[]}"#).is_err());
        assert!(parse_embedding_response(r#"{"data":[{}]}"#).is_err());
        assert!(parse_embedding_response(r#"{"data":[{"embedding":[]}]}"#).is_err());
        assert!(parse_embedding_response(r#"{"data":[{"embedding":["x"]}]}"#).is_err());
        let err = parse_embedding_response(r#"{"error":{"message":"boom"}}"#).unwrap_err();
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn transport_and_config_errors_are_actionable() {
        let timeout = friendly_transport_error("timed out reading response");
        assert!(timeout.contains("超时"), "{timeout}");
        let refused = friendly_transport_error("Connection refused (os error 111)");
        assert!(refused.contains("无法连接"), "{refused}");
        assert!(friendly_transport_error("boom").contains("发送失败"));
        let client = EmbeddingClient::new("", "", "m");
        assert!(client.embed("x").unwrap_err().contains("Base URL"));
        let client = EmbeddingClient::new("http://127.0.0.1:1/v1", "", "");
        assert!(client.embed("x").unwrap_err().contains("模型名"));
    }

    // ──────── HTTP mock（std TcpListener） ────────

    fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    fn content_length(head: &str) -> Option<usize> {
        head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
    }

    /// Serve exactly one request, then answer with `status`/`body` (after
    /// `delay`). Returns the base URL and a handle yielding the raw request.
    fn start_mock(
        status: &'static str,
        body: &str,
        delay: Duration,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::io::Read;
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = body.to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut expected: Option<usize> = None;
            loop {
                let n = match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => break,
                };
                buf.extend_from_slice(&chunk[..n]);
                if expected.is_none() {
                    if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                        expected = Some(pos + 4 + content_length(&head).unwrap_or(0));
                    }
                }
                if let Some(total) = expected {
                    if buf.len() >= total {
                        break;
                    }
                }
            }
            std::thread::sleep(delay);
            let response = format!(
                "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            String::from_utf8_lossy(&buf).to_string()
        });
        (format!("http://{addr}/v1"), handle)
    }

    #[test]
    fn http_client_posts_openai_embedding_request() {
        let (base, handle) = start_mock(
            "HTTP/1.1 200 OK",
            r#"{"data":[{"embedding":[0.25,0.5,0.75]}]}"#,
            Duration::ZERO,
        );
        let client = EmbeddingClient::new(&base, "sk-test-secret", "mock-embed");
        let debug = format!("{client:?}");
        assert!(!debug.contains("sk-test-secret"), "{debug}");
        assert!(debug.contains("mock-embed"), "{debug}");
        let vector = client.embed("你好").unwrap();
        assert_eq!(vector, vec![0.25, 0.5, 0.75]);

        let request = handle.join().unwrap();
        assert!(request.starts_with("POST /v1/embeddings HTTP/1.1"), "{request}");
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer sk-test-secret"), "{request}");
        let body = request.split("\r\n\r\n").nth(1).unwrap();
        let json: serde_json::Value = serde_json::from_str(body.trim()).unwrap();
        assert_eq!(json["model"], "mock-embed");
        assert_eq!(json["input"], "你好");
    }

    #[test]
    fn http_client_omits_authorization_for_an_empty_key() {
        let (base, handle) = start_mock(
            "HTTP/1.1 200 OK",
            r#"{"data":[{"embedding":[1.0]}]}"#,
            Duration::ZERO,
        );
        let client = EmbeddingClient::new(&base, "", "m");
        assert_eq!(client.embed("x").unwrap(), vec![1.0]);
        let request = handle.join().unwrap();
        assert!(!request.to_ascii_lowercase().contains("authorization"), "{request}");
    }

    #[test]
    fn http_errors_are_diagnosed_in_chinese() {
        for (status, code, needle) in [
            ("HTTP/1.1 401 Unauthorized", 401u16, "鉴权"),
            ("HTTP/1.1 404 Not Found", 404, "接口不存在"),
            ("HTTP/1.1 429 Too Many Requests", 429, "限流"),
            ("HTTP/1.1 500 Internal Server Error", 500, "服务端"),
        ] {
            let (base, handle) =
                start_mock(status, r#"{"error":"boom"}"#, Duration::ZERO);
            let client = EmbeddingClient::new(&base, "sk-x", "m");
            let err = client.embed("x").unwrap_err();
            assert!(err.contains(&format!("HTTP {code}")), "{err}");
            assert!(err.contains(needle), "{err}");
            assert!(!err.contains("sk-x"), "{err}");
            handle.join().unwrap();
        }
    }

    #[test]
    fn http_update_fills_the_index() {
        let (base, handle) = start_mock(
            "HTTP/1.1 200 OK",
            r#"{"data":[{"embedding":[0.1,0.2]}]}"#,
            Duration::ZERO,
        );
        let client = EmbeddingClient::new(&base, "sk-y", "model-x");
        let dir = tmp_dir("http-update");
        let mut index = EmbedIndex::open(&dir);
        let report = index.update_with_http(&[note("a.md", "h1", "alpha")], &client);
        assert_eq!(report.embedded, 1);
        assert!(report.failures.is_empty());
        assert_eq!(index.model(), "model-x");
        assert_eq!(index.entry("a.md").unwrap().vector, vec![0.1, 0.2]);
        handle.join().unwrap();
        cleanup(&dir);
    }

    // ──────── by_rel 索引 / top-k 差分 / 性能探针 ────────

    /// Deterministic xorshift so the perf/differential tests need no `rand`.
    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    fn pseudo_vector(state: &mut u64, dim: usize) -> Vec<f32> {
        (0..dim)
            .map(|_| ((next_u64(state) >> 40) as f32 / (1u64 << 24) as f32) - 0.5)
            .collect()
    }

    /// The pre-optimization implementation: cosine over the whole table, clone
    /// every rel, full sort, then truncate. Used as the differential oracle.
    fn reference_top_k(entries: &[EmbedEntry], query: &[f32], top_k: usize) -> Vec<SearchHit> {
        if top_k == 0 || query.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<SearchHit> = Vec::new();
        for entry in entries {
            if entry.vector.len() != query.len() {
                continue;
            }
            let Some(score) = cosine(&entry.vector, query) else {
                continue;
            };
            hits.push(SearchHit {
                rel: entry.rel.clone(),
                score,
            });
        }
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.rel.cmp(&b.rel))
        });
        hits.truncate(top_k);
        hits
    }

    #[test]
    fn entry_index_stays_in_sync_across_mutations() {
        let dir = tmp_dir("by-rel");
        let mut index = EmbedIndex::open(&dir);
        assert!(index.entry("a.md").is_none());

        index.update(
            &[note("a.md", "h1", "alpha"), note("b.md", "h2", "beta")],
            &mut |text| Ok(vec![text.len() as f32, 1.0]),
        );
        assert_eq!(index.entry("a.md").unwrap().sha256, "h1");
        assert_eq!(index.entry("b.md").unwrap().sha256, "h2");
        assert_eq!(index.by_rel.len(), index.entries().len());

        // 失败但保留旧条目：索引必须仍指向旧条目。
        index.update(
            &[note("a.md", "h1x", "alpha2")],
            &mut |_| Err("boom".into()),
        );
        assert_eq!(index.entry("a.md").unwrap().sha256, "h1");
        assert_eq!(index.by_rel.len(), index.entries().len());

        // 删除 b：不能留下陈旧键。
        index.update(&[note("a.md", "h1", "alpha")], &mut |_| Ok(vec![1.0, 1.0]));
        assert!(index.entry("b.md").is_none());
        assert_eq!(index.by_rel.len(), index.entries().len());

        // save -> reopen 走 Loaded 路径。
        index.ensure_model("m");
        index.save().unwrap();
        let mut reopened = EmbedIndex::open(&dir);
        assert_eq!(reopened.status(), &IndexStatus::Loaded);
        for entry in reopened.entries() {
            assert_eq!(reopened.entry(&entry.rel), Some(entry));
        }
        assert_eq!(reopened.by_rel.len(), reopened.entries().len());

        // ensure_model 变化：整体清空。
        assert!(reopened.ensure_model("other"));
        assert!(reopened.is_empty());
        assert!(reopened.by_rel.is_empty());
        assert!(reopened.entry("a.md").is_none());

        // reset：整体清空。
        reopened.update(&[note("c.md", "h3", "gamma")], &mut |_| Ok(vec![1.0, 0.0]));
        assert!(reopened.entry("c.md").is_some());
        reopened.reset();
        assert!(reopened.entry("c.md").is_none());
        assert!(reopened.by_rel.is_empty());
        cleanup(&dir);
    }

    #[test]
    fn search_top_k_matches_full_sort_exactly() {
        let dir = tmp_dir("top-k-diff");
        let mut index = EmbedIndex::open(&dir);
        // 大量重复向量（分量取自 {-1,0,1}）制造同分，rel 逆序制造 tie-break 压力。
        let notes: Vec<NoteText> = (0..300)
            .map(|i| {
                note(
                    &format!("note-{:03}.md", 299 - i),
                    &format!("h{i}"),
                    &format!("{i}"),
                )
            })
            .collect();
        index.update(&notes, &mut |text| {
            let seed: u64 = text.parse().unwrap();
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x1234;
            let dim = 6;
            Ok((0..dim)
                .map(|_| match next_u64(&mut state) % 3 {
                    0 => -1.0,
                    1 => 0.0,
                    _ => 1.0,
                })
                .collect())
        });

        let mut state = 0xDEAD_BEEF_CAFE_1234u64;
        let mut queries: Vec<Vec<f32>> = (0..20).map(|_| pseudo_vector(&mut state, 6)).collect();
        queries.push(vec![0.0; 6]); // 零查询：无命中
        queries.push(vec![f32::NAN; 6]); // NaN：无命中且不 panic
        queries.push(vec![1.0; 5]); // 维度不一致：无命中
        queries.push(Vec::new()); // 空查询

        for query in &queries {
            for top_k in [0, 1, 2, 5, 12, 13, 299, 300, 1000] {
                assert_eq!(
                    index.search_top_k(query, top_k),
                    reference_top_k(index.entries(), query, top_k),
                    "query={query:?} top_k={top_k}"
                );
            }
        }
        cleanup(&dir);
    }

    /// 8k × 768 模拟索引：对比旧全排序与新有界堆的耗时，以及 entry 线性扫 vs 哈希。
    /// 运行：`cargo test --release --bin runenote embed::tests::perf_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "性能探针，需要 --release --ignored --nocapture"]
    fn perf_probe_search_8k_768() {
        const N: usize = 8000;
        const DIM: usize = 768;
        let dir = tmp_dir("perf");
        let mut index = EmbedIndex::open(&dir);
        let notes: Vec<NoteText> = (0..N)
            .map(|i| note(&format!("folder/note-{i:05}.md"), "h", &format!("{i}")))
            .collect();
        index.update(&notes, &mut |text| {
            let seed: u64 = text.parse().unwrap();
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xABCD;
            Ok(pseudo_vector(&mut state, DIM))
        });
        let queries: Vec<Vec<f32>> = (0..5)
            .map(|q| {
                let mut state = 0x5EED_0000 + q;
                pseudo_vector(&mut state, DIM)
            })
            .collect();

        let _ = index.search_top_k(&queries[0], 13); // warmup

        let mut new_ms: Vec<f64> = Vec::new();
        let mut old_ms: Vec<f64> = Vec::new();
        for query in &queries {
            let start = std::time::Instant::now();
            let hits = index.search_top_k(query, 13);
            new_ms.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            let reference = reference_top_k(index.entries(), query, 13);
            old_ms.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(hits, reference);
        }

        // entry：哈希查找 vs 旧的线性扫描，各 10k 次随机查询。
        let rels: Vec<&str> = index.entries().iter().map(|e| e.rel.as_str()).collect();
        let mut state = 42u64;
        let lookups: Vec<&str> = (0..10_000)
            .map(|_| rels[(next_u64(&mut state) as usize) % N])
            .collect();
        let start = std::time::Instant::now();
        let mut found = 0usize;
        for rel in &lookups {
            found += usize::from(index.entry(rel).is_some());
        }
        let entry_new = start.elapsed().as_secs_f64() * 1000.0;
        let start = std::time::Instant::now();
        for rel in &lookups {
            found += usize::from(index.entries().iter().any(|e| e.rel == *rel));
        }
        let entry_old = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(found, 20_000);

        eprintln!(
            "B7EMBED perf 8k x 768: search_top_k new={new_ms:?} ms old={old_ms:?} ms; \
             entry 10k new={entry_new:.3} ms old={entry_old:.3} ms"
        );
        cleanup(&dir);
    }
}
