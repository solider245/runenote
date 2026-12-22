//! Vault scanning, note IO, frontmatter preservation, wikilinks, outline and backlinks.
//! Pure helpers live here so they are easy to unit test.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteMeta {
    pub rel: String,
    pub title: String,
    /// File modification time in nanoseconds since the Unix epoch (`0` when unknown).
    /// Used as the tie-break for equal title-search scores (newest first).
    pub mtime: u128,
}

impl NoteMeta {
    pub fn from_rel(rel: &str) -> Self {
        Self::from_rel_mtime(rel, 0)
    }

    pub fn from_rel_mtime(rel: &str, mtime: u128) -> Self {
        let title = Path::new(rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(rel)
            .to_string();
        Self { rel: rel.to_string(), title, mtime }
    }
}

#[derive(Debug, Default)]
pub struct Vault {
    pub root: PathBuf,
    pub notes: Vec<NoteMeta>,
    pub dirs: Vec<String>,
    pub expanded_dirs: BTreeSet<String>,
    /// Derived sidebar index, built lazily from `notes`/`dirs` (P1-3). It is pure cache:
    /// cloning a vault starts empty, and the index is rebuilt from the cloned contents.
    pub(crate) tree_index: std::sync::OnceLock<TreeIndex>,
}

impl Clone for Vault {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            notes: self.notes.clone(),
            dirs: self.dirs.clone(),
            expanded_dirs: self.expanded_dirs.clone(),
            tree_index: std::sync::OnceLock::new(),
        }
    }
}

impl Vault {
    /// The sidebar tree index for this vault, built once on first use and then reused.
    /// It is a pure cache of `notes`/`dirs`, so every in-place replacement of those goes
    /// through [`Self::set_contents`] and drops it.
    pub(crate) fn tree_index(&self) -> &TreeIndex {
        self.tree_index.get_or_init(|| TreeIndex::build(&self.notes, &self.dirs))
    }

    /// Replace the scanned contents (refresh) and invalidate the derived sidebar index.
    /// The index stores positions into `notes`, so keeping it after a rescan would point
    /// past the end when notes were deleted, or hide notes that were just added.
    pub(crate) fn set_contents(&mut self, notes: Vec<NoteMeta>, dirs: Vec<String>) {
        self.notes = notes;
        self.dirs = dirs;
        self.tree_index = std::sync::OnceLock::new();
    }
}

/// Precomputed parent→children structure for the sidebar file tree (P1-3): grouping notes
/// and directories by parent used to happen on every frame (two `BTreeMap`s and a `String`
/// per parent path). Orders are precomputed too, so a frame only walks visible rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct TreeIndex {
    /// Parent dir rel ("" = root) → child dir rels, sorted.
    pub(crate) dir_children: BTreeMap<String, Vec<String>>,
    /// Parent dir rel → positions in [`Vault::notes`], sorted by title.
    pub(crate) notes_by_name: BTreeMap<String, Vec<usize>>,
    /// Parent dir rel → positions in [`Vault::notes`], newest mtime first (title tie-break).
    pub(crate) notes_by_recent: BTreeMap<String, Vec<usize>>,
}

impl TreeIndex {
    fn build(notes: &[NoteMeta], dirs: &[String]) -> Self {
        let mut index = TreeIndex::default();
        for d in dirs {
            let (parent, _name) = match d.rsplit_once('/') {
                Some((p, _)) => (p.to_string(), d),
                None => (String::new(), d),
            };
            index.dir_children.entry(parent).or_default().push(d.clone());
        }
        for children in index.dir_children.values_mut() {
            children.sort();
        }
        for (i, n) in notes.iter().enumerate() {
            let parent = Path::new(&n.rel)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            index.notes_by_name.entry(parent.clone()).or_default().push(i);
            index.notes_by_recent.entry(parent).or_default().push(i);
        }
        for positions in index.notes_by_name.values_mut() {
            positions.sort_by(|&a, &b| notes[a].title.cmp(&notes[b].title));
        }
        for positions in index.notes_by_recent.values_mut() {
            // Newest first; ties fall back to the title so the order is deterministic.
            positions.sort_by(|&a, &b| {
                notes[b]
                    .mtime
                    .cmp(&notes[a].mtime)
                    .then_with(|| notes[a].title.cmp(&notes[b].title))
            });
        }
        index
    }
}

/// Build-tool and cache directories that never hold vault notes.
const IGNORED_COMPONENTS: &[&str] = &["node_modules", "target", "vendor", "dist"];

pub fn is_ignored_component(comp: &str) -> bool {
    comp.starts_with('.')
        || IGNORED_COMPONENTS.contains(&comp)
        || comp.contains(".sync-conflict-")
}

/// Entries inspected per [`ScanSession::step`] call by [`scan`].
const SCAN_STEP: usize = 4096;

/// Walk `root` collecting `.md` notes and directories (skipping `.obsidian`, `.trash`,
/// `.runenote`, `.git` and other dotted entries, plus `node_modules`, `target`, `vendor`
/// and `dist`). Deterministic sorted order.
pub fn scan(root: &Path) -> (Vec<NoteMeta>, Vec<String>) {
    let mut session = ScanSession::new(root);
    while !session.step(SCAN_STEP) {}
    session.finish()
}

/// Same walk as [`scan`] plus each note's file size, for the persistent metadata cache:
/// the (rel, mtime, size) triples let a warm start rebuild `state::scan_signature` without
/// touching the vault again.
pub fn scan_with_sizes(root: &Path) -> (Vec<NoteMeta>, Vec<String>, BTreeMap<String, u64>) {
    let mut session = ScanSession::new(root);
    while !session.step(SCAN_STEP) {}
    session.finish_with_sizes()
}

/// Incremental vault walk (#69): the same rules as [`scan`] (hidden/build dirs skipped,
/// symlinks followed only inside the vault, cycles cut) but advanced in budgeted steps, so a
/// huge vault never blocks a frame and the UI can show how many files were found so far.
pub struct ScanSession {
    root: PathBuf,
    /// Canonical root: symlinks are only followed when they resolve inside it (#85).
    root_canon: PathBuf,
    /// Directories still to walk, deepest last.
    stack: Vec<PathBuf>,
    /// Entries of the directory currently being read.
    current: Option<fs::ReadDir>,
    visited: BTreeSet<PathBuf>,
    notes: Vec<NoteMeta>,
    /// File size per note rel, collected from the same metadata as `notes` (the cache
    /// snapshot needs it; plain [`Self::finish`] drops it).
    sizes: Vec<(String, u64)>,
    dirs: Vec<String>,
}

impl ScanSession {
    pub fn new(root: &Path) -> Self {
        let root_canon = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut visited = BTreeSet::new();
        visited.insert(root_canon.clone());
        Self {
            root: root.to_path_buf(),
            root_canon,
            stack: vec![root.to_path_buf()],
            current: None,
            visited,
            notes: Vec::new(),
            sizes: Vec::new(),
            dirs: Vec::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Note files found so far (drives 「扫描中… 已 N 个文件」).
    pub fn found(&self) -> usize {
        self.notes.len()
    }

    /// Progress text shown in the sidebar while the walk runs (#69).
    pub fn progress_label(&self) -> String {
        format!("扫描中… 已 {} 个文件", self.found())
    }

    /// Inspect at most `budget` directory entries. Returns true when the walk is complete.
    pub fn step(&mut self, budget: usize) -> bool {
        let mut left = budget.max(1);
        while left > 0 {
            let next = match self.current.as_mut() {
                Some(read) => read.next(),
                None => {
                    let Some(dir) = self.stack.pop() else { return true };
                    if let Ok(read) = fs::read_dir(&dir) {
                        self.current = Some(read);
                    }
                    continue;
                }
            };
            match next {
                Some(Ok(entry)) => {
                    left -= 1;
                    self.visit_entry(entry.path());
                }
                Some(Err(_)) => left -= 1,
                None => self.current = None,
            }
        }
        self.current.is_none() && self.stack.is_empty()
    }

    fn visit_entry(&mut self, path: PathBuf) {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return };
        if is_ignored_component(name) {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else { return };
        if meta.file_type().is_symlink() {
            // Only follow links that resolve to something inside the vault; broken links
            // and links escaping the root are skipped (#85).
            let Ok(canon) = fs::canonicalize(&path) else { return };
            if !canon.starts_with(&self.root_canon) {
                return;
            }
            let Ok(target) = fs::metadata(&path) else { return };
            if target.is_dir() {
                self.descend(&path, canon);
            } else if target.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md") {
                push_note(&self.root, &path, &target, &mut self.notes, &mut self.sizes);
            }
        } else if meta.is_dir() {
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            self.descend(&path, canon);
        } else if path.extension().and_then(|s| s.to_str()) == Some("md") {
            push_note(&self.root, &path, &meta, &mut self.notes, &mut self.sizes);
        }
    }

    /// Enter a directory once: `canon` is the resolved path, so a symlink cycle or a second
    /// link to an already-walked directory is skipped instead of recursing forever.
    fn descend(&mut self, path: &Path, canon: PathBuf) {
        if !self.visited.insert(canon) {
            return;
        }
        if let Ok(rel) = path.strip_prefix(&self.root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !rel.is_empty() {
                self.dirs.push(rel);
            }
        }
        self.stack.push(path.to_path_buf());
    }

    /// Sorted notes and directories, exactly like [`scan`].
    pub fn finish(self) -> (Vec<NoteMeta>, Vec<String>) {
        let (notes, dirs, _sizes) = self.finish_with_sizes();
        (notes, dirs)
    }

    /// [`Self::finish`] plus the per-note file sizes collected during the walk.
    pub fn finish_with_sizes(mut self) -> (Vec<NoteMeta>, Vec<String>, BTreeMap<String, u64>) {
        self.notes.sort_by(|a, b| a.rel.cmp(&b.rel));
        self.dirs.sort();
        self.dirs.dedup();
        self.sizes.sort_by(|a, b| a.0.cmp(&b.0));
        self.sizes.dedup_by(|a, b| a.0 == b.0);
        (self.notes, self.dirs, self.sizes.into_iter().collect())
    }
}

fn mtime_nanos(meta: &fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn push_note(
    root: &Path,
    path: &Path,
    meta: &fs::Metadata,
    notes: &mut Vec<NoteMeta>,
    sizes: &mut Vec<(String, u64)>,
) {
    if let Ok(rel) = path.strip_prefix(root) {
        let rel = rel.to_string_lossy().replace('\\', "/");
        notes.push(NoteMeta::from_rel_mtime(&rel, mtime_nanos(meta)));
        sizes.push((rel, meta.len()));
    }
}

pub fn safe_rel(rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return None;
    }
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => return None,
        }
    }
    Some(p.to_path_buf())
}

pub fn note_path(root: &Path, rel: &str) -> Option<PathBuf> {
    safe_rel(rel).map(|p| root.join(p))
}

pub fn read_note(root: &Path, rel: &str) -> std::io::Result<String> {
    let path = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::read_to_string(path)
}

pub fn write_note(root: &Path, rel: &str, content: &str) -> std::io::Result<PathBuf> {
    let path = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_file_atomic(&path, content.as_bytes())?;
    Ok(path)
}

/// Prefix reserved for atomic-write temp files. It is short and never contains the target
/// file name, so a note close to the filesystem's 255-byte per-name limit can still be
/// written atomically.
const ATOMIC_TMP_PREFIX: &str = ".runenote-tmp-";

/// Per-write suffix for [`atomic_tmp_path`]: a process-local counter (unique even for
/// concurrent writes) plus the clock's sub-second part (distinct across runs that reuse a
/// pid).
fn unique_tmp_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    format!("{seq}-{nanos}")
}

/// Sibling temp path used by [`write_file_atomic`] (and the hub):
/// `.runenote-tmp-<pid>-<seq>-<nanos>`. The leading dot keeps it out of `scan`, and the
/// name length is independent of the target basename (see [`is_atomic_tmp_name`]).
pub fn atomic_tmp_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(
        "{ATOMIC_TMP_PREFIX}{}-{}",
        std::process::id(),
        unique_tmp_suffix()
    ))
}

/// Write `data` to a sibling temp file, then `rename` it over `path`. A failure at any step
/// leaves the original file untouched and removes the temp file.
pub fn write_file_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = atomic_tmp_path(path);
    write_file_atomic_with_tmp(path, data, &tmp)
}

/// [`write_file_atomic`] with an explicit temp path, so tests can force a failure.
fn write_file_atomic_with_tmp(path: &Path, data: &[u8], tmp: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let write = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(tmp)?;
        f.write_all(data)?;
        f.flush()
    })();
    if let Err(e) = write {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(tmp, path) {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    Ok(())
}

/// Age after which an atomic-write temp file is considered abandoned (#66).
pub const TMP_FILE_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// True for an all-decimal, dash-separated suffix such as `123`, `42-7` or `1-2-3`.
fn is_numeric_tmp_suffix(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// True for the sibling temp names written by [`write_file_atomic`] (and the hub):
/// - current: `.runenote-tmp-<pid>-<seq>-<nanos>` (at least three numeric parts);
/// - older versions: `.<name>.tmp-<pid>` or `.<name>.tmp-<pid>-<n>[-<n>…]`.
/// Every suffix part must be numeric, so ordinary user files are never matched by the
/// cleanup. The `.runenote-tmp-` prefix is reserved for these temp files.
pub fn is_atomic_tmp_name(name: &str) -> bool {
    if let Some(suffix) = name.strip_prefix(ATOMIC_TMP_PREFIX) {
        if suffix.split('-').count() >= 3 && is_numeric_tmp_suffix(suffix) {
            return true;
        }
    }
    let Some(rest) = name.strip_prefix('.') else { return false };
    let Some((stem, suffix)) = rest.rsplit_once(".tmp-") else { return false };
    !stem.is_empty() && is_numeric_tmp_suffix(suffix)
}

/// Remove abandoned atomic-write temp files older than `max_age` under `root` (#66).
/// Only regular files matching [`is_atomic_tmp_name`] are removed; symlinks are never
/// followed and hidden/build directories are skipped like [`scan`] does. `now` is
/// injectable so the age check is testable. Returns the removed vault-relative paths.
pub fn cleanup_stale_tmp_files(
    root: &Path,
    now: std::time::SystemTime,
    max_age: std::time::Duration,
) -> Vec<String> {
    let mut removed = Vec::new();
    let root_canon = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    cleanup_walk(root, root, &root_canon, now, max_age, &mut removed);
    removed.sort();
    removed
}

fn cleanup_walk(
    root: &Path,
    dir: &Path,
    root_canon: &Path,
    now: std::time::SystemTime,
    max_age: std::time::Duration,
    removed: &mut Vec<String>,
) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if is_ignored_component(name) {
                continue;
            }
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if canon.starts_with(root_canon) {
                cleanup_walk(root, &path, root_canon, now, max_age, removed);
            }
        } else if meta.is_file() && is_atomic_tmp_name(name) {
            let stale = meta
                .modified()
                .ok()
                .and_then(|mtime| now.duration_since(mtime).ok())
                .is_some_and(|age| age > max_age);
            if stale && fs::remove_file(&path).is_ok() {
                if let Ok(rel) = path.strip_prefix(root) {
                    removed.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
}

/// Splits a note into its raw frontmatter prefix (including delimiters and trailing newline)
/// and body. Only recognizes a `---` block at the very beginning. Byte-exact prefix.
pub fn split_frontmatter(content: &str) -> (String, String) {
    let bytes = content.as_bytes();
    if !(bytes.starts_with(b"---\n") || bytes.starts_with(b"---\r\n")) {
        return (String::new(), content.to_string());
    }
    let first_nl = content.find('\n').unwrap();
    let mut pos = first_nl + 1;
    while pos <= bytes.len() {
        let line_end = content[pos..].find('\n').map(|i| pos + i).unwrap_or(bytes.len());
        let mut line = &content[pos..line_end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        if line == "---" {
            let end = if line_end < bytes.len() { line_end + 1 } else { line_end };
            return (content[..end].to_string(), content[end..].to_string());
        }
        if line_end >= bytes.len() {
            break;
        }
        pos = line_end + 1;
    }
    (String::new(), content.to_string())
}

/// Minimal frontmatter key/value extraction: top-level `key: value` pairs, with
/// YAML block scalars (`key: >` folded / `key: |` literal, optional `-`/`+` chomp)
/// collected into a single value. Plain multi-line continuations are folded with spaces.
pub fn parse_frontmatter_fields(content: &str) -> Vec<(String, String)> {
    let (fm, _) = split_frontmatter(content);
    if fm.is_empty() {
        return Vec::new();
    }
    let inner = fm
        .trim_start_matches("---")
        .trim_end_matches("---")
        .trim_matches(['\r', '\n']);
    let lines: Vec<&str> = inner.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') {
            // Continuation of a plain scalar: fold into the previous key.
            if let Some(last) = out.last_mut() {
                if !last.1.is_empty() {
                    last.1.push(' ');
                }
                last.1.push_str(trimmed);
            }
            i += 1;
            continue;
        }
        let Some((k, v)) = raw.split_once(':') else {
            i += 1;
            continue;
        };
        let key = k.trim().to_string();
        let val = v.trim();
        if matches!(val, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let folded = val.starts_with('>');
            let strip = val.ends_with('-');
            let mut block: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    block.push("");
                    i += 1;
                } else if l.starts_with(' ') || l.starts_with('\t') {
                    block.push(l);
                    i += 1;
                } else {
                    break;
                }
            }
            let indent = block
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
                .min()
                .unwrap_or(0);
            let mut dedented: Vec<String> = block
                .iter()
                .map(|l| {
                    if l.len() >= indent {
                        l[indent..].trim_end().to_string()
                    } else {
                        String::new()
                    }
                })
                .collect();
            while dedented.last().is_some_and(|l| l.is_empty()) {
                dedented.pop();
            }
            let mut value = if folded {
                // Fold line breaks inside a paragraph to spaces; blank lines separate paragraphs.
                let mut parts: Vec<String> = Vec::new();
                let mut cur: Vec<&str> = Vec::new();
                for l in &dedented {
                    if l.is_empty() {
                        if !cur.is_empty() {
                            parts.push(cur.join(" "));
                            cur.clear();
                        }
                    } else {
                        cur.push(l.trim());
                    }
                }
                if !cur.is_empty() {
                    parts.push(cur.join(" "));
                }
                parts.join("\n")
            } else {
                dedented.join("\n")
            };
            if !strip && !value.is_empty() {
                value.push('\n');
            }
            out.push((key, value));
        } else {
            out.push((key, val.to_string()));
            i += 1;
        }
    }
    out
}

/// Extract wikilink targets from markdown body: text between `[[` and `]]`, taking the part
/// before `|` (alias) and before `#` (heading). Empty targets are skipped.
// Legacy pre-v0.4.0 backlinks path: kept for tests/module API; the UI now uses
// the cached `links::LinkGraph` (and never scans the vault on note switch/save).
#[allow(dead_code)]
pub fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let raw = &after[..end];
        let target = raw.split('|').next().unwrap_or("").split('#').next().unwrap_or("").trim();
        if !target.is_empty() {
            out.push(target.to_string());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Resolve a wikilink target against vault notes: exact relative path (with/without `.md`),
/// or basename/title, case-insensitive fallback.
pub fn resolve_wikilink(notes: &[NoteMeta], target: &str) -> Option<String> {
    let target = target.trim().trim_start_matches("./");
    let target_no_ext = target.strip_suffix(".md").unwrap_or(target);
    let lower = target_no_ext.to_lowercase();
    for n in notes {
        let rel_no_ext = n.rel.strip_suffix(".md").unwrap_or(&n.rel);
        if rel_no_ext == target_no_ext || n.title == target {
            return Some(n.rel.clone());
        }
    }
    for n in notes {
        let rel_no_ext = n.rel.strip_suffix(".md").unwrap_or(&n.rel);
        if rel_no_ext.to_lowercase() == lower || n.title.to_lowercase() == lower {
            return Some(n.rel.clone());
        }
    }
    None
}

/// Relative path for a newly created wikilink note. Rejects traversal and cleans each
/// path component with [`sanitize_file_name`].
pub fn wikilink_new_rel(target: &str) -> String {
    let target = target.trim().trim_start_matches("./");
    let base = target.strip_suffix(".md").unwrap_or(target);
    let mut clean: Vec<String> = Vec::new();
    for part in base.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        clean.push(sanitize_file_name(part));
    }
    let joined = if clean.is_empty() { "未命名".to_string() } else { clean.join("/") };
    if joined.ends_with(".md") { joined } else { format!("{joined}.md") }
}

/// Split a wikilink target into the note part and the optional `#heading` anchor.
/// `[[#小节]]` yields an empty note part (stay in the current note).
pub fn split_wikilink_anchor(target: &str) -> (&str, Option<&str>) {
    match target.split_once('#') {
        Some((note, anchor)) => {
            let anchor = anchor.trim();
            (note.trim(), if anchor.is_empty() { None } else { Some(anchor) })
        }
        None => (target.trim(), None),
    }
}

/// Byte offset of the line holding the ATX heading `heading` (case-insensitive, trimmed).
/// Used to place the caret after following `[[Note#Heading]]`.
pub fn heading_byte_offset(body: &str, heading: &str) -> Option<usize> {
    let want = heading.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let item = outline(body).into_iter().find(|it| it.text.to_lowercase() == want)?;
    Some(body.split_inclusive('\n').take(item.line).map(|l| l.len()).sum())
}

fn is_illegal_filename_char(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20
}

/// Windows device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`), reserved
/// with or without an extension and regardless of case.
pub fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim();
    let upper = stem.to_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let mut chars = upper.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let rest: String = chars.collect();
    if (prefix == "COM" || prefix == "LPT") && rest.len() == 1 {
        let digit = rest.chars().next().unwrap_or(' ');
        return ('1'..='9').contains(&digit);
    }
    false
}

/// Clean a single file-name component: replace characters Windows forbids with `_`, drop
/// trailing dots/spaces, and escape reserved device names by appending `_`.
pub fn sanitize_file_name(raw: &str) -> String {
    let replaced: String = raw.chars().map(|c| if is_illegal_filename_char(c) { '_' } else { c }).collect();
    let trimmed = replaced.trim().trim_end_matches(['.', ' ']).trim();
    if trimmed.is_empty() || trimmed.chars().all(|c| c == '.') {
        return "未命名".to_string();
    }
    if is_windows_reserved_name(trimmed) { format!("{trimmed}_") } else { trimmed.to_string() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

/// Scan ATX headings (`#` to `######` followed by space).
pub fn outline(body: &str) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let rest = &line[hashes..];
            if let Some(text) = rest.strip_prefix(' ') {
                let text = text.trim();
                if !text.is_empty() {
                    out.push(OutlineItem { level: hashes as u8, text: text.to_string(), line: i });
                }
            }
        }
    }
    out
}

/// Notes whose body contains a wikilink targeting `current_rel` (by title/basename or rel path).
#[allow(dead_code)]
pub fn backlinks(notes: &[NoteMeta], bodies: &[(String, String)], current_rel: &str) -> Vec<NoteMeta> {
    let current = Path::new(current_rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(current_rel)
        .to_lowercase();
    let current_no_ext = current_rel.strip_suffix(".md").unwrap_or(current_rel).to_lowercase();
    let mut out = Vec::new();
    for (rel, body) in bodies {
        if rel == current_rel {
            continue;
        }
        let hit = extract_wikilinks(body).into_iter().any(|t| {
            let tl = t.trim_start_matches("./").strip_suffix(".md").unwrap_or(t.trim_start_matches("./")).to_lowercase();
            tl == current
                || tl == current_no_ext
                || tl.rsplit('/').next().unwrap_or(&tl) == current
        });
        if hit {
            if let Some(meta) = notes.iter().find(|n| &n.rel == rel) {
                out.push(meta.clone());
            } else {
                out.push(NoteMeta::from_rel(rel));
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// Move a note into `<root>/.trash/<rel>`. Returns the trash-relative path.
pub fn trash_note(root: &Path, rel: &str) -> std::io::Result<String> {
    let src = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    let dst = root.join(".trash").join(safe_rel(rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        let _ = fs::remove_file(&dst);
    }
    fs::rename(&src, &dst)?;
    Ok(format!(".trash/{rel}"))
}

/// Rename a note within its directory. Ensures `.md` suffix and cleans the new name with
/// [`sanitize_file_name`]. Returns the new rel path.
pub fn rename_note(root: &Path, rel: &str, new_name: &str) -> std::io::Result<String> {
    let src = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    let raw = new_name.trim();
    if raw.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid name"));
    }
    let stem = raw.strip_suffix(".md").unwrap_or(raw);
    let clean = sanitize_file_name(stem);
    let file = format!("{clean}.md");
    let parent = Path::new(rel).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let new_rel = if parent.is_empty() { file } else { format!("{parent}/{file}") };
    let dst = note_path(root, &new_rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::rename(src, dst)?;
    Ok(new_rel)
}

/// Move a note into another folder of the same vault. `target_dir` is vault-relative
/// (empty = vault root) and must already exist. Traversal (`..`, absolute paths), a
/// missing target, the note's current folder and an existing destination all fail
/// without touching the source, so a move never overwrites another note.
pub fn move_note(root: &Path, rel: &str, target_dir: &str) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};

    let src_rel = safe_rel(rel).ok_or_else(|| Error::new(ErrorKind::InvalidInput, "笔记路径非法"))?;
    let src = root.join(&src_rel);
    if !src.is_file() {
        return Err(Error::new(ErrorKind::NotFound, format!("笔记不存在: {rel}")));
    }
    let dir_rel = safe_rel(target_dir)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("目标文件夹非法: {target_dir}")))?;
    let dst_dir = root.join(&dir_rel);
    if !dst_dir.is_dir() {
        return Err(Error::new(ErrorKind::NotFound, format!("目标文件夹不存在: {target_dir}")));
    }
    // A symlinked folder must not move the note outside the vault.
    let root_canon = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let dst_canon = fs::canonicalize(&dst_dir)?;
    if !dst_canon.starts_with(&root_canon) {
        return Err(Error::new(ErrorKind::InvalidInput, "目标文件夹不在 vault 内"));
    }
    let current_dir = src_rel.parent().map(Path::to_path_buf).unwrap_or_default();
    if current_dir == dir_rel {
        return Err(Error::new(ErrorKind::InvalidInput, "笔记已在该文件夹"));
    }
    let Some(name) = src_rel.file_name() else {
        return Err(Error::new(ErrorKind::InvalidInput, "笔记路径非法"));
    };
    let dst_rel = dir_rel.join(name);
    let dst_rel = dst_rel.to_string_lossy().replace('\\', "/");
    let dst = root.join(&dst_rel);
    if dst.exists() {
        return Err(Error::new(ErrorKind::AlreadyExists, format!("目标已存在同名文件: {dst_rel}")));
    }
    fs::rename(&src, &dst)?;
    Ok(dst_rel)
}

pub fn new_folder(root: &Path, rel: &str) -> std::io::Result<()> {
    let clean = safe_rel(rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::create_dir_all(root.join(clean))
}

/// Rough word count: each CJK character counts as one, runs of other non-space chars as words.
pub fn count_words(text: &str) -> usize {
    let mut words = 0usize;
    let mut in_word = false;
    for c in text.chars() {
        if c.is_whitespace() {
            in_word = false;
        } else if is_cjk(c) {
            words += 1;
            in_word = false;
        } else if !in_word {
            words += 1;
            in_word = true;
        }
    }
    words
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF)
}

pub fn char_count(text: &str) -> usize {
    text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn frontmatter_is_split_byte_exact() {
        let src = "---\ntitle: Hello\ntags: [a, b]\n---\n# Body\n\ntext\n";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm, "---\ntitle: Hello\ntags: [a, b]\n---\n");
        assert_eq!(body, "# Body\n\ntext\n");
        assert_eq!(format!("{fm}{body}"), src);
    }

    #[test]
    fn frontmatter_absent_returns_empty_prefix() {
        let src = "# Just a note\n";
        let (fm, body) = split_frontmatter(src);
        assert!(fm.is_empty());
        assert_eq!(body, src);
    }

    #[test]
    fn frontmatter_fields_parse_simple_pairs() {
        let src = "---\nname: writer\ndescription: Helps rewrite\n---\nbody";
        let fields = parse_frontmatter_fields(src);
        assert!(fields.contains(&("name".into(), "writer".into())));
        assert!(fields.contains(&("description".into(), "Helps rewrite".into())));
    }

    #[test]
    fn frontmatter_fields_parse_block_scalars() {
        let src = "---\nname: demo\ndescription: >\n  First line\n  second line\n\n  New paragraph\nenabled: true\n---\nbody";
        let fields = parse_frontmatter_fields(src);
        let get = |k: &str| fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.as_str());
        assert_eq!(get("name"), Some("demo"));
        assert_eq!(get("description"), Some("First line second line\nNew paragraph\n"));
        assert_eq!(get("enabled"), Some("true"));

        let literal = "---\ndescription: |-\n  line one\n  line two\n---\nbody";
        let fields = parse_frontmatter_fields(literal);
        let desc = fields.iter().find(|(k, _)| k == "description").map(|(_, v)| v.as_str());
        assert_eq!(desc, Some("line one\nline two"));
    }

    #[test]
    fn wikilinks_extract_alias_and_heading() {
        let body = "See [[使用说明]] and [[Note|alias]] and [[Target#Section]] and [[a#b|c]].";
        assert_eq!(extract_wikilinks(body), vec!["使用说明", "Note", "Target", "a"]);
    }

    #[test]
    fn wikilink_resolves_by_title_path_or_case() {
        let notes = vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("文件夹/嵌套.md"),
            NoteMeta::from_rel("使用说明.md"),
        ];
        assert_eq!(resolve_wikilink(&notes, "使用说明"), Some("使用说明.md".into()));
        assert_eq!(resolve_wikilink(&notes, "嵌套"), Some("文件夹/嵌套.md".into()));
        assert_eq!(resolve_wikilink(&notes, "文件夹/嵌套"), Some("文件夹/嵌套.md".into()));
        assert_eq!(resolve_wikilink(&notes, "missing"), None);
        assert_eq!(resolve_wikilink(&notes, "欢迎"), Some("欢迎.md".into()));
    }

    #[test]
    fn wikilink_new_rel_rejects_traversal() {
        assert_eq!(wikilink_new_rel("新笔记"), "新笔记.md");
        assert_eq!(wikilink_new_rel("目录/笔记"), "目录/笔记.md");
        assert_eq!(wikilink_new_rel("../../etc/passwd"), "etc/passwd.md");
    }

    #[test]
    fn outline_scans_heading_levels() {
        let body = "# One\n\ntext\n## Two\n###### Six\n####### Seven\n#NoSpace\n";
        let items = outline(body);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0], OutlineItem { level: 1, text: "One".into(), line: 0 });
        assert_eq!(items[1], OutlineItem { level: 2, text: "Two".into(), line: 3 });
        assert_eq!(items[2].level, 6);
    }

    #[test]
    fn backlinks_find_notes_linking_to_current() {
        let notes = vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("使用说明.md"),
            NoteMeta::from_rel("其他.md"),
        ];
        let bodies = vec![
            ("欢迎.md".to_string(), "link [[使用说明]]".to_string()),
            ("使用说明.md".to_string(), "self [[使用说明]]".to_string()),
            ("其他.md".to_string(), "[[使用说明|alias]]".to_string()),
        ];
        let found = backlinks(&notes, &bodies, "使用说明.md");
        assert_eq!(found.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["其他.md", "欢迎.md"]);
    }

    #[test]
    fn scan_skips_hidden_dirs_and_sorts() {
        let root = tmp("scan");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::create_dir_all(root.join(".obsidian")).unwrap();
        fs::write(root.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(root.join("欢迎.md"), "hi").unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "nested").unwrap();
        fs::write(root.join("空.md"), "").unwrap();
        let (notes, dirs) = scan(&root);
        assert_eq!(notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["文件夹/嵌套.md", "欢迎.md", "空.md"]);
        assert!(dirs.contains(&"文件夹".to_string()));
        assert!(!dirs.iter().any(|d| d.contains("obsidian")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_moves_note_to_vault_trash_with_relative_path() {
        let root = tmp("trash");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "body").unwrap();
        let rel = trash_note(&root, "文件夹/嵌套.md").unwrap();
        assert_eq!(rel, ".trash/文件夹/嵌套.md");
        assert!(!root.join("文件夹/嵌套.md").exists());
        assert_eq!(fs::read_to_string(root.join(".trash/文件夹/嵌套.md")).unwrap(), "body");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_keeps_directory_and_adds_md() {
        let root = tmp("rename");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "x").unwrap();
        let new_rel = rename_note(&root, "文件夹/嵌套.md", "改名").unwrap();
        assert_eq!(new_rel, "文件夹/改名.md");
        assert!(root.join("文件夹/改名.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_note_into_folder_keeps_content_and_returns_new_rel() {
        let root = tmp("move-ok");
        fs::create_dir_all(root.join("归档/子目录")).unwrap();
        fs::write(root.join("草稿.md"), "正文\n").unwrap();
        let new_rel = move_note(&root, "草稿.md", "归档/子目录").unwrap();
        assert_eq!(new_rel, "归档/子目录/草稿.md");
        assert!(!root.join("草稿.md").exists());
        assert_eq!(fs::read_to_string(root.join(&new_rel)).unwrap(), "正文\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_note_back_to_root_uses_the_bare_name() {
        let root = tmp("move-root");
        fs::create_dir_all(root.join("归档")).unwrap();
        fs::write(root.join("归档/笔记.md"), "x").unwrap();
        let new_rel = move_note(&root, "归档/笔记.md", "").unwrap();
        assert_eq!(new_rel, "笔记.md");
        assert!(root.join("笔记.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_note_refuses_same_name_without_overwriting() {
        let root = tmp("move-conflict");
        fs::create_dir_all(root.join("归档")).unwrap();
        fs::write(root.join("a.md"), "源内容").unwrap();
        fs::write(root.join("归档/a.md"), "已有内容").unwrap();
        let err = move_note(&root, "a.md", "归档").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists, "{err}");
        assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "源内容", "source stays");
        assert_eq!(fs::read_to_string(root.join("归档/a.md")).unwrap(), "已有内容", "destination untouched");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_note_rejects_traversal_missing_target_and_current_folder() {
        let root = tmp("move-invalid");
        fs::create_dir_all(root.join("归档")).unwrap();
        fs::write(root.join("a.md"), "x").unwrap();

        for bad in ["..", "../外面", "/绝对路径", "归档/../../etc"] {
            let err = move_note(&root, "a.md", bad).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{bad}: {err}");
        }
        let err = move_note(&root, "a.md", "不存在").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
        let err = move_note(&root, "a.md", "").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{err}");

        assert!(root.join("a.md").exists(), "failed moves never touch the source");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_and_read_note_roundtrip_creates_dirs() {
        let root = tmp("save");
        write_note(&root, "a/b/c.md", "hello").unwrap();
        assert_eq!(read_note(&root, "a/b/c.md").unwrap(), "hello");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn word_and_char_counts_handle_cjk() {
        assert_eq!(count_words("hello world 你好"), 4);
        assert_eq!(char_count("你好ab"), 4);
    }

    #[test]
    fn ignored_components_cover_build_tool_dirs() {
        for name in ["target", "vendor", "dist", "node_modules", ".git", ".obsidian"] {
            assert!(is_ignored_component(name), "{name} should be ignored");
        }
        for name in ["notes", "target.md", "dist-notes", "vendorized"] {
            assert!(!is_ignored_component(name), "{name} should not be ignored");
        }
    }

    #[test]
    fn ignored_components_cover_syncthing_conflict_files() {
        for name in [
            "笔记.sync-conflict-20261219T123456Z.md",
            "笔记.sync-conflict-20261219-123456.md",
            "a.sync-conflict-x.md",
        ] {
            assert!(is_ignored_component(name), "{name} should be ignored");
        }
        // 合法名字不应被误杀：没有前导点的 "sync-conflict" 片段不是 Syncthing 冲突文件。
        for name in ["sync-conflict-notes.md", "我的sync.md", "conflict.md"] {
            assert!(!is_ignored_component(name), "{name} should not be ignored");
        }
    }

    #[test]
    fn scan_skips_syncthing_conflict_files_and_dot_dirs() {
        let root = tmp("sync-conflict");
        fs::write(root.join("正常.md"), "# 正常\n").unwrap();
        fs::write(
            root.join("正常.sync-conflict-20261219T123456Z.md"),
            "# 冲突副本\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".stfolder")).unwrap();
        fs::write(root.join(".stfolder/a.md"), "a\n").unwrap();
        fs::create_dir_all(root.join(".stversions")).unwrap();
        fs::write(root.join(".stversions/b.md"), "b\n").unwrap();
        fs::create_dir_all(root.join(".trash")).unwrap();
        fs::write(root.join(".trash/c.md"), "c\n").unwrap();
        let (notes, dirs) = scan(&root);
        assert_eq!(
            notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(),
            vec!["正常.md"],
            "{notes:?}"
        );
        assert!(
            !dirs.iter().any(|d| d == ".stfolder" || d == ".stversions" || d == ".trash"),
            "{dirs:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_skips_target_vendor_and_dist_directories() {
        let root = tmp("ignored-dirs");
        for d in ["target", "vendor", "dist"] {
            fs::create_dir_all(root.join(d)).unwrap();
            fs::write(root.join(d).join("junk.md"), "junk").unwrap();
        }
        fs::write(root.join("real.md"), "real").unwrap();
        let (notes, dirs) = scan(&root);
        assert_eq!(notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["real.md"]);
        assert!(dirs.is_empty(), "{dirs:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn scan_skips_symlinks_pointing_outside_the_vault() {
        use std::os::unix::fs::symlink;
        let root = tmp("symlink-outside");
        let outside = tmp("symlink-outside-target");
        fs::create_dir_all(outside.join("sub")).unwrap();
        fs::write(outside.join("secret.md"), "secret").unwrap();
        fs::write(outside.join("sub/deep.md"), "deep").unwrap();
        symlink(outside.join("secret.md"), root.join("外链.md")).unwrap();
        symlink(outside.join("sub"), root.join("外目录")).unwrap();
        symlink(root.join("missing.md"), root.join("坏链.md")).unwrap();
        fs::write(root.join("inside.md"), "inside").unwrap();

        let (notes, dirs) = scan(&root);
        assert_eq!(notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["inside.md"]);
        assert!(dirs.is_empty(), "outside symlink dirs must not appear: {dirs:?}");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn scan_follows_symlinks_that_stay_inside_the_vault() {
        use std::os::unix::fs::symlink;
        let root = tmp("symlink-inside");
        fs::create_dir_all(root.join("real")).unwrap();
        fs::write(root.join("real/a.md"), "a").unwrap();
        symlink(root.join("real/a.md"), root.join("link.md")).unwrap();

        let (notes, _) = scan(&root);
        let rels: Vec<&str> = notes.iter().map(|n| n.rel.as_str()).collect();
        assert!(rels.contains(&"link.md"), "{rels:?}");
        assert!(rels.contains(&"real/a.md"), "{rels:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn scan_counts_notes_reached_through_a_symlinked_dir_once() {
        use std::os::unix::fs::symlink;
        let root = tmp("symlink-dir-once");
        fs::create_dir_all(root.join("real")).unwrap();
        fs::write(root.join("real/a.md"), "a").unwrap();
        symlink(root.join("real"), root.join("alias")).unwrap();

        let (notes, _) = scan(&root);
        assert_eq!(notes.len(), 1, "a symlinked dir must not duplicate notes: {notes:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn scan_does_not_loop_on_symlink_cycles() {
        use std::os::unix::fs::symlink;
        let root = tmp("symlink-cycle");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/note.md"), "n").unwrap();
        symlink(root.join("a"), root.join("a/b/loop")).unwrap();
        symlink(&root, root.join("a/root-loop")).unwrap();

        let (notes, dirs) = scan(&root);
        assert_eq!(notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["a/b/note.md"]);
        assert!(dirs.iter().all(|d| !d.contains("loop")), "{dirs:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_leaves_no_temp_file_and_replaces_content() {
        let root = tmp("atomic-ok");
        write_note(&root, "a.md", "one").unwrap();
        write_note(&root, "a.md", "two").unwrap();
        assert_eq!(read_note(&root, "a.md").unwrap(), "two");
        let names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["a.md".to_string()], "{names:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_failure_keeps_the_original_file() {
        let root = tmp("atomic-fail");
        write_note(&root, "a.md", "original").unwrap();
        let target = root.join("a.md");
        // Occupy the temp path with a directory so creating the temp file fails.
        let tmp_path = root.join(".a.md.tmp-test");
        fs::create_dir_all(&tmp_path).unwrap();
        let err = write_file_atomic_with_tmp(&target, b"clobbered", &tmp_path);
        assert!(err.is_err(), "write should fail when the temp path is unusable");
        assert_eq!(read_note(&root, "a.md").unwrap(), "original");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_tmp_names_are_unique_and_still_cleanable() {
        use std::collections::BTreeSet;
        use std::time::{Duration, SystemTime};

        let root = tmp("tmp-unique");
        let target = root.join("a.md");
        let paths: BTreeSet<PathBuf> = (0..32).map(|_| atomic_tmp_path(&target)).collect();
        assert_eq!(paths.len(), 32, "every atomic write needs its own temp name");
        for path in &paths {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(ATOMIC_TMP_PREFIX), "{name}");
            assert!(is_atomic_tmp_name(name), "cleanup must recognise {name}");
            // The suffix stays all-numeric: <pid>-<seq>-<nanos>, independent of the target.
            let suffix = name.strip_prefix(ATOMIC_TMP_PREFIX).unwrap();
            assert_eq!(suffix.split('-').count(), 3, "{name}");
            assert!(
                suffix.split('-').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
                "{name} must keep the numeric <pid>-<seq>-<nanos> shape"
            );
            fs::write(path, "x").unwrap();
        }

        // An old-style cleanup pass removes every abandoned temp file.
        let now = SystemTime::now() + Duration::from_secs(2 * 60 * 60);
        let removed = cleanup_stale_tmp_files(&root, now, TMP_FILE_MAX_AGE);
        assert_eq!(removed.len(), 32, "{removed:?}");
        assert!(paths.iter().all(|p| !p.exists()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_file_name_replaces_windows_illegal_characters() {
        assert_eq!(sanitize_file_name("a<b>c:d\"e|f?g*h"), "a_b_c_d_e_f_g_h");
        assert_eq!(sanitize_file_name("a/b\\c"), "a_b_c");
        assert_eq!(sanitize_file_name("trailing . "), "trailing");
        assert_eq!(sanitize_file_name("   "), "未命名");
        assert_eq!(sanitize_file_name(".."), "未命名");
    }

    #[test]
    fn windows_reserved_names_are_detected_and_escaped() {
        for name in ["CON", "con", "Prn", "AUX", "nul", "COM1", "com9", "LPT1", "lpt9", "CON.md"] {
            assert!(is_windows_reserved_name(name), "{name} should be reserved");
        }
        for name in ["CONSOLE", "COM10", "COM0", "LPT", "aux-notes", "notes"] {
            assert!(!is_windows_reserved_name(name), "{name} should not be reserved");
        }
        assert_eq!(sanitize_file_name("CON"), "CON_");
        assert_eq!(sanitize_file_name("com1"), "com1_");
    }

    #[test]
    fn wikilink_new_rel_cleans_illegal_and_reserved_names() {
        assert_eq!(wikilink_new_rel("CON"), "CON_.md");
        assert_eq!(wikilink_new_rel("目录/CON"), "目录/CON_.md");
        assert_eq!(wikilink_new_rel("a:b/c*d"), "a_b/c_d.md");
        assert_eq!(wikilink_new_rel("lpt1"), "lpt1_.md");
    }

    #[test]
    fn rename_sanitizes_illegal_characters_and_keeps_directory() {
        let root = tmp("rename-sanitize");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "x").unwrap();
        let new_rel = rename_note(&root, "文件夹/嵌套.md", "改名:版本?").unwrap();
        assert_eq!(new_rel, "文件夹/改名_版本_.md");
        assert!(root.join("文件夹/改名_版本_.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn split_wikilink_anchor_handles_heading_only_and_alias_free_forms() {
        assert_eq!(split_wikilink_anchor("目标#小节"), ("目标", Some("小节")));
        assert_eq!(split_wikilink_anchor("目标"), ("目标", None));
        assert_eq!(split_wikilink_anchor("#小节"), ("", Some("小节")));
        assert_eq!(split_wikilink_anchor("目标#"), ("目标", None));
    }

    #[test]
    fn heading_byte_offset_points_at_the_heading_line() {
        let body = "# 一\n\ntext\n## 二 小节\nmore\n";
        let off = heading_byte_offset(body, "二 小节").unwrap();
        assert_eq!(&body[off..], "## 二 小节\nmore\n");
        assert_eq!(heading_byte_offset(body, "缺失"), None);
        assert_eq!(heading_byte_offset(body, ""), None);
        let crlf = "# A\r\n## B\r\nx\r\n";
        let off = heading_byte_offset(crlf, "b").unwrap();
        assert_eq!(&crlf[off..], "## B\r\nx\r\n");
    }

    #[test]
    fn atomic_tmp_names_match_only_our_temp_pattern() {
        for name in [
            ".runenote-tmp-123-4-5678",
            ".runenote-tmp-0-0-0",
            ".a.md.tmp-123",
            ".note.tmp-42-7",
            ".x.tmp-0",
        ] {
            assert!(is_atomic_tmp_name(name), "{name} should match");
        }
        for name in [
            ".runenote-tmp-",
            ".runenote-tmp-123",
            ".runenote-tmp-12-34",
            ".runenote-tmp-1-2-x",
            ".runenote-tmpfile",
            ".runenote-notes.md",
            "runenote-tmp-1-2-3",
            "a.md.tmp-123",
            ".a.md.tmp",
            ".tmp-1",
            ".a.md.tmp-x",
            ".a.md.tmp-1-x",
            ".gitignore",
            "note.md",
        ] {
            assert!(!is_atomic_tmp_name(name), "{name} should not match");
        }
    }

    #[test]
    fn stale_tmp_cleanup_removes_only_old_atomic_temp_files() {
        use std::time::{Duration, SystemTime};
        let root = tmp("tmp-cleanup");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join(".a.md.tmp-123"), "x").unwrap();
        fs::write(root.join("sub/.b.md.tmp-456-1"), "x").unwrap();
        fs::write(root.join(".runenote-tmp-4242-7-123456789"), "x").unwrap();
        // Not our naming: must survive even when old.
        fs::write(root.join(".keep.tmp"), "x").unwrap();
        fs::write(root.join(".runenote-notes.md"), "x").unwrap();
        fs::write(root.join("note.md"), "x").unwrap();

        let now = SystemTime::now() + Duration::from_secs(2 * 60 * 60);
        let removed = cleanup_stale_tmp_files(&root, now, TMP_FILE_MAX_AGE);
        assert_eq!(
            removed,
            vec![".a.md.tmp-123", ".runenote-tmp-4242-7-123456789", "sub/.b.md.tmp-456-1"]
        );
        assert!(!root.join(".a.md.tmp-123").exists());
        assert!(!root.join(".runenote-tmp-4242-7-123456789").exists());
        assert!(!root.join("sub/.b.md.tmp-456-1").exists());
        assert!(root.join(".keep.tmp").exists(), "user file must not be removed");
        assert!(root.join(".runenote-notes.md").exists(), "user file must not be removed");
        assert!(root.join("note.md").exists());

        // A fresh temp file (younger than the max age) is left alone.
        fs::write(root.join(".c.md.tmp-789"), "x").unwrap();
        assert!(cleanup_stale_tmp_files(&root, SystemTime::now(), TMP_FILE_MAX_AGE).is_empty());
        assert!(root.join(".c.md.tmp-789").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_tmp_name_is_short_and_independent_of_the_target_basename() {
        let root = tmp("tmp-longname-shape");
        // 80 Chinese chars = 240 bytes, plus ".md" = 243 bytes (the NAS note was 241).
        let long = format!("{}.md", "长".repeat(80));
        assert_eq!(long.len(), 243);
        let long_tmp = atomic_tmp_path(&root.join(&long));
        let short_tmp = atomic_tmp_path(&root.join("a.md"));
        assert_eq!(long_tmp.parent(), Some(root.as_path()));
        assert_eq!(short_tmp.parent(), Some(root.as_path()));
        for tmp_path in [&long_tmp, &short_tmp] {
            let name = tmp_path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(ATOMIC_TMP_PREFIX), "{name}");
            assert!(name.len() <= 64, "temp name is {} bytes: {name}", name.len());
            assert!(is_atomic_tmp_name(name), "{name}");
        }
        assert!(
            !long_tmp.to_string_lossy().contains(&long),
            "the target name must not leak into the temp name"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn long_chinese_note_name_saves_atomically_and_cleans_up() {
        use std::time::{Duration, SystemTime};
        let root = tmp("long-note-save");
        let dir = "真实笔记目录";
        let file = format!("{}.md", "笔记".repeat(40)); // 240 bytes + ".md"
        let rel = format!("{dir}/{file}");
        assert_eq!(file.len(), 243);
        assert!(file.len() <= 255, "single component must fit the filesystem limit");
        assert!(rel.len() <= 1024);
        let content = "---\ntitle: 长文件名\n---\n\n正文\n";

        let path = write_note(&root, &rel, content).unwrap();
        assert_eq!(read_note(&root, &rel).unwrap(), content);
        // A second write replaces the note in place; no temp file is left behind.
        write_note(&root, &rel, "第二版\n").unwrap();
        assert_eq!(read_note(&root, &rel).unwrap(), "第二版\n");
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![file.clone()], "{names:?}");

        // The new short temp name is still picked up by the stale-file cleanup.
        let stale = atomic_tmp_path(&path);
        fs::write(&stale, "x").unwrap();
        let now = SystemTime::now() + Duration::from_secs(2 * 60 * 60);
        let removed = cleanup_stale_tmp_files(&root, now, TMP_FILE_MAX_AGE);
        let stale_name = stale.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(removed, vec![format!("{dir}/{stale_name}")]);
        assert!(!stale.exists());
        assert!(path.exists(), "the real note must survive cleanup");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_records_modification_times() {
        let root = tmp("mtimes");
        fs::write(root.join("a.md"), "a").unwrap();
        let (notes, _) = scan(&root);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].mtime > 0, "mtime should be captured from the filesystem");
        assert_eq!(NoteMeta::from_rel("a.md").mtime, 0);
        let _ = fs::remove_dir_all(&root);
    }

    // #69: the budgeted walk yields exactly the same notes/dirs as the one-shot scan.
    #[test]
    fn incremental_scan_matches_the_one_shot_scan() {
        let root = tmp("incremental");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("one.md"), "1").unwrap();
        fs::write(root.join("a/two.md"), "2").unwrap();
        fs::write(root.join("a/b/three.md"), "3").unwrap();
        fs::write(root.join("a/skip.txt"), "x").unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join(".hidden/four.md"), "4").unwrap();

        let (notes, dirs) = scan(&root);
        let mut session = ScanSession::new(&root);
        let mut calls = 0;
        while !session.step(2) {
            calls += 1;
            assert!(calls < 100, "the walk must make progress");
        }
        assert!(calls > 1, "a budget of 2 entries must need several steps");
        let (inc_notes, inc_dirs) = session.finish();
        assert_eq!(
            inc_notes.iter().map(|n| &n.rel).collect::<Vec<_>>(),
            notes.iter().map(|n| &n.rel).collect::<Vec<_>>()
        );
        assert_eq!(inc_dirs, dirs);
        let _ = fs::remove_dir_all(&root);
    }

    // #69: the file counter grows while stepping and feeds the sidebar progress text.
    #[test]
    fn scan_progress_counts_files_as_they_are_found() {
        let root = tmp("progress");
        for i in 0..5 {
            fs::write(root.join(format!("n{i}.md")), "x").unwrap();
        }
        let mut session = ScanSession::new(&root);
        assert_eq!(session.found(), 0);
        assert!(session.progress_label().contains("已 0 个文件"), "{}", session.progress_label());
        assert!(!session.step(1), "one entry is not the whole vault");
        assert_eq!(session.found(), 1);
        assert!(session.progress_label().contains("已 1 个文件"), "{}", session.progress_label());
        while !session.step(10) {}
        assert_eq!(session.found(), 5);
        let _ = fs::remove_dir_all(&root);
    }
}

/// Convert `[[wikilink]]` / `[[target|alias]]` occurrences into Markdown links that the
/// preview renderer can route back to the vault through the `runenote://wikilink/` scheme.
pub fn wikilinks_to_markdown(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("]]") {
            let inner = &after[..end];
            let (raw_target, alias) = match inner.split_once('|') {
                Some((t, a)) => (t, Some(a)),
                None => (inner, None),
            };
            let target = raw_target.split('#').next().unwrap_or(raw_target).trim();
            let anchor = raw_target.split_once('#').map(|(_, a)| a.trim()).filter(|a| !a.is_empty());
            let label = alias.unwrap_or(raw_target).trim();
            if target.is_empty() {
                out.push_str(&rest[start..start + 2 + end + 2]);
            } else {
                out.push('[');
                out.push_str(label);
                out.push_str("](runenote://wikilink/");
                out.push_str(target);
                if let Some(a) = anchor {
                    out.push('#');
                    out.push_str(a);
                }
                out.push(')');
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod wikilink_md_tests {
    use super::*;

    #[test]
    fn converts_wikilinks_with_alias_and_anchor() {
        let md = wikilinks_to_markdown("见 [[使用说明]] 和 [[欢迎|首页]] 以及 [[目标#小节]]");
        assert_eq!(
            md,
            "见 [使用说明](runenote://wikilink/使用说明) 和 [首页](runenote://wikilink/欢迎) 以及 [目标#小节](runenote://wikilink/目标#小节)"
        );
    }

    #[test]
    fn leaves_unclosed_brackets_untouched() {
        assert_eq!(wikilinks_to_markdown("a [[b"), "a [[b");
    }

    #[test]
    fn alias_wikilink_keeps_anchor_in_url() {
        assert_eq!(
            wikilinks_to_markdown("[[目标#小节|别名]]"),
            "[别名](runenote://wikilink/目标#小节)"
        );
    }
}
