//! Virtual views v1 — saved searches persisted in `<vault>/.runenote/views.json`.
//!
//! Pure storage + query module for the Wave 1 lane `arch-views`.
//! It never moves, copies, renames or deletes notes, and it never creates physical
//! folders: the only filesystem touch is `create_dir_all(.runenote)` plus an atomic,
//! owner-only (0600 on Unix) write of `views.json`.
//!
//! ## JSON model (`version: 1`)
//!
//! ```json
//! {
//!   "version": 1,
//!   "views": [
//!     { "id": "view-1", "name": "会议笔记", "query": "会议", "folder": "工作/2026", "tags": ["工作"] }
//!   ]
//! }
//! ```
//!
//! - `id` — stable handle. Generated deterministically from `name` (ASCII slug,
//!   `view-<n>` fallback) when absent; collisions get `-2`, `-3`, … appended.
//! - `name` — display name; must be unique and non-empty, validated on add/update.
//! - `query` — whitespace-separated keywords. Every term must match the note title,
//!   vault-relative path or body (AND across terms, case-insensitive).
//! - `folder` — optional vault-relative prefix; only notes under that folder match.
//! - `tags` — tolerated in v1. When present, frontmatter `tags` must contain every
//!   listed tag (case-insensitive, tolerant parsing); otherwise ignored.
//!
//! ## Built-in views (not persisted, always available)
//!
//! `ViewSpec::all()`, `ViewSpec::recent(N)` and `ViewSpec::unfiled()`.
//!
//! ## Tolerance
//!
//! Missing file, unreadable file or invalid JSON yields an empty view set — never a
//! panic. Duplicate or empty-named entries found in the file are skipped on load.
//!
//! ## Char safety
//!
//! All matching runs on `str`/char boundaries; no byte indexing, so UTF-8 note
//! contents and names are handled correctly.

#![allow(dead_code)] // Wave 1 `arch-views` lane: standalone module, not wired into the shell yet.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::vault::NoteMeta;

pub const VIEWS_DIR: &str = ".runenote";
pub const VIEWS_FILE: &str = ".runenote/views.json";
pub const VIEWS_VERSION: u32 = 1;

/// A user-saved view. `id` is the stable handle; `name` must be unique and non-empty.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct View {
    pub id: String,
    pub name: String,
    pub query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ViewsFile {
    pub version: u32,
    pub views: Vec<View>,
}

impl Default for ViewsFile {
    fn default() -> Self {
        Self { version: VIEWS_VERSION, views: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddError {
    EmptyName,
    DuplicateName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    NotFound,
    EmptyName,
    DuplicateName,
}

/// In-memory view set bound to a vault root. Loaded lazily from disk; the caller
/// decides when to persist with [`ViewsStore::save`].
pub struct ViewsStore {
    root: PathBuf,
    path: PathBuf,
    views: Vec<View>,
}

impl ViewsStore {
    pub fn new(vault_root: &Path) -> Self {
        Self { root: vault_root.to_path_buf(), path: vault_root.join(VIEWS_FILE), views: Vec::new() }
    }

    pub fn vault_root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn views(&self) -> &[View] {
        &self.views
    }

    /// Load from `<vault_root>/.runenote/views.json`. Missing file, unreadable file or
    /// invalid JSON yields an empty store — never a panic. Invalid entries (empty or
    /// duplicate names) are skipped, so a damaged file never crashes the caller.
    pub fn load(vault_root: &Path) -> io::Result<Self> {
        let path = vault_root.join(VIEWS_FILE);
        let views = match fs::read_to_string(&path) {
            Ok(text) => normalize_views(
                serde_json::from_str::<ViewsFile>(&text).unwrap_or_default().views,
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => Vec::new(),
        };
        Ok(Self { root: vault_root.to_path_buf(), path, views })
    }

    pub fn find_by_id(&self, id: &str) -> Option<&View> {
        self.views.iter().find(|v| v.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&View> {
        self.views.iter().find(|v| v.name == name)
    }

    /// Validate and add a view. The id is generated when empty; `name` is trimmed and
    /// must be unique. Returns [`AddError`] on validation failure without touching the
    /// store.
    pub fn add(&mut self, view: View) -> Result<(), AddError> {
        let name = view.name.trim().to_string();
        if name.is_empty() {
            return Err(AddError::EmptyName);
        }
        if self.views.iter().any(|v| v.name == name) {
            return Err(AddError::DuplicateName);
        }
        let mut view = view;
        view.name = name;
        view.id = resolve_id(&view, &self.views);
        self.views.push(view);
        Ok(())
    }

    /// Replace the view with `id`. `name` must stay unique among the other views; the
    /// id on the passed view is ignored, the stored id stays stable.
    pub fn update(&mut self, id: &str, view: View) -> Result<(), UpdateError> {
        let idx = match self.views.iter().position(|v| v.id == id) {
            Some(idx) => idx,
            None => return Err(UpdateError::NotFound),
        };
        let name = view.name.trim().to_string();
        if name.is_empty() {
            return Err(UpdateError::EmptyName);
        }
        if self.views.iter().any(|v| v.id != id && v.name == name) {
            return Err(UpdateError::DuplicateName);
        }
        let mut view = view;
        view.id = id.to_string();
        view.name = name;
        self.views[idx] = view;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Option<View> {
        let idx = self.views.iter().position(|v| v.id == id)?;
        Some(self.views.remove(idx))
    }

    /// Atomically write `views.json` (0600 on Unix) into `.runenote`, creating the
    /// directory if needed. A failure leaves any previous file untouched.
    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = ViewsFile { version: VIEWS_VERSION, views: self.views.clone() };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        write_views_atomic(&self.path, text.as_bytes())
    }
}

/// Either a persisted user view or an in-memory built-in view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewSpec {
    User(View),
    Builtin(Builtin),
}

/// Built-in views that never hit the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// Every note.
    All,
    /// The `limit` most recently modified notes.
    Recent { limit: usize },
    /// Notes sitting directly in the vault root (no `/` in their relative path).
    Unfiled,
}

impl ViewSpec {
    pub fn all() -> Self {
        Self::Builtin(Builtin::All)
    }

    pub fn recent(limit: usize) -> Self {
        Self::Builtin(Builtin::Recent { limit })
    }

    pub fn unfiled() -> Self {
        Self::Builtin(Builtin::Unfiled)
    }

    pub fn is_builtin(&self) -> bool {
        matches!(self, ViewSpec::Builtin(_))
    }
}

/// Apply a view spec to `notes` and return the matching vault-relative paths, newest
/// first by `mtime` then by relative path.
///
/// `bodies` maps rel → body text for body/frontmatter matching; notes without a body
/// entry are matched on title/path only. `limit == 0` means no cap — for the built-in
/// `Recent`, its own `limit` still applies and is combined with `limit`.
///
/// All matching is case-insensitive, runs on `str`/char boundaries (UTF-8 safe), and
/// never touches the filesystem or any note file.
pub fn apply_view<S: AsRef<str>, B: AsRef<str>>(
    spec: &ViewSpec,
    notes: &[NoteMeta],
    bodies: &[(S, B)],
    limit: usize,
) -> Vec<String> {
    let borrowed: Vec<(&str, &str)> =
        bodies.iter().map(|(rel, body)| (rel.as_ref(), body.as_ref())).collect();
    apply_view_borrowed(spec, notes, &borrowed, limit)
}

/// Borrowing variant of [`apply_view`]: `bodies` is a slice of `(rel, body)` string
/// pairs, so a caller that already owns the bodies elsewhere (e.g. `AppState`'s body
/// cache) can filter without cloning ~90 MB of note text. Results are identical to
/// [`apply_view`].
pub fn apply_view_borrowed(
    spec: &ViewSpec,
    notes: &[NoteMeta],
    bodies: &[(&str, &str)],
    limit: usize,
) -> Vec<String> {
    // Query terms and tag filters are derived once per call, not once per note.
    let (terms, tag_terms) = match spec {
        ViewSpec::User(view) => (view_terms(&view.query), lower_tags(view.tags.as_deref())),
        _ => (Vec::new(), Vec::new()),
    };
    let needs_body = !terms.is_empty() || !tag_terms.is_empty();
    let matchers: Vec<LowerMatcher> = terms.iter().map(|term| LowerMatcher::new(term)).collect();

    // rel → body lookup, only when this spec actually reads bodies. The first
    // duplicate wins, matching the previous `entry(..).or_insert(..)` behaviour.
    let body_by_rel: HashMap<&str, &str> = if needs_body {
        let mut map = HashMap::with_capacity(bodies.len());
        for &(rel, body) in bodies {
            map.entry(rel).or_insert(body);
        }
        map
    } else {
        HashMap::new()
    };

    // Keep borrowed rels while filtering/sorting; only the final rows are cloned.
    let mut selected: Vec<(u128, &str)> = Vec::with_capacity(notes.len());
    match spec {
        ViewSpec::Builtin(Builtin::All) | ViewSpec::Builtin(Builtin::Recent { .. }) => {
            selected.extend(notes.iter().map(|note| (note.mtime, note.rel.as_str())));
        }
        ViewSpec::Builtin(Builtin::Unfiled) => {
            selected.extend(
                notes
                    .iter()
                    .filter(|note| !note.rel.contains('/'))
                    .map(|note| (note.mtime, note.rel.as_str())),
            );
        }
        ViewSpec::User(view) => {
            let folder = normalized_folder(view.folder.as_deref());
            for note in notes {
                let rel = note.rel.as_str();
                if !folder_matches(rel, folder) {
                    continue;
                }
                let body =
                    if needs_body { body_by_rel.get(rel).copied().unwrap_or("") } else { "" };
                if !query_matches(&note.title, rel, body, &matchers) {
                    continue;
                }
                if !tags_match(body, &tag_terms) {
                    continue;
                }
                selected.push((note.mtime, rel));
            }
        }
    }

    selected.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));

    let user_cap = if limit == 0 { usize::MAX } else { limit };
    let cap = match spec {
        ViewSpec::Builtin(Builtin::Recent { limit }) => (*limit).min(user_cap),
        _ => user_cap,
    };
    selected.truncate(cap);
    selected.into_iter().map(|(_, rel)| rel.to_string()).collect()
}

/// Trimmed folder prefix, or `None` when the folder is absent/empty.
fn normalized_folder(folder: Option<&str>) -> Option<&str> {
    let folder = folder?.trim().trim_matches('/');
    if folder.is_empty() { None } else { Some(folder) }
}

/// `folder` is a vault-relative prefix: notes directly in that folder (or nested under
/// it) match. `None` matches everything.
fn folder_matches(rel: &str, folder: Option<&str>) -> bool {
    match folder {
        Some(folder) => rel == folder || rel.starts_with(folder),
        None => true,
    }
}

/// Whitespace-separated, lowercased query terms.
fn view_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(|t| t.to_lowercase()).collect()
}

/// Lowercased tag filters; empty when the view has none.
fn lower_tags(tags: Option<&[String]>) -> Vec<String> {
    tags.map(|tags| tags.iter().map(|tag| tag.to_lowercase()).collect()).unwrap_or_default()
}

/// Every term must appear in the title, relative path or body (AND across terms,
/// case-insensitive substring match). Empty query matches everything.
fn query_matches(title: &str, rel: &str, body: &str, terms: &[LowerMatcher]) -> bool {
    terms.iter().all(|term| term.matches(title) || term.matches(rel) || term.matches(body))
}

/// Prepared case-insensitive substring matcher, equivalent to
/// `haystack.to_lowercase().contains(needle)` for an already-lowercase needle, but it
/// lowercases the haystack on the fly instead of allocating a full lowercase copy
/// (the old per-note `body.to_lowercase()` allocated ~90 MB per vault query).
struct LowerMatcher {
    needle: String,
    pattern: Vec<char>,
    /// KMP failure table for `pattern`.
    fail: Vec<usize>,
    /// `pattern` as bytes when it is pure ASCII (fast path for ASCII haystacks).
    ascii: Option<Vec<u8>>,
    /// All pattern chars are caseless and can never be produced by lowercasing a
    /// different char, so a plain substring search is exact.
    literal_safe: bool,
    /// Whether `pattern` contains σ/ς, the only chars affected by contextual casing.
    has_sigma: bool,
}

impl LowerMatcher {
    fn new(needle: &str) -> Self {
        let pattern: Vec<char> = needle.chars().collect();
        let mut fail = vec![0usize; pattern.len()];
        let mut k = 0usize;
        for i in 1..pattern.len() {
            while k > 0 && pattern[i] != pattern[k] {
                k = fail[k - 1];
            }
            if pattern[i] == pattern[k] {
                k += 1;
            }
            fail[i] = k;
        }
        Self {
            needle: needle.to_string(),
            ascii: needle.is_ascii().then(|| needle.as_bytes().to_vec()),
            literal_safe: pattern.iter().all(|&c| literal_safe_char(c)),
            has_sigma: pattern.iter().any(|&c| c == 'σ' || c == 'ς'),
            pattern,
            fail,
        }
    }

    /// True when the lowercased haystack contains the pattern.
    fn matches(&self, haystack: &str) -> bool {
        if self.pattern.is_empty() {
            return true;
        }
        // CJK/digits/punctuation: no char lowercases into these, so the plain
        // substring search is exactly equivalent (and uses the std two-way search).
        if self.literal_safe {
            return haystack.contains(&self.needle);
        }
        if haystack.is_ascii() {
            // Lowercasing ASCII stays ASCII, so a non-ASCII pattern cannot match.
            let Some(needle) = self.ascii.as_deref() else { return false };
            return haystack.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle));
        }
        if self.ascii.is_some() {
            return self.matches_ascii_needle(haystack);
        }
        // `str::to_lowercase` has exactly one context-sensitive mapping (Greek final
        // sigma). Only a pattern containing sigma can observe it, so keep the exact
        // legacy result for that rare input.
        if self.has_sigma && haystack.contains('\u{03A3}') {
            return haystack.to_lowercase().contains(&self.needle);
        }
        let mut q = 0usize;
        for c in haystack.chars() {
            if c.is_ascii() {
                self.feed(c.to_ascii_lowercase(), &mut q);
                if q == self.pattern.len() {
                    return true;
                }
            } else if c.is_uppercase() || is_titlecase(c) {
                // Every char with a lowercase mapping is either uppercase or one
                // of the 31 titlecase chars (verified across all of Unicode).
                for lc in c.to_lowercase() {
                    self.feed(lc, &mut q);
                    if q == self.pattern.len() {
                        return true;
                    }
                }
            } else {
                self.feed(c, &mut q);
                if q == self.pattern.len() {
                    return true;
                }
            }
        }
        false
    }

    /// ASCII pattern against a non-ASCII haystack. Only `İ` (→ `i` + U+0307) and
    /// `K` (Kelvin, → `k`) can lowercase into ASCII; every other non-ASCII char
    /// breaks the match, so no per-char `to_lowercase()` is needed.
    fn matches_ascii_needle(&self, haystack: &str) -> bool {
        let mut q = 0usize;
        for c in haystack.chars() {
            if c.is_ascii() {
                self.feed(c.to_ascii_lowercase(), &mut q);
            } else if c == '\u{212A}' {
                self.feed('k', &mut q);
            } else if c == '\u{0130}' {
                // The combining dot that follows cannot extend an ASCII match.
                self.feed('i', &mut q);
                if q == self.pattern.len() {
                    return true;
                }
                q = 0;
                continue;
            } else {
                q = 0;
                continue;
            }
            if q == self.pattern.len() {
                return true;
            }
        }
        false
    }

    /// Advance the KMP state by one lowercased char.
    fn feed(&self, lc: char, q: &mut usize) {
        while *q > 0 && self.pattern[*q] != lc {
            *q = self.fail[*q - 1];
        }
        if self.pattern[*q] == lc {
            *q += 1;
        }
    }
}

/// True for chars that are caseless and never produced by lowercasing another char,
/// so a literal substring search is exact for needles made only of them.
fn literal_safe_char(c: char) -> bool {
    match c as u32 {
        // ASCII digits, punctuation and space.
        0x20..=0x40 | 0x5B..=0x60 | 0x7B..=0x7E => true,
        // CJK Unified Ideographs (+ Extension A and compatibility ideographs).
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => true,
        // Hangul syllables.
        0xAC00..=0xD7A3 => true,
        _ => false,
    }
}

/// Titlecase chars (`Lt`) have a lowercase mapping but are not `is_uppercase()`.
fn is_titlecase(c: char) -> bool {
    matches!(
        c,
        '\u{01C5}'
            | '\u{01C8}'
            | '\u{01CB}'
            | '\u{01F2}'
            | '\u{1F88}'..='\u{1F8F}'
            | '\u{1F98}'..='\u{1F9F}'
            | '\u{1FA8}'..='\u{1FAF}'
            | '\u{1FBC}'
            | '\u{1FCC}'
            | '\u{1FFC}'
    )
}

/// When `tags` is non-empty (already lowercased), every listed tag must appear in the
/// note's frontmatter `tags` (case-insensitive). Empty tags match everything.
fn tags_match(body: &str, tags: &[String]) -> bool {
    if tags.is_empty() {
        return true;
    }
    let note_tags = frontmatter_tags(body);
    tags.iter().all(|tag| note_tags.contains(tag))
}

/// Tolerant frontmatter `tags` extraction: `[a, b]`, `a, b`, `- a\n- b`,
/// `"a" 'b'` are all accepted; matching is case-insensitive.
fn frontmatter_tags(body: &str) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    let prefix = frontmatter_prefix(body);
    if prefix.is_empty() {
        return tags;
    }
    for (key, value) in crate::vault::parse_frontmatter_fields(prefix) {
        if key.eq_ignore_ascii_case("tags") {
            for token in tag_tokens(&value) {
                let token = token.to_lowercase();
                if !token.is_empty() {
                    tags.insert(token);
                }
            }
        }
    }
    tags
}

/// Borrowed frontmatter prefix (including the closing delimiter line), using the same
/// boundary rules as [`crate::vault::split_frontmatter`]. Parsing just this prefix
/// keeps the tags path from copying whole note bodies.
fn frontmatter_prefix(content: &str) -> &str {
    let bytes = content.as_bytes();
    if !(bytes.starts_with(b"---\n") || bytes.starts_with(b"---\r\n")) {
        return "";
    }
    let Some(first_nl) = content.find('\n') else { return "" };
    let mut pos = first_nl + 1;
    while pos <= bytes.len() {
        let line_end = content[pos..].find('\n').map(|i| pos + i).unwrap_or(bytes.len());
        let mut line = &content[pos..line_end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        if line == "---" {
            let end = if line_end < bytes.len() { line_end + 1 } else { line_end };
            return &content[..end];
        }
        if line_end >= bytes.len() {
            break;
        }
        pos = line_end + 1;
    }
    ""
}

fn tag_tokens(value: &str) -> Vec<String> {
    let normalized: String = value
        .chars()
        .map(|c| match c {
            ',' | '[' | ']' | '\n' | '\r' | '-' | '|' => ' ',
            _ => c,
        })
        .collect();
    normalized
        .split_whitespace()
        .map(|t| t.trim_matches('"').trim_matches('\'').to_string())
        .collect()
}

/// Resolve a stable id for `view` against `existing`: a caller-supplied non-empty id is
/// kept unless it collides, in which case `-2`, `-3`, … is appended; an empty id is
/// generated deterministically from `name`.
fn resolve_id(view: &View, existing: &[View]) -> String {
    resolve_id_with(&view.id, &view.name, |id| existing.iter().any(|v| v.id == id))
}

/// Shared id resolution: keep `requested` when free, otherwise suffix `-2`, `-3`, …
/// (or derive a slug from `name` when `requested` is empty).
fn resolve_id_with(requested: &str, name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !requested.is_empty() && !taken(requested) {
        return requested.to_string();
    }
    let base = if requested.is_empty() {
        let slug = slugify(name);
        if slug.is_empty() { "view".to_string() } else { slug }
    } else {
        requested.to_string()
    };
    let mut id = base.clone();
    let mut n = 2u64;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn slugify(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or('-') } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<&str>>()
        .join("-")
}

/// Skip empty-named entries and duplicate names (first wins); give stable ids to
/// entries missing one.
fn normalize_views(views: Vec<View>) -> Vec<View> {
    let mut names = BTreeSet::new();
    // Hash set keeps id resolution O(1) per view instead of scanning `out` (O(n²)
    // for the 2000-view file measured in the audit).
    let mut ids: HashSet<String> = HashSet::new();
    let mut out: Vec<View> = Vec::new();
    for mut view in views {
        let name = view.name.trim().to_string();
        if name.is_empty() || !names.insert(name.clone()) {
            continue;
        }
        view.name = name;
        view.id = resolve_id_with(&view.id, &view.name, |id| ids.contains(id));
        ids.insert(view.id.clone());
        out.push(view);
    }
    out
}

/// Atomic, owner-only write of `views.json`: sibling temp file in `.runenote`, then
/// `rename`. Any failure removes the temp file and leaves the target untouched.
fn write_views_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = match path.parent() {
        Some(dir) => dir.join(format!(".views.json.{}.tmp", std::process::id())),
        None => PathBuf::from(format!(".views.json.{}.tmp", std::process::id())),
    };
    let file = (|| -> io::Result<fs::File> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
        }
        #[cfg(not(unix))]
        {
            fs::File::create(&tmp)
        }
    })();
    let mut file = match file {
        Ok(f) => f,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    if let Err(e) = file.write_all(data).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_root() -> PathBuf {
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("runenote-views-{}-{}", std::process::id(), n))
    }

    fn note(rel: &str, mtime: u128) -> NoteMeta {
        NoteMeta::from_rel_mtime(rel, mtime)
    }

    fn bodies(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(rel, body)| (rel.to_string(), body.to_string()))
            .collect()
    }

    fn empty_bodies() -> Vec<(String, String)> {
        Vec::new()
    }

    #[test]
    fn load_missing_file_and_missing_root_yield_empty_store() {
        let root = temp_root();
        let store = ViewsStore::load(&root).unwrap();
        assert!(store.views().is_empty());
        assert_eq!(store.path(), root.join(VIEWS_FILE));
    }

    #[test]
    fn bad_json_falls_back_to_empty_without_panic() {
        let root = temp_root();
        fs::create_dir_all(root.join(VIEWS_DIR)).unwrap();
        for garbage in ["{ not json ", r#"{"version": 1, "views": not-an-array}"#, ""] {
            fs::write(root.join(VIEWS_FILE), garbage).unwrap();
            let store = ViewsStore::load(&root).unwrap();
            assert!(store.views().is_empty(), "garbage {garbage:?}");
        }
    }

    #[test]
    fn save_creates_views_dir_when_absent() {
        let root = temp_root();
        assert!(!root.join(VIEWS_DIR).exists());
        let mut store = ViewsStore::new(&root);
        let mut view = View::default();
        view.name = "X".into();
        store.add(view).unwrap();
        store.save().unwrap();
        assert!(root.join(VIEWS_DIR).is_dir());
        assert!(root.join(VIEWS_FILE).is_file());
    }

    #[test]
    fn roundtrip_preserves_version_names_tags_and_ids() {
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        let mut store = ViewsStore::new(&root);
        let view = View {
            id: String::new(),
            name: "会议笔记".into(),
            query: "会议".into(),
            folder: Some("工作/2026".into()),
            tags: Some(vec!["工作".into()]),
        };
        store.add(view.clone()).unwrap();
        store.save().unwrap();

        let raw = fs::read_to_string(root.join(VIEWS_FILE)).unwrap();
        assert!(raw.contains("\"version\": 1"), "{raw}");
        assert!(raw.contains("会议笔记"), "{raw}");
        assert!(raw.contains("工作/2026"), "{raw}");
        assert!(raw.contains("\"工作\""), "{raw}");

        let loaded = ViewsStore::load(&root).unwrap();
        let mut expected = view;
        expected.id = "会议笔记".into();
        assert_eq!(loaded.views(), &[expected]);
        // Re-loading is stable: no new ids, no duplicates.
        let again = ViewsStore::load(&root).unwrap();
        assert_eq!(again.views(), loaded.views());
    }

    #[cfg(unix)]
    #[test]
    fn views_file_is_owner_only_and_no_temp_left() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        let mut store = ViewsStore::new(&root);
        let mut view = View::default();
        view.name = "X".into();
        store.add(view).unwrap();
        store.save().unwrap();

        let dir = root.join(VIEWS_DIR);
        let entries: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries.len(), 1, "no temp files left: {entries:?}");
        assert!(entries.iter().any(|e| e == "views.json"));

        let mode = fs::metadata(dir.join("views.json")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "views.json must be 0600, got {mode:o}");
    }

    #[test]
    fn add_rejects_empty_and_duplicate_names() {
        let root = temp_root();
        let mut store = ViewsStore::new(&root);
        let mut view = View::default();
        view.name = "A".into();
        assert!(store.add(view.clone()).is_ok());
        // Duplicate after trimming.
        let mut dup = View::default();
        dup.name = " A ".into();
        assert_eq!(store.add(dup), Err(AddError::DuplicateName));
        // Empty / whitespace-only name.
        let mut empty = View::default();
        empty.name = "   ".into();
        assert_eq!(store.add(empty), Err(AddError::EmptyName));
        // Valid add still works.
        let mut ok = View::default();
        ok.name = "B".into();
        assert!(store.add(ok).is_ok());
        assert_eq!(store.views().len(), 2);
    }

    #[test]
    fn update_keeps_id_changes_fields_rejects_conflicts() {
        let root = temp_root();
        let mut store = ViewsStore::new(&root);
        let mut view = View::default();
        view.name = "A".into();
        view.query = "q1".into();
        store.add(view.clone()).unwrap();
        let id = store.views()[0].id.clone();

        let mut updated = View::default();
        updated.name = "A2".into();
        updated.query = "q2".into();
        updated.folder = Some("d".into());
        assert!(store.update(&id, updated).is_ok());
        let stored = store.find_by_id(&id).unwrap();
        assert_eq!(stored.name, "A2");
        assert_eq!(stored.query, "q2");
        assert_eq!(stored.folder.as_deref(), Some("d"));
        // Id stays stable even if the input carries a different one.
        let mut impostor = View::default();
        impostor.id = "impostor".into();
        impostor.name = "A3".into();
        assert!(store.update(&id, impostor).is_ok());
        assert_eq!(store.find_by_id(&id).unwrap().name, "A3");
        assert!(store.find_by_id("impostor").is_none());

        // Name collision with another view.
        let mut other = View::default();
        other.name = "B".into();
        store.add(other).unwrap();
        let other_id = store.find_by_name("B").unwrap().id.clone();
        let mut clash = View::default();
        clash.name = "A3".into();
        assert_eq!(store.update(&other_id, clash), Err(UpdateError::DuplicateName));
        // Unknown id.
        let mut anything = View::default();
        anything.name = "X".into();
        assert_eq!(store.update("no-such-id", anything), Err(UpdateError::NotFound));
        // Empty name.
        let mut empty = View::default();
        empty.name = "".into();
        assert_eq!(store.update(&id, empty), Err(UpdateError::EmptyName));
    }

    #[test]
    fn remove_removes_view_by_id() {
        let root = temp_root();
        let mut store = ViewsStore::new(&root);
        let mut view = View::default();
        view.name = "A".into();
        store.add(view).unwrap();
        let id = store.views()[0].id.clone();
        let removed = store.remove(&id).unwrap();
        assert_eq!(removed.name, "A");
        assert!(store.remove(&id).is_none());
        assert!(store.find_by_id(&id).is_none());
        assert!(store.views().is_empty());
    }

    #[test]
    fn load_skips_invalid_and_duplicate_entries() {
        let root = temp_root();
        fs::create_dir_all(root.join(VIEWS_DIR)).unwrap();
        let json = r#"{
            "version": 99,
            "views": [
                { "name": "", "query": "x" },
                { "id": "keep", "name": "First", "query": "a" },
                { "id": "keep", "name": "First-copy", "query": "c" },
                { "name": "First", "query": "b" },
                { "name": "Second" }
            ]
        }"#;
        fs::write(root.join(VIEWS_FILE), json).unwrap();
        let store = ViewsStore::load(&root).unwrap();
        let views = store.views();
        assert_eq!(views.len(), 3);
        assert_eq!(views[0].name, "First");
        assert_eq!(views[0].id, "keep");
        assert_eq!(views[1].name, "First-copy");
        assert_eq!(views[1].id, "keep-2"); // 碰撞 id 得到 -2 后缀
        assert_eq!(views[2].name, "Second");
        assert!(!views[2].id.is_empty());
    }

    #[test]
    fn default_id_is_deterministic_slug() {
        let root = temp_root();
        let mut store = ViewsStore::new(&root);

        let mut view = View::default();
        view.name = "Hello World".into();
        store.add(view).unwrap();
        assert_eq!(store.views()[0].id, "hello-world");

        // 显式传入一个已被占用的 id，且名字不同 → id 得到 -2 后缀。
        let mut clash = View::default();
        clash.name = "Other".into();
        clash.id = "hello-world".into();
        store.add(clash).unwrap();
        assert_eq!(store.views()[1].id, "hello-world-2");

        // 非字母数字名字回退到 `view`。
        let mut view3 = View::default();
        view3.name = "!!!".into();
        store.add(view3).unwrap();
        assert_eq!(store.views().last().unwrap().id, "view");

        // CJK 名字保留为可读 slug，且决定性。
        let root2 = temp_root();
        let mut store2 = ViewsStore::new(&root2);
        let mut view4 = View::default();
        view4.name = "会议笔记".into();
        store2.add(view4).unwrap();
        assert_eq!(store2.views()[0].id, "会议笔记");
    }

    #[test]
    fn apply_user_view_matches_title_body_and_terms() {
        let notes = vec![note("Alpha.md", 1), note("Beta.md", 2), note("Gamma.md", 3)];
        let bodies = bodies(&[
            ("Alpha.md", "alpha body\n"),
            ("Beta.md", "gamma body\n"),
            ("Gamma.md", "alpha gamma\n"),
        ]);
        let spec = ViewSpec::User(View { name: "t".into(), query: "beta".into(), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["Beta.md"]);

        // AND across terms: only Gamma.md has both "alpha" and "gamma".
        let spec = ViewSpec::User(View { name: "t".into(), query: "alpha gamma".into(), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["Gamma.md"]);

        // Case-insensitive.
        let spec = ViewSpec::User(View { name: "t".into(), query: "BETA".into(), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["Beta.md"]);

        // No term matches anything.
        let spec = ViewSpec::User(View { name: "t".into(), query: "delta".into(), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), Vec::<String>::new());
    }

    #[test]
    fn apply_user_view_folder_prefix() {
        let notes = vec![note("d/x.md", 1), note("d/y.md", 2), note("d/sub/w.md", 3), note("z.md", 4)];
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), folder: Some("d".into()), ..Default::default() });
        assert_eq!(
            apply_view(&spec, &notes, &empty_bodies(), 0),
            vec!["d/sub/w.md", "d/y.md", "d/x.md"],
        );
        // Trailing slash is tolerated.
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), folder: Some("d/".into()), ..Default::default() });
        assert_eq!(
            apply_view(&spec, &notes, &empty_bodies(), 0),
            vec!["d/sub/w.md", "d/y.md", "d/x.md"],
        );
        // No match.
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), folder: Some("missing".into()), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &empty_bodies(), 0), Vec::<String>::new());
    }

    #[test]
    fn apply_user_view_tags() {
        let notes = vec![note("a.md", 1), note("b.md", 2), note("c.md", 3)];
        let bodies = bodies(&[
            ("a.md", "---\ntags: [foo, bar]\n---\nbody\n"),
            ("b.md", "---\ntags: baz\n---\nbody\n"),
            ("c.md", "no frontmatter at all\n"),
        ]);
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), tags: Some(vec!["foo".into()]), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["a.md"]);

        // Case-insensitive tag match.
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), tags: Some(vec!["FOO".into()]), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["a.md"]);

        // All tags must match (AND).
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), tags: Some(vec!["foo".into(), "baz".into()]), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), Vec::<String>::new());

        // Empty tag list matches everything.
        let spec = ViewSpec::User(View { name: "t".into(), query: String::new(), tags: Some(Vec::new()), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["c.md", "b.md", "a.md"]);
    }

    #[test]
    fn apply_view_without_bodies_title_only() {
        let notes = vec![note("Alpha.md", 1), note("Beta.md", 2)];
        let spec = ViewSpec::User(View { name: "t".into(), query: "beta".into(), ..Default::default() });
        assert_eq!(apply_view(&spec, &notes, &empty_bodies(), 0), vec!["Beta.md"]);
    }

    #[test]
    fn apply_builtin_recent_takes_n_newest_first() {
        let notes = vec![note("a.md", 100), note("b.md", 300), note("c.md", 200)];
        assert_eq!(apply_view(&ViewSpec::recent(2), &notes, &empty_bodies(), 0), vec!["b.md", "c.md"]);
        assert_eq!(apply_view(&ViewSpec::recent(10), &notes, &empty_bodies(), 0), vec!["b.md", "c.md", "a.md"]);
        assert_eq!(apply_view(&ViewSpec::recent(0), &notes, &empty_bodies(), 0), Vec::<String>::new());
        // The caller's limit is combined with the built-in limit.
        assert_eq!(apply_view(&ViewSpec::recent(10), &notes, &empty_bodies(), 1), vec!["b.md"]);
    }

    #[test]
    fn apply_builtin_all_orders_by_mtime() {
        let notes = vec![note("a.md", 100), note("b.md", 300), note("c.md", 200)];
        assert_eq!(
            apply_view(&ViewSpec::all(), &notes, &empty_bodies(), 0),
            vec!["b.md", "c.md", "a.md"],
        );
        assert_eq!(apply_view(&ViewSpec::all(), &notes, &empty_bodies(), 2), vec!["b.md", "c.md"]);
    }

    #[test]
    fn apply_builtin_unfiled_only_root_notes() {
        let notes = vec![note("x.md", 1), note("d/y.md", 2), note("d/sub/z.md", 3), note("w.md", 4)];
        assert_eq!(apply_view(&ViewSpec::unfiled(), &notes, &empty_bodies(), 0), vec!["w.md", "x.md"]);
    }

    #[test]
    fn apply_respects_limit_and_breaks_ties_by_rel() {
        let notes = vec![note("b.md", 5), note("a.md", 5), note("c.md", 5)];
        let spec = ViewSpec::User(View::default()); // empty query matches everything
        assert_eq!(apply_view(&spec, &notes, &empty_bodies(), 2), vec!["a.md", "b.md"]);
    }

    #[test]
    fn apply_empty_query_matches_all_subject_to_folder() {
        let notes = vec![note("x.md", 1), note("d/y.md", 2)];
        let spec = ViewSpec::User(View::default());
        assert_eq!(apply_view(&spec, &notes, &empty_bodies(), 0), vec!["d/y.md", "x.md"]);
    }

    #[test]
    fn unicode_roundtrip_and_matching() {
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        let mut store = ViewsStore::new(&root);
        let view = View {
            id: String::new(),
            name: "笔记视图".into(),
            query: "紫水晶".into(),
            folder: Some("项目/笔记".into()),
            tags: Some(vec!["标签".into()]),
        };
        store.add(view.clone()).unwrap();
        store.save().unwrap();

        let loaded = ViewsStore::load(&root).unwrap();
        assert_eq!(loaded.views().len(), 1);
        let raw = fs::read_to_string(root.join(VIEWS_FILE)).unwrap();
        assert!(raw.contains("笔记视图"), "{raw}");
        assert!(raw.contains("紫水晶"), "{raw}");
        assert!(raw.contains("\"version\": 1"), "{raw}");

        // Unicode query + body match; char-safe (no byte indexing).
        let notes = vec![note("项目/笔记/紫水晶.md", 5)];
        let bodies = bodies(&[(
            "项目/笔记/紫水晶.md",
            "---\ntags: [标签]\n---\n关于紫水晶的笔记\n",
        )]);
        let spec = ViewSpec::User(loaded.views()[0].clone());
        assert_eq!(apply_view(&spec, &notes, &bodies, 0), vec!["项目/笔记/紫水晶.md"]);
    }

    /// Old (HEAD) `apply_view`, kept only as the reference for the perf probe.
    fn legacy_apply_view(
        spec: &ViewSpec,
        notes: &[NoteMeta],
        bodies: &[(String, String)],
        limit: usize,
    ) -> Vec<String> {
        let mut body_by_rel: HashMap<&str, &str> = HashMap::with_capacity(notes.len());
        for (rel, body) in bodies {
            body_by_rel.entry(rel.as_str()).or_insert(body.as_str());
        }
        let mut selected: Vec<(u128, String)> = Vec::with_capacity(notes.len());
        match spec {
            ViewSpec::Builtin(Builtin::All) | ViewSpec::Builtin(Builtin::Recent { .. }) => {
                for note in notes {
                    selected.push((note.mtime, note.rel.clone()));
                }
            }
            ViewSpec::Builtin(Builtin::Unfiled) => {
                for note in notes {
                    if !note.rel.contains('/') {
                        selected.push((note.mtime, note.rel.clone()));
                    }
                }
            }
            ViewSpec::User(view) => {
                let terms = view_terms(&view.query);
                for note in notes {
                    let rel = &note.rel;
                    if !legacy_folder_matches(rel, view.folder.as_deref()) {
                        continue;
                    }
                    let body = body_by_rel.get(rel.as_str()).copied().unwrap_or("");
                    let title = note.title.to_lowercase();
                    let rel_lower = rel.to_lowercase();
                    let body_lower = body.to_lowercase();
                    if !terms.iter().all(|term| {
                        title.contains(term) || rel_lower.contains(term) || body_lower.contains(term)
                    }) {
                        continue;
                    }
                    if !legacy_tags_match(body, view.tags.as_deref()) {
                        continue;
                    }
                    selected.push((note.mtime, rel.clone()));
                }
            }
        }
        selected.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let user_cap = if limit == 0 { usize::MAX } else { limit };
        let cap = match spec {
            ViewSpec::Builtin(Builtin::Recent { limit }) => (*limit).min(user_cap),
            _ => user_cap,
        };
        selected.truncate(cap);
        selected.into_iter().map(|(_, rel)| rel).collect()
    }

    fn legacy_folder_matches(rel: &str, folder: Option<&str>) -> bool {
        let Some(folder) = folder.map(|f| f.trim().trim_matches('/')) else { return true };
        if folder.is_empty() {
            return true;
        }
        rel == folder || rel.starts_with(folder)
    }

    fn legacy_tags_match(body: &str, tags: Option<&[String]>) -> bool {
        let Some(tags) = tags.filter(|t| !t.is_empty()) else { return true };
        let mut note_tags = BTreeSet::new();
        for (key, value) in crate::vault::parse_frontmatter_fields(body) {
            if key.eq_ignore_ascii_case("tags") {
                for token in tag_tokens(&value) {
                    let token = token.to_lowercase();
                    if !token.is_empty() {
                        note_tags.insert(token);
                    }
                }
            }
        }
        tags.iter().all(|tag| note_tags.contains(&tag.to_lowercase()))
    }

    fn mixed_notes() -> Vec<NoteMeta> {
        vec![
            note("Inbox/Alpha.md", 5),
            note("Inbox/Beta.md", 5),
            note("工作/会议记录.md", 9),
            note("工作/Zeta.md", 1),
            note("readme.md", 7),
            note("阅读/紫水晶.md", 3),
            note("阅读/Notes.md", 3),
        ]
    }

    fn mixed_bodies() -> Vec<(&'static str, &'static str)> {
        vec![
            ("Inbox/Alpha.md", "Alpha body: 链接 and 笔记\n"),
            ("Inbox/Beta.md", "BETA body with LINKS\n"),
            ("工作/会议记录.md", "---\ntags: [工作, 会议]\n---\n今天开会讨论链接\n"),
            ("工作/Zeta.md", "---\ntags: 工作\n---\n没有关键词\n"),
            ("readme.md", "紫水晶 README\n"),
            ("阅读/紫水晶.md", "---\ntags: [阅读]\n---\n关于紫水晶的笔记\n"),
        ]
    }

    fn mixed_specs() -> Vec<ViewSpec> {
        vec![
            ViewSpec::all(),
            ViewSpec::recent(3),
            ViewSpec::unfiled(),
            ViewSpec::User(View::default()),
            ViewSpec::User(View { query: "链接".into(), ..Default::default() }),
            ViewSpec::User(View { query: "ALPHA beta".into(), ..Default::default() }),
            ViewSpec::User(View { query: "紫水晶".into(), ..Default::default() }),
            ViewSpec::User(View {
                query: String::new(),
                folder: Some("工作/".into()),
                ..Default::default()
            }),
            ViewSpec::User(View {
                query: String::new(),
                tags: Some(vec!["工作".into()]),
                ..Default::default()
            }),
            ViewSpec::User(View {
                query: "笔记".into(),
                tags: Some(vec!["阅读".into()]),
                ..Default::default()
            }),
            ViewSpec::User(View { query: "zzz-missing".into(), ..Default::default() }),
        ]
    }

    #[test]
    fn borrowed_owned_and_legacy_results_agree() {
        let notes = mixed_notes();
        let pairs = mixed_bodies();
        let owned = bodies(&pairs);
        for spec in mixed_specs() {
            for limit in [0usize, 1, 2, 3, 200] {
                let expected = legacy_apply_view(&spec, &notes, &owned, limit);
                assert_eq!(
                    apply_view(&spec, &notes, &owned, limit),
                    expected,
                    "owned spec {spec:?} limit {limit}"
                );
                assert_eq!(
                    apply_view_borrowed(&spec, &notes, &pairs, limit),
                    expected,
                    "borrowed spec {spec:?} limit {limit}"
                );
            }
        }

        // No bodies at all: title/path matching only.
        let empty: Vec<(&str, &str)> = Vec::new();
        for spec in mixed_specs() {
            assert_eq!(
                apply_view_borrowed(&spec, &notes, &empty, 0),
                apply_view(&spec, &notes, &empty_bodies(), 0),
                "empty bodies spec {spec:?}"
            );
        }

        // Duplicate rel entries: the first body wins in both variants.
        let dup = [("readme.md", "first 紫水晶"), ("readme.md", "second")];
        let spec = ViewSpec::User(View { query: "second".into(), ..Default::default() });
        assert_eq!(
            apply_view_borrowed(&spec, &notes, &dup, 0),
            apply_view(&spec, &notes, &bodies(&dup), 0),
        );
    }

    #[test]
    fn optimized_matching_agrees_with_lowercase_contains() {
        let haystacks = [
            "Alpha BETA gamma",
            "中文内容：链接 笔记 ABC",
            "Straße ẞ STRASSE",
            "İstanbul İ I ı",
            "ΟΣ ΟΔΟΣ ΣΟΦΙΑ",
            "Kelvin K K",
            "ǅungla Ǆ ǆ",
            "ᾈ ᾀ",
            "under_score-dash.dot",
            "no case 12345",
            "",
        ];
        let needles = [
            "",
            "alpha",
            "beta",
            "gamma",
            "链接",
            "笔记",
            "abc",
            "straße",
            "ß",
            "i\u{307}",
            "i",
            "istanbul",
            "i\u{307}stanbul",
            "σ",
            "ς",
            "ος",
            "k",
            "kelvin",
            "ǆ",
            "ǆungla",
            "ᾀ",
            "δ",
            "中",
            "123",
            "no case",
            "_",
            "σo",
            "oσ",
        ];
        for hay in haystacks {
            for needle in needles {
                assert_eq!(
                    LowerMatcher::new(needle).matches(hay),
                    hay.to_lowercase().contains(needle),
                    "hay {hay:?} needle {needle:?}"
                );
            }
        }
    }

    #[test]
    fn frontmatter_tags_match_full_body_parse() {
        let cases = [
            "",
            "no frontmatter",
            "---\ntags: [a, b]\n---\nbody",
            "---\ntags: a, b\n---\r\nbody\r\n",
            "---\r\ntags: [crlf]\r\n---\r\nbody",
            "---\ntags:\n  - one\n  - two\n---\nbody",
            "---\ntags: >\n  folded\n  value\n---\nbody with --- inside",
            "---\nuntagged: x\n---\n---\ntags: [late]\n---\n",
            "---\ntags: [unterminated\nbody",
            "---\ntitle: x\n",
        ];
        for body in cases {
            let mut expected = BTreeSet::new();
            for (key, value) in crate::vault::parse_frontmatter_fields(body) {
                if key.eq_ignore_ascii_case("tags") {
                    for token in tag_tokens(&value) {
                        let token = token.to_lowercase();
                        if !token.is_empty() {
                            expected.insert(token);
                        }
                    }
                }
            }
            assert_eq!(frontmatter_tags(body), expected, "body {body:?}");
        }
    }

    #[test]
    fn normalize_many_views_assigns_unique_stable_ids() {
        let views: Vec<View> = (0..2000)
            .map(|i| View {
                id: if i % 3 == 0 { String::new() } else { "dup".into() },
                name: format!("v{i}"),
                ..Default::default()
            })
            .collect();
        let out = normalize_views(views);
        assert_eq!(out.len(), 2000);
        let ids: BTreeSet<&str> = out.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids.len(), 2000);
        assert_eq!(out[0].id, "v0");
        assert_eq!(out[1].id, "dup");
        assert_eq!(out[2].id, "dup-2");
        assert_eq!(out[3].id, "v3");
        // Re-normalizing is stable: no new ids, no duplicates.
        assert_eq!(normalize_views(out.clone()), out);
    }

    /// Perf probe kept as an ignored test so the numbers in the audit are
    /// reproducible:
    /// `cargo test --release --bin runenote views::perf_probe_8126_notes -- --ignored --nocapture`
    #[test]
    #[ignore = "perf probe: run explicitly with --release --ignored --nocapture"]
    fn perf_probe_8126_notes() {
        use std::time::Instant;

        let filler =
            "在笔记系统里，链接和笔记的关系很重要，不同的笔记有不同的结构。RuneNote keeps Markdown notes in a vault. ";
        let mut notes = Vec::with_capacity(8126);
        let mut store: Vec<(String, String)> = Vec::with_capacity(8126);
        for i in 0..8126usize {
            let rel = format!("{}/note-{i:05}.md", ["01-AI", "02-工作", "03-生活", "Inbox"][i % 4]);
            notes.push(note(&rel, (i as u128) * 1_000_000));
            let mut body = String::with_capacity(11_200);
            body.push_str("---\ntags: [clippings");
            if i % 7 == 0 {
                body.push_str(", 工作");
            }
            body.push_str("]\n---\n");
            while body.len() < 11_100 {
                body.push_str(filler);
            }
            if i % 500 == 0 {
                body.push_str(" 紫水晶 ");
            }
            store.push((rel, body));
        }
        let total: usize = store.iter().map(|(_, body)| body.len()).sum();
        eprintln!("probe: notes={} body_bytes={total}", notes.len());
        let borrowed: Vec<(&str, &str)> =
            store.iter().map(|(rel, body)| (rel.as_str(), body.as_str())).collect();
        let specs = [
            ("kw-common", ViewSpec::User(View { query: "的".into(), ..Default::default() })),
            ("kw-rare", ViewSpec::User(View { query: "紫水晶".into(), ..Default::default() })),
            ("kw-multi", ViewSpec::User(View { query: "链接 笔记".into(), ..Default::default() })),
            (
                "kw-none",
                ViewSpec::User(View { query: "zzzz-not-found".into(), ..Default::default() }),
            ),
            (
                "tags",
                ViewSpec::User(View {
                    tags: Some(vec!["clippings".into()]),
                    ..Default::default()
                }),
            ),
            ("empty", ViewSpec::User(View::default())),
        ];
        for (name, spec) in &specs {
            let t = Instant::now();
            let legacy = legacy_apply_view(spec, &notes, &store, 200);
            let legacy_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let optimized = apply_view_borrowed(spec, &notes, &borrowed, 200);
            let optimized_ms = t.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(legacy, optimized, "{name}");
            eprintln!(
                "probe {name}: legacy={legacy_ms:.1}ms borrowed={optimized_ms:.1}ms results={}",
                optimized.len()
            );
        }
    }
}
