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

use std::collections::{BTreeSet, HashMap};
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
    let mut body_by_rel: HashMap<&str, &str> = HashMap::with_capacity(notes.len());
    for (rel, body) in bodies {
        body_by_rel.entry(rel.as_ref()).or_insert(body.as_ref());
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
                if !folder_matches(rel, view.folder.as_deref()) {
                    continue;
                }
                let body = body_by_rel.get(rel.as_str()).copied().unwrap_or("");
                if !query_matches(&note.title, rel, body, &terms) {
                    continue;
                }
                if !tags_match(body, view.tags.as_deref()) {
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

/// `folder` is a vault-relative prefix: notes directly in that folder (or nested under
/// it) match. `None` / empty matches everything.
fn folder_matches(rel: &str, folder: Option<&str>) -> bool {
    let Some(folder) = folder.map(|f| f.trim().trim_matches('/')) else { return true };
    if folder.is_empty() {
        return true;
    }
    rel == folder || rel.starts_with(&folder)
}

/// Whitespace-separated, lowercased query terms.
fn view_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(|t| t.to_lowercase()).collect()
}

/// Every term must appear in the title, the relative path or the body (AND across
/// terms, case-insensitive substring match). Empty query matches everything.
fn query_matches(title: &str, rel: &str, body: &str, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let title = title.to_lowercase();
    let rel = rel.to_lowercase();
    let body = body.to_lowercase();
    terms.iter().all(|term| title.contains(term) || rel.contains(term) || body.contains(term))
}

/// When `tags` is non-empty, every listed tag must appear in the note's frontmatter
/// `tags` (case-insensitive). Empty or absent tags match everything.
fn tags_match(body: &str, tags: Option<&[String]>) -> bool {
    let Some(tags) = tags.filter(|t| !t.is_empty()) else { return true };
    let note_tags = frontmatter_tags(body);
    tags.iter().all(|tag| note_tags.contains(&tag.to_lowercase()))
}

/// Tolerant frontmatter `tags` extraction: `[a, b]`, `a, b`, `- a\n- b`,
/// `"a" 'b'` are all accepted; matching is case-insensitive.
fn frontmatter_tags(body: &str) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    for (key, value) in crate::vault::parse_frontmatter_fields(body) {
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
    if view.id.is_empty() {
        return default_id(&view.name, existing);
    }
    if !existing.iter().any(|v| v.id == view.id) {
        return view.id.clone();
    }
    let mut n = 2u64;
    let mut id = format!("{}-{}", view.id, n);
    while existing.iter().any(|v| v.id == id) {
        n += 1;
        id = format!("{}-{}", view.id, n);
    }
    id
}

/// Deterministic id from `name`: slug, `view-<n>` fallback, collision-suffixed against
/// `existing` (`-2`, `-3`, …).
fn default_id(name: &str, existing: &[View]) -> String {
    let base = slugify(name);
    let base = if base.is_empty() { "view" } else { base.as_str() };
    let mut id = base.to_string();
    let mut n = 2u64;
    while existing.iter().any(|v| v.id == id) {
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
    let mut ids = BTreeSet::new();
    let mut out: Vec<View> = Vec::new();
    for mut view in views {
        let name = view.name.trim().to_string();
        if name.is_empty() || !names.insert(name.clone()) {
            continue;
        }
        view.name = name;
        view.id = resolve_id(&view, &out);
        let _ = ids.insert(view.id.clone());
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
}
