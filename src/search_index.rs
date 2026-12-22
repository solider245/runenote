//! Persistent derived full-text search index.
//!
//! The index lives in `app_dir/search-index/<vault-key>/index.sqlite` (see
//! [`crate::state::search_index_dir`]) and is built from the vault with SQLite FTS5
//! (`rusqlite` + `bundled`). The vault Markdown stays the only source of truth: the
//! index is a cache that can be deleted and rebuilt at any time, it is never written
//! into the vault, and a corrupt or incompatible database is wiped and rebuilt on
//! open.
//!
//! Matching semantics mirror [`crate::search`] exactly: every line is stored with its
//! original text and with `line.to_lowercase()`; a body query is AND across terms on a
//! single line, falling back to the OR ranking of [`crate::search::search_body`] when
//! the AND pass finds nothing. FTS5's trigram tokenizer is only used as a candidate
//! filter for terms of at least three characters; the stored lowercase text is the
//! final verifier, so CJK, case folding, snippets, line numbers and `max_hits` behave
//! exactly like the linear scan.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection};

use crate::search::{self, SearchHit};
use crate::vault::{self, NoteMeta};

/// Subdirectory of `app_dir` holding one SQLite index per vault.
pub const SEARCH_INDEX_DIR: &str = "search-index";
/// Schema version stored in `PRAGMA user_version`; a mismatch rebuilds the index.
const SCHEMA_VERSION: i64 = 2;
const DB_FILE: &str = "index.sqlite";

const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS notes(\
  id INTEGER PRIMARY KEY,\
  rel TEXT NOT NULL UNIQUE,\
  mtime_ns INTEGER NOT NULL,\
  len INTEGER NOT NULL\
);\
CREATE TABLE IF NOT EXISTS lines(\
  id INTEGER PRIMARY KEY,\
  note_id INTEGER NOT NULL,\
  line_no INTEGER NOT NULL,\
  text TEXT NOT NULL,\
  lower TEXT NOT NULL\
);\
CREATE INDEX IF NOT EXISTS lines_note ON lines(note_id, line_no);\
CREATE VIRTUAL TABLE IF NOT EXISTS lines_fts USING fts5(\
  lower, content='lines', content_rowid='id', tokenize='trigram case_sensitive 1'\
);\
CREATE TRIGGER IF NOT EXISTS lines_ai AFTER INSERT ON lines BEGIN \
  INSERT INTO lines_fts(rowid, lower) VALUES (new.id, new.lower);\
END;\
CREATE TRIGGER IF NOT EXISTS lines_ad AFTER DELETE ON lines BEGIN \
  INSERT INTO lines_fts(lines_fts, rowid, lower) VALUES ('delete', old.id, old.lower);\
END;\
CREATE TRIGGER IF NOT EXISTS lines_au AFTER UPDATE ON lines BEGIN \
  INSERT INTO lines_fts(lines_fts, rowid, lower) VALUES ('delete', old.id, old.lower);\
  INSERT INTO lines_fts(rowid, lower) VALUES (new.id, new.lower);\
END;\
";

/// Per-sync counters (used by tests and the benchmark).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncStats {
    /// Notes (re)read and re-indexed.
    pub indexed: usize,
    /// Notes dropped because they left the vault.
    pub removed: usize,
    /// Notes whose stored mtime/size still matched the scan.
    pub unchanged: usize,
}

/// One vault's persistent search index. Not `Sync`: it is owned by the UI state.
pub struct SearchIndex {
    conn: Connection,
    root: PathBuf,
}

impl SearchIndex {
    /// Open (or create) the index in `dir` for `root`. A corrupt, foreign or
    /// incompatible database is removed and rebuilt empty; the vault is never
    /// touched. Returns `None` only when even a fresh database cannot be opened
    /// (e.g. the app dir is not writable).
    pub fn open(dir: &Path, root: &Path) -> Option<Self> {
        if let Some(idx) = Self::try_open(dir, root) {
            return Some(idx);
        }
        let _ = std::fs::remove_dir_all(dir);
        Self::try_open(dir, root)
    }

    fn try_open(dir: &Path, root: &Path) -> Option<Self> {
        std::fs::create_dir_all(dir).ok()?;
        let conn = Connection::open(dir.join(DB_FILE)).ok()?;
        let _ = conn.busy_timeout(Duration::from_secs(2));
        // Derived data: a crash can only cost a rebuild, so skip fsyncs.
        let _ = conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=OFF;");
        let version: i64 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0)).ok()?;
        // A fresh file has version 0 and no tables; anything else with a foreign
        // version is not ours and is wiped by the caller.
        let tables: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |row| row.get(0))
            .ok()?;
        if version != SCHEMA_VERSION && !(version == 0 && tables == 0) {
            return None;
        }
        // A truncated/garbage file fails here and is rebuilt by the caller.
        let ok: String =
            conn.query_row("PRAGMA quick_check", [], |row| row.get(0)).unwrap_or_default();
        if ok != "ok" {
            return None;
        }
        conn.execute_batch(SCHEMA).ok()?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION).ok()?;
        Some(Self { conn, root: root.to_path_buf() })
    }

    /// Drop every table and recreate the empty schema (corruption recovery).
    pub fn rebuild(&mut self) -> bool {
        let ok = self
            .conn
            .execute_batch(
                "DROP TRIGGER IF EXISTS lines_ai;\
                 DROP TRIGGER IF EXISTS lines_ad;\
                 DROP TRIGGER IF EXISTS lines_au;\
                 DROP TABLE IF EXISTS lines_fts;\
                 DROP TABLE IF EXISTS lines;\
                 DROP TABLE IF EXISTS notes;",
            )
            .is_ok()
            && self.conn.execute_batch(SCHEMA).is_ok();
        ok
    }

    /// [`Self::sync`], retrying once from an empty schema when the stored database
    /// is internally corrupt (FTS shadow tables out of step, …). Returns whether the
    /// index is now in sync.
    pub fn sync_or_rebuild(&mut self, notes: &[NoteMeta]) -> bool {
        if self.sync(notes).is_ok() {
            return true;
        }
        self.rebuild() && self.sync(notes).is_ok()
    }

    /// Bring the index in sync with `notes` (the vault scan). Only notes whose
    /// mtime/size changed since the last sync are read from disk, so a warm index
    /// costs one metadata check per changed note instead of a full vault read.
    pub fn sync(&mut self, notes: &[NoteMeta]) -> rusqlite::Result<SyncStats> {
        let mut stats = SyncStats::default();
        let mut existing: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT rel, mtime_ns, len FROM notes")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, (row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)))
            })?;
            for row in rows {
                let (rel, meta) = row?;
                existing.insert(rel, meta);
            }
        }
        // Notes touched seconds ago can change again before the next vault scan, so
        // their recorded mtime is not trusted: same rule as the body cache.
        const RECENT_NS: u128 = 30 * 1_000_000_000;
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tx = self.conn.transaction()?;
        for note in notes {
            let rel = note.rel.as_str();
            let scan_mtime = note.mtime.min(i64::MAX as u128) as i64;
            let recent = note.mtime > 0 && now_ns.saturating_sub(note.mtime) <= RECENT_NS;
            if let Some(&(mtime, _len)) = existing.get(rel) {
                if scan_mtime != 0 && mtime == scan_mtime && !recent {
                    existing.remove(rel);
                    stats.unchanged += 1;
                    continue;
                }
            }
            existing.remove(rel);
            let path = self.root.join(rel);
            let meta = std::fs::metadata(&path).ok();
            let mtime_ns = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
                .unwrap_or(0);
            let len = meta.as_ref().map(|m| m.len().min(i64::MAX as u64) as i64).unwrap_or(-1);
            let body = if len >= 0 {
                vault::read_note(&self.root, rel)
                    .ok()
                    .map(|content| vault::split_frontmatter(&content).1.to_string())
            } else {
                None
            };
            let Some(body) = body else {
                // Unreadable/gone: drop its rows so stale text is never served.
                if let Ok(id) =
                    tx.query_row("SELECT id FROM notes WHERE rel=?1", [rel], |r| r.get::<_, i64>(0))
                {
                    tx.execute("DELETE FROM lines WHERE note_id=?1", [id])?;
                    tx.execute("DELETE FROM notes WHERE id=?1", [id])?;
                }
                continue;
            };
            let len = body.len().min(i64::MAX as usize) as i64;
            tx.execute(
                "INSERT INTO notes(rel, mtime_ns, len) VALUES(?1, ?2, ?3)\
                 ON CONFLICT(rel) DO UPDATE SET mtime_ns=excluded.mtime_ns, len=excluded.len",
                params![rel, mtime_ns, len],
            )?;
            let note_id: i64 =
                tx.query_row("SELECT id FROM notes WHERE rel=?1", [rel], |r| r.get(0))?;
            tx.execute("DELETE FROM lines WHERE note_id=?1", [note_id])?;
            {
                let mut ins = tx.prepare(
                    "INSERT INTO lines(note_id, line_no, text, lower) VALUES(?1, ?2, ?3, ?4)",
                )?;
                for (i, line) in body.lines().enumerate() {
                    ins.execute(params![
                        note_id,
                        (i + 1) as i64,
                        line,
                        line.to_lowercase()
                    ])?;
                }
            }
            stats.indexed += 1;
        }
        for rel in existing.keys() {
            if let Ok(id) = tx.query_row(
                "SELECT id FROM notes WHERE rel=?1",
                [rel.as_str()],
                |r| r.get::<_, i64>(0),
            ) {
                tx.execute("DELETE FROM lines WHERE note_id=?1", [id])?;
                tx.execute("DELETE FROM notes WHERE id=?1", [id])?;
                stats.removed += 1;
            }
        }
        tx.commit()?;
        Ok(stats)
    }

    /// Body search over `notes`, equivalent to [`search::search_body`] on the same
    /// bodies. `allowed` optionally narrows the set of notes with a usable body
    /// (unreadable notes, an excluded note, …); the first entry for a duplicate rel
    /// wins, matching the linear scan.
    pub fn search(
        &self,
        notes: &[NoteMeta],
        allowed: Option<&HashSet<&str>>,
        query: &str,
        max_hits: usize,
    ) -> rusqlite::Result<Vec<SearchHit>> {
        let terms = search::query_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let max_hits = max_hits.clamp(1, search::MAX_HITS_LIMIT);
        let scope: HashSet<&str> = notes.iter().map(|n| n.rel.as_str()).collect();
        let allowed: &HashSet<&str> = allowed.unwrap_or(&scope);
        let mut titles: HashMap<&str, &str> = HashMap::with_capacity(notes.len());
        for n in notes {
            titles.entry(n.rel.as_str()).or_insert(n.title.as_str());
        }
        let (long, short): (Vec<&str>, Vec<&str>) =
            terms.iter().map(String::as_str).partition(|t| t.chars().count() >= 3);
        let first_term = terms[0].as_str();
        let allowed_is_all =
            allowed.len() == scope.len() && allowed.iter().all(|rel| scope.contains(rel));
        let hits =
            self.and_hits(&long, &short, &titles, first_term, allowed, allowed_is_all, max_hits)?;
        if hits.is_empty() && terms.len() > 1 {
            return self.or_hits(&long, &short, &terms, &titles, allowed, max_hits);
        }
        Ok(hits)
    }

    /// AND pass: lines containing every term, in `(rel, line)` order, capped at
    /// `max_hits` (the linear scan stops at the same point because the vault notes
    /// are sorted by rel, so its iteration order already is `(rel, line)`).
    fn and_hits(
        &self,
        long: &[&str],
        short: &[&str],
        titles: &HashMap<&str, &str>,
        first_term: &str,
        allowed: &HashSet<&str>,
        allowed_is_all: bool,
        max_hits: usize,
    ) -> rusqlite::Result<Vec<SearchHit>> {
        // Drive the join from `notes` (in rel order, via its UNIQUE index) and read
        // `lines` through `lines(note_id, line_no)`: SQLite then emits rows already in
        // `(rel, line)` order, so with LIMIT it can stop after `max_hits` matches instead
        // of materialising and sorting every matching line. The FTS index (3+ char
        // terms) stays a rowid filter on each line. 1-2 char terms cannot use trigram
        // FTS at all and are verified by `instr` on the stored lowercase text.
        let mut sql = String::from(
            "SELECT n.rel, l.line_no, l.text, l.lower FROM notes n \
             CROSS JOIN lines l ON l.note_id=n.id",
        );
        let mut args: Vec<String> = Vec::new();
        sql.push_str(" WHERE n.len <= ?1");
        args.push(search::MAX_BODY_SEARCH_BYTES.to_string());
        if !long.is_empty() {
            sql.push_str(" AND l.id IN (SELECT rowid FROM lines_fts WHERE lines_fts MATCH ?)");
            args.push(fts_and(long));
        }
        for term in short {
            sql.push_str(" AND instr(l.lower, ?) > 0");
            args.push((*term).to_string());
        }
        sql.push_str(" ORDER BY n.rel, l.line_no");
        // When every note is allowed the cap can go straight into SQL, so a very
        // common term stops after `max_hits` rows instead of materialising all of
        // them (the narrowed case keeps the Rust-side filter for exactness).
        if allowed_is_all {
            sql.push_str(" LIMIT ?");
            args.push(max_hits.to_string());
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args.iter()))?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            if !allowed.contains(rel.as_str()) {
                continue;
            }
            hits.push(SearchHit {
                title: title_of(&rel, titles),
                rel,
                line: row.get::<_, i64>(1)? as usize,
                snippet: search::make_snippet(&row.get::<_, String>(2)?, first_term),
            });
            if hits.len() >= max_hits {
                break;
            }
        }
        Ok(hits)
    }

    /// OR fallback: every line matching at least one term, ranked exactly like
    /// [`crate::search::search_body`]'s fallback.
    #[allow(clippy::too_many_arguments)]
    fn or_hits(
        &self,
        long: &[&str],
        short: &[&str],
        terms: &[String],
        titles: &HashMap<&str, &str>,
        allowed: &HashSet<&str>,
        max_hits: usize,
    ) -> rusqlite::Result<Vec<SearchHit>> {
        let mut sql = String::from(
            "SELECT n.rel, l.line_no, l.text, l.lower FROM lines l \
             JOIN notes n ON n.id=l.note_id",
        );
        if !long.is_empty() {
            sql.push_str(" JOIN lines_fts ON lines_fts.rowid=l.id");
        }
        sql.push_str(" WHERE n.len <= ?1 AND (");
        let mut args: Vec<String> = vec![search::MAX_BODY_SEARCH_BYTES.to_string()];
        let mut ors: Vec<String> = Vec::new();
        if !long.is_empty() {
            ors.push("lines_fts MATCH ?".to_string());
            args.push(fts_or(long));
        }
        for term in short {
            ors.push("instr(l.lower, ?) > 0".to_string());
            args.push((*term).to_string());
        }
        sql.push_str(&ors.join(" OR "));
        sql.push(')');
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args.iter()))?;
        let mut scored: Vec<(i64, SearchHit)> = Vec::new();
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            if !allowed.contains(rel.as_str()) {
                continue;
            }
            let lower: String = row.get(3)?;
            let title_lower = titles.get(rel.as_str()).map(|t| t.to_lowercase()).unwrap_or_default();
            let title_matched =
                terms.iter().filter(|t| title_lower.contains(t.as_str())).count() as i64;
            let mut matched = 0i64;
            let mut occurrences = 0usize;
            let mut snippet_term: Option<&str> = None;
            for t in terms {
                let n = lower.matches(t.as_str()).count();
                if n > 0 {
                    matched += 1;
                    occurrences += n;
                    if snippet_term.is_none() {
                        snippet_term = Some(t.as_str());
                    }
                }
            }
            if matched == 0 {
                continue;
            }
            let score = matched * 100 + title_matched * 50 + occurrences.min(20) as i64;
            scored.push((
                score,
                SearchHit {
                    title: title_of(&rel, titles),
                    rel,
                    line: row.get::<_, i64>(1)? as usize,
                    snippet: search::make_snippet(
                        &row.get::<_, String>(2)?,
                        snippet_term.unwrap_or(&terms[0]),
                    ),
                },
            ));
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.rel.cmp(&b.1.rel))
                .then_with(|| a.1.line.cmp(&b.1.line))
        });
        scored.truncate(max_hits);
        Ok(scored.into_iter().map(|(_, hit)| hit).collect())
    }

    /// Notes whose body contains `term` (any line), for the saved-view pre-filter.
    /// Uses the trigram index for terms of at least three characters and an exact
    /// `instr` scan otherwise; both are exact substring checks on the stored
    /// lowercase text, so the result is a superset-safe candidate set.
    pub fn notes_matching(&self, term: &str) -> rusqlite::Result<HashSet<String>> {
        let needle = term.to_lowercase();
        let mut out = HashSet::new();
        if needle.chars().count() >= 3 {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT n.rel FROM lines_fts \
                 JOIN lines l ON l.id=lines_fts.rowid JOIN notes n ON n.id=l.note_id \
                 WHERE lines_fts MATCH ?1",
            )?;
            let rows = stmt.query_map([fts_quote(&needle)], |row| row.get::<_, String>(0))?;
            for row in rows {
                out.insert(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT n.rel FROM lines l JOIN notes n ON n.id=l.note_id \
                 WHERE instr(l.lower, ?1) > 0",
            )?;
            let rows = stmt.query_map([needle], |row| row.get::<_, String>(0))?;
            for row in rows {
                out.insert(row?);
            }
        }
        Ok(out)
    }
}

/// Quote one term as an FTS5 string (internal `"` doubled).
fn fts_quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

fn fts_and(terms: &[&str]) -> String {
    terms.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" AND ")
}

fn fts_or(terms: &[&str]) -> String {
    terms.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" OR ")
}

/// Title lookup: the note's scanned title, else the one derived from its rel
/// (identical to the linear scan's fallback).
fn title_of(rel: &str, titles: &HashMap<&str, &str>) -> String {
    titles.get(rel).map(|t| (*t).to_string()).unwrap_or_else(|| NoteMeta::from_rel(rel).title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("runenote-search-index-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn corpus(root: &Path) {
        let files: &[(&str, &str)] = &[
            (
                "欢迎.md",
                "# 欢迎\n\n这里提到 xyzzy 关键字。\n第二行 NEEDLE MixedCase\n\
                 İstanbul line\nΣΟΦΟΣ line\n",
            ),
            (
                "使用说明.md",
                "普通内容\nNEEDLE and 数据库\n备份 数据库\nneedle 数据库 备份 同线\n",
            ),
            ("sub/嵌套.md", "数据 库\n数据库 备份 同线\nno match here\n"),
            ("mixed.md", "Alpha beta\nbeta only\nALPHA BETA 一起\n"),
            ("empty.md", ""),
        ];
        for (rel, body) in files {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let mut big = String::from("needle at the top\n");
        while big.len() <= search::MAX_BODY_SEARCH_BYTES {
            big.push_str("padding padding padding padding padding padding\n");
        }
        fs::write(root.join("big.md"), big).unwrap();
    }

    fn bodies(root: &Path, notes: &[NoteMeta]) -> Vec<(String, String)> {
        notes
            .iter()
            .filter_map(|n| {
                let c = vault::read_note(root, &n.rel).ok()?;
                Some((n.rel.clone(), vault::split_frontmatter(&c).1.to_string()))
            })
            .collect()
    }

    fn open(root: &Path, app: &Path) -> SearchIndex {
        let mut idx = SearchIndex::open(&app.join(SEARCH_INDEX_DIR).join("k"), root).unwrap();
        let (notes, _) = vault::scan(root);
        idx.sync(&notes).unwrap();
        idx
    }

    #[test]
    fn fts5_is_available_in_the_bundled_sqlite() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(x, tokenize='trigram case_sensitive 1');
             INSERT INTO t(x) VALUES ('hello 世界');",
        )
        .unwrap();
        let hit: i64 = conn
            .query_row("SELECT COUNT(*) FROM t WHERE t MATCH '\"ell\"'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(hit, 1);
        let cjk: i64 = conn
            .query_row("SELECT COUNT(*) FROM t WHERE t MATCH '\"世界\"'", [], |r| r.get(0))
            .unwrap_or(0);
        // Two CJK chars are below the trigram minimum, so this must not error.
        assert_eq!(cjk, 0);
    }

    #[test]
    fn index_search_matches_the_linear_scan_exactly() {
        let root = tmp("parity");
        let app = tmp("parity-app");
        corpus(&root);
        let (notes, _) = vault::scan(&root);
        let idx = open(&root, &app);
        let bodies = bodies(&root, &notes);
        let queries = [
            "needle", "NEEDLE", "Needle", "数据库", "数据库 备份", "备份 数据库", "i", "İ",
            "i̇", "σ", "ΣΟΦΟΣ", "zzzz", "", "   ", "a b", "line", "alpha beta", "紫水晶",
            "mixedcase", "padding",
        ];
        for q in queries {
            for max in [0usize, 1, 7, 100, 1000, usize::MAX] {
                let want = search::search_body(&notes, &bodies, q, max);
                let got = idx.search(&notes, None, q, max).unwrap();
                assert_eq!(got, want, "query={q:?} max={max}");
            }
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn incremental_sync_reindexes_changed_and_drops_deleted_notes() {
        let root = tmp("incremental");
        let app = tmp("incremental-app");
        fs::write(root.join("a.md"), "alpha old\n").unwrap();
        fs::write(root.join("b.md"), "beta\n").unwrap();
        let mut idx = open(&root, &app);
        let (notes, _) = vault::scan(&root);
        assert_eq!(idx.search(&notes, None, "alpha", 100).unwrap().len(), 1);

        fs::write(root.join("a.md"), "gamma new\n").unwrap();
        let (notes, _) = vault::scan(&root);
        let stats = idx.sync(&notes).unwrap();
        assert!(stats.indexed >= 1);
        assert!(idx.search(&notes, None, "alpha", 100).unwrap().is_empty());
        assert_eq!(idx.search(&notes, None, "gamma", 100).unwrap().len(), 1);

        fs::remove_file(root.join("b.md")).unwrap();
        let (notes, _) = vault::scan(&root);
        let stats = idx.sync(&notes).unwrap();
        assert_eq!(stats.removed, 1);
        assert!(idx.search(&notes, None, "beta", 100).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn corrupt_index_is_rebuilt_from_the_vault() {
        let root = tmp("corrupt");
        let app = tmp("corrupt-app");
        fs::write(root.join("a.md"), "recover me\n").unwrap();
        {
            let idx = open(&root, &app);
            let (notes, _) = vault::scan(&root);
            assert_eq!(idx.search(&notes, None, "recover", 100).unwrap().len(), 1);
        }
        // Trash the database file: the next open must wipe and rebuild it.
        let db = app.join(SEARCH_INDEX_DIR).join("k").join(DB_FILE);
        fs::write(&db, b"this is not a sqlite database").unwrap();
        let mut idx = SearchIndex::open(&app.join(SEARCH_INDEX_DIR).join("k"), &root).unwrap();
        let (notes, _) = vault::scan(&root);
        idx.sync(&notes).unwrap();
        assert_eq!(idx.search(&notes, None, "recover", 100).unwrap().len(), 1);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn index_never_writes_into_the_vault() {
        let root = tmp("no-write");
        let app = tmp("no-write-app");
        corpus(&root);
        let snapshot = |dir: &Path| {
            let mut out = Vec::new();
            fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) {
                for e in fs::read_dir(dir).unwrap().flatten() {
                    let p = e.path();
                    let rel = p.strip_prefix(base).unwrap().to_string_lossy().to_string();
                    if p.is_dir() {
                        walk(&p, base, out);
                    } else {
                        out.push((rel, fs::read(&p).unwrap()));
                    }
                }
            }
            walk(dir, dir, &mut out);
            out.sort();
            out
        };
        let before = snapshot(&root);
        {
            let mut idx = SearchIndex::open(&app.join(SEARCH_INDEX_DIR).join("k"), &root).unwrap();
            let (notes, _) = vault::scan(&root);
            idx.sync(&notes).unwrap();
            let _ = idx.search(&notes, None, "数据库 备份", 100).unwrap();
            let _ = idx.notes_matching("needle").unwrap();
        }
        assert_eq!(before, snapshot(&root), "the vault must stay untouched");
        assert!(app.join(SEARCH_INDEX_DIR).join("k").join(DB_FILE).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn allowed_set_narrows_results_like_the_body_cache() {
        let root = tmp("allowed");
        let app = tmp("allowed-app");
        fs::write(root.join("a.md"), "needle a\n").unwrap();
        fs::write(root.join("b.md"), "needle b\n").unwrap();
        let idx = open(&root, &app);
        let (notes, _) = vault::scan(&root);
        let allowed: HashSet<&str> = ["b.md"].into_iter().collect();
        let hits = idx.search(&notes, Some(&allowed), "needle", 100).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "b.md");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    /// Micro-benchmark, run manually:
    /// `cargo test --release bench_index_vs_linear -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_index_vs_linear() {
        let root = tmp("bench");
        let app = tmp("bench-app");
        for i in 0..2000 {
            let body = format!(
                "# note {i}\n\ncommon word repeated\nfiller line {i}\nrara token{i}\n{}",
                "lorem ipsum dolor sit amet\n".repeat(20)
            );
            fs::write(root.join(format!("n{i:04}.md")), body).unwrap();
        }
        let (notes, _) = vault::scan(&root);
        let bodies = bodies(&root, &notes);
        let mut idx = SearchIndex::open(&app.join(SEARCH_INDEX_DIR).join("k"), &root).unwrap();
        idx.sync(&notes).unwrap();

        for q in ["rara token1999", "common", "token42"] {
            let t = std::time::Instant::now();
            for _ in 0..20 {
                let _ = search::search_body(&notes, &bodies, q, 100);
            }
            let linear = t.elapsed();
            let t = std::time::Instant::now();
            for _ in 0..20 {
                let _ = idx.search(&notes, None, q, 100).unwrap();
            }
            let indexed = t.elapsed();
            println!(
                "query {q:?}: linear {:?} vs index {:?} -> {:.1}x",
                linear,
                indexed,
                linear.as_secs_f64() / indexed.as_secs_f64()
            );
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }
}

