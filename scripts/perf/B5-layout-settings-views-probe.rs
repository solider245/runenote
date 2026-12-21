//! B5-layout-settings-views performance probe (temporary lane file, never merged).
//!
//! Measures layout config load/save, layout switching through `AppState`, virtual
//! view filtering on the real 8126-note vault (read-only), `ViewsStore` loading,
//! settings apply/reset and settings/shell frame rendering.
//!
//! Run one scenario per process, single-threaded:
//!   cargo test --offline perf_b5_layout_config_load -- --nocapture --test-threads=1
//!
//! Every measurement line starts with `B5MEASURE` so the report can quote the raw
//! output verbatim.

use std::collections::HashMap;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rune::{Env, Runtime};

use crate::layout::{ContextTab, LayoutConfig};
use crate::state::{AppState, SettingsEdits, SettingsSection};
use crate::vault::{self, NoteMeta};
use crate::views::{self, View, ViewSpec, ViewsStore};

const REAL_VAULT: &str = "/home/solider245/notes/Obsidian";

fn real_vault() -> PathBuf {
    std::env::var_os("PERF_B5_VAULT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(REAL_VAULT))
}

/// Writable copy of the real vault, prepared by the shell script (AppState may
/// touch `.runenote` / stale tmp files, so it must never point at the real one).
fn vault_copy() -> Option<PathBuf> {
    std::env::var_os("PERF_B5_VAULT_COPY").map(PathBuf::from).filter(|p| p.is_dir())
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("perf-b5-{name}-{}", std::process::id()));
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
        self.0.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(",")
    }
}

fn elapsed_ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn emit(test: &str, phase: &str, s: &Samples, extra: &str) {
    println!("B5MEASURE test={test} phase={phase} {} runs=[{}] {extra}", s.summary(), s.vals());
}

fn emit_value(test: &str, phase: &str, ms: f64, extra: &str) {
    println!("B5MEASURE test={test} phase={phase} value={ms:.3} {extra}");
}

/// Average microseconds per call over `reps` calls (for sub-microsecond work).
fn avg_us(reps: usize, mut f: impl FnMut()) -> f64 {
    let t = Instant::now();
    for _ in 0..reps {
        f();
    }
    t.elapsed().as_secs_f64() * 1e6 / reps as f64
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

// -------------------------------------------------------------- layout ----

fn preset_json(i: usize) -> serde_json::Value {
    serde_json::json!({
        "label": format!("custom {i} {}", "x".repeat(120)),
        "ribbon": i % 2 == 0,
        "tabs": i % 3 != 0,
        "left": { "visible": i % 2 == 0, "width": 200 + (i % 100), "savedViews": true },
        "center": { "mode": "split", "readingWidth": 600 + (i % 100), "splitRatio": 0.5 },
        "right": {
            "visible": true,
            "width": 300 + (i % 100),
            "tabs": ["links", "ai", "outline"],
            "activeTab": "ai"
        }
    })
}

fn custom_config_json(n: usize) -> String {
    let mut custom = serde_json::Map::new();
    for i in 0..n {
        custom.insert(format!("custom-{i}"), preset_json(i));
    }
    let doc = serde_json::json!({
        "version": 1,
        "active": format!("custom-{}", n - 1),
        "presets": {},
        "custom": custom,
    });
    serde_json::to_string_pretty(&doc).unwrap()
}

#[test]
fn perf_b5_layout_config_load() {
    let test = "layout-config";
    let dir = temp_dir("cfg");

    // Missing file.
    let mut s = Samples::default();
    for _ in 0..200 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-missing", &s, "file=absent");

    // Missing file, effective_preset only.
    let cfg = LayoutConfig::builtin();
    let us = avg_us(100_000, || {
        black_box(cfg.effective_preset());
    });
    emit_value(test, "effective-preset", us / 1000.0, "unit=ms avg_of_100k");

    // Normal saved file (built-ins expanded).
    LayoutConfig::builtin().save(&dir).unwrap();
    let mut s = Samples::default();
    for _ in 0..200 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-builtin-file", &s, &format!("bytes={}", fs::metadata(dir.join("layouts.json")).unwrap().len()));

    // 150 custom layouts.
    let text150 = custom_config_json(150);
    fs::write(dir.join("layouts.json"), &text150).unwrap();
    let mut s = Samples::default();
    let mut presets = 0;
    for _ in 0..50 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        presets = cfg.preset_names().len();
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-150-custom", &s, &format!("bytes={} presets={presets}", text150.len()));

    // 2000 custom layouts (large file).
    let text2000 = custom_config_json(2000);
    fs::write(dir.join("layouts.json"), &text2000).unwrap();
    let mut s = Samples::default();
    let mut presets = 0;
    for _ in 0..20 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        presets = cfg.preset_names().len();
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-2000-custom", &s, &format!("bytes={} presets={presets}", text2000.len()));

    // Truncated 1 MB JSON: parser scans to EOF before failing.
    let bad = format!("{{\"presets\": {{{}", "1".repeat(1_000_000));
    fs::write(dir.join("layouts.json"), &bad).unwrap();
    let mut s = Samples::default();
    for _ in 0..50 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-bad-json-1mb", &s, &format!("bytes={}", bad.len()));

    // Valid JSON with a huge ignored field: full parse, no layout work.
    let mut big = String::from("{\"version\":1,\"junk\":[");
    big.push_str(&"1234567890,".repeat(90_000));
    big.push_str("0]}");
    fs::write(dir.join("layouts.json"), &big).unwrap();
    let mut s = Samples::default();
    for _ in 0..50 {
        let t = Instant::now();
        let cfg = LayoutConfig::load(&dir);
        black_box(cfg.effective_preset());
        s.add(elapsed_ms(t));
    }
    emit(test, "load-big-ignored-field", &s, &format!("bytes={}", big.len()));

    // Empty file.
    fs::write(dir.join("layouts.json"), b"   \n").unwrap();
    let mut s = Samples::default();
    for _ in 0..100 {
        let t = Instant::now();
        black_box(LayoutConfig::load(&dir));
        s.add(elapsed_ms(t));
    }
    emit(test, "load-empty", &s, "");

    // Save cost for a large config.
    fs::write(dir.join("layouts.json"), &text2000).unwrap();
    let cfg = LayoutConfig::load(&dir);
    let out = temp_dir("cfg-save");
    let mut s = Samples::default();
    for _ in 0..10 {
        let t = Instant::now();
        cfg.save(&out).unwrap();
        s.add(elapsed_ms(t));
    }
    emit(test, "save-2000-custom", &s, &format!("bytes={}", fs::metadata(out.join("layouts.json")).unwrap().len()));

    println!("B5MEASURE test={test} phase=memory rss_kb={} hwm_kb={}", rss_kb(), hwm_kb());
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out);
}

#[test]
fn perf_b5_layout_switch_state() {
    let test = "layout-switch";
    let root = temp_dir("switch");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    for i in 0..20 {
        fs::write(vault.join(format!("n{i}.md")), format!("# N{i}\n\nbody {i}\n")).unwrap();
    }
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    let mut s = AppState::setup(app, Some(vault));
    assert!(s.set_layout("workbench"));

    let link_sig_before = s.link_graph_sig;
    let body_before = s.body_cache.len();
    let preview_before = s.preview_cache.borrow().len();
    let mut samples = Samples::default();
    let names = ["reading", "studio", "workbench"];
    for i in 0..100 {
        let name = names[i % names.len()];
        let t = Instant::now();
        assert!(s.set_layout(name));
        samples.add(elapsed_ms(t));
    }
    emit(
        test,
        "set-layout-100",
        &samples,
        &format!(
            "active={} left={} right={} layout_sig={:?} link_sig_before={:?} link_sig_after={:?} body_cache={} preview_cache={} file_bytes={}",
            s.active_layout_name(),
            s.left_width,
            s.right_width,
            s.layout_sig,
            link_sig_before,
            s.link_graph_sig,
            s.body_cache.len(),
            s.preview_cache.borrow().len(),
            fs::metadata(crate::layout::layout_path(&s.app_dir)).unwrap().len()
        ),
    );
    assert_eq!(body_before, s.body_cache.len(), "layout switch must not flush the body cache");
    assert_eq!(preview_before, s.preview_cache.borrow().len(), "layout switch must not clear the preview cache");

    // Unknown name: rejected, file untouched.
    let before = fs::read(crate::layout::layout_path(&s.app_dir)).unwrap();
    let t = Instant::now();
    let ok = s.set_layout("does-not-exist");
    emit_value(test, "set-layout-unknown", elapsed_ms(t), &format!("ok={ok} active={}", s.active_layout_name()));
    assert!(!ok);
    assert_eq!(before, fs::read(crate::layout::layout_path(&s.app_dir)).unwrap());

    // No-op reload (signature unchanged).
    let mut noop = Samples::default();
    let mut changed = 0;
    for _ in 0..1000 {
        let t = Instant::now();
        if s.reload_layout_config() {
            changed += 1;
        }
        noop.add(elapsed_ms(t));
    }
    emit(test, "reload-noop-1000", &noop, &format!("changed={changed}"));

    // Reload after an external edit (real file change each iteration).
    let mut reloads = Samples::default();
    for i in 0..100 {
        let name = if i % 2 == 0 { "reading" } else { "workbench" };
        let mut cfg = LayoutConfig::load(&s.app_dir);
        cfg.set_active(name);
        cfg.save(&s.app_dir).unwrap();
        // mtime has ns resolution, but make the change visible even on coarse FS.
        std::thread::sleep(std::time::Duration::from_millis(1));
        let t = Instant::now();
        let did = s.reload_layout_config();
        reloads.add(elapsed_ms(t));
        assert!(did, "external edit must be picked up");
    }
    emit(test, "reload-after-external-edit-100", &reloads, &format!("active={}", s.active_layout_name()));

    // Big layouts.json (~100 KB): set_layout rewrites the whole file each time.
    let text150 = custom_config_json(150);
    fs::write(crate::layout::layout_path(&s.app_dir), &text150).unwrap();
    assert!(s.reload_layout_config());
    let mut big = Samples::default();
    for i in 0..50 {
        let name = if i % 2 == 0 { "custom-0" } else { "custom-149" };
        let t = Instant::now();
        assert!(s.set_layout(name));
        big.add(elapsed_ms(t));
    }
    emit(
        test,
        "set-layout-large-config-50",
        &big,
        &format!("config_bytes={} active={}", text150.len(), s.active_layout_name()),
    );

    println!("B5MEASURE test={test} phase=memory rss_kb={} hwm_kb={}", rss_kb(), hwm_kb());
    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------- views ----

fn tag_tokens(value: &str) -> Vec<String> {
    value
        .chars()
        .map(|c| match c {
            ',' | '[' | ']' | '\n' | '\r' | '-' | '|' => ' ',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .map(|t| t.trim_matches('"').trim_matches('\'').to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

#[test]
fn perf_b5_views_real_vault() {
    let test = "views-real-vault";
    let root = real_vault();
    if !root.is_dir() {
        eprintln!("SKIP {test}: no vault at {}", root.display());
        return;
    }

    let t = Instant::now();
    let (notes, _dirs) = vault::scan(&root);
    emit_value(test, "vault-scan", elapsed_ms(t), &format!("notes={}", notes.len()));

    let t = Instant::now();
    let bodies: Vec<(String, String)> = notes
        .iter()
        .filter_map(|n| vault::read_note(&root, &n.rel).ok().map(|b| (n.rel.clone(), b)))
        .collect();
    emit_value(test, "read-all-bodies", elapsed_ms(t), &format!("bodies={}", bodies.len()));

    // Most common frontmatter tag, so the tag case matches something real.
    let mut tag_counts: HashMap<String, usize> = HashMap::new();
    for (_, body) in &bodies {
        for (key, value) in vault::parse_frontmatter_fields(body) {
            if key.eq_ignore_ascii_case("tags") {
                for tag in tag_tokens(&value) {
                    *tag_counts.entry(tag).or_default() += 1;
                }
            }
        }
    }
    let top_tag = tag_counts
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(t, n)| (t.clone(), *n))
        .unwrap_or_else(|| ("work".to_string(), 0));
    let folder = notes
        .iter()
        .find_map(|n| n.rel.split_once('/').map(|(d, _)| d.to_string()))
        .unwrap_or_default();

    let no_bodies: Vec<(String, String)> = Vec::new();
    let user = |query: &str, folder: Option<&str>, tags: Option<&[&str]>| {
        ViewSpec::User(View {
            id: String::new(),
            name: "probe".into(),
            query: query.into(),
            folder: folder.map(str::to_string),
            tags: tags.map(|t| t.iter().map(|x| x.to_string()).collect()),
        })
    };
    let tag_refs = [top_tag.0.as_str()];
    let cases: Vec<(&str, ViewSpec, bool, usize)> = vec![
        ("builtin-all", ViewSpec::all(), false, 0),
        ("builtin-recent-200", ViewSpec::recent(200), false, 0),
        ("builtin-unfiled", ViewSpec::unfiled(), false, 0),
        ("user-empty-query", user("", None, None), true, 200),
        ("user-empty-query-nolimit", user("", None, None), true, 0),
        ("user-keyword-common", user("的", None, None), true, 200),
        ("user-keyword-common-titleonly", user("的", None, None), false, 200),
        ("user-keyword-rare", user("紫水晶", None, None), true, 200),
        ("user-two-terms", user("链接 笔记", None, None), true, 200),
        ("user-folder", user("", Some(&folder), None), true, 200),
        ("user-tags", user("", None, Some(&tag_refs)), true, 200),
        ("user-no-match", user("zzzz-not-found", None, None), true, 200),
    ];

    for (label, spec, with_bodies, limit) in cases {
        let mut s = Samples::default();
        let mut results = 0;
        for _ in 0..3 {
            let t = Instant::now();
            let out = views::apply_view(
                &spec,
                &notes,
                if with_bodies { &bodies } else { &no_bodies },
                limit,
            );
            s.add(elapsed_ms(t));
            results = out.len();
        }
        emit(
            test,
            label,
            &s,
            &format!(
                "notes={} bodies={} limit={limit} results={results} folder={folder:?} top_tag={:?}",
                notes.len(),
                if with_bodies { bodies.len() } else { 0 },
                top_tag
            ),
        );
    }

    println!("B5MEASURE test={test} phase=memory rss_kb={} hwm_kb={}", rss_kb(), hwm_kb());
}

fn views_json(n: usize) -> String {
    let views: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            serde_json::json!({
                "id": format!("v{i}"),
                "name": format!("view {i}"),
                "query": if i % 3 == 0 { format!("term{i}") } else { String::new() },
                "folder": if i % 5 == 0 { Some(format!("dir{i}")) } else { None },
                "tags": if i % 7 == 0 { Some(vec![format!("tag{i}")]) } else { None },
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "version": 1, "views": views })).unwrap()
}

#[test]
fn perf_b5_views_store_load() {
    let test = "views-store-load";
    let root = temp_dir("views-store");
    fs::create_dir_all(root.join(".runenote")).unwrap();
    let path = root.join(".runenote/views.json");

    let cases: Vec<(&str, Option<String>, usize)> = vec![
        ("missing", None, 100),
        ("empty-file", Some(String::new()), 100),
        ("bad-json", Some("{ not json".into()), 100),
        ("200-views", Some(views_json(200)), 100),
        ("2000-views", Some(views_json(2000)), 30),
    ];
    for (label, content, reps) in cases {
        match &content {
            Some(text) => fs::write(&path, text).unwrap(),
            None => {
                let _ = fs::remove_file(&path);
            }
        }
        let mut s = Samples::default();
        let mut count = 0;
        for _ in 0..reps {
            let t = Instant::now();
            let store = ViewsStore::load(&root).unwrap();
            count = store.views().len();
            s.add(elapsed_ms(t));
        }
        emit(
            test,
            label,
            &s,
            &format!(
                "bytes={} views={count}",
                content.as_ref().map(|c| c.len()).unwrap_or(0)
            ),
        );
    }

    println!("B5MEASURE test={test} phase=memory rss_kb={} hwm_kb={}", rss_kb(), hwm_kb());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn perf_b5_views_app_state() {
    let test = "views-app-state";
    let Some(copy) = vault_copy() else {
        eprintln!("SKIP {test}: PERF_B5_VAULT_COPY not set");
        return;
    };
    let root = temp_dir("views-state");
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();

    // Four saved views written into the temporary vault copy (never the real vault).
    let vdir = copy.join(".runenote");
    fs::create_dir_all(&vdir).unwrap();
    let saved = serde_json::json!({
        "version": 1,
        "views": [
            { "id": "kw", "name": "kw", "query": "链接" },
            { "id": "folder", "name": "folder", "folder": "01-工作 (Work)" },
            { "id": "tags", "name": "tags", "tags": ["工作"] },
            { "id": "empty", "name": "empty", "query": "" },
        ]
    });
    fs::write(vdir.join("views.json"), serde_json::to_string_pretty(&saved).unwrap()).unwrap();

    let mut s = AppState::setup(app, Some(copy.clone()));
    let t = Instant::now();
    s.load_views_for_vault();
    emit_value(test, "load-views-for-vault", elapsed_ms(t), &format!("views={}", s.saved_views().len()));

    for id in ["kw", "folder", "tags", "empty"] {
        s.clear_active_view();
        let t = Instant::now();
        let ok = s.open_saved_view(id);
        let open_ms = elapsed_ms(t);
        let count = s.view_results.len();
        let t = Instant::now();
        let cached = s.view_results(id);
        let cached_ms = elapsed_ms(t);
        emit_value(
            test,
            &format!("open-{id}"),
            open_ms,
            &format!("ok={ok} results={count} cached_ms={cached_ms:.3} cached_len={}", cached.len()),
        );
    }

    // Non-active view: recomputed on every call (no cache).
    s.clear_active_view();
    let mut again = Samples::default();
    let mut count = 0;
    for _ in 0..3 {
        let t = Instant::now();
        count = s.view_results("kw").len();
        again.add(elapsed_ms(t));
    }
    emit(test, "non-active-view-results-3", &again, &format!("results={count}"));

    println!(
        "B5MEASURE test={test} phase=memory-after-first-open rss_kb={} hwm_kb={} body_cache={}",
        rss_kb(),
        hwm_kb(),
        s.body_cache.len()
    );

    // Frame cost: sidebar with and without the active view's result rows.
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    rt.frame(0.0);
    let mut base = Samples::default();
    for _ in 0..3 {
        let t = Instant::now();
        rt.frame(0.0);
        base.add(elapsed_ms(t));
    }
    emit(test, "frame-sidebar-no-view", &base, "headless 1280x800");

    rt.update(|s, _| {
        s.clear_active_view();
        s.open_saved_view("kw");
    });
    rt.frame(0.0);
    let mut with_view = Samples::default();
    for _ in 0..3 {
        let t = Instant::now();
        rt.frame(0.0);
        with_view.add(elapsed_ms(t));
    }
    emit(
        test,
        "frame-sidebar-active-view",
        &with_view,
        &format!("rows={}", rt.state.view_results.len()),
    );
    drop(rt);
    let _ = fs::remove_dir_all(&root);
}

// ------------------------------------------------------------ settings ----

#[test]
fn perf_b5_settings_state() {
    let test = "settings-state";
    let root = temp_dir("settings");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n\nbody\n").unwrap();
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    let mut s = AppState::setup(app, Some(vault));

    let cfg = s.config.clone();
    let us = avg_us(1000, || {
        black_box(SettingsEdits::from_config(&cfg));
    });
    emit_value(test, "settings-edits-from-config", us / 1000.0, "unit=ms avg_of_1000");

    let mut apply_ai = Samples::default();
    for _ in 0..100 {
        let t = Instant::now();
        s.apply_ai_settings_from_edits();
        apply_ai.add(elapsed_ms(t));
    }
    emit(test, "apply-ai-settings-from-edits-100", &apply_ai, "");

    let mut apply = Samples::default();
    for _ in 0..100 {
        let t = Instant::now();
        crate::view::settings::apply_settings(&mut s);
        apply.add(elapsed_ms(t));
    }
    emit(test, "apply-settings-100", &apply, "");

    let mut persist = Samples::default();
    for _ in 0..100 {
        let t = Instant::now();
        s.persist_config();
        persist.add(elapsed_ms(t));
    }
    emit(test, "persist-config-100", &persist, "");

    let mut reset = Samples::default();
    for _ in 0..100 {
        let t = Instant::now();
        s.reset_settings_section(SettingsSection::Ai);
        reset.add(elapsed_ms(t));
    }
    emit(test, "reset-settings-ai-100", &reset, "");

    let cfg_bytes = fs::metadata(crate::state::config_path(&s.app_dir)).map(|m| m.len()).unwrap_or(0);
    println!(
        "B5MEASURE test={test} phase=memory rss_kb={} hwm_kb={} config_bytes={cfg_bytes}",
        rss_kb(),
        hwm_kb()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn perf_b5_settings_render() {
    let test = "settings-render";
    let root = temp_dir("settings-render");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n\nbody\n").unwrap();
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    let s = AppState::setup(app, Some(vault));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);

    rt.update(|s, _| {
        s.settings_open = true;
        s.settings_section = SettingsSection::General;
    });
    let t = Instant::now();
    rt.frame(0.0);
    emit_value(test, "first-open", elapsed_ms(t), "general");

    for section in [
        SettingsSection::General,
        SettingsSection::Ai,
        SettingsSection::Sync,
        SettingsSection::Notify,
        SettingsSection::Git,
        SettingsSection::Plugins,
        SettingsSection::About,
    ] {
        rt.update(|s, _| s.settings_section = section);
        rt.frame(0.0);
        let mut samples = Samples::default();
        for _ in 0..3 {
            let t = Instant::now();
            rt.frame(0.0);
            samples.add(elapsed_ms(t));
        }
        emit(test, section.label(), &samples, "headless 1280x800");
    }

    // Closed settings: baseline shell frame.
    rt.update(|s, _| s.settings_open = false);
    rt.frame(0.0);
    let mut samples = Samples::default();
    for _ in 0..3 {
        let t = Instant::now();
        rt.frame(0.0);
        samples.add(elapsed_ms(t));
    }
    emit(test, "closed", &samples, "headless 1280x800");
    drop(rt);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn perf_b5_layout_frame_effects() {
    let test = "layout-frame";
    let root = temp_dir("layout-frame");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), format!("# A\n\n{}\n", "para ".repeat(200))).unwrap();
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    let mut s = AppState::setup(app, Some(vault));
    s.open_note("a.md");
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    rt.frame(0.0);

    for name in ["reading", "studio", "workbench"] {
        for round in 0..3 {
            let before_preview = rt.state.preview_cache.borrow().len();
            let before_body = rt.state.body_cache.len();
            let before_link = rt.state.link_graph_sig;
            rt.update(|s, _| assert!(s.set_layout(name)));
            let after_preview = rt.state.preview_cache.borrow().len();
            let t = Instant::now();
            rt.frame(0.0);
            emit_value(
                test,
                &format!("{name}-round{round}"),
                elapsed_ms(t),
                &format!(
                    "preview_cache {before_preview}->{after_preview} body_cache {before_body}->{} link_sig {before_link:?}->{:?} left={} right={}",
                    rt.state.body_cache.len(),
                    rt.state.link_graph_sig,
                    rt.state.left_width,
                    rt.state.right_width
                ),
            );
        }
    }
    drop(rt);
    let _ = fs::remove_dir_all(&root);
}

// Keep the compiler honest about imports used only in some cfg/test paths.
#[allow(dead_code)]
fn _unused(_: ContextTab, _: NoteMeta, _: &Path) {}
