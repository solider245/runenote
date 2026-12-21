//! B2-links performance probe (temporary lane file, never merged).
//!
//! Measures the v0.4.2 link-graph pipeline on the real 8126-note vault
//! (read-only) plus small-vault / refresh / render branches.
//!
//! Run one scenario per process, single-threaded:
//!   cargo test --offline perf_b2_real_vault_pipeline -- --nocapture --test-threads=1
//!
//! Every measurement line starts with `B2MEASURE` so the report can quote the
//! raw output verbatim.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rune::{Env, Runtime};

use crate::links::{LinkGraph, MAX_BACKLINKS, MAX_MENTIONS, MAX_RELATED};
use crate::state::{AppState, Config, EditorMode, RightTab};
use crate::vault::{self, NoteMeta};

const REAL_VAULT: &str = "/home/solider245/notes/Obsidian";

fn real_vault() -> PathBuf {
    std::env::var_os("PERF_B2_VAULT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(REAL_VAULT))
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("perf-b2-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------------------------------------------------------------- stats ----

#[derive(Default)]
struct Samples(Vec<f64>);

impl Samples {
    fn add(&mut self, ms: f64) {
        self.0.push(ms);
    }
    fn sorted(&self) -> Vec<f64> {
        let mut v = self.0.clone();
        v.sort_by(f64::total_cmp);
        v
    }
    fn p(&self, q: f64) -> f64 {
        let v = self.sorted();
        if v.is_empty() {
            return 0.0;
        }
        let idx = (((v.len() - 1) as f64) * q).round() as usize;
        v[idx.min(v.len() - 1)]
    }
    fn summary(&self) -> String {
        format!(
            "n={} p50={:.3} p95={:.3} max={:.3}",
            self.0.len(),
            self.p(0.5),
            self.p(0.95),
            self.p(1.0)
        )
    }
    fn vals(&self) -> String {
        self.0
            .iter()
            .map(|v| format!("{v:.3}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn emit(test: &str, phase: &str, s: &Samples, extra: &str) {
    println!(
        "B2MEASURE test={test} phase={phase} {} runs=[{}] {extra}",
        s.summary(),
        s.vals()
    );
}

fn emit_value(test: &str, phase: &str, ms: f64, extra: &str) {
    println!("B2MEASURE test={test} phase={phase} value={ms:.3} {extra}");
}

// ------------------------------------------------------------- process ----

fn status_kb(field: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

fn rss_kb() -> u64 {
    status_kb("VmRSS:")
}

fn hwm_kb() -> u64 {
    status_kb("VmHWM:")
}

/// Process CPU time (user + system) from /proc/self/stat, in ms (100 Hz clock).
fn cpu_ms() -> f64 {
    let text = fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = text.rfind(')').map(|i| &text[i + 2..]).unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    // Field 3 is `state` at f[0], so utime (field 14) is f[11], stime (15) f[12].
    (ticks(11) + ticks(12)) * 10.0
}

// -------------------------------------------------------------- vault ----

fn vault_fingerprint(root: &Path) -> (u64, usize, u64) {
    use std::hash::{Hash, Hasher};
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) {
        let Ok(read) = fs::read_dir(dir) else { return };
        for entry in read.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name == ".git" {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            let rel = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            out.push((rel, meta.len(), mtime));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    walk(root, root, &mut entries);
    entries.sort();
    let total_bytes: u64 = entries.iter().map(|e| e.1).sum();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    (hasher.finish(), entries.len(), total_bytes)
}

fn read_all(root: &Path, notes: &[NoteMeta]) -> (Vec<(String, String)>, usize, usize) {
    let mut bodies = Vec::with_capacity(notes.len());
    let mut bytes = 0usize;
    let mut errors = 0usize;
    for note in notes {
        match vault::read_note(root, &note.rel) {
            Ok(body) => {
                bytes += body.len();
                bodies.push((note.rel.clone(), body));
            }
            Err(_) => errors += 1,
        }
    }
    (bodies, bytes, errors)
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap().flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn write_synth_vault(dir: &Path, count: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 0..count {
        fs::write(
            dir.join(format!("n{i:03}.md")),
            format!(
                "---\naliases: [Synth Alias {i}]\n---\n# n{i:03}\n\nlinks [[n000]] and Target Note mention.\n中文内容 filler line.\n"
            ),
        )
        .unwrap();
    }
}

fn poll_until_done(s: &mut AppState, timeout: Duration) -> (Duration, usize) {
    let started = Instant::now();
    let mut polls = 0usize;
    while s.link_building && started.elapsed() < timeout {
        let _ = s.poll_link_build();
        polls += 1;
        if s.link_building {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    (started.elapsed(), polls)
}

// ------------------------------------------------------ graph structure ----

fn is_cjk_local(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

/// Mirrors links.rs `name_meets_threshold` (CJK >= 2 chars, ASCII >= 3).
fn name_meets_threshold_local(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let chars = name.chars().count();
    if name.chars().any(is_cjk_local) {
        chars >= 2
    } else {
        chars >= 3
    }
}

#[derive(Default)]
struct GraphStats {
    notes: usize,
    aliases: usize,
    notes_with_aliases: usize,
    outgoing: usize,
    outgoing_resolved: usize,
    outgoing_missing: usize,
    backlinks: usize,
    backlinks_max: usize,
    backlinks_at_cap: usize,
    mentions: usize,
    mentions_max: usize,
    mentions_at_cap: usize,
    duplicate_titles: usize,
    name_chars: usize,
    trie_prefixes: usize,
    structural_bytes: usize,
}

fn graph_stats(g: &LinkGraph) -> GraphStats {
    let mut st = GraphStats { notes: g.len(), ..GraphStats::default() };
    let mut titles: HashMap<String, usize> = HashMap::new();
    let mut prefixes: HashSet<String> = HashSet::new();
    for note in g.notes() {
        *titles.entry(note.title.to_lowercase()).or_default() += 1;
        let aliases = g.aliases_for(&note.rel);
        st.aliases += aliases.len();
        if !aliases.is_empty() {
            st.notes_with_aliases += 1;
        }
        let mut seen: HashSet<String> = HashSet::new();
        for name in std::iter::once(&note.title).chain(aliases.iter()) {
            let name = name.trim();
            if !name_meets_threshold_local(name) {
                continue;
            }
            let lower = name.to_lowercase();
            if !seen.insert(lower.clone()) {
                continue;
            }
            st.name_chars += lower.chars().count();
            for (idx, ch) in lower.char_indices() {
                prefixes.insert(lower[..idx + ch.len_utf8()].to_string());
            }
        }
        for link in g.outgoing_links(&note.rel) {
            st.outgoing += 1;
            if link.resolved.is_some() {
                st.outgoing_resolved += 1;
            } else {
                st.outgoing_missing += 1;
            }
            st.structural_bytes += 48
                + link.target.len()
                + link.display.len()
                + link.resolved.as_ref().map(|r| r.len() + 24).unwrap_or(0);
        }
        let backlinks = g.backlinks_for(&note.rel);
        st.backlinks += backlinks.len();
        st.backlinks_max = st.backlinks_max.max(backlinks.len());
        if backlinks.len() >= MAX_BACKLINKS {
            st.backlinks_at_cap += 1;
        }
        for b in backlinks {
            st.structural_bytes += 56 + b.rel.len() + b.title.len() + b.snippet.len();
        }
        let mentions = g.unlinked_mentions_for(&note.rel);
        st.mentions += mentions.len();
        st.mentions_max = st.mentions_max.max(mentions.len());
        if mentions.len() >= MAX_MENTIONS {
            st.mentions_at_cap += 1;
        }
        for m in mentions {
            st.structural_bytes +=
                72 + m.rel.len() + m.title.len() + m.snippet.len() + m.matched.len();
        }
        st.structural_bytes += 48 + note.rel.len() + note.title.len();
    }
    st.duplicate_titles = titles.values().filter(|&&n| n > 1).map(|&n| n - 1).sum();
    st.trie_prefixes = prefixes.len() + 1;
    st
}

fn sample_rels(g: &LinkGraph, k: usize) -> Vec<String> {
    let n = g.len();
    if n == 0 {
        return Vec::new();
    }
    let step = (n / k).max(1);
    g.notes()
        .iter()
        .step_by(step)
        .take(k)
        .map(|n| n.rel.clone())
        .collect()
}

// --------------------------------------------------------------- tests ----

#[test]
fn perf_b2_real_vault_pipeline() {
    let test = "real-vault-pipeline";
    let root = real_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: {REAL_VAULT} missing");
        return;
    }
    let app_dir = temp_dir("app-pipeline");
    let (fp_before, entries_before, bytes_before) = vault_fingerprint(&root);
    println!(
        "B2ENV test={test} vault={REAL_VAULT} entries={entries_before} bytes={bytes_before} fp={fp_before:016x} rss0_kb={} hwm0_kb={}",
        rss_kb(),
        hwm_kb()
    );

    // 1) scan
    let mut scan_ms = Samples::default();
    let mut note_count = 0;
    let mut dir_count = 0;
    let mut notes: Vec<NoteMeta> = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let (n, d) = vault::scan(&root);
        scan_ms.add(started.elapsed().as_secs_f64() * 1000.0);
        note_count = n.len();
        dir_count = d.len();
        notes = n;
    }
    emit(test, "scan", &scan_ms, &format!("notes={note_count} dirs={dir_count}"));

    // 2) disk read every note (fresh process, page cache shared with the OS)
    let mut read_ms = Samples::default();
    let mut bodies: Vec<(String, String)> = Vec::new();
    let mut body_bytes = 0usize;
    let mut read_errors = 0usize;
    for _ in 0..3 {
        let started = Instant::now();
        let (b, bytes, errors) = read_all(&root, &notes);
        read_ms.add(started.elapsed().as_secs_f64() * 1000.0);
        bodies = b;
        body_bytes = bytes;
        read_errors = errors;
    }
    emit(
        test,
        "disk-read-all-bodies",
        &read_ms,
        &format!(
            "notes={note_count} bytes={body_bytes} errors={read_errors} mib_per_s_last={:.1}",
            (body_bytes as f64 / 1048576.0) / (read_ms.sorted().last().copied().unwrap_or(1.0) / 1000.0)
        ),
    );

    // 3) LinkGraph::build from those bodies (pure logic, no IO)
    let mut build_ms = Samples::default();
    for _ in 0..3 {
        let started = Instant::now();
        let g = LinkGraph::build(&notes, &bodies);
        build_ms.add(started.elapsed().as_secs_f64() * 1000.0);
        drop(g);
    }
    emit(test, "graph-build-pure", &build_ms, &format!("notes={note_count}"));

    // 3b) index/trie-only base cost (no bodies)
    let started = Instant::now();
    let base = LinkGraph::build(&notes, &[]);
    emit_value(
        test,
        "graph-build-no-bodies",
        started.elapsed().as_secs_f64() * 1000.0,
        &format!("notes={}", base.len()),
    );

    // 3c) alias parsing alone
    let started = Instant::now();
    let mut alias_total = 0usize;
    for (_, body) in &bodies {
        alias_total += crate::links::parse_aliases(body).len();
    }
    emit_value(
        test,
        "parse-aliases-all",
        started.elapsed().as_secs_f64() * 1000.0,
        &format!("aliases={alias_total}"),
    );

    // 4) full UI-thread chain: request_links_build + poll_link_build
    let mut s = AppState::setup(app_dir.clone(), Some(root.clone()));
    let mut request_ms = Samples::default();
    let mut chain_ms = Samples::default();
    let mut worker_ms = Samples::default();
    let mut polls = Samples::default();
    for _ in 0..3 {
        s.clear_links();
        let started = Instant::now();
        let requested = s.request_links_build();
        request_ms.add(started.elapsed().as_secs_f64() * 1000.0);
        assert!(requested, "request starts a build");
        let (elapsed, poll_count) = poll_until_done(&mut s, Duration::from_secs(180));
        chain_ms.add(elapsed.as_secs_f64() * 1000.0);
        worker_ms.add(s.link_graph_ms as f64);
        polls.add(poll_count as f64);
        assert!(s.link_graph.is_some(), "graph installed");
    }
    emit(test, "request-return-ui", &request_ms, "includes NoteMeta clone + thread spawn");
    emit(test, "request-to-poll-done", &chain_ms, "wall, poll loop 1ms sleep");
    emit(test, "worker-reported", &worker_ms, "state.link_graph_ms (read+build)");
    emit(test, "poll-count", &polls, "");

    // 5) synchronous ensure_links path (what current_links/related_notes_current call)
    let mut ensure_ms = Samples::default();
    for run in 0..2 {
        s.invalidate_links();
        let rss0 = rss_kb();
        let started = Instant::now();
        let rebuilt = s.ensure_links();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        ensure_ms.add(ms);
        assert!(rebuilt);
        println!(
            "B2MEASURE test={test} phase=ensure-links-sync run={run} value={ms:.3} body_cache={} rss_delta_kb={}",
            s.body_cache.len(),
            rss_kb() as i64 - rss0 as i64
        );
    }
    emit(test, "ensure-links-sync", &ensure_ms, "run0 fills body_cache from disk, run1 clones cache");

    // 5b) where the synchronous path spends its time (cache already warm):
    //     metadata validation, body clone, NoteMeta clone, graph build.
    s.invalidate_links();
    let started = Instant::now();
    let _ = s.ensure_body_cache();
    let cache_validate_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let cloned_bodies = s.cached_bodies();
    let body_clone_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let cloned_notes = s.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
    let notes_clone_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let rebuilt = LinkGraph::build(&cloned_notes, &cloned_bodies);
    let rebuild_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2BREAK ensure_components cache_validate_ms={cache_validate_ms:.3} body_clone_ms={body_clone_ms:.3} notes_clone_ms={notes_clone_ms:.3} build_ms={rebuild_ms:.3} bodies={} bytes={} notes={}",
        cloned_bodies.len(),
        cloned_bodies.iter().map(|(_, b)| b.len()).sum::<usize>(),
        rebuilt.len()
    );
    drop(rebuilt);

    // 6) per-note queries on the cached graph
    let rels = sample_rels(s.link_graph.as_ref().unwrap(), 25);
    let mut cur_ms = Samples::default();
    let mut kw_ms = Samples::default();
    let mut rel_ms = Samples::default();
    {
        let g = s.link_graph.as_ref().unwrap();
        for rel in &rels {
            let started = Instant::now();
            let links = g.links_for_current(rel);
            cur_ms.add(started.elapsed().as_secs_f64() * 1000.0);
            let _ = links;
            let started = Instant::now();
            let kw = g.keyword_related(rel, MAX_RELATED);
            kw_ms.add(started.elapsed().as_secs_f64() * 1000.0);
            let _ = kw;
            let started = Instant::now();
            let rels_out = g.related_for_current(rel, &[], MAX_RELATED);
            rel_ms.add(started.elapsed().as_secs_f64() * 1000.0);
            let _ = rels_out;
        }
    }
    emit(test, "links-for-current", &cur_ms, "clones 3 result vecs");
    emit(test, "keyword-related", &kw_ms, "O(notes x outgoing) per call");
    emit(test, "related-for-current", &rel_ms, "keyword fallback merge");

    let mut state_rel_ms = Samples::default();
    for rel in rels.iter().take(5) {
        s.open_note(rel);
        let started = Instant::now();
        let r = s.related_notes_current(MAX_RELATED);
        state_rel_ms.add(started.elapsed().as_secs_f64() * 1000.0);
        let _ = r;
    }
    emit(test, "state-related-notes-current", &state_rel_ms, "includes ensure_links no-op + embed index probe");

    println!(
        "B2MEM test={test} rss_kb={} hwm_kb={} body_cache={} graph_notes={}",
        rss_kb(),
        hwm_kb(),
        s.body_cache.len(),
        s.link_graph.as_ref().map(|g| g.len()).unwrap_or(0)
    );

    // 7) invalidate keeps the old graph visible, refresh rebuilds in background
    let graph_kept = {
        s.invalidate_links();
        s.link_graph.is_some() && s.links_stale()
    };
    let started = Instant::now();
    let refreshed = s.request_links_refresh();
    let refresh_request_ms = started.elapsed().as_secs_f64() * 1000.0;
    let old_graph_visible_while_building = s.link_graph.is_some() && s.link_building;
    let (refresh_done, _) = poll_until_done(&mut s, Duration::from_secs(180));
    println!(
        "B2MEASURE test={test} phase=refresh-after-save graph_kept={graph_kept} requested={refreshed} request_ms={refresh_request_ms:.3} old_graph_visible_while_building={old_graph_visible_while_building} poll_done_ms={:.3} worker_ms={}",
        refresh_done.as_secs_f64() * 1000.0,
        s.link_graph_ms
    );

    // 8) a second request while a build runs: invalidate does not stop the worker
    s.clear_links();
    let cpu0 = cpu_ms();
    let wall0 = Instant::now();
    s.request_links_build();
    std::thread::sleep(Duration::from_millis(20));
    s.invalidate_links();
    let requested_again = s.request_links_build();
    let (first_done, _) = poll_until_done(&mut s, Duration::from_secs(180));
    // Let the orphaned first worker finish before sampling CPU.
    std::thread::sleep(Duration::from_millis(500));
    let cpu_double = cpu_ms() - cpu0;
    let wall_double = wall0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2MEASURE test={test} phase=double-build requested_again={requested_again} wall_ms={wall_double:.3} poll_done_ms={:.3} cpu_ms={cpu_double:.1}",
        first_done.as_secs_f64() * 1000.0
    );
    // Baseline single build in the same process for a CPU comparison.
    s.clear_links();
    let cpu0 = cpu_ms();
    let wall0 = Instant::now();
    s.request_links_build();
    let (single_done, _) = poll_until_done(&mut s, Duration::from_secs(180));
    let cpu_single = cpu_ms() - cpu0;
    let wall_single = wall0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2MEASURE test={test} phase=single-build wall_ms={wall_single:.3} poll_done_ms={:.3} cpu_ms={cpu_single:.1}",
        single_done.as_secs_f64() * 1000.0
    );

    drop(s);
    let _ = fs::remove_dir_all(&app_dir);
    let (fp_after, entries_after, bytes_after) = vault_fingerprint(&root);
    println!(
        "B2VAULT test={test} before={fp_before:016x}/{entries_before}/{bytes_before} after={fp_after:016x}/{entries_after}/{bytes_after} unchanged={}",
        fp_before == fp_after && entries_before == entries_after
    );
}

#[test]
fn perf_b2_real_vault_structure() {
    let test = "real-vault-structure";
    let root = real_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}");
        return;
    }
    let (notes, _) = vault::scan(&root);
    let started = Instant::now();
    let (bodies, bytes, errors) = read_all(&root, &notes);
    let read_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let graph = LinkGraph::build(&notes, &bodies);
    let build_ms = started.elapsed().as_secs_f64() * 1000.0;
    let stats = graph_stats(&graph);
    println!(
        "B2STRUCT notes={} bodies={} body_bytes={} read_errors={} read_ms={read_ms:.1} build_ms={build_ms:.1} aliases={} notes_with_aliases={} outgoing={} resolved={} missing={} backlinks={} backlinks_max={} backlinks_at_cap={} mentions={} mentions_max={} mentions_at_cap={} duplicate_titles={} name_chars={} trie_prefix_nodes_upper_bound={} structural_bytes_est={} rss_kb={} hwm_kb={}",
        stats.notes,
        bodies.len(),
        bytes,
        errors,
        stats.aliases,
        stats.notes_with_aliases,
        stats.outgoing,
        stats.outgoing_resolved,
        stats.outgoing_missing,
        stats.backlinks,
        stats.backlinks_max,
        stats.backlinks_at_cap,
        stats.mentions,
        stats.mentions_max,
        stats.mentions_at_cap,
        stats.duplicate_titles,
        stats.name_chars,
        stats.trie_prefixes,
        stats.structural_bytes,
        rss_kb(),
        hwm_kb()
    );

    // Where the build time goes: split_frontmatter copies every body (it returns
    // owned Strings), and it is called twice per note (aliases + main loop).
    let started = Instant::now();
    let mut copied = 0usize;
    for (_, body) in &bodies {
        let (fm, rest) = crate::vault::split_frontmatter(body);
        copied += fm.len() + rest.len();
    }
    println!(
        "B2BREAK split_frontmatter_all_ms={:.3} copied_bytes={copied}",
        started.elapsed().as_secs_f64() * 1000.0
    );

    // Same bodies, but titles that can never match: isolates the Aho-Corasick
    // walk (still runs over every line) from match bookkeeping.
    let mut renamed = notes.clone();
    for (i, note) in renamed.iter_mut().enumerate() {
        note.title = format!("zzq{i:05}");
    }
    let started = Instant::now();
    let no_match = LinkGraph::build(&renamed, &bodies);
    println!(
        "B2BREAK no_match_build_ms={:.3} notes={} mentions={}",
        started.elapsed().as_secs_f64() * 1000.0,
        no_match.len(),
        no_match
            .notes()
            .iter()
            .map(|n| no_match.unlinked_mentions_for(&n.rel).len())
            .sum::<usize>()
    );
    drop(no_match);

    // Query costs across the whole vault.
    let mut all_cur_ms = Samples::default();
    let mut all_cur_total = 0.0f64;
    let mut slowest = (String::new(), 0.0f64);
    for note in graph.notes() {
        let started = Instant::now();
        let links = graph.links_for_current(&note.rel);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        all_cur_ms.add(ms);
        all_cur_total += ms;
        if ms > slowest.1 {
            slowest = (note.rel.clone(), ms);
        }
        let _ = links;
    }
    emit(
        test,
        "links-for-current-all",
        &all_cur_ms,
        &format!("total_ms={all_cur_total:.3} slowest={}", slowest.0),
    );

    let sample = sample_rels(&graph, 100);
    let mut kw_ms = Samples::default();
    for rel in &sample {
        let started = Instant::now();
        let _ = graph.keyword_related(rel, MAX_RELATED);
        kw_ms.add(started.elapsed().as_secs_f64() * 1000.0);
    }
    emit(test, "keyword-related-sampled-100", &kw_ms, "");
}

#[test]
fn perf_b2_small_vault_and_refresh() {
    let test = "small-vault";
    let root = temp_dir("small");
    let vault_dir = root.join("vault");
    copy_dir(Path::new("fixtures/vault"), &vault_dir);
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = AppState::setup(app_dir, Some(vault_dir.clone()));
    let count = s.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
    s.clear_links();
    let started = Instant::now();
    let requested = s.request_links_build();
    let request_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2MEASURE test={test} phase=request-small requested={requested} request_ms={request_ms:.3} building={} graph={} notes={count}",
        s.link_building,
        s.link_graph.is_some()
    );
    assert!(!s.link_building, "<=64 notes builds synchronously");
    assert!(s.link_graph.is_some());

    s.invalidate_links();
    let kept = s.link_graph.is_some();
    let stale = s.links_stale();
    let started = Instant::now();
    let refreshed = s.request_links_refresh();
    let refresh_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2MEASURE test={test} phase=invalidate-refresh-small old_graph_kept={kept} stale={stale} refreshed={refreshed} refresh_ms={refresh_ms:.3} building={} stale_after={}",
        s.link_building,
        s.links_stale()
    );

    // Save path on the temp vault: old graph stays visible, note marks it stale.
    let first = s.vault.as_ref().unwrap().notes.first().unwrap().rel.clone();
    s.open_note(&first);
    s.set_mode(EditorMode::Edit);
    s.editor.text.push_str("\n[[新链接]]\n");
    s.flush_editor_to_tab();
    let saved = s.save_active();
    let stale_after_save = s.links_stale();
    let graph_kept_after_save = s.link_graph.is_some();
    let started = Instant::now();
    s.request_links_refresh();
    let after_save_refresh_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "B2MEASURE test={test} phase=save-refresh saved={saved} stale_after_save={stale_after_save} graph_kept={graph_kept_after_save} refresh_ms={after_save_refresh_ms:.3} building={} stale_after={}",
        s.link_building,
        s.links_stale()
    );
    drop(s);
    let _ = fs::remove_dir_all(&root);

    // 64 vs 65 boundary: sync vs background branch.
    for count in [64usize, 65, 80] {
        let root = temp_dir(&format!("boundary-{count}"));
        let vault_dir = root.join("vault");
        write_synth_vault(&vault_dir, count);
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup(app_dir, Some(vault_dir));
        s.clear_links();
        let started = Instant::now();
        let requested = s.request_links_build();
        let request_ms = started.elapsed().as_secs_f64() * 1000.0;
        let building = s.link_building;
        let graph_now = s.link_graph.is_some();
        let (done_ms, _) = if building {
            poll_until_done(&mut s, Duration::from_secs(30))
        } else {
            (Duration::ZERO, 0)
        };
        println!(
            "B2MEASURE test={test} phase=boundary notes={count} requested={requested} request_ms={request_ms:.3} building={building} graph_immediately={graph_now} poll_done_ms={:.3} worker_ms={}",
            done_ms.as_secs_f64() * 1000.0,
            s.link_graph_ms
        );
        drop(s);
        let _ = fs::remove_dir_all(&root);
    }

    // Frame cost per right tab on a tiny fixed vault (isolates panel shell cost
    // from large-note preview rendering).
    let root = temp_dir("frame-small");
    let vault_dir = root.join("vault");
    fs::create_dir_all(&vault_dir).unwrap();
    fs::write(vault_dir.join("a.md"), "# A\n\nshort body [[b]]\n").unwrap();
    fs::write(vault_dir.join("b.md"), "# B\n\nshort body\n").unwrap();
    fs::write(vault_dir.join("c.md"), "# C\n\nshort body\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let state = AppState::setup(app_dir, Some(vault_dir));
    let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.update(|s, _| s.open_note("a.md"));
    for _round in 0..3 {
        for (label, tab) in [
            ("ai", RightTab::Ai),
            ("outline", RightTab::Outline),
            ("links", RightTab::Backlinks),
        ] {
            rt.update(|s, _| s.right_tab = tab);
            rt.frame(0.0);
            let started = Instant::now();
            rt.frame(0.0);
            println!(
                "B2MEASURE test={test} phase=frame-small-tab-{label}-round value={:.3}",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
    drop(rt);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn perf_b2_real_vault_frame_render() {
    let test = "real-vault-frame";
    let root = real_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}");
        return;
    }
    let app_dir = temp_dir("app-frame");
    crate::state::save_config(&app_dir, &Config::default()).unwrap();
    let state = AppState::setup(app_dir.clone(), Some(root.clone()));
    let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);

    // Baseline: AI tab (default), warm frame first.
    rt.frame(0.0);
    rt.frame(0.0);
    let mut base_ms = Samples::default();
    for _ in 0..3 {
        let started = Instant::now();
        rt.frame(0.0);
        base_ms.add(started.elapsed().as_secs_f64() * 1000.0);
    }
    emit(test, "frame-baseline-ai-tab", &base_ms, "headless software render 1280x800");

    // Links tab, empty graph: on_mount starts the background build.
    rt.update(|s, _| {
        s.right_tab = RightTab::Backlinks;
        s.clear_links();
    });
    let started = Instant::now();
    rt.frame(0.0);
    let first_links_frame_ms = started.elapsed().as_secs_f64() * 1000.0;
    let building = rt.state.link_building;
    println!(
        "B2MEASURE test={test} phase=first-links-frame value={first_links_frame_ms:.3} building={building} panel={}",
        rt.find("links-panel").is_some()
    );
    let started = Instant::now();
    rt.frame(0.0);
    println!(
        "B2MEASURE test={test} phase=second-links-frame-building value={:.3} building={}",
        started.elapsed().as_secs_f64() * 1000.0,
        rt.state.link_building
    );
    // Poll the worker outside the frame loop, then render the full four sections.
    while rt.state.link_building {
        rt.update(|s, _| {
            let _ = s.poll_link_build();
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    let first_rel = rt.state.vault.as_ref().unwrap().notes[0].rel.clone();
    rt.update(|s, _| s.open_note(&first_rel));
    rt.frame(0.0);
    rt.frame(0.0);
    let mut links_ms = Samples::default();
    for _ in 0..3 {
        let started = Instant::now();
        rt.frame(0.0);
        links_ms.add(started.elapsed().as_secs_f64() * 1000.0);
    }
    emit(
        test,
        "frame-links-panel-full",
        &links_ms,
        &format!(
            "graph_ms={} sections={}/{}/{}/{}",
            rt.state.link_graph_ms,
            rt.state.link_graph.as_ref().map(|g| g.links_for_current(rt.state.active_tab().map(|t| t.note_path.as_str()).unwrap_or("")).outgoing.len()).unwrap_or(0),
            rt.state.link_graph.as_ref().map(|g| g.links_for_current(rt.state.active_tab().map(|t| t.note_path.as_str()).unwrap_or("")).backlinks.len()).unwrap_or(0),
            rt.state.link_graph.as_ref().map(|g| g.links_for_current(rt.state.active_tab().map(|t| t.note_path.as_str()).unwrap_or("")).unlinked_mentions.len()).unwrap_or(0),
            rt.state.link_graph.as_ref().map(|g| g.related_for_current(rt.state.active_tab().map(|t| t.note_path.as_str()).unwrap_or(""), &[], MAX_RELATED).len()).unwrap_or(0),
        ),
    );

    // Worst case (most mentions) vs a quiet note, same panel.
    let (cap_rel, _cap_mentions, _cap_backlinks) = rt
        .state
        .link_graph
        .as_ref()
        .map(|g| {
            g.notes()
                .iter()
                .map(|n| (n.rel.clone(), g.unlinked_mentions_for(&n.rel).len(), g.backlinks_for(&n.rel).len()))
                .max_by_key(|(_, m, b)| (*m, *b))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let quiet_rel = rt
        .state
        .link_graph
        .as_ref()
        .and_then(|g| {
            g.notes().iter().find(|n| {
                g.unlinked_mentions_for(&n.rel).is_empty() && g.backlinks_for(&n.rel).is_empty()
            }).map(|n| n.rel.clone())
        })
        .unwrap_or_default();
    for (label, rel) in [("cap-note", &cap_rel), ("quiet-note", &quiet_rel)] {
        if rel.is_empty() {
            continue;
        }
        let (m, b) = rt
            .state
            .link_graph
            .as_ref()
            .map(|g| {
                (
                    g.unlinked_mentions_for(rel).len(),
                    g.backlinks_for(rel).len(),
                )
            })
            .unwrap_or((0, 0));
        rt.update(|s, _| s.open_note(rel));
        rt.frame(0.0);
        rt.frame(0.0);
        let mut ms = Samples::default();
        for _ in 0..3 {
            let started = Instant::now();
            rt.frame(0.0);
            ms.add(started.elapsed().as_secs_f64() * 1000.0);
        }
        emit(
            test,
            &format!("frame-links-{label}"),
            &ms,
            &format!("rel={rel} mentions={m} backlinks={b}"),
        );
    }

    // Per-tab frame cost with the graph already built, same note, 3 rounds:
    // average the steady-state cost instead of trusting one warm-up.
    rt.update(|s, _| s.open_note(&first_rel));
    for _round in 0..3 {
        for (label, tab) in [
            ("ai", RightTab::Ai),
            ("outline", RightTab::Outline),
            ("links", RightTab::Backlinks),
        ] {
            rt.update(|s, _| s.right_tab = tab);
            rt.frame(0.0);
            let started = Instant::now();
            rt.frame(0.0);
            println!(
                "B2MEASURE test={test} phase=frame-tab-{label}-round value={:.3}",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    // Direct cost of the embedding-index probe the panel's on_mount runs.
    let started = Instant::now();
    let loaded = rt.state.ensure_embed_index();
    println!(
        "B2MEASURE test={test} phase=ensure-embed-index value={:.3} loaded={loaded} status={:?}",
        started.elapsed().as_secs_f64() * 1000.0,
        rt.state.embed_index.status
    );
    println!(
        "B2MEM test={test} rss_kb={} hwm_kb={}",
        rss_kb(),
        hwm_kb()
    );
}
