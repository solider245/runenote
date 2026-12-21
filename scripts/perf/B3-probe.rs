//! B3-editor-search performance probe (temporary lane file, never merged).
//!
//! Measures, on the real 8126-note vault (read-only) and on a `cp -a` copy:
//!   - title search (`search::filter_notes`) and body search (`search::search_body`);
//!   - the real body-search path through `AppState::refresh_search` / `body_cache`
//!     (cold cache, hot cache, external change, save invalidation);
//!   - note opening, 100-tab open/switch/close, generated 1 MB / 5 MB notes;
//!   - editor insert / flush / save / autosave action / paste / image paste;
//!   - headless preview frames (software rendering, not a GUI frame measurement).
//!
//! Run one scenario per process, single-threaded:
//!   cargo test --offline --release perf_b3_search_pure -- --nocapture --test-threads=1
//!
//! Every measurement line starts with `B3MEASURE` so the report can quote the raw
//! output verbatim.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rune::{Env, Runtime};

use crate::search;
use crate::state::{AppState, EditorMode, SearchMode};
use crate::vault;

fn real_vault() -> PathBuf {
    std::env::var_os("PERF_B3_REAL_VAULT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("notes/Obsidian"))
}

fn temp_vault() -> PathBuf {
    std::env::var_os("PERF_B3_VAULT").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp/perf-b3-vault"))
}

fn app_dir() -> PathBuf {
    PathBuf::from("/tmp/perf-b3-app")
}

fn fresh_app_dir() -> PathBuf {
    let dir = app_dir();
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn setup_state(vault: &Path) -> AppState {
    let app = fresh_app_dir();
    let mut s = AppState::setup(app, Some(vault.to_path_buf()));
    // The search field must start clean even if a previous test left config behind.
    s.search.query.text.clear();
    s.search.mode = SearchMode::Title;
    s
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
        format!("n={} p50={:.3} p95={:.3} max={:.3}", self.0.len(), self.p(0.5), self.p(0.95), self.p(1.0))
    }
    fn vals(&self) -> String {
        self.0.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(",")
    }
}

fn emit(test: &str, phase: &str, s: &Samples, extra: &str) {
    println!("B3MEASURE test={test} phase={phase} {} runs=[{}] {extra}", s.summary(), s.vals());
}

fn emit_value(test: &str, phase: &str, ms: f64, extra: &str) {
    println!("B3MEASURE test={test} phase={phase} value={ms:.3} {extra}");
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

fn mem(tag: &str) {
    println!("B3MEM tag={tag} rss_kb={} hwm_kb={}", rss_kb(), hwm_kb());
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

// --------------------------------------------------------------- vault ----

fn read_all_bodies(root: &Path, notes: &[vault::NoteMeta]) -> (Vec<(String, String)>, usize, usize) {
    let mut bodies = Vec::with_capacity(notes.len());
    let mut bytes = 0usize;
    let mut errors = 0usize;
    for note in notes {
        match vault::read_note(root, &note.rel) {
            Ok(content) => {
                let (_, body) = vault::split_frontmatter(&content);
                bytes += body.len();
                bodies.push((note.rel.clone(), body));
            }
            Err(_) => errors += 1,
        }
    }
    (bodies, bytes, errors)
}

fn largest_note(root: &Path, notes: &[vault::NoteMeta]) -> (String, u64) {
    let mut best = (String::new(), 0u64);
    for note in notes {
        let len = fs::metadata(root.join(&note.rel)).map(|m| m.len()).unwrap_or(0);
        if len > best.1 {
            best = (note.rel.clone(), len);
        }
    }
    best
}

fn generated_note(target_bytes: usize) -> String {
    let mut text = String::with_capacity(target_bytes + 256);
    text.push_str("# 生成的大笔记\n\n");
    let mut i = 0usize;
    while text.len() < target_bytes {
        text.push_str(&format!(
            "## 小节 {i}\n\n这是第 {i} 段：缓存、渲染、搜索与保存的耗时都要记录真实数字。cache render search sync。\n\n- 列表项 {i}\n- 中文内容与 English words mixed together\n\n"
        ));
        i += 1;
    }
    text
}

fn write_generated_notes(root: &Path) -> (String, String) {
    let one = "B3-generated/one-mb.md".to_string();
    let five = "B3-generated/five-mb.md".to_string();
    vault::write_note(root, &one, &generated_note(1024 * 1024)).unwrap();
    vault::write_note(root, &five, &generated_note(5 * 1024 * 1024)).unwrap();
    (one, five)
}

// --------------------------------------------------------------- tests ----

const TITLE_QUERIES: &[&str] =
    &["项目", "AI", "数据库", "zzzznotfound", "这是一个非常长的不会命中的搜索关键词abcdefghijklmnopqrstuvwxyz"];
const BODY_QUERIES: &[&str] = &[
    "项目",
    "cache",
    "紫水晶",
    "zzzznotfound",
    "这是一个非常长的不会命中的搜索关键词abcdefghijklmnopqrstuvwxyz",
    "数据库 备份",
];

#[test]
fn perf_b3_search_pure() {
    let test = "search-pure";
    let root = real_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: vault missing: {}", root.display());
        return;
    }
    let started = Instant::now();
    let (notes, dirs) = vault::scan(&root);
    emit_value(test, "scan", elapsed_ms(started), &format!("notes={} dirs={}", notes.len(), dirs.len()));

    let started = Instant::now();
    let (bodies, body_bytes, read_errors) = read_all_bodies(&root, &notes);
    emit_value(
        test,
        "read-all-bodies-once",
        elapsed_ms(started),
        &format!("notes={} body_bytes={} errors={}", bodies.len(), body_bytes, read_errors),
    );

    for q in TITLE_QUERIES {
        let mut samples = Samples::default();
        let mut hits = 0usize;
        for _ in 0..5 {
            let started = Instant::now();
            let out = search::filter_notes(&notes, q);
            samples.add(elapsed_ms(started));
            hits = out.len();
        }
        emit(test, &format!("title-filter query={q:?}"), &samples, &format!("hits={hits} notes={}", notes.len()));
    }

    for q in BODY_QUERIES {
        let mut samples = Samples::default();
        let mut hits = 0usize;
        for _ in 0..5 {
            let started = Instant::now();
            let out = search::search_body(&notes, &bodies, q, search::DEFAULT_MAX_HITS);
            samples.add(elapsed_ms(started));
            hits = out.len();
        }
        emit(
            test,
            &format!("body-search query={q:?}"),
            &samples,
            &format!("hits={hits} max_hits={} bytes={body_bytes}", search::DEFAULT_MAX_HITS),
        );
    }

    mem("search-pure-end");
}

#[test]
fn perf_b3_search_state() {
    let test = "search-state";
    let root = temp_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: copied vault missing: {}", root.display());
        return;
    }
    let mut s = setup_state(&root);
    let notes = s.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
    println!("B3ENV test={test} notes={notes} vault={} app={}", root.display(), app_dir().display());

    s.search.mode = SearchMode::Body;
    let worst = "zzzznotfound";

    // Cold: body_cache empty, so every note is read from disk. The OS page cache
    // cannot be dropped (no root), so "cold" is cold for the app cache only.
    let mut cold = Samples::default();
    for run in 0..5 {
        s.body_cache.clear();
        s.search.query.text = worst.to_string();
        let started = Instant::now();
        s.refresh_search();
        let ms = elapsed_ms(started);
        cold.add(ms);
        println!(
            "B3MEASURE test={test} phase=cold-body-cache run={run} value={ms:.3} cache_entries={} hits={}",
            s.body_cache.len(),
            s.search.body_hits.len()
        );
    }
    emit(test, "cold-body-cache", &cold, "cache cleared before each run; disk page cache may be warm");
    mem("after-cold");

    // Hot: cache populated; ensure_body_cache still stats every note.
    for q in BODY_QUERIES {
        let mut samples = Samples::default();
        let mut hits = 0usize;
        for _ in 0..5 {
            s.search.query.text = (*q).to_string();
            let started = Instant::now();
            s.refresh_search();
            samples.add(elapsed_ms(started));
            hits = s.search.body_hits.len();
        }
        emit(
            test,
            &format!("hot-body-search query={q:?}"),
            &samples,
            &format!("hits={hits} cache_entries={}", s.body_cache.len()),
        );
    }

    // Title quick-open through AppState (filter_notes + full NoteMeta clones).
    s.search.mode = SearchMode::Title;
    for q in ["项目", ""] {
        let mut samples = Samples::default();
        let mut matches = 0usize;
        for _ in 0..5 {
            s.quick_query.text = q.to_string();
            let started = Instant::now();
            matches = s.quick_open_matches().len();
            samples.add(elapsed_ms(started));
        }
        emit(
            test,
            &format!("quick-open query={q:?}"),
            &samples,
            &format!("matches={matches}"),
        );
    }

    // External change: one note is rewritten, the next body search re-reads exactly it.
    // (The quick-open block above switches to title mode; go back to body mode.)
    s.search.mode = SearchMode::Body;
    let rel = s.vault.as_ref().unwrap().notes[1].rel.clone();
    let path = root.join(&rel);
    let mut text = fs::read_to_string(&path).unwrap_or_default();
    text.push_str("\nB3 external change marker\n");
    fs::write(&path, text).unwrap();
    let mut after_change = Samples::default();
    for _ in 0..5 {
        s.search.query.text = worst.to_string();
        let started = Instant::now();
        s.refresh_search();
        after_change.add(elapsed_ms(started));
    }
    emit(test, "body-search-after-one-external-change", &after_change, "stats all, re-reads 1 note");

    // Save removes the saved note from body_cache, so the next search re-reads it.
    s.open_note(&rel);
    s.set_mode(EditorMode::Edit);
    let mut after_save = Samples::default();
    let mut cache_after_save = 0usize;
    for _ in 0..5 {
        s.editor.text.push_str("\nB3 save marker\n");
        s.flush_editor_to_tab();
        let idx = s.active_tab.unwrap();
        let saved = s.save_tab_if_dirty(idx);
        assert!(saved, "save must succeed");
        cache_after_save = s.body_cache.len();
        s.search.query.text = worst.to_string();
        let started = Instant::now();
        s.refresh_search();
        after_save.add(elapsed_ms(started));
    }
    emit(
        test,
        "body-search-after-save",
        &after_save,
        &format!("cache_entries={cache_after_save} hits={}", s.search.body_hits.len()),
    );

    mem("search-state-end");
}

#[test]
fn perf_b3_editor_tabs() {
    let test = "editor-tabs";
    let root = temp_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: copied vault missing: {}", root.display());
        return;
    }
    let mut s = setup_state(&root);
    let notes = s.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
    let (largest_rel, largest_len) = largest_note(&root, &notes);
    println!(
        "B3ENV test={test} notes={} largest={largest_rel} bytes={largest_len}",
        notes.len()
    );

    // Open / close the real largest note 5 times.
    let mut open_largest = Samples::default();
    for _ in 0..5 {
        let started = Instant::now();
        s.open_note(&largest_rel);
        open_largest.add(elapsed_ms(started));
        if let Some(idx) = s.active_tab {
            s.close_tab(idx);
        }
    }
    emit(test, "open-largest-note", &open_largest, &format!("rel={largest_rel} bytes={largest_len}"));

    // Open 100 notes and keep them as tabs.
    let mut open_100 = Samples::default();
    for note in notes.iter().take(100) {
        let started = Instant::now();
        s.open_note(&note.rel);
        open_100.add(elapsed_ms(started));
    }
    emit(test, "open-100-notes", &open_100, &format!("tabs_after={}", s.tabs.len()));

    // Switch across those 100 tabs, 5 rounds.
    let mut switch = Samples::default();
    for round in 0..5 {
        let mut round_samples = Samples::default();
        for i in 0..s.tabs.len() {
            let started = Instant::now();
            s.switch_tab(i);
            let ms = elapsed_ms(started);
            round_samples.add(ms);
            switch.add(ms);
        }
        println!("B3MEASURE test={test} phase=switch-round-{round} {} runs=[]", round_samples.summary());
    }
    emit(test, "switch-100-tabs-5-rounds", &switch, "per switch; includes load_editor + remember_last_note");

    // Close all 100 tabs, measuring each close.
    let mut close = Samples::default();
    while !s.tabs.is_empty() {
        let started = Instant::now();
        s.close_tab(0);
        close.add(elapsed_ms(started));
    }
    emit(test, "close-100-tabs", &close, "per close; active tab each time");

    // Config persistence alone (remember_last_note calls it on every switch).
    let mut persist = Samples::default();
    for _ in 0..5 {
        let started = Instant::now();
        s.persist_config();
        persist.add(elapsed_ms(started));
    }
    emit(test, "persist-config", &persist, "JSON serialize + write config.json");

    // Generated 1 MB / 5 MB notes, open/close 5 times each.
    let (one, five) = write_generated_notes(&root);
    s.refresh_vault();
    for (label, rel) in [("1mb", &one), ("5mb", &five)] {
        let mut samples = Samples::default();
        let mut size = 0u64;
        for _ in 0..5 {
            let started = Instant::now();
            s.open_note(rel);
            samples.add(elapsed_ms(started));
            if let Some(tab) = s.active_tab() {
                size = tab.draft.len() as u64;
            }
            if let Some(idx) = s.active_tab {
                s.close_tab(idx);
            }
        }
        emit(test, &format!("open-generated-{label}-note"), &samples, &format!("rel={rel} body_bytes={size}"));
    }

    mem("editor-tabs-end");
}

#[test]
fn perf_b3_preview() {
    let test = "preview";
    let root = temp_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: copied vault missing: {}", root.display());
        return;
    }
    let mut s = setup_state(&root);
    let notes = s.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
    let (largest_rel, largest_len) = largest_note(&root, &notes);
    let (one, five) = write_generated_notes(&root);
    s.refresh_vault();
    s.open_note(&largest_rel);
    s.set_mode(EditorMode::Preview);
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(0.0);

    // Real largest note: cache miss (cleared) vs hit, 5 each. `update` is required
    // because a frame only re-runs the view after a marked state change; clearing the
    // cache through `rt.state` directly would leave the previous frame in place.
    let mut miss = Samples::default();
    for _ in 0..5 {
        rt.update(|s, _| s.preview_cache.borrow_mut().clear());
        let started = Instant::now();
        rt.frame(0.0);
        miss.add(elapsed_ms(started));
    }
    emit(test, "largest-preview-frame-miss", &miss, &format!("rel={largest_rel} bytes={largest_len}"));
    let mut hit = Samples::default();
    for _ in 0..5 {
        rt.update(|_, _| {});
        let started = Instant::now();
        rt.frame(0.0);
        hit.add(elapsed_ms(started));
    }
    emit(test, "largest-preview-frame-hit", &hit, &format!("rel={largest_rel}"));

    // Edit <-> preview toggle 5 times, timing each frame separately.
    let mut to_edit = Samples::default();
    let mut to_preview = Samples::default();
    for _ in 0..5 {
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        let started = Instant::now();
        rt.frame(0.0);
        to_edit.add(elapsed_ms(started));
        rt.update(|s, _| s.set_mode(EditorMode::Preview));
        let started = Instant::now();
        rt.frame(0.0);
        to_preview.add(elapsed_ms(started));
    }
    emit(test, "switch-to-edit-frame", &to_edit, "set_mode(Edit) already applied; frame only");
    emit(test, "switch-to-preview-frame", &to_preview, "set_mode(Preview) already applied; frame only, cache hit");

    // Per-note preview: normal, largest, 1 MB, 5 MB (miss then hit, 5 each).
    let normal = notes.get(10).map(|n| n.rel.clone()).unwrap_or_else(|| notes[0].rel.clone());
    for (label, rel) in [("normal", &normal), ("largest", &largest_rel), ("1mb", &one), ("5mb", &five)] {
        rt.update(|s, _| {
            s.open_note(rel);
            s.set_mode(EditorMode::Preview);
        });
        rt.frame(0.0);
        let mut m = Samples::default();
        for _ in 0..5 {
            rt.update(|s, _| s.preview_cache.borrow_mut().clear());
            let started = Instant::now();
            rt.frame(0.0);
            m.add(elapsed_ms(started));
        }
        emit(test, &format!("preview-miss-{label}"), &m, &format!("rel={rel}"));
        let mut h = Samples::default();
        for _ in 0..5 {
            rt.update(|_, _| {});
            let started = Instant::now();
            rt.frame(0.0);
            h.add(elapsed_ms(started));
        }
        emit(test, &format!("preview-hit-{label}"), &h, &format!("rel={rel}"));
    }

    // Lower bound for the per-frame part that scales with the full draft: the key
    // hashes the whole draft every frame, even though the preview only shows 200 KB.
    for (label, rel) in [("normal", &normal), ("largest", &largest_rel), ("1mb", &one), ("5mb", &five)] {
        rt.update(|s, _| s.open_note(rel));
        let mut hash = Samples::default();
        let mut bytes = 0usize;
        for _ in 0..5 {
            let tab = rt.state.active_tab().unwrap();
            bytes = tab.draft.len();
            let started = Instant::now();
            std::hint::black_box(crate::state::preview_source_hash(&tab.draft));
            hash.add(elapsed_ms(started));
        }
        emit(test, &format!("preview-source-hash-{label}"), &hash, &format!("draft_bytes={bytes}"));
    }

    let cache = rt.state.preview_cache.borrow();
    println!("B3MEASURE test={test} phase=preview-cache-counters hits={} misses={} entries={}", cache.hits(), cache.misses(), cache.len());
    drop(cache);
    mem("preview-end");
}

#[test]
fn perf_b3_edit_save() {
    let test = "edit-save";
    let root = temp_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: copied vault missing: {}", root.display());
        return;
    }
    let mut s = setup_state(&root);
    let notes = s.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
    let normal = notes.get(10).map(|n| n.rel.clone()).unwrap_or_else(|| notes[0].rel.clone());
    let (one, five) = write_generated_notes(&root);
    s.refresh_vault();

    // Normal note: 200 inserts at the end, then 200 flushes.
    s.open_note(&normal);
    s.set_mode(EditorMode::Edit);
    let mut insert = Samples::default();
    for _ in 0..200 {
        let started = Instant::now();
        s.editor.insert("字");
        insert.add(elapsed_ms(started));
    }
    emit(test, "normal-insert-end", &insert, &format!("rel={normal} len={}", s.editor.text.len()));
    let mut flush = Samples::default();
    for _ in 0..200 {
        s.editor.insert("x");
        let started = Instant::now();
        s.flush_editor_to_tab();
        flush.add(elapsed_ms(started));
    }
    emit(test, "normal-flush-after-insert", &flush, "clones the whole editor text into the tab draft");

    // 1 MB note: insert / flush / save / save_active / paste text / paste image.
    for (label, rel, inserts, saves) in [("1mb", &one, 100usize, 5usize), ("5mb", &five, 30usize, 5usize)] {
        s.open_note(rel);
        s.set_mode(EditorMode::Edit);
        let mut ins = Samples::default();
        for _ in 0..inserts {
            let started = Instant::now();
            s.editor.insert("字");
            ins.add(elapsed_ms(started));
        }
        emit(test, &format!("{label}-insert-end"), &ins, &format!("rel={rel} len={}", s.editor.text.len()));
        let mut fl = Samples::default();
        for _ in 0..inserts {
            s.editor.insert("x");
            let started = Instant::now();
            s.flush_editor_to_tab();
            fl.add(elapsed_ms(started));
        }
        emit(test, &format!("{label}-flush-after-insert"), &fl, "full draft clone");
        let mut save = Samples::default();
        for _ in 0..saves {
            s.editor.insert("y");
            s.flush_editor_to_tab();
            let idx = s.active_tab.unwrap();
            let started = Instant::now();
            let ok = s.save_tab_if_dirty(idx);
            save.add(elapsed_ms(started));
            assert!(ok, "save must succeed");
        }
        emit(test, &format!("{label}-save-tab-if-dirty"), &save, "atomic write of the whole note");
        let mut save_active = Samples::default();
        for _ in 0..saves {
            s.editor.insert("z");
            let started = Instant::now();
            let ok = s.save_active();
            save_active.add(elapsed_ms(started));
            assert!(ok, "save_active must succeed");
        }
        emit(test, &format!("{label}-save-active"), &save_active, "flush + save_tab_if_dirty");
        let mut paste = Samples::default();
        let block = "粘贴的大段文本。".repeat(8 * 1024); // ~100 KB UTF-8
        for _ in 0..5 {
            s.editor.set_selection(s.editor.text.len(), s.editor.text.len());
            let started = Instant::now();
            s.editor.insert(&block);
            paste.add(elapsed_ms(started));
        }
        emit(test, &format!("{label}-paste-100kb-text"), &paste, &format!("block_bytes={}", block.len()));
        let mut img = Samples::default();
        for i in 0..5u8 {
            let png = rune::ClipboardImage::from_rgba(2, 1, &[i, 0, 0, 255, 0, 255, 0, 255]).unwrap().png().to_vec();
            let started = Instant::now();
            let ok = s.paste_image_bytes(&png);
            img.add(elapsed_ms(started));
            assert!(ok, "image paste must succeed");
        }
        emit(test, &format!("{label}-paste-image"), &img, "writes asset + saves the note");
    }

    mem("edit-save-end");
}
