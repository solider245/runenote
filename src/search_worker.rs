//! Background search worker: one thread owns the SQLite search index so the UI
//! thread only submits requests and polls results.
//!
//! The derived index ([`crate::search_index`]) is opened and incrementally synced
//! **once per vault generation** instead of on every keystroke, and every query runs
//! on the worker thread. The UI keeps the last results visible until a newer answer
//! arrives; queued requests coalesce to the newest query and in-flight answers for an
//! older request id are discarded by the caller.
//!
//! The synchronous API (`refresh_search`, saved-view candidate narrowing) still gets
//! an answer through a blocking request, so Enter, tests and AI retrieval keep exactly
//! their old semantics while typing never blocks the UI.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::search::SearchHit;
use crate::search_index::SearchIndex;
use crate::vault::NoteMeta;

/// How long a synchronous caller waits for the worker before giving up and letting
/// the caller fall back to the linear scan.
const BLOCKING_TIMEOUT: Duration = Duration::from_secs(30);

fn log_search(app_dir: &Path, msg: &str) {
    if !crate::app::headless_scene_run() {
        crate::log::log_line(app_dir, &format!("search: {msg}"));
    }
}

/// Shorten a query for a log line without splitting a UTF-8 character.
pub fn log_query(query: &str) -> String {
    let mut out: String = query.chars().take(24).collect();
    if query.chars().count() > 24 {
        out.push('…');
    }
    out
}

/// The index and its sync bookkeeping, owned by the worker thread (also unit
/// tested directly, without a thread).
#[derive(Default)]
pub struct SearchEngine {
    index: Option<SearchIndex>,
    /// Vault key the open index belongs to; a switch reopens the database.
    key: Option<String>,
    /// Vault generation the index is synced for. Queries for the same generation
    /// never run `sync_or_rebuild` again.
    synced_generation: Option<u64>,
    /// Number of real sync passes (tests/logs).
    sync_runs: usize,
}

impl SearchEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Real sync passes so far (a second query in the same generation does not add one).
    pub fn sync_runs(&self) -> usize {
        self.sync_runs
    }

    /// Forget the synced generation so the next request syncs again (a note changed).
    pub fn invalidate(&mut self) {
        self.synced_generation = None;
    }

    /// Open (once per vault) and sync the index for `generation`. A corrupt index is
    /// still rebuilt automatically by [`SearchIndex::sync_or_rebuild`]. `force` is
    /// used by the legacy synchronous API (Enter/tests/AI), which must keep the old
    /// per-call freshness; background typing requests sync once per generation.
    /// Returns whether the index is ready to answer queries.
    pub fn ensure_synced(
        &mut self,
        app_dir: &Path,
        root: &Path,
        generation: u64,
        notes: &[NoteMeta],
        force: bool,
    ) -> bool {
        if !force && self.index.is_some() && self.synced_generation == Some(generation) {
            return true;
        }
        let key = crate::state::vault_index_key(root);
        if self.key.as_deref() != Some(key.as_str()) || self.index.is_none() {
            let dir = crate::state::search_index_dir(app_dir, root);
            self.index = SearchIndex::open(&dir, root);
            self.key = Some(key);
            self.synced_generation = None;
        }
        let Some(idx) = self.index.as_mut() else { return false };
        let started = Instant::now();
        let ok = idx.sync_or_rebuild(notes);
        let ms = started.elapsed().as_millis();
        self.sync_runs += 1;
        if ok {
            self.synced_generation = Some(generation);
        }
        log_search(
            app_dir,
            &format!("sync gen={generation} notes={} ok={ok} ms={ms}", notes.len()),
        );
        ok
    }

    /// Body search over the synced index; `None` when the index is unavailable.
    pub fn search(&self, notes: &[NoteMeta], query: &str, max_hits: usize) -> Option<Vec<SearchHit>> {
        self.index.as_ref()?.search(notes, None, query, max_hits).ok()
    }

    /// Notes whose body contains `term` (saved-view pre-filter).
    pub fn notes_matching(&self, term: &str) -> Option<HashSet<String>> {
        self.index.as_ref()?.notes_matching(term).ok()
    }
}

/// Shared counters so the UI (and tests) can see that the worker did the work.
#[derive(Default)]
struct StatsInner {
    syncs: AtomicU64,
    queries: AtomicU64,
}

#[derive(Clone, Default)]
pub struct WorkerStats(Arc<StatsInner>);

impl WorkerStats {
    fn add_sync(&self) {
        self.0.syncs.fetch_add(1, Ordering::Relaxed);
    }
    fn add_query(&self) {
        self.0.queries.fetch_add(1, Ordering::Relaxed);
    }
    /// Index sync passes that actually ran (not requests that were already in sync).
    #[cfg(test)]
    pub fn syncs(&self) -> u64 {
        self.0.syncs.load(Ordering::Relaxed)
    }
    /// Queries answered.
    #[cfg(test)]
    pub fn queries(&self) -> u64 {
        self.0.queries.load(Ordering::Relaxed)
    }
}

/// Answer of a synchronous (blocking) query.
pub struct QueryReply {
    pub hits: Option<Vec<SearchHit>>,
}

/// One async query answer handed back to the UI through [`SearchWorker::try_recv`].
pub struct Outcome {
    pub id: u64,
    pub query: String,
    pub generation: u64,
    pub hits: Option<Vec<SearchHit>>,
    pub query_ms: u128,
    pub sync_ms: u128,
}

enum Job {
    Query {
        id: u64,
        query: String,
        max_hits: usize,
        generation: u64,
        root: PathBuf,
        notes: Arc<Vec<NoteMeta>>,
        /// The legacy synchronous API keeps its per-call freshness; the typing path
        /// syncs once per generation.
        force_sync: bool,
        /// `Some` for the synchronous API, `None` for the coalescing UI request.
        reply: Option<Sender<QueryReply>>,
    },
    NotesMatching {
        term: String,
        generation: u64,
        root: PathBuf,
        notes: Arc<Vec<NoteMeta>>,
        reply: Sender<Option<HashSet<String>>>,
    },
    Invalidate,
    Shutdown,
}

struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    cv: Condvar,
}

impl Queue {
    fn push(&self, job: Job) {
        self.jobs.lock().unwrap().push_back(job);
        self.cv.notify_one();
    }

    /// Queue an async query, dropping any async query that has not started yet: the
    /// newest keystroke wins. Blocking requests are never dropped.
    fn push_async_query(&self, job: Job) {
        let mut jobs = self.jobs.lock().unwrap();
        jobs.retain(|j| !matches!(j, Job::Query { reply: None, .. }));
        jobs.push_back(job);
        self.cv.notify_one();
    }
}

pub struct SearchWorker {
    queue: Arc<Queue>,
    outcomes: Receiver<Outcome>,
    handle: Option<JoinHandle<()>>,
    next_id: u64,
    /// Cached vault snapshot: `Arc` clone per request instead of copying 8k notes.
    snapshot: Option<(u64, Arc<Vec<NoteMeta>>)>,
    /// Only read by tests; the worker logs its own timings.
    #[allow(dead_code)]
    stats: WorkerStats,
    app_dir: PathBuf,
}

impl SearchWorker {
    /// Start the worker thread. `None` when the thread cannot be spawned.
    pub fn spawn(app_dir: PathBuf) -> Option<Self> {
        let queue = Arc::new(Queue { jobs: Mutex::new(VecDeque::new()), cv: Condvar::new() });
        let (tx, rx) = mpsc::channel();
        let stats = WorkerStats::default();
        let thread_queue = Arc::clone(&queue);
        let thread_stats = stats.clone();
        let thread_dir = app_dir.clone();
        let handle = thread::Builder::new()
            .name("search-worker".into())
            .spawn(move || run(thread_queue, tx, thread_stats, thread_dir))
            .ok()?;
        Some(Self {
            queue,
            outcomes: rx,
            handle: Some(handle),
            next_id: 1,
            snapshot: None,
            stats,
            app_dir,
        })
    }

    #[cfg(test)]
    pub fn stats(&self) -> WorkerStats {
        self.stats.clone()
    }

    /// The `Arc` vault snapshot for `generation`, rebuilt only when the vault changed.
    fn notes(&mut self, generation: u64, notes: &[NoteMeta]) -> Arc<Vec<NoteMeta>> {
        match &self.snapshot {
            Some((g, arc)) if *g == generation && arc.len() == notes.len() => Arc::clone(arc),
            _ => {
                let arc = Arc::new(notes.to_vec());
                self.snapshot = Some((generation, Arc::clone(&arc)));
                arc
            }
        }
    }

    /// Queue an async query; returns its request id (the UI keeps only the newest).
    pub fn submit(
        &mut self,
        root: &Path,
        generation: u64,
        notes: &[NoteMeta],
        query: String,
        max_hits: usize,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let notes = self.notes(generation, notes);
        self.queue.push_async_query(Job::Query {
            id,
            query,
            max_hits,
            generation,
            root: root.to_path_buf(),
            notes,
            force_sync: false,
            reply: None,
        });
        id
    }

    /// Non-blocking poll of finished async queries.
    pub fn try_recv(&self) -> Option<Outcome> {
        self.outcomes.try_recv().ok()
    }

    /// Synchronous query for Enter / tests / AI retrieval and saved views.
    pub fn search_blocking(
        &mut self,
        root: &Path,
        generation: u64,
        notes: &[NoteMeta],
        query: &str,
        max_hits: usize,
    ) -> Option<Vec<SearchHit>> {
        let (tx, rx) = mpsc::channel();
        let notes = self.notes(generation, notes);
        self.queue.push(Job::Query {
            id: 0,
            query: query.to_string(),
            max_hits,
            generation,
            root: root.to_path_buf(),
            notes,
            force_sync: true,
            reply: Some(tx),
        });
        match rx.recv_timeout(BLOCKING_TIMEOUT) {
            Ok(reply) => reply.hits,
            Err(_) => {
                log_search(&self.app_dir, &format!("blocking query timed out q={:?}", log_query(query)));
                None
            }
        }
    }

    /// Synchronous candidate narrowing for saved views.
    pub fn notes_matching_blocking(
        &mut self,
        root: &Path,
        generation: u64,
        notes: &[NoteMeta],
        term: &str,
    ) -> Option<HashSet<String>> {
        let (tx, rx) = mpsc::channel();
        let notes = self.notes(generation, notes);
        self.queue.push(Job::NotesMatching {
            term: term.to_string(),
            generation,
            root: root.to_path_buf(),
            notes,
            reply: tx,
        });
        rx.recv_timeout(BLOCKING_TIMEOUT).ok().flatten()
    }

    /// The vault changed without a new generation (a save): resync on the next query.
    pub fn invalidate(&mut self) {
        self.snapshot = None;
        self.queue.push(Job::Invalidate);
    }
}

impl Drop for SearchWorker {
    fn drop(&mut self) {
        // Drop anything not started yet, then let the thread exit after the job it is
        // running. The handle is detached on purpose: joining here could block the UI
        // on a long query during a vault switch or shutdown.
        self.queue.jobs.lock().unwrap().clear();
        self.queue.push(Job::Shutdown);
        let _ = self.handle.take();
    }
}

fn run(queue: Arc<Queue>, outcomes: Sender<Outcome>, stats: WorkerStats, app_dir: PathBuf) {
    let mut engine = SearchEngine::new();
    loop {
        let job = {
            let mut jobs = queue.jobs.lock().unwrap();
            while jobs.is_empty() {
                jobs = queue.cv.wait(jobs).unwrap();
            }
            jobs.pop_front().unwrap()
        };
        match job {
            Job::Shutdown => break,
            Job::Invalidate => engine.invalidate(),
            Job::Query { id, query, max_hits, generation, root, notes, force_sync, reply } => {
                let sync_started = Instant::now();
                let before = engine.sync_runs();
                let synced = engine.ensure_synced(&app_dir, &root, generation, &notes, force_sync);
                let sync_ms = if engine.sync_runs() > before {
                    stats.add_sync();
                    sync_started.elapsed().as_millis()
                } else {
                    0
                };
                let started = Instant::now();
                let hits = if synced { engine.search(&notes, &query, max_hits) } else { None };
                let query_ms = started.elapsed().as_millis();
                stats.add_query();
                log_search(
                    &app_dir,
                    &format!(
                        "query q={:?} hits={} ms={query_ms} sync_ms={sync_ms}",
                        log_query(&query),
                        hits.as_ref().map(Vec::len).unwrap_or(0)
                    ),
                );
                match reply {
                    Some(tx) => {
                        let _ = tx.send(QueryReply { hits });
                    }
                    None => {
                        let _ = outcomes.send(Outcome {
                            id,
                            query,
                            generation,
                            hits,
                            query_ms,
                            sync_ms,
                        });
                    }
                }
            }
            Job::NotesMatching { term, generation, root, notes, reply } => {
                let synced = engine.ensure_synced(&app_dir, &root, generation, &notes, true);
                let _ = reply.send(if synced { engine.notes_matching(&term) } else { None });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("runenote-search-worker-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn scan(root: &Path) -> Vec<NoteMeta> {
        crate::vault::scan(root).0
    }

    fn bodies(root: &Path, notes: &[NoteMeta]) -> Vec<(String, String)> {
        notes
            .iter()
            .filter_map(|n| {
                let c = crate::vault::read_note(root, &n.rel).ok()?;
                Some((n.rel.clone(), crate::vault::split_frontmatter(&c).1.to_string()))
            })
            .collect()
    }

    fn wait_outcome(worker: &SearchWorker, id: u64) -> Outcome {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            while let Some(o) = worker.try_recv() {
                if o.id == id {
                    return o;
                }
            }
            assert!(Instant::now() < deadline, "worker did not answer request {id}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn engine_syncs_once_per_generation_and_short_terms_match_the_linear_scan() {
        let root = tmp("engine");
        let app = tmp("engine-app");
        fs::write(root.join("a.md"), "今天中文测试\n数据库 备份\n").unwrap();
        fs::write(root.join("b.md"), "普通一行\n中文\n").unwrap();
        let notes = scan(&root);
        let mut engine = SearchEngine::new();

        assert!(engine.ensure_synced(&app, &root, 1, &notes, false));
        assert_eq!(engine.sync_runs(), 1);
        assert!(engine.ensure_synced(&app, &root, 1, &notes, false), "already in sync");
        assert_eq!(engine.sync_runs(), 1, "same generation must not sync again");

        // 1/2-char terms take the short-term path; 3 chars the trigram path. All must
        // agree exactly with the linear scan.
        let bodies = bodies(&root, &notes);
        for q in ["中", "中文", "中文测", "数", "数据", "备份", "zzz"] {
            let want = crate::search::search_body(&notes, &bodies, q, 100);
            let got = engine.search(&notes, q, 100).unwrap();
            assert_eq!(got, want, "query {q:?}");
        }

        // A new generation syncs exactly once more.
        assert!(engine.ensure_synced(&app, &root, 2, &notes, false));
        assert_eq!(engine.sync_runs(), 2);
        // The legacy synchronous API asks for a forced refresh, keeping its old
        // per-call freshness (external edits are seen without a rescan).
        assert!(engine.ensure_synced(&app, &root, 2, &notes, true));
        assert_eq!(engine.sync_runs(), 3);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn engine_rebuilds_a_corrupt_index() {
        let root = tmp("corrupt");
        let app = tmp("corrupt-app");
        fs::write(root.join("a.md"), "recover me\n").unwrap();
        let notes = scan(&root);
        {
            let mut engine = SearchEngine::new();
            assert!(engine.ensure_synced(&app, &root, 1, &notes, false));
            assert_eq!(engine.search(&notes, "recover", 100).unwrap().len(), 1);
        }
        let db = crate::state::search_index_dir(&app, &root).join("index.sqlite");
        fs::write(&db, b"definitely not sqlite").unwrap();
        let mut engine = SearchEngine::new();
        assert!(engine.ensure_synced(&app, &root, 1, &notes, false), "corrupt index is rebuilt");
        assert_eq!(engine.search(&notes, "recover", 100).unwrap().len(), 1);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn worker_answers_in_the_background_and_syncs_once() {
        let root = tmp("worker");
        let app = tmp("worker-app");
        fs::write(root.join("a.md"), "alpha needle\n").unwrap();
        fs::write(root.join("b.md"), "beta\n").unwrap();
        let notes = scan(&root);
        let mut worker = SearchWorker::spawn(app.clone()).unwrap();
        let stats = worker.stats();

        let started = Instant::now();
        let id = worker.submit(&root, 1, &notes, "needle".to_string(), 100);
        assert!(started.elapsed() < Duration::from_millis(250), "submit must not run the query");
        let out = wait_outcome(&worker, id);
        assert_eq!(out.hits.unwrap().len(), 1);
        assert_eq!(stats.syncs(), 1);

        // Second query in the same generation: no second sync.
        let id = worker.submit(&root, 1, &notes, "beta".to_string(), 100);
        let out = wait_outcome(&worker, id);
        assert_eq!(out.hits.unwrap().len(), 1);
        assert_eq!(stats.syncs(), 1, "two queries, one sync");
        assert_eq!(stats.queries(), 2);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn worker_blocking_query_keeps_sync_semantics() {
        let root = tmp("blocking");
        let app = tmp("blocking-app");
        fs::write(root.join("a.md"), "alpha needle\n").unwrap();
        fs::write(root.join("b.md"), "beta needle\n").unwrap();
        let notes = scan(&root);
        let mut worker = SearchWorker::spawn(app.clone()).unwrap();
        assert_eq!(worker.search_blocking(&root, 1, &notes, "needle", 1).unwrap().len(), 1);
        assert_eq!(worker.search_blocking(&root, 1, &notes, "needle", 100).unwrap().len(), 2);
        assert_eq!(worker.notes_matching_blocking(&root, 1, &notes, "alpha").unwrap().len(), 1);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn queued_async_queries_coalesce_to_the_latest() {
        let queue = Queue { jobs: Mutex::new(VecDeque::new()), cv: Condvar::new() };
        let root = PathBuf::from("/tmp/root");
        let notes = Arc::new(Vec::new());
        for id in [1u64, 2] {
            queue.push_async_query(Job::Query {
                id,
                query: format!("q{id}"),
                max_hits: 100,
                generation: 1,
                root: root.clone(),
                notes: Arc::clone(&notes),
                force_sync: false,
                reply: None,
            });
        }
        let jobs = queue.jobs.lock().unwrap();
        assert_eq!(jobs.len(), 1, "the older queued query is dropped");
        match &jobs[0] {
            Job::Query { id, .. } => assert_eq!(*id, 2),
            _ => panic!("expected a query"),
        }
    }

    /// Micro-benchmark, run manually:
    /// `cargo test --release bench_short_query_latency -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_short_query_latency() {
        let root = tmp("bench-short");
        let app = tmp("bench-short-app");
        for i in 0..8000 {
            let body = format!(
                "# 笔记 {i}\n\n这是第 {i} 篇笔记，包含 数据库 备份 紫水晶 项目 中文测试 等内容。\n\
                 普通行 {i} lorem ipsum dolor sit amet\n\
                 另一行 今天天气不错 我们在做性能优化 搜索要丝滑\n"
            );
            fs::write(root.join(format!("n{i:04}.md")), body).unwrap();
        }
        let notes = scan(&root);
        let mut engine = SearchEngine::new();
        let t = Instant::now();
        assert!(engine.ensure_synced(&app, &root, 1, &notes, false));
        println!("sync {} notes in {:?}", notes.len(), t.elapsed());

        let bodies = bodies(&root, &notes);
        for q in ["中", "中文", "中文测", "数", "数据", "数据库"] {
            let t = Instant::now();
            for _ in 0..20 {
                let _ = engine.search(&notes, q, 100).unwrap();
            }
            let indexed = t.elapsed();
            let t = Instant::now();
            for _ in 0..3 {
                let _ = crate::search::search_body(&notes, &bodies, q, 100);
            }
            let linear = t.elapsed() / 3;
            println!(
                "query {q:?} ({} chars): index {:?}/query vs linear {:?}/query -> {:.1}x",
                q.chars().count(),
                indexed / 20,
                linear,
                linear.as_secs_f64() / (indexed.as_secs_f64() / 20.0)
            );
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app);
    }
}
