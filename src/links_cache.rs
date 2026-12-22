//! Persistent incremental cache for the link graph (`links::links_cache`).
//!
//! One JSON entry per note lives under `<app_dir>/link-cache/<vault-key>/`,
//! keyed by vault + note rel + content hash, written atomically with 0600
//! permissions. A small `manifest.json` records the entry stamps and the
//! name-table hash the entries were computed against.
//!
//! A warm start assembles the graph from the entries without reading any note
//! body; only notes whose mtime changed are re-read and re-indexed. Anything
//! suspicious (missing/corrupt/old-version entry, deleted or renamed note,
//! alias/title change, switched vault) falls back to a full build, so the
//! result is always exactly what [`LinkGraph::build`] would produce.
//!
//! The vault Markdown stays the single source of truth: this directory is
//! derived data, never synced and safe to delete.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    assemble, frontmatter_len, parse_aliases_prefix, LinkGraph, NoteMeta, NoteScan, ScanContext,
};

/// Bump whenever the entry layout or the scan semantics change.
pub const LINK_CACHE_VERSION: u32 = 1;

const MANIFEST_FILE: &str = "manifest.json";

/// One backlink this note contributes to a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklinkEmit {
    pub target: String,
    pub line: usize,
    pub snippet: String,
}

/// One unlinked mention this note contributes to a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionEmit {
    pub target: String,
    pub line: usize,
    pub snippet: String,
    pub matched: String,
}

/// Cached per-note contribution (everything that does not depend on the
/// per-target caps or the final sort).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteLinkEntry {
    pub version: u32,
    pub rel: String,
    pub title: String,
    pub aliases: Vec<String>,
    /// Vault scan mtime (ns). `0` means unknown and forces a re-read.
    pub mtime: u128,
    pub content_hash: String,
    pub outgoing: Vec<super::OutgoingLink>,
    pub backlinks: Vec<BacklinkEmit>,
    pub mentions: Vec<MentionEmit>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct EntryMeta {
    mtime: u128,
    content_hash: String,
    file: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    /// `AppState::vault_sig` at save time (diagnostics / fast-path hint).
    vault_sig: Option<u64>,
    /// Hash over (rel, title, aliases) of every indexed note.
    trie_hash: u64,
    entries: BTreeMap<String, EntryMeta>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: 0,
            vault_sig: None,
            trie_hash: 0,
            entries: BTreeMap::new(),
        }
    }
}

/// What one cached build did, for the UI log.
#[derive(Clone, Debug, Default)]
pub struct CacheReport {
    /// True when the graph came from the cache (+ changed notes) instead of a
    /// full rebuild.
    pub warm: bool,
    pub reused: usize,
    pub recomputed: usize,
    pub removed: usize,
    pub load_ms: u128,
    pub build_ms: u128,
    pub save_ms: u128,
    pub fallback: Option<String>,
}

impl CacheReport {
    pub fn summary(&self) -> String {
        format!(
            "links-cache: {} reused={} recomputed={} removed={} load={}ms build={}ms save={}ms{}",
            if self.warm { "warm" } else { "full" },
            self.reused,
            self.recomputed,
            self.removed,
            self.load_ms,
            self.build_ms,
            self.save_ms,
            self.fallback
                .as_deref()
                .map(|reason| format!(" fallback={reason}"))
                .unwrap_or_default()
        )
    }
}

fn hex16(bytes: &[u8]) -> String {
    bytes.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Stable digest of a note rel path (case-insensitive, like the vault scan).
fn rel_digest(rel: &str) -> String {
    hex16(&Sha256::digest(rel.to_lowercase().as_bytes()))
}

/// Content hash of one indexed body.
pub fn content_hash(body: &str) -> String {
    hex16(&Sha256::digest(body.as_bytes()))
}

fn entry_file_name(rel: &str, content_hash: &str) -> String {
    format!("{}-{content_hash}.json", rel_digest(rel))
}

/// Hash of the mention/resolution name table. Any title or alias change makes
/// cached resolutions and mentions untrustworthy, so it forces a full build.
fn trie_hash(ctx: &ScanContext) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ctx.metas.len().hash(&mut hasher);
    for (idx, note) in ctx.metas.iter().enumerate() {
        note.rel.to_lowercase().hash(&mut hasher);
        note.title.to_lowercase().hash(&mut hasher);
        ctx.aliases[idx].len().hash(&mut hasher);
        for alias in &ctx.aliases[idx] {
            alias.to_lowercase().hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Atomic 0600 write (same-directory temp file, then rename).
fn atomic_write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("entry");
    let tmp = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            dir.join(format!("{name}.{}.tmp", std::process::id()))
        }
        _ => PathBuf::from(format!("{name}.{}.tmp", std::process::id())),
    };
    {
        use std::io::Write;
        let mut opts = fs::OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(data)?;
        file.flush()?;
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    let bytes = fs::read(dir.join(MANIFEST_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn read_entry(path: &Path) -> Option<NoteLinkEntry> {
    let bytes = fs::read(path).ok()?;
    let entry: NoteLinkEntry = serde_json::from_slice(&bytes).ok()?;
    (entry.version == LINK_CACHE_VERSION).then_some(entry)
}

/// In-memory handle for one vault's cache directory.
pub struct LinkCache {
    dir: PathBuf,
    manifest: Manifest,
    entries: BTreeMap<String, NoteLinkEntry>,
    dirty: HashSet<String>,
    /// Rel paths whose old entry file must be deleted on save.
    removed: HashSet<String>,
    /// A deleted note was seen: the name table changed, force a full build.
    force_full: bool,
    /// Manifest was unusable: wipe the directory on the next save.
    reset_files: bool,
    trie_hash: u64,
    vault_sig: Option<u64>,
}

impl LinkCache {
    fn open(dir: &Path, notes: &[NoteMeta]) -> Self {
        let mut cache = Self {
            dir: dir.to_path_buf(),
            manifest: Manifest::default(),
            entries: BTreeMap::new(),
            dirty: HashSet::new(),
            removed: HashSet::new(),
            force_full: false,
            reset_files: false,
            trie_hash: 0,
            vault_sig: None,
        };
        let Some(manifest) = read_manifest(dir) else {
            return cache;
        };
        if manifest.version != LINK_CACHE_VERSION {
            cache.reset_files = true;
            return cache;
        }
        let known: HashMap<&str, u128> =
            notes.iter().map(|n| (n.rel.as_str(), n.mtime)).collect();
        cache.manifest = manifest;
        for (rel, meta) in cache.manifest.entries.clone() {
            match known.get(rel.as_str()) {
                None => {
                    // A note disappeared: the title/alias table shrank, so the
                    // cached mention data of every other note is suspect.
                    cache.force_full = true;
                    cache.removed.insert(rel);
                }
                Some(&mtime) => {
                    let entry = read_entry(&dir.join(&meta.file));
                    match entry {
                        Some(entry)
                            if mtime != 0
                                && entry.mtime == mtime
                                && entry.rel == rel
                                && entry.content_hash == meta.content_hash =>
                        {
                            cache.entries.insert(rel, entry);
                        }
                        _ => {
                            // Stale or corrupt: drop it, the note is re-read.
                            cache.removed.insert(rel);
                        }
                    }
                }
            }
        }
        cache
    }

    fn usable(&self) -> bool {
        self.manifest.version == LINK_CACHE_VERSION
            && !self.force_full
            && !self.manifest.entries.is_empty()
    }

    fn entry(&self, rel: &str) -> Option<&NoteLinkEntry> {
        self.entries.get(rel)
    }

    fn insert(&mut self, entry: NoteLinkEntry) {
        self.removed.remove(&entry.rel);
        self.dirty.insert(entry.rel.clone());
        self.entries.insert(entry.rel.clone(), entry);
    }

    fn reset(&mut self) {
        self.entries.clear();
        self.dirty.clear();
        self.removed = self.manifest.entries.keys().cloned().collect();
        self.reset_files = true;
    }

    /// Normalize the notes, take cached aliases (or freshly read bodies for
    /// changed notes), and check the name-table hash. `None` means: rebuild
    /// everything.
    fn warm_context(
        &self,
        notes: &[NoteMeta],
        fresh: &HashMap<String, (String, String)>,
    ) -> Option<(ScanContext, Vec<usize>)> {
        if !self.usable() {
            return None;
        }
        let mut metas: Vec<NoteMeta> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for note in notes {
            if seen.insert(note.rel.to_lowercase()) {
                metas.push(note.clone());
            }
        }
        let mut aliases: Vec<Vec<String>> = vec![Vec::new(); metas.len()];
        for (idx, note) in metas.iter().enumerate() {
            if let Some(entry) = self.entries.get(&note.rel) {
                aliases[idx] = entry.aliases.clone();
            } else if let Some((body, _)) = fresh.get(&note.rel) {
                let fm_len = frontmatter_len(body);
                aliases[idx] = parse_aliases_prefix(&body[..fm_len]);
            }
        }
        let ctx = ScanContext::from_parts(metas, aliases);
        if trie_hash(&ctx) != self.manifest.trie_hash {
            return None;
        }
        let mut ordered: Vec<usize> = (0..ctx.metas.len())
            .filter(|&idx| {
                let rel = &ctx.metas[idx].rel;
                fresh.contains_key(rel) || self.entries.contains_key(rel)
            })
            .collect();
        ordered.sort_by(|&a, &b| ctx.metas[a].rel.cmp(&ctx.metas[b].rel));
        Some((ctx, ordered))
    }

    fn save(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        if self.reset_files {
            // Unusable/old manifest: drop every entry file in this vault dir.
            if let Ok(read) = fs::read_dir(&self.dir) {
                for entry in read.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if name.ends_with(".json") && name != MANIFEST_FILE {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
            self.manifest.entries.clear();
            self.reset_files = false;
        }
        for rel in self.removed.clone() {
            if let Some(old) = self.manifest.entries.remove(&rel) {
                let _ = fs::remove_file(self.dir.join(old.file));
            }
        }
        self.removed.clear();
        for rel in self.dirty.clone() {
            let Some(entry) = self.entries.get(&rel) else { continue };
            let file = entry_file_name(&entry.rel, &entry.content_hash);
            let data = serde_json::to_vec(entry).map_err(io::Error::other)?;
            atomic_write_private(&self.dir.join(&file), &data)?;
            let meta = EntryMeta {
                mtime: entry.mtime,
                content_hash: entry.content_hash.clone(),
                file: file.clone(),
            };
            if let Some(old) = self.manifest.entries.insert(rel.clone(), meta) {
                if old.file != file {
                    let _ = fs::remove_file(self.dir.join(old.file));
                }
            }
        }
        self.dirty.clear();
        self.manifest.version = LINK_CACHE_VERSION;
        self.manifest.trie_hash = self.trie_hash;
        self.manifest.vault_sig = self.vault_sig;
        let data = serde_json::to_vec(&self.manifest).map_err(io::Error::other)?;
        atomic_write_private(&self.dir.join(MANIFEST_FILE), &data)
    }
}

impl NoteLinkEntry {
    fn from_scan(
        scan: &NoteScan,
        ctx: &ScanContext,
        mtime: u128,
        content_hash: String,
    ) -> Self {
        Self {
            version: LINK_CACHE_VERSION,
            rel: scan.rel.clone(),
            title: scan.title.clone(),
            aliases: scan.aliases.clone(),
            mtime,
            content_hash,
            outgoing: scan.outgoing.clone(),
            backlinks: scan
                .backlinks
                .iter()
                .map(|(target, line, snippet)| BacklinkEmit {
                    target: ctx.metas[*target].rel.clone(),
                    line: *line,
                    snippet: snippet.clone(),
                })
                .collect(),
            mentions: scan
                .mentions
                .iter()
                .map(|(target, line, snippet, matched)| MentionEmit {
                    target: ctx.metas[*target].rel.clone(),
                    line: *line,
                    snippet: snippet.clone(),
                    matched: matched.clone(),
                })
                .collect(),
        }
    }

    /// Rebuild the per-note scan from the cache. `None` when a target no
    /// longer resolves (forces a full build).
    fn to_scan(&self, ctx: &ScanContext, idx: usize) -> Option<NoteScan> {
        let target_idx = |rel: &str| -> Option<usize> {
            let key = rel.strip_suffix(".md").unwrap_or(rel).to_lowercase();
            ctx.by_rel.get(&key).copied()
        };
        let mut backlinks = Vec::with_capacity(self.backlinks.len());
        for item in &self.backlinks {
            backlinks.push((target_idx(&item.target)?, item.line, item.snippet.clone()));
        }
        let mut mentions = Vec::with_capacity(self.mentions.len());
        for item in &self.mentions {
            mentions.push((
                target_idx(&item.target)?,
                item.line,
                item.snippet.clone(),
                item.matched.clone(),
            ));
        }
        Some(NoteScan {
            idx,
            rel: self.rel.clone(),
            title: self.title.clone(),
            aliases: self.aliases.clone(),
            outgoing: self.outgoing.clone(),
            backlinks,
            mentions,
        })
    }
}

/// Build the link graph for `notes`, reusing the persistent cache when it is
/// trustworthy. `read_body` is called only for notes that are new or changed
/// (or for every note on a full rebuild). Never writes into the vault.
pub fn build_with_cache(
    notes: &[NoteMeta],
    cache_dir: &Path,
    vault_sig: Option<u64>,
    read_body: &mut dyn FnMut(&str) -> Option<String>,
) -> (LinkGraph, CacheReport) {
    let mut report = CacheReport::default();
    let started = Instant::now();
    let mut cache = LinkCache::open(cache_dir, notes);
    report.load_ms = started.elapsed().as_millis();
    let mtimes: HashMap<String, u128> =
        notes.iter().map(|n| (n.rel.clone(), n.mtime)).collect();

    let mut fresh: HashMap<String, (String, String)> = HashMap::new();
    for note in notes {
        if cache.entry(&note.rel).is_some() {
            continue;
        }
        if let Some(body) = read_body(&note.rel) {
            let hash = content_hash(&body);
            fresh.insert(note.rel.clone(), (body, hash));
        }
    }
    report.recomputed = fresh.len();

    let build_started = Instant::now();
    if let Some((ctx, ordered)) = cache.warm_context(notes, &fresh) {
        let mut scans: Vec<NoteScan> = Vec::with_capacity(ordered.len());
        let mut new_entries: Vec<NoteLinkEntry> = Vec::new();
        let mut ok = true;
        for idx in ordered {
            let rel = ctx.metas[idx].rel.clone();
            let scan = if let Some((body, _)) = fresh.get(&rel) {
                ctx.scan(idx, body)
            } else if let Some(entry) = cache.entry(&rel) {
                match entry.to_scan(&ctx, idx) {
                    Some(scan) => scan,
                    None => {
                        ok = false;
                        break;
                    }
                }
            } else {
                ok = false;
                break;
            };
            if let Some((_, hash)) = fresh.get(&rel) {
                new_entries.push(NoteLinkEntry::from_scan(
                    &scan,
                    &ctx,
                    mtimes.get(&rel).copied().unwrap_or(0),
                    hash.clone(),
                ));
            }
            scans.push(scan);
        }
        if ok {
            report.warm = true;
            report.reused = scans.len().saturating_sub(new_entries.len());
            let graph = assemble(&ctx, scans);
            for entry in new_entries {
                cache.insert(entry);
            }
            cache.trie_hash = trie_hash(&ctx);
            cache.vault_sig = vault_sig;
            let save_started = Instant::now();
            if let Err(e) = cache.save() {
                report.fallback = Some(format!("save failed: {e}"));
            }
            report.save_ms = save_started.elapsed().as_millis();
            report.build_ms = build_started.elapsed().as_millis();
            return (graph, report);
        }
    }

    // Full rebuild: read every body once and rewrite the whole cache.
    report.fallback.get_or_insert_with(|| {
        if cache.force_full {
            "note set changed".to_string()
        } else if cache.manifest.version != LINK_CACHE_VERSION {
            "no cache".to_string()
        } else {
            "names changed".to_string()
        }
    });
    let mut bodies: Vec<(String, String)> = Vec::with_capacity(notes.len());
    let mut hashes: HashMap<String, String> = HashMap::new();
    for note in notes {
        if let Some(body) = read_body(&note.rel) {
            hashes.insert(note.rel.clone(), content_hash(&body));
            bodies.push((note.rel.clone(), body));
        }
    }
    let (ctx, ordered) = ScanContext::prepare(notes, &bodies);
    let scans: Vec<NoteScan> = ordered
        .iter()
        .map(|&(idx, body_idx)| ctx.scan(idx, &bodies[body_idx].1))
        .collect();
    cache.reset();
    for scan in &scans {
        cache.insert(NoteLinkEntry::from_scan(
            scan,
            &ctx,
            mtimes.get(&scan.rel).copied().unwrap_or(0),
            hashes.get(&scan.rel).cloned().unwrap_or_default(),
        ));
    }
    let graph = assemble(&ctx, scans);
    cache.trie_hash = trie_hash(&ctx);
    cache.vault_sig = vault_sig;
    let save_started = Instant::now();
    if let Err(e) = cache.save() {
        report.fallback = Some(format!("save failed: {e}"));
    }
    report.save_ms = save_started.elapsed().as_millis();
    report.build_ms = build_started.elapsed().as_millis();
    (graph, report)
}

/// Assemble the graph from the cache alone, without reading any note body.
/// `None` when the cache is missing, stale or not fully trustworthy.
pub fn preload_cached_graph(
    notes: &[NoteMeta],
    cache_dir: &Path,
    vault_sig: Option<u64>,
) -> Option<(LinkGraph, CacheReport)> {
    let started = Instant::now();
    let cache = LinkCache::open(cache_dir, notes);
    // Cheap whole-vault sanity check before trusting per-note stamps.
    if let (Some(current), Some(cached)) = (vault_sig, cache.manifest.vault_sig) {
        if current != cached {
            return None;
        }
    }
    let fresh: HashMap<String, (String, String)> = HashMap::new();
    // No bodies can be read here: every note must already have a valid entry,
    // otherwise the assembled graph would silently miss its links.
    if notes.iter().any(|note| cache.entry(&note.rel).is_none()) {
        return None;
    }
    let (ctx, ordered) = cache.warm_context(notes, &fresh)?;
    let mut scans = Vec::with_capacity(ordered.len());
    for idx in ordered {
        let rel = &ctx.metas[idx].rel;
        let entry = cache.entry(rel)?;
        scans.push(entry.to_scan(&ctx, idx)?);
    }
    let graph = assemble(&ctx, scans);
    Some((
        graph,
        CacheReport {
            warm: true,
            reused: ctx.metas.len(),
            load_ms: started.elapsed().as_millis(),
            ..CacheReport::default()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    fn mtime_of(body: &str) -> u128 {
        let mut h: u128 = 1_469_598_103_934_665_603;
        for b in body.bytes() {
            h ^= b as u128;
            h = h.wrapping_mul(1_099_511_628_211);
        }
        h | 1 // never 0: 0 means "unknown mtime" and forces a re-read
    }

    fn note_rel(i: usize) -> String {
        format!("folder/note-{i:03}.md")
    }

    fn make_body(i: usize, n: usize) -> String {
        let mut body = String::new();
        if i % 5 == 0 {
            body.push_str(&format!("---\naliases:\n  - Alias {i}\n---\n"));
        }
        body.push_str(&format!("# Note {i}\n\n"));
        body.push_str(&format!("See [[folder/note-{:03}]] for more.\n", (i + 1) % n));
        body.push_str(&format!("Also mentions Note {} inline.\n", (i + 2) % n));
        body.push_str("[relative](./note-002.md)\n");
        body
    }

    struct Fixture {
        root: PathBuf,
        cache_dir: PathBuf,
        notes: Vec<NoteMeta>,
        bodies: BTreeMap<String, String>,
        reads: usize,
    }

    impl Fixture {
        fn new(tag: &str, n: usize) -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "runenote-links-cache-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            let cache_dir = root.join("app-dir/link-cache/vault-a");
            let mut notes = Vec::with_capacity(n);
            let mut bodies = BTreeMap::new();
            for i in 0..n {
                let rel = note_rel(i);
                let body = make_body(i, n);
                notes.push(NoteMeta::from_rel_mtime(&rel, mtime_of(&body)));
                bodies.insert(rel, body);
            }
            Self {
                root,
                cache_dir,
                notes,
                bodies,
                reads: 0,
            }
        }

        fn set_body(&mut self, i: usize, body: String) {
            let rel = note_rel(i);
            self.notes[i].mtime = mtime_of(&body);
            self.bodies.insert(rel, body);
        }

        fn remove_note(&mut self, i: usize) {
            let rel = note_rel(i);
            self.notes.retain(|n| n.rel != rel);
            self.bodies.remove(&rel);
        }

        fn reference(&self) -> LinkGraph {
            let bodies: Vec<(String, String)> = self
                .notes
                .iter()
                .filter_map(|n| self.bodies.get(&n.rel).map(|b| (n.rel.clone(), b.clone())))
                .collect();
            LinkGraph::build(&self.notes, &bodies)
        }

        fn build(&mut self) -> (LinkGraph, CacheReport) {
            let bodies = self.bodies.clone();
            let mut reads = 0usize;
            let mut read = |rel: &str| {
                reads += 1;
                bodies.get(rel).cloned()
            };
            let out = build_with_cache(&self.notes, &self.cache_dir, Some(7), &mut read);
            self.reads = reads;
            out
        }

        fn entry_path(&self, rel: &str) -> PathBuf {
            let manifest = read_manifest(&self.cache_dir).expect("manifest");
            let meta = manifest.entries.get(rel).expect("entry");
            self.cache_dir.join(&meta.file)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn assert_same(a: &LinkGraph, b: &LinkGraph) {
        assert_eq!(a.notes, b.notes, "notes");
        assert_eq!(a.aliases, b.aliases, "aliases");
        assert_eq!(a.outgoing, b.outgoing, "outgoing");
        assert_eq!(a.backlinks, b.backlinks, "backlinks");
        assert_eq!(a.mentions, b.mentions, "mentions");
        assert_eq!(a.by_rel, b.by_rel, "by_rel");
        assert_eq!(a.by_title, b.by_title, "by_title");
    }

    #[test]
    fn fresh_build_then_warm_start_reuses_every_entry() {
        let mut f = Fixture::new("warm", 40);
        let reference = f.reference();
        let (first, report) = f.build();
        assert!(!report.warm);
        assert_eq!(report.recomputed, 40);
        assert_same(&first, &reference);

        let (second, report) = f.build();
        assert!(report.warm, "{}", report.summary());
        assert_eq!(report.reused, 40);
        assert_eq!(report.recomputed, 0);
        assert_eq!(f.reads, 0, "a warm start must not read any body");
        assert_same(&second, &reference);
    }

    #[test]
    fn single_note_change_reindexes_only_that_note() {
        let mut f = Fixture::new("single", 30);
        let _ = f.build();
        f.set_body(7, "# Note 7\n\nNow links [[folder/note-011]] and mentions Note 3.\n".into());
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(report.warm, "{}", report.summary());
        assert_eq!(report.recomputed, 1);
        assert_eq!(f.reads, 1);
        assert_eq!(report.reused, 29);
        assert_same(&graph, &reference);
    }

    #[test]
    fn corrupt_entry_is_recomputed_without_losing_the_warm_path() {
        let mut f = Fixture::new("corrupt", 12);
        let _ = f.build();
        let path = f.entry_path(&note_rel(3));
        fs::write(&path, b"{not json").unwrap();
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(report.warm, "{}", report.summary());
        assert_eq!(report.recomputed, 1);
        assert_same(&graph, &reference);
    }

    #[test]
    fn version_change_falls_back_to_a_full_build() {
        let mut f = Fixture::new("version", 10);
        let _ = f.build();
        let mut manifest = read_manifest(&f.cache_dir).unwrap();
        manifest.version = LINK_CACHE_VERSION + 1;
        atomic_write_private(
            &f.cache_dir.join(MANIFEST_FILE),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(!report.warm);
        assert_same(&graph, &reference);
    }

    #[test]
    fn deleted_note_falls_back_and_prunes_its_entry() {
        let mut f = Fixture::new("deleted", 10);
        let _ = f.build();
        f.remove_note(5);
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(!report.warm, "a deleted note changes the name table");
        assert_same(&graph, &reference);
        let manifest = read_manifest(&f.cache_dir).unwrap();
        assert!(!manifest.entries.contains_key(&note_rel(5)));
    }

    #[test]
    fn new_note_falls_back_to_a_full_build() {
        let mut f = Fixture::new("new", 10);
        let _ = f.build();
        let rel = "folder/note-new.md".to_string();
        let body = "# Brand new\n\n[[folder/note-001]]\n".to_string();
        f.notes
            .push(NoteMeta::from_rel_mtime(&rel, mtime_of(&body)));
        f.bodies.insert(rel, body);
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(!report.warm);
        assert_same(&graph, &reference);
    }

    #[test]
    fn alias_change_falls_back_because_the_name_table_changed() {
        let mut f = Fixture::new("alias", 10);
        let _ = f.build();
        f.set_body(0, "---\naliases:\n  - Renamed Alias\n---\n# Note 0\n".into());
        let reference = f.reference();
        let (graph, report) = f.build();
        assert!(!report.warm, "{}", report.summary());
        assert_same(&graph, &reference);
    }

    #[test]
    fn two_vaults_never_share_cache_entries() {
        let mut a = Fixture::new("vault-a", 8);
        let mut b = Fixture::new("vault-b", 8);
        // Same rel paths, different content.
        for i in 0..8 {
            b.set_body(i, format!("# B {i}\n\n[[folder/note-000]]\n"));
        }
        let _ = a.build();
        let _ = b.build();
        let ref_a = a.reference();
        let ref_b = b.reference();
        let (warm_a, report_a) = a.build();
        let (warm_b, report_b) = b.build();
        assert!(report_a.warm && report_b.warm);
        assert_same(&warm_a, &ref_a);
        assert_same(&warm_b, &ref_b);
        assert_ne!(a.cache_dir, b.cache_dir);
    }

    #[cfg(unix)]
    #[test]
    fn cache_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = Fixture::new("perms", 3);
        let _ = f.build();
        let manifest = f.cache_dir.join(MANIFEST_FILE);
        assert_eq!(
            fs::metadata(&manifest).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let entry = f.entry_path(&note_rel(0));
        assert_eq!(
            fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn preload_assembles_without_bodies_and_rejects_a_stale_note() {
        let mut f = Fixture::new("preload", 12);
        let reference = f.reference();
        let _ = f.build();
        let (graph, report) =
            preload_cached_graph(&f.notes, &f.cache_dir, Some(7)).expect("preload");
        assert!(report.warm);
        assert_same(&graph, &reference);

        // Any changed mtime invalidates the no-read preload.
        f.set_body(2, "# changed\n".into());
        assert!(preload_cached_graph(&f.notes, &f.cache_dir, Some(7)).is_none());
    }

    #[test]
    fn unreadable_note_is_skipped_like_the_full_build() {
        let mut f = Fixture::new("unreadable", 6);
        f.bodies.remove(&note_rel(2));
        let reference = f.reference();
        let (first, _) = f.build();
        assert_same(&first, &reference);
        let (second, report) = f.build();
        assert!(report.warm, "{}", report.summary());
        assert_same(&second, &reference);
    }

    /// Bench: full build vs warm start vs one changed note.
    /// `cargo test --release --bin runenote links::links_cache::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark; run with --release --ignored --nocapture"]
    fn bench_full_vs_warm_vs_single_change() {
        let n = 2000;
        let mut f = Fixture::new("bench", n);
        let t = Instant::now();
        let (_, first) = f.build();
        let full = t.elapsed();
        assert!(!first.warm);

        let t = Instant::now();
        let (_, warm) = f.build();
        let warm_elapsed = t.elapsed();
        assert!(warm.warm);
        assert_eq!(warm.recomputed, 0);

        f.set_body(123, "# changed\n\n[[folder/note-124]]\n".into());
        let t = Instant::now();
        let (_, single) = f.build();
        let single_elapsed = t.elapsed();
        assert!(single.warm);
        assert_eq!(single.recomputed, 1);

        eprintln!(
            "B2LINKS cache bench: notes={n} full={full:?} warm={warm_elapsed:?} single={single_elapsed:?}"
        );
        assert!(warm_elapsed < full, "warm {warm_elapsed:?} vs full {full:?}");
        assert!(
            single_elapsed < full,
            "single {single_elapsed:?} vs full {full:?}"
        );
    }
}
