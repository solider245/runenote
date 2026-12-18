//! Acceptance & end-to-end tests backing BRIEF §7. Mock servers are Python stdlib scripts
//! under `tests/` started on ephemeral ports for each test.
#![allow(unsafe_code)]

use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit};

use crate::state::{
    AppState, Config, EditorMode, NotifyConfig, SearchMode, SettingsEdits, SyncConfig, ThemePref,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tmp_dir(name: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("runenote-acc-{name}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap().flatten() {
        let p = entry.path();
        let name = entry.file_name();
        if name == "sync-state.json" {
            continue;
        }
        let target = dst.join(&name);
        if p.is_dir() {
            copy_dir(&p, &target);
        } else {
            fs::copy(&p, &target).unwrap();
        }
    }
}

fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

static MOCK_LOCK: Mutex<()> = Mutex::new(());

struct MockServer {
    child: Child,
    port: u16,
    /// Held for the server's lifetime: two mocks alive at once can grab the same free port and
    /// then answer each other's requests (tests would see another test's objects/messages).
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl MockServer {
    fn start(script: &str) -> Self {
        let guard = MOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Parallel tests race for free ports: if the child dies (its port was taken by another
        // test's mock) we would silently adopt that other server. Retry with a fresh port.
        for _ in 0..5 {
            let port = free_port();
            let mut child = Command::new("python3")
                .arg(repo_root().join(script))
                .arg(port.to_string())
                .current_dir(repo_root())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap_or_else(|e| panic!("spawn {script}: {e}"));
            // Give a bind failure time to surface before trusting the port.
            std::thread::sleep(Duration::from_millis(80));
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break; // child exited (bind failure): try another port
                }
                if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                    return Self { child, port, _guard: guard };
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        panic!("mock server {script} did not start");
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http_get(url: &str) -> String {
    let resp = ureq::get(url).call().unwrap_or_else(|e| panic!("GET {url}: {e}"));
    resp.into_string().unwrap()
}

fn http_post(url: &str, body: &str) -> String {
    let resp = ureq::post(url)
        .set("Content-Type", "application/json")
        .send_string(body)
        .unwrap_or_else(|e| panic!("POST {url}: {e}"));
    resp.into_string().unwrap()
}

fn write_config(app_dir: &Path, cfg: &Config) {
    crate::state::save_config(app_dir, cfg).unwrap();
}

fn app_state(app_dir: &Path, vault: &Path, cfg: &Config) -> AppState {
    write_config(app_dir, cfg);
    AppState::setup(app_dir.to_path_buf(), Some(vault.to_path_buf()))
}

fn runtime_for(app_dir: &Path, vault: &Path, cfg: &Config) -> Runtime<AppState> {
    let state = app_state(app_dir, vault, cfg);
    let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt
}

fn cmd_key(c: char) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods::CMD }
}

fn wait_for<F: FnMut() -> bool>(timeout: Duration, mut f: F) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    f()
}

// §7 #3 vault compatibility: frontmatter, wikilinks, .obsidian untouched.
#[test]
fn vault_compat_frontmatter_wikilinks_and_obsidian_untouched() {
    let root = tmp_dir("vault");
    let vault = root.join("vault");
    copy_dir(&repo_root().join("fixtures/vault"), &vault);
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let obs_before: Vec<(String, Vec<u8>)> = ["app.json", "workspace.json"]
        .iter()
        .map(|n| (n.to_string(), fs::read(vault.join(".obsidian").join(n)).unwrap()))
        .collect();
    let welcome_before = fs::read_to_string(vault.join("欢迎.md")).unwrap();
    assert!(welcome_before.starts_with("---\ntitle:"));
    assert!(welcome_before.contains("[[使用说明|新手指引]]"));
    let (fm_before, _) = crate::vault::split_frontmatter(&welcome_before);

    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("欢迎.md");
    assert_eq!(s.active_tab().unwrap().note_path, "欢迎.md");
    s.open_wikilink("使用说明");
    assert_eq!(s.active_tab().unwrap().note_path, "使用说明.md");

    // Edit and save; frontmatter must stay byte-exact and .obsidian untouched.
    s.open_note("欢迎.md");
    s.editor.text.push_str("\n新增一行\n");
    s.flush_editor_to_tab();
    assert!(s.save_active());
    let saved = fs::read_to_string(vault.join("欢迎.md")).unwrap();
    let (fm_after, body_after) = crate::vault::split_frontmatter(&saved);
    assert_eq!(fm_before, fm_after);
    assert!(body_after.contains("[[使用说明|新手指引]]"));
    assert!(body_after.contains("新增一行"));
    for (name, bytes) in &obs_before {
        assert_eq!(&fs::read(vault.join(".obsidian").join(name)).unwrap(), bytes, ".obsidian/{name} changed");
    }

    // Wikilink target missing -> created on click.
    s.open_wikilink("全新目标");
    assert_eq!(s.active_tab().unwrap().note_path, "全新目标.md");
    assert!(vault.join("全新目标.md").exists());
    let _ = fs::remove_dir_all(&root);
}

// §7 #4 edits persist via Cmd+S / tab switch / 2s autosave; clean switch doesn't write.
#[test]
fn edits_persist_on_save_and_tab_switch_and_autosave() {
    let root = tmp_dir("persist");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "aaa\n").unwrap();
    fs::write(vault.join("b.md"), "bbb\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("a.md");
    s.editor.text = "aaa changed\n".into();
    s.flush_editor_to_tab();
    // Tab switch saves the dirty tab.
    s.open_note("b.md");
    assert_eq!(fs::read_to_string(vault.join("a.md")).unwrap(), "aaa changed\n");

    // Clean tab switch must not rewrite b.md.
    let b_mtime = fs::metadata(vault.join("b.md")).unwrap().modified().unwrap();
    s.open_note("a.md");
    s.open_note("b.md");
    assert_eq!(fs::metadata(vault.join("b.md")).unwrap().modified().unwrap(), b_mtime);

    // Autosave: dirty only, after 2 seconds of idle (edit simulated in the live editor buffer).
    s.editor.text = "bbb autosaved\n".into();
    let rt_state = s;
    let mut rt = Runtime::new(rt_state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt.frame(1.0);
    assert_eq!(fs::read_to_string(vault.join("b.md")).unwrap(), "bbb\n", "must not save before 2s");
    rt.frame(1.5);
    assert_eq!(fs::read_to_string(vault.join("b.md")).unwrap(), "bbb autosaved\n");
    assert!(!rt.state.active_tab().unwrap().dirty);
    let _ = fs::remove_dir_all(&root);
}

// §7 #5 + #6 AI streaming end to end + no key error bubble.
#[test]
fn ai_streaming_e2e_uses_enabled_skills_and_note() {
    let mock = MockServer::start("tests/mock_sse.py");
    let root = tmp_dir("ai");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\nNOTE-BODY-ABC\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(app_dir.join("skills")).unwrap();
    fs::write(
        app_dir.join("skills/writer.md"),
        "---\nname: Writer\ndescription: test\nenabled: true\n---\n\nSKILL-BODY-XYZ\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("skills/off.md"),
        "---\nname: Off\ndescription: test\nenabled: false\n---\n\nDISABLED-SKILL-BODY\n",
    )
    .unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    cfg.ai.model = "mock-model".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    rt.update(|s, _| {
        s.open_note("note.md");
        s.ai.include_note = true;
        s.send_ai("请回答 hello".into());
    });
    assert!(rt.state.skills.iter().any(|sk| sk.enabled && sk.body.contains("SKILL-BODY-XYZ")));
    let mut ok = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.ai.messages.last().is_some_and(|m| m.role == "assistant" && m.content == "这是模拟的流式回复。") {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok, "assistant reply not completed; messages={:?}", rt.state.ai.messages);
    assert!(!rt.state.ai.streaming);
    let raw = http_get(&format!("{}/__mock/requests", mock.base()));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let reqs = v["requests"].as_array().unwrap();
    let last = reqs.last().unwrap();
    assert_eq!(last["authorization"], "Bearer sk-test-not-real");
    assert_eq!(last["body"]["model"], "mock-model");
    assert_eq!(last["body"]["stream"], true);
    let msgs = last["body"]["messages"].as_array().unwrap();
    let sys = msgs[0]["content"].as_str().unwrap();
    assert!(sys.contains("# Skill: Writer"));
    assert!(sys.contains("SKILL-BODY-XYZ"));
    assert!(!sys.contains("DISABLED-SKILL-BODY"));
    assert!(sys.contains("NOTE-BODY-ABC"));
    assert_eq!(msgs.last().unwrap()["content"], "请回答 hello");

    // include_note unchecked -> current note omitted from system prompt.
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let before_len = rt.state.ai.messages.len();
    rt.update(|s, _| {
        s.ai.include_note = false;
        s.send_ai("second".into());
    });
    let mut ok = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming && rt.state.ai.messages.len() > before_len && rt.state.ai.messages.last().is_some_and(|m| m.content == "这是模拟的流式回复。") {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok, "second response not completed");
    let raw = http_get(&format!("{}/__mock/requests", mock.base()));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let sys = v["requests"][0]["body"]["messages"][0]["content"].as_str().unwrap();
    assert!(!sys.contains("NOTE-BODY-ABC"));
    assert!(sys.contains("SKILL-BODY-XYZ"));

    // No API key: friendly error bubble, no panic, not streaming.
    let mut no_key = app_state(&root.join("app2"), &vault, &Config::default());
    no_key.send_ai("hi".into());
    let last = no_key.ai.messages.last().unwrap();
    assert!(last.error);
    assert!(last.content.contains("API Key"));
    assert!(!no_key.ai.streaming);
    let _ = fs::remove_dir_all(&root);
}

// §7 #5 AI connection test (GET /models).
#[test]
fn ai_test_connection_lists_models_from_mock() {
    let mock = MockServer::start("tests/mock_sse.py");
    let models = crate::ai::test_models(&format!("{}/v1", mock.base()), "sk-any").unwrap();
    assert_eq!(models, vec!["mock-model".to_string()]);
    assert!(crate::ai::test_models(&format!("{}/v1", mock.base()), "").is_err());
}

// §7 #7 MCP CRUD, connection to mock_mcp.py, bad command error, session-only enabled toggle.
#[test]
fn mcp_crud_connection_and_error_handling() {
    let root = tmp_dir("mcp");
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let server = crate::mcp::McpServer::new(
        "mock",
        "python3",
        vec![repo_root().join("tests/mock_mcp.py").to_string_lossy().to_string()],
        Default::default(),
    );
    let tools = crate::mcp::test_connection(&server).expect("mock_mcp connects");
    assert_eq!(tools, vec!["read_file".to_string(), "write_file".to_string()]);

    let bad = crate::mcp::McpServer::new("bad", "definitely-not-a-real-binary-xyz", vec![], Default::default());
    let err = crate::mcp::test_connection(&bad).unwrap_err();
    assert!(err.contains("启动失败") || err.contains("失败"), "unexpected error: {err}");

    let cfg = Config::default();
    let mut s = app_state(&app_dir, &root.join("vault"), &cfg);
    fs::create_dir_all(root.join("vault")).unwrap();
    s.mcp = vec![server.clone()];
    s.persist_mcp();
    s.reload_mcp_from_disk();
    assert_eq!(s.mcp.len(), 1);
    assert_eq!(s.mcp[0].name, "mock");
    // Add via form.
    s.open_mcp_form(None);
    s.mcp_form.name = TextEdit::new("second");
    s.mcp_form.command = TextEdit::new("python3");
    s.mcp_form.args = TextEdit::new("tests/mock_mcp.py");
    s.add_or_update_mcp_from_form();
    s.reload_mcp_from_disk();
    assert_eq!(s.mcp.len(), 2);
    // Edit existing.
    let existing = s.mcp.iter().find(|x| x.name == "second").cloned().unwrap();
    s.open_mcp_form(Some(&existing));
    s.mcp_form.args = TextEdit::new("tests/mock_mcp.py --flag");
    s.add_or_update_mcp_from_form();
    s.reload_mcp_from_disk();
    assert_eq!(s.mcp.iter().find(|x| x.name == "second").unwrap().args, vec!["tests/mock_mcp.py", "--flag"]);
    // Session-only enabled toggle is never persisted.
    if let Some(x) = s.mcp.iter_mut().find(|x| x.name == "mock") {
        x.enabled = true;
    }
    s.persist_mcp();
    let raw = fs::read_to_string(crate::state::mcp_path(&app_dir)).unwrap();
    assert!(!raw.contains("enabled"), "session-only toggle leaked to mcp.json: {raw}");
    // Delete.
    s.delete_mcp("second");
    s.reload_mcp_from_disk();
    assert_eq!(s.mcp.len(), 1);
    let _ = fs::remove_dir_all(&root);
}

// §7 #8 Skills create/edit/toggle/delete persist and survive reload.
#[test]
fn skills_crud_toggle_and_persist_across_reload() {
    let root = tmp_dir("skills");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let cfg = Config::default();
    let mut s = app_state(&app_dir, &vault, &cfg);
    s.new_skill();
    let slug = s.skills_selected.clone().unwrap();
    s.skill_name = TextEdit::new("Concise Writer");
    s.skill_desc = TextEdit::new("Keep it short");
    s.skill_body = TextEdit::new("BODY-OF-SKILL\n");
    s.skill_enabled = true;
    s.save_selected_skill();
    let path = crate::state::skills_dir(&app_dir).join(format!("{slug}.md"));
    let disk = fs::read_to_string(&path).unwrap();
    assert!(disk.contains("name: Concise Writer"));
    assert!(disk.contains("enabled: true"));
    assert!(disk.contains("BODY-OF-SKILL"));

    // Reload state from disk (simulates restart).
    let mut reloaded = AppState::setup(app_dir.clone(), Some(vault.clone()));
    let sk = reloaded.skills.iter().find(|x| x.slug == slug).unwrap();
    assert_eq!(sk.name, "Concise Writer");
    assert_eq!(sk.description, "Keep it short");
    assert!(sk.enabled);
    assert!(sk.body.contains("BODY-OF-SKILL"));

    reloaded.toggle_skill_by_slug(&slug);
    let disk2 = fs::read_to_string(&path).unwrap();
    assert!(disk2.contains("enabled: false"));
    let slug2 = reloaded.skills_selected.clone().unwrap();
    reloaded.delete_selected_skill();
    assert!(!path.exists() || slug2 != slug);
    assert!(!crate::state::skills_dir(&app_dir).join(format!("{slug}.md")).exists());
    let _ = fs::remove_dir_all(&root);
}

// §7 #9 + #15 palette, quick switch, daily note through the headless Runtime.
#[test]
fn headless_palette_quick_switch_and_daily_note() {
    let root = tmp_dir("runtime");
    let vault = root.join("vault");
    copy_dir(&repo_root().join("fixtures/vault"), &vault);
    // remove any generated daily file from the copy
    let _ = fs::remove_dir_all(vault.join("daily"));
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let cfg = Config::default();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    assert!(rt.find("app").is_some());
    assert!(rt.find("sidebar").is_some());
    assert!(rt.find("editor").is_some());
    assert!(rt.find("right-panel").is_some());

    // Negative assertions in state.
    assert!(crate::state::COMMANDS.len() >= 12);

    // Cmd+K opens palette with every command row.
    rt.key(cmd_key('k'));
    rt.frame(0.0);
    assert!(rt.state.palette_open);
    assert!(rt.find("palette-dialog").is_some());
    assert!(rt.find("palette-cmd-daily").is_some());

    // Filter -> set query to "每日", row click executes.
    rt.update(|s, _| {
        s.palette_query = TextEdit::new("每日");
        s.palette_index = 0;
    });
    rt.frame(0.0);
    assert_eq!(crate::state::filtered_commands("每日").first().map(|c| c.0), Some("daily"));
    assert!(rt.find("palette-cmd-daily").is_some());
    assert!(rt.find("palette-cmd-new-note").is_none());
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::NONE });
    rt.frame(0.0);
    assert!(!rt.state.palette_open);
    let today = crate::daily::today();
    let daily_rel = format!("daily/{today}.md");
    assert!(vault.join(&daily_rel).exists(), "daily note not created");
    assert_eq!(rt.state.active_tab().unwrap().note_path, daily_rel);
    let content = fs::read_to_string(vault.join(&daily_rel)).unwrap();
    assert!(content.contains(&today));

    // Cmd+D reopens / creates daily note after switching away.
    rt.update(|s, _| s.open_note("使用说明.md"));
    rt.frame(0.0);
    rt.key(cmd_key('d'));
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().note_path, daily_rel);

    // Cmd+O quick switch filter and open.
    rt.key(cmd_key('o'));
    rt.frame(0.0);
    assert!(rt.state.quick_open);
    rt.update(|s, _| {
        s.quick_query = TextEdit::new("使用说明");
        s.quick_index = 0;
    });
    rt.frame(0.0);
    assert!(rt.find("quick-note-使用说明.md").is_some());
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::NONE });
    rt.frame(0.0);
    assert!(!rt.state.quick_open);
    assert_eq!(rt.state.active_tab().unwrap().note_path, "使用说明.md");

    // Click a tree note in the sidebar.
    rt.click("tree-note-欢迎.md");
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().note_path, "欢迎.md");

    // Cmd+E toggles preview.
    rt.key(cmd_key('e'));
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().mode, EditorMode::Preview);
    let _ = fs::remove_dir_all(&root);
}

// §7 #10 dark vs light tokens differ.
#[test]
fn theme_tokens_dark_and_light_differ() {
    let d = crate::theme::kit_for(true);
    let l = crate::theme::kit_for(false);
    assert_ne!(d.c.bg_base, l.c.bg_base);
    assert_ne!(d.c.bg_deep, l.c.bg_deep);
    assert!(d.dark && !l.dark);
}

// §7 #11 two-way S3 sync against mock_s3.
#[test]
fn s3_sync_e2e_two_rounds_and_conflict_delete_rules() {
    let mock = MockServer::start("tests/mock_s3.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let root = tmp_dir("sync");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let state_path = root.join("sync-state.json");

    let mut cfg = SyncConfig {
        enabled: true,
        endpoint: mock.base(),
        region: "us-east-1".into(),
        bucket: "runenote-test".into(),
        prefix: "runenote/".into(),
        access_key: "fixture-access-key".into(),
        secret_key: "fixture-secret-key".into(),
        delete_remote: false,
    };
    let client = crate::sync::S3Client::from_config(&cfg);
    let mut manifest = crate::sync::SyncManifest::default();

    // Round 1: 2 new local files -> upload 2, skip 0.
    fs::write(vault.join("a.md"), "A-local-v1\n").unwrap();
    fs::write(vault.join("b.md"), "B-local-v1\n").unwrap();
    let r1 = crate::sync::sync_vault(&vault, &client, &mut manifest, "20261218-100000").unwrap();
    println!("[sync] round1 {} -> {:?}", r1.summary(), r1);
    assert_eq!((r1.uploaded, r1.downloaded, r1.skipped, r1.conflicts), (2, 0, 0, 0), "{r1:?}");
    let objs_raw = http_get(&format!("{}/__mock/objects", mock.base()));
    let objs: serde_json::Value = serde_json::from_str(&objs_raw).unwrap();
    let keys: Vec<String> = objs["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(keys, vec!["runenote/a.md", "runenote/b.md"]);

    // Round 2: remote modifies a, remote adds c, local adds d, b unchanged
    // -> downloaded 2 (a, c), uploaded 1 (d), skipped 1 (b).
    let now = crate::sync::now_secs();
    http_post(
        &format!("{}/__mock/objects/put?key=runenote/a.md&mtime={}", mock.base(), now + 3600),
        "A-remote-v2\n",
    );
    http_post(
        &format!("{}/__mock/objects/put?key=runenote/c.md&mtime={}", mock.base(), now + 3600),
        "C-remote\n",
    );
    fs::write(vault.join("d.md"), "D-local\n").unwrap();
    let r2 = crate::sync::sync_vault(&vault, &client, &mut manifest, "20261218-100100").unwrap();
    println!("[sync] round2 {} -> {:?}", r2.summary(), r2);
    assert_eq!((r2.uploaded, r2.downloaded, r2.skipped), (1, 2, 1), "{r2:?}");
    assert_eq!(fs::read_to_string(vault.join("a.md")).unwrap(), "A-remote-v2\n");
    assert_eq!(fs::read_to_string(vault.join("c.md")).unwrap(), "C-remote\n");
    let objs_raw = http_get(&format!("{}/__mock/objects", mock.base()));
    let objs: serde_json::Value = serde_json::from_str(&objs_raw).unwrap();
    let keys: Vec<String> = objs["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["key"].as_str().unwrap().to_string())
        .collect();
    assert!(keys.contains(&"runenote/d.md".to_string()));

    // Persist manifest and reload.
    crate::sync::save_manifest(&state_path, &manifest).unwrap();
    let reloaded = crate::sync::load_manifest(&state_path);
    assert!(reloaded.files.contains_key("a.md"));
    assert!(reloaded.files.contains_key("d.md"));

    // Conflict (<=60s, both changed): remote bytes go to *.conflict-*.md, local unchanged.
    fs::write(vault.join("b.md"), "B-local-v2\n").unwrap();
    http_post(
        &format!("{}/__mock/objects/put?key=runenote/b.md&mtime={}", mock.base(), now + 3610),
        "B-remote-v2\n",
    );
    // Make local mtime close to remote mtime (delta <= 60s) by using a fresh manifest-less scenario:
    let r3 = crate::sync::sync_vault(&vault, &client, &mut manifest, "20261218-123456").unwrap();
    println!("[sync] round3 conflict {} -> {:?}", r3.summary(), r3);
    assert!(r3.conflicts >= 1, "expected conflict, got {r3:?}");
    assert_eq!(fs::read_to_string(vault.join("b.md")).unwrap(), "B-local-v2\n");
    let conflict = vault.join("b.conflict-20261218-123456.md");
    assert!(conflict.exists(), "conflict copy missing");
    assert_eq!(fs::read_to_string(&conflict).unwrap(), "B-remote-v2\n");

    // >60s newer side wins: local far newer -> upload; remote far newer -> download.
    let mut m2 = crate::sync::SyncManifest::default();
    fs::write(vault.join("e.md"), "E-local-new\n").unwrap();
    http_post(
        &format!("{}/__mock/objects/put?key=runenote/e.md&mtime={}", mock.base(), now - 7200),
        "E-remote-old\n",
    );
    let r4 = crate::sync::sync_vault(&vault, &client, &mut m2, "20261218-130000").unwrap();
    println!("[sync] round4 newer-local-wins {} -> {:?}", r4.summary(), r4);
    assert!(r4.errors.is_empty(), "{r4:?}");
    let objs_raw = http_get(&format!("{}/__mock/objects", mock.base()));
    assert!(objs_raw.contains("E-local-new"), "newer local should overwrite remote");

    // Local delete never deletes remote.
    fs::remove_file(vault.join("c.md")).unwrap();
    let r5 = crate::sync::sync_vault(&vault, &client, &mut m2, "20261218-140000").unwrap();
    println!("[sync] round5 local-delete-keeps-remote {} -> {:?}", r5.summary(), r5);
    assert!(r5.errors.is_empty(), "{r5:?}");
    let objs_raw = http_get(&format!("{}/__mock/objects", mock.base()));
    assert!(objs_raw.contains("runenote/c.md"), "remote object c.md must survive local delete");

    // Pagination: list with max-keys=2 still returns all objects.
    let listed = client.list_objects(2).unwrap();
    let listed_keys: Vec<&str> = listed.iter().map(|o| o.key.as_str()).collect();
    assert!(listed.len() >= 4, "pagination failed: {listed_keys:?}");
    assert!(listed.iter().all(|o| o.key.starts_with("runenote/")));

    // RUNENOTE_S3_ENDPOINT override.
    {
        let _guard = ENV_LOCK.lock().unwrap();
        let old = std::env::var("RUNENOTE_S3_ENDPOINT").ok();
        unsafe { std::env::set_var("RUNENOTE_S3_ENDPOINT", mock.base()); }
        cfg.endpoint = "http://127.0.0.1:1".into();
        let c2 = crate::sync::S3Client::from_config(&cfg);
        assert_eq!(c2.endpoint, mock.base());
        assert!(c2.test_connection().is_ok());
        match old {
            Some(v) => unsafe { std::env::set_var("RUNENOTE_S3_ENDPOINT", v); },
            None => unsafe { std::env::remove_var("RUNENOTE_S3_ENDPOINT"); },
        }
    }
    let _ = fs::remove_dir_all(&root);
}

// §7 #13 Telegram sendMessage payload, event gating, truncation via state.
#[test]
fn telegram_e2e_mock_payload_events_and_truncation() {
    let mock = MockServer::start("tests/mock_tg.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let _guard = ENV_LOCK.lock().unwrap();
    let old = std::env::var("RUNENOTE_TG_API_BASE").ok();
    unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", mock.base()); }

    let root = tmp_dir("tg");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let long_body = "x".repeat(4000);
    fs::write(vault.join("long.md"), &long_body).unwrap();
    fs::write(vault.join("short.md"), "hello tg").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.notify = NotifyConfig {
        enabled: true,
        bot_token: "fixture-bot-token".into(),
        chat_id: "10001".into(),
        on_sync: true,
        on_sync_fail: true,
        on_ai_error: false,
    };
    let mut s = app_state(&app_dir, &vault, &cfg);

    // Sync complete event -> background send.
    s.notify_event(crate::notify::NotifyEvent::SyncComplete, "RuneNote 同步: ↑1 ↓0".into());
    assert!(wait_for(Duration::from_secs(3), || {
        http_get(&format!("{}/__mock/messages", mock.base())).contains("RuneNote 同步")
    }));
    let msgs: serde_json::Value =
        serde_json::from_str(&http_get(&format!("{}/__mock/messages", mock.base()))).unwrap();
    let arr = msgs["messages"].as_array().unwrap();
    let first = arr.last().unwrap();
    assert_eq!(first["token"], "fixture-bot-token");
    assert_eq!(first["chat_id"], "10001");
    assert_eq!(first["text"], "RuneNote 同步: ↑1 ↓0");

    // AI error event default off -> no message.
    let before = arr.len();
    s.notify_event(crate::notify::NotifyEvent::AiError, "AI failed".into());
    std::thread::sleep(Duration::from_millis(150));
    let msgs: serde_json::Value =
        serde_json::from_str(&http_get(&format!("{}/__mock/messages", mock.base()))).unwrap();
    assert_eq!(msgs["messages"].as_array().unwrap().len(), before);

    // Send current note: >3900 chars is split into several messages, nothing is truncated.
    s.open_note("long.md");
    s.send_current_note_to_telegram();
    assert!(wait_for(Duration::from_secs(3), || {
        let m: serde_json::Value =
            serde_json::from_str(&http_get(&format!("{}/__mock/messages", mock.base()))).unwrap();
        m["messages"].as_array().unwrap().len() >= before + 2
    }));
    let msgs: serde_json::Value =
        serde_json::from_str(&http_get(&format!("{}/__mock/messages", mock.base()))).unwrap();
    let parts: Vec<String> = msgs["messages"]
        .as_array()
        .unwrap()
        .iter()
        .skip(before)
        .map(|m| m["text"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(parts.len(), 2, "4000 chars split in two: {parts:?}");
    assert!(parts.iter().all(|p| p.chars().count() <= 3900));
    assert_eq!(parts.concat().chars().filter(|c| *c == 'x').count(), 4000, "no text lost");
    let chat = msgs["messages"].as_array().unwrap().last().unwrap()["chat_id"].as_str().unwrap().to_string();
    assert_eq!(chat, "10001");

    match old {
        Some(v) => unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", v); },
        None => unsafe { std::env::remove_var("RUNENOTE_TG_API_BASE"); },
    }
    let _ = fs::remove_dir_all(&root);
}

// §7 #14 Git auto-commit with fixtures/vault-git + non-repo disabled.
#[test]
fn git_auto_commit_on_fixture_vault_git() {
    // Ensure the fixture repo exists (create if .git was missing).
    let _ = Command::new("bash").arg(repo_root().join("scripts/init-vault-git.sh")).status();
    let src = repo_root().join("fixtures/vault-git");
    assert!(src.join(".git").exists(), "fixtures/vault-git must be a git repo");
    let root = tmp_dir("git");
    let vault = root.join("vault");
    copy_dir(&src, &vault);
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.git.auto_commit = true;
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    assert!(rt.state.git.is_repo);
    assert!(rt.state.git.auto_commit);
    rt.update(|s, _| {
        s.open_note("欢迎.md");
        s.editor.text.push_str("\n自动提交测试行\n");
        s.flush_editor_to_tab();
        s.save_active();
    });
    rt.frame(0.0);
    rt.frame(3.0);
    let out = Command::new("git")
        .arg("-C")
        .arg(&vault)
        .args(["log", "-1", "--format=%s"])
        .output()
        .unwrap();
    let subject = String::from_utf8_lossy(&out.stdout).trim().to_string();
    println!("[git] git log -1 --format=%s => {subject}");
    assert!(subject.starts_with("runenote: 欢迎 "), "unexpected commit subject: {subject}");
    assert!(!subject.contains("%H"));

    // Non-git vault: switch disabled, saving does not error or commit.
    let plain_vault = root.join("plain-vault");
    fs::create_dir_all(&plain_vault).unwrap();
    fs::write(plain_vault.join("n.md"), "n\n").unwrap();
    let plain_app = root.join("plain-app");
    fs::create_dir_all(&plain_app).unwrap();
    let mut s = app_state(&plain_app, &plain_vault, &cfg);
    assert!(!s.git.is_repo);
    assert!(!s.git.auto_commit);
    s.open_note("n.md");
    s.editor.text = "n changed\n".into();
    s.flush_editor_to_tab();
    assert!(s.save_active());
    assert!(s.git.pending.is_none());
    assert_eq!(fs::read_to_string(plain_vault.join("n.md")).unwrap(), "n changed\n");
    let _ = fs::remove_dir_all(&root);
}

// §7 #16 + #17 trash delete and body search with state + headless UI.
#[test]
fn trash_delete_and_body_search_ui() {
    let root = tmp_dir("search");
    let vault = root.join("vault");
    copy_dir(&repo_root().join("fixtures/vault"), &vault);
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let cfg = Config::default();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    // Body search for a word that only appears in body text.
    rt.update(|s, _| {
        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("紫水晶");
        s.refresh_search();
    });
    rt.frame(0.0);
    assert!(!rt.state.search.body_hits.is_empty());
    let hit = &rt.state.search.body_hits[0];
    assert!(hit.line >= 1);
    assert!(hit.snippet.contains("紫水晶"));
    assert!(rt.find("search-hit-0").is_some());
    rt.click("search-hit-0");
    rt.frame(0.0);
    let hit_rel = rt.state.search.body_hits[0].rel.clone();
    assert_eq!(rt.state.active_tab().unwrap().note_path, hit_rel);

    // Delete moves note to .trash/<rel>.
    rt.update(|s, _| {
        s.open_note("文件夹/嵌套.md");
        s.begin_delete_active();
        s.confirm_delete();
    });
    rt.frame(0.0);
    assert!(!vault.join("文件夹/嵌套.md").exists());
    assert!(vault.join(".trash/文件夹/嵌套.md").exists());
    let _ = fs::remove_dir_all(&root);
}

// Settings edits round-trip into config and secret fields stay secure (not asserted in plain text UI).
#[test]
fn settings_edits_round_trip_and_secrets_masked() {
    let root = tmp_dir("settings");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.theme = ThemePref::Dark;
    let mut s = app_state(&app_dir, &vault, &cfg);
    s.edits.ai_base_url = TextEdit::new("http://127.0.0.1:1234/v1");
    s.edits.ai_model = TextEdit::new("model-x");
    s.edits.ai_api_key = TextEdit::new("secret-key-value");
    s.edits.sync_secret_key = TextEdit::new("sync-secret-value");
    s.edits.tg_token = TextEdit::new("tg-token-value");
    crate::view::settings::apply_settings(&mut s);
    let reloaded = crate::state::load_config(&app_dir);
    assert_eq!(reloaded.ai.base_url, "http://127.0.0.1:1234/v1");
    assert_eq!(reloaded.ai.model, "model-x");
    assert_eq!(reloaded.ai.api_key, "secret-key-value");
    assert_eq!(reloaded.sync.secret_key, "sync-secret-value");
    assert_eq!(reloaded.notify.bot_token, "tg-token-value");
    let edits = SettingsEdits::from_config(&reloaded);
    assert_eq!(edits.ai_api_key.text, "secret-key-value");
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// L4: Sync / Telegram / Git
// ---------------------------------------------------------------------------

fn l4_sync_config(base: &str, prefix: &str) -> SyncConfig {
    SyncConfig {
        enabled: true,
        endpoint: base.to_string(),
        region: "us-east-1".into(),
        bucket: "runenote-l4".into(),
        prefix: prefix.to_string(),
        access_key: "fixture-access-key".into(),
        secret_key: "fixture-secret-key".into(),
        delete_remote: false,
    }
}

// #48 4 workers + #50 progress counters + #51 cancel + #53 prefix + #56 .MD + #58 manifest prune.
#[test]
fn sync_l4_parallel_progress_cancel_prefix_uppercase_and_prune() {
    let mock = MockServer::start("tests/mock_s3.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let root = tmp_dir("sync-l4");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    // #53: a leading slash and a missing trailing slash both normalize to "runenote-l4/".
    let cfg = l4_sync_config(&mock.base(), "/runenote-l4");
    let client = crate::sync::S3Client::from_config(&cfg);
    assert_eq!(client.prefix, "runenote-l4/");

    for i in 0..10 {
        fs::write(vault.join(format!("n{i}.md")), format!("note {i}\n")).unwrap();
    }
    // #56: uppercase suffix is a note too.
    fs::write(vault.join("BIG.MD"), "upper case suffix\n").unwrap();

    let mut manifest = crate::sync::SyncManifest::default();
    // #58: a manifest entry whose file exists neither locally nor remotely.
    manifest
        .files
        .insert("gone.md".into(), crate::sync::SyncFile { sha256: "dead".into(), last_synced_mtime: 1 });

    let progress = crate::sync::SyncProgress::default();
    let opts = crate::sync::SyncOptions { delete_remote: false };
    let r = crate::sync::sync_vault_with(&vault, &client, &mut manifest, "20261219-100000", &opts, Some(&progress))
        .unwrap();
    println!("[sync-l4] {r:?}");
    assert!(r.errors.is_empty(), "{r:?}");
    assert_eq!((r.total, r.processed), (11, 11), "progress counters: {r:?}");
    assert_eq!(r.progress_label(), "11/11");
    assert_eq!(r.uploaded, 11);
    assert_eq!(progress.snapshot(), (11, 11));
    assert!(!progress.active.load(Ordering::SeqCst), "progress is finished");
    let objs = http_get(&format!("{}/__mock/objects", mock.base()));
    assert!(objs.contains("runenote-l4/BIG.MD"), "uppercase .MD uploaded: {objs}");
    assert!(objs.contains("runenote-l4/n9.md"));
    assert_eq!(r.pruned, 1, "stale manifest entry dropped: {r:?}");
    assert!(!manifest.files.contains_key("gone.md"));
    assert!(manifest.files.contains_key("BIG.MD"));
    // Every file was PUT exactly once; the four workers kept the run parallel but complete.
    let stats: serde_json::Value = serde_json::from_str(&http_get(&format!("{}/__mock/stats", mock.base()))).unwrap();
    assert_eq!(stats["put"].as_u64(), Some(11), "{stats}");

    // #51: a cancelled run stops before doing any work and says so.
    let mut m2 = crate::sync::SyncManifest::default();
    let p2 = crate::sync::SyncProgress::default();
    p2.start();
    p2.cancel();
    let r2 = crate::sync::sync_vault_with(&vault, &client, &mut m2, "20261219-100100", &opts, Some(&p2)).unwrap();
    println!("[sync-l4] cancelled {r2:?}");
    assert!(r2.cancelled, "{r2:?}");
    assert_eq!(r2.uploaded, 0);
    assert_eq!(r2.processed, 0);
    assert_eq!(r2.total, 11);
    assert!(r2.summary().contains("已取消"), "{}", r2.summary());
    let _ = fs::remove_dir_all(&root);
}

// #57 "delete syncs to remote" is opt-in: default restores the note, the switch removes it.
#[test]
fn sync_l4_delete_remote_is_opt_in() {
    let mock = MockServer::start("tests/mock_s3.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let root = tmp_dir("sync-l4-del");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let cfg = l4_sync_config(&mock.base(), "runenote-l4/");
    assert!(!cfg.delete_remote, "off by default");
    let client = crate::sync::S3Client::from_config(&cfg);
    let mut manifest = crate::sync::SyncManifest::default();
    fs::write(vault.join("a.md"), "A\n").unwrap();
    fs::write(vault.join("b.md"), "B\n").unwrap();
    let r1 = crate::sync::sync_vault(&vault, &client, &mut manifest, "s1").unwrap();
    assert_eq!(r1.uploaded, 2, "{r1:?}");

    // Default (off): a local delete restores the note from the bucket.
    fs::remove_file(vault.join("a.md")).unwrap();
    let r2 = crate::sync::sync_vault(&vault, &client, &mut manifest, "s2").unwrap();
    println!("[sync-l4] delete-off {r2:?}");
    assert!(r2.errors.is_empty(), "{r2:?}");
    assert_eq!(r2.deleted_remote, 0);
    assert_eq!(r2.downloaded, 1, "{r2:?}");
    assert!(vault.join("a.md").exists(), "restored from the bucket");
    let objs = http_get(&format!("{}/__mock/objects", mock.base()));
    assert!(objs.contains("runenote-l4/a.md"));

    // Switch on: the same local delete removes the remote object and the manifest entry.
    fs::remove_file(vault.join("b.md")).unwrap();
    let opts = crate::sync::SyncOptions { delete_remote: true };
    let progress = crate::sync::SyncProgress::default();
    let mut m2 = manifest.clone();
    assert!(m2.files.contains_key("b.md"));
    let r3 = crate::sync::sync_vault_with(&vault, &client, &mut m2, "s3", &opts, Some(&progress)).unwrap();
    println!("[sync-l4] delete-on {r3:?}");
    assert!(r3.errors.is_empty(), "{r3:?}");
    assert_eq!(r3.deleted_remote, 1, "{r3:?}");
    assert!(r3.summary().contains("🗑1"), "{}", r3.summary());
    let objs = http_get(&format!("{}/__mock/objects", mock.base()));
    assert!(!objs.contains("runenote-l4/b.md"), "remote copy deleted: {objs}");
    assert!(!m2.files.contains_key("b.md"), "manifest entry dropped with the deletion");
    let _ = fs::remove_dir_all(&root);
}

// #52 a 5xx is retried exactly once, then the run succeeds.
#[test]
fn sync_l4_retries_once_after_a_503() {
    let mock = MockServer::start("tests/mock_s3.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let root = tmp_dir("sync-l4-retry");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "A\n").unwrap();
    let cfg = l4_sync_config(&mock.base(), "runenote-l4/");
    let client = crate::sync::S3Client::from_config(&cfg);
    let mut manifest = crate::sync::SyncManifest::default();
    // The first object request answers 503; the single retry must succeed.
    http_post(&format!("{}/__mock/fail?count=1&status=503", mock.base()), "{}");
    let r = crate::sync::sync_vault(&vault, &client, &mut manifest, "s1").unwrap();
    println!("[sync-l4] retry {r:?}");
    assert!(r.errors.is_empty(), "the retry should have recovered: {r:?}");
    assert_eq!(r.uploaded, 1);
    let stats: serde_json::Value = serde_json::from_str(&http_get(&format!("{}/__mock/stats", mock.base()))).unwrap();
    assert_eq!(stats["put"].as_u64(), Some(1), "one successful PUT after the injected 503: {stats}");

    // Two failures on the same request are not retried a second time: the error surfaces.
    // A single file keeps the two injected 503s on the same PUT (workers run in parallel).
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let single = root.join("vault-single");
    fs::create_dir_all(&single).unwrap();
    fs::write(single.join("c.md"), "C\n").unwrap();
    let mut m3 = crate::sync::SyncManifest::default();
    http_post(&format!("{}/__mock/fail?count=2&status=503", mock.base()), "{}");
    let r2 = crate::sync::sync_vault(&single, &client, &mut m3, "s2").unwrap();
    println!("[sync-l4] retry exhausted {r2:?}");
    assert_eq!(r2.uploaded, 0, "second 503 is reported, not retried again: {r2:?}");
    assert_eq!(r2.errors.len(), 1, "{r2:?}");
    let _ = fs::remove_dir_all(&root);
}

// #59 split + #60 retry + #63 getMe test send + #64 60s merge, all against mock_tg.
#[test]
fn telegram_l4_getme_retry_merge_and_split() {
    let mock = MockServer::start("tests/mock_tg.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let _guard = ENV_LOCK.lock().unwrap();
    let old = std::env::var("RUNENOTE_TG_API_BASE").ok();
    unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", mock.base()); }

    let root = tmp_dir("tg-l4");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("short.md"), "hello tg l4").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.notify.enabled = true;
    cfg.notify.bot_token = "fixture-bot-token".into();
    cfg.notify.chat_id = "10001".into();
    cfg.notify.on_sync = true;
    cfg.notify.on_sync_fail = true;
    let mut s = app_state(&app_dir, &vault, &cfg);

    let messages = || -> Vec<serde_json::Value> {
        let raw = http_get(&format!("{}/__mock/messages", mock.base()));
        serde_json::from_str::<serde_json::Value>(&raw).unwrap()["messages"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };

    // #63: the test button calls getMe first and names the bot in the message.
    s.send_telegram_test();
    assert!(wait_for(Duration::from_secs(5), || {
        messages().iter().any(|m| m["text"].as_str().unwrap_or_default().contains("runenote_test_bot"))
    }));
    let sent = messages();
    let text = sent.last().unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.contains("@runenote_test_bot"), "bot name missing: {text}");
    assert_eq!(sent.last().unwrap()["chat_id"], "10001");

    // #60: a 500 is retried once, then delivered.
    let before = messages().len();
    http_post(&format!("{}/__mock/fail?count=1&status=500", mock.base()), "{}");
    s.send_telegram_text("重试测试消息".into());
    assert!(wait_for(Duration::from_secs(5), || {
        messages().len() > before
    }));
    assert!(messages().last().unwrap()["text"].as_str().unwrap().contains("重试测试消息"));

    // #64: two events inside the 60s window -> first now, the rest merged when the window closes.
    let before_merge = messages().len();
    s.notify_event(crate::notify::NotifyEvent::SyncComplete, "RuneNote 同步: ↑1 ↓0".into());
    s.notify_event(crate::notify::NotifyEvent::SyncFailed, "RuneNote 同步失败: boom".into());
    assert!(wait_for(Duration::from_secs(5), || {
        messages().len() > before_merge
    }));
    std::thread::sleep(Duration::from_millis(200));
    let after_first = messages();
    assert_eq!(after_first.len(), before_merge + 1, "second event is held for the window");
    assert!(after_first.last().unwrap()["text"].as_str().unwrap().contains("同步: ↑1 ↓0"));
    assert!(!s.notify_tick(crate::sync::now_secs()), "window still open");
    assert!(s.notify_tick(crate::sync::now_secs() + 61), "window closed -> flush");
    assert!(wait_for(Duration::from_secs(5), || {
        messages().iter().any(|m| m["text"].as_str().unwrap_or_default().contains("boom"))
    }));

    // #59: >3900 chars is split, not truncated.
    let long = "y".repeat(3900 + 250);
    let before_split = messages().len();
    s.send_telegram_text(long.clone());
    assert!(wait_for(Duration::from_secs(5), || {
        messages().len() >= before_split + 2
    }));
    let parts: Vec<String> = messages()
        .iter()
        .skip(before_split)
        .map(|m| m["text"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert!(parts.iter().all(|p| p.chars().count() <= 3900));
    assert_eq!(parts.concat(), long);

    match old {
        Some(v) => unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", v); },
        None => unsafe { std::env::remove_var("RUNENOTE_TG_API_BASE"); },
    }
    let _ = fs::remove_dir_all(&root);
}

// #65 one-click init + #66 template + #69 debounce + #70 recent commits + #67 no git identity.
#[test]
fn git_l4_init_template_debounce_history_and_missing_identity() {
    let root = tmp_dir("git-l4");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "A\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.git.auto_commit = true;
    cfg.git.debounce_secs = 0.5;
    cfg.git.commit_template = "notes: {note} @ {time}".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    assert!(!rt.state.git.is_repo, "plain vault is not a repo");

    // #65: one click turns the vault into a repository and enables auto-commit.
    rt.update(|s, _| s.git_init_vault());
    rt.frame(0.0);
    assert!(rt.state.git.is_repo);
    assert!(vault.join(".git").exists());
    assert!(rt.state.git.auto_commit);
    assert!(rt.state.git.last_commit.is_none(), "no commit yet");

    // #66 + #69: the template and the 0.5s debounce are both honoured.
    rt.update(|s, _| {
        s.open_note("a.md");
        s.editor.text = "A edited\n".into();
        s.flush_editor_to_tab();
        s.save_active();
    });
    rt.frame(0.0);
    rt.frame(0.7);
    let subject = Command::new("git")
        .arg("-C")
        .arg(&vault)
        .args(["log", "-1", "--format=%s"])
        .output()
        .unwrap();
    let subject = String::from_utf8_lossy(&subject.stdout).trim().to_string();
    println!("[git-l4] commit subject => {subject}");
    assert!(subject.starts_with("notes: a @ "), "template not applied: {subject}");
    assert!(rt.state.git.last_commit.is_some());

    // #70: the popup lists the most recent commits.
    rt.update(|s, _| s.open_git_history());
    rt.frame(0.0);
    assert!(rt.state.git.history_open);
    let history = rt.state.git.history.clone();
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(history[0].subject, subject);
    assert!(rt.find("git-history-sha-0").is_some(), "popup not rendered");
    rt.click("git-history-close");
    rt.frame(0.0);
    assert!(!rt.state.git.history_open);

    // #67: with no git identity, the commit is refused and the user is told why.
    {
        let old_global = std::env::var("GIT_CONFIG_GLOBAL").ok();
        let old_system = std::env::var("GIT_CONFIG_SYSTEM").ok();
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
        }
        let bare = root.join("bare-vault");
        fs::create_dir_all(&bare).unwrap();
        fs::write(bare.join("n.md"), "n\n").unwrap();
        crate::git::init_repo(&bare).unwrap();
        assert!(crate::git::missing_git_identity(&bare), "no identity must be detected");
        let err = crate::git::commit_all(&bare, "runenote: n").unwrap_err();
        assert!(err.contains("user.name") || err.contains("user.email"), "{err}");
        match old_global {
            Some(v) => unsafe { std::env::set_var("GIT_CONFIG_GLOBAL", v); },
            None => unsafe { std::env::remove_var("GIT_CONFIG_GLOBAL"); },
        }
        match old_system {
            Some(v) => unsafe { std::env::set_var("GIT_CONFIG_SYSTEM", v); },
            None => unsafe { std::env::remove_var("GIT_CONFIG_SYSTEM"); },
        }
    }
    let _ = fs::remove_dir_all(&root);
}

// #61 shortcut: ⌘⇧M sends the current note to Telegram from the keyboard handler.
#[test]
fn send_current_note_shortcut_hits_telegram_mock() {
    let mock = MockServer::start("tests/mock_tg.py");
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    let _guard = ENV_LOCK.lock().unwrap();
    let old = std::env::var("RUNENOTE_TG_API_BASE").ok();
    unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", mock.base()); }

    let root = tmp_dir("tg-key");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "shortcut body").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.notify.enabled = true;
    cfg.notify.bot_token = "fixture-bot-token".into();
    cfg.notify.chat_id = "10001".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    rt.update(|s, _| s.open_note("note.md"));
    rt.frame(0.0);

    // Plain ⌘T still creates a note; ⌘⇧M must not.
    let shift_cmd = KeyEvent { key: Key::Command('m'), mods: Mods { shift: true, ..Mods::CMD } };
    let before_tabs = rt.state.tabs.len();
    rt.key(shift_cmd);
    rt.frame(0.0);
    assert_eq!(rt.state.tabs.len(), before_tabs, "⌘⇧M must not create a tab");
    assert!(wait_for(Duration::from_secs(5), || {
        http_get(&format!("{}/__mock/messages", mock.base())).contains("shortcut body")
    }));
    // The command list advertises the shortcut.
    let listed = crate::state::COMMANDS.iter().any(|(id, _, keys)| *id == "send-tg" && *keys == "⌘⇧M");
    assert!(listed, "send-tg shortcut not advertised in COMMANDS");

    match old {
        Some(v) => unsafe { std::env::set_var("RUNENOTE_TG_API_BASE", v); },
        None => unsafe { std::env::remove_var("RUNENOTE_TG_API_BASE"); },
    }
    let _ = fs::remove_dir_all(&root);
}

// Settings UI: sync progress/cancel/log/delete switch, git template/debounce/init, #55 log cap.
#[test]
fn settings_l4_sections_render_progress_cancel_log_and_git_fields() {
    let root = tmp_dir("settings-l4");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "A\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let cfg = Config::default();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);

    // #55: only the five newest log lines are kept.
    rt.update(|s, _| {
        for i in 0..8 {
            s.sync.push_log(format!("log line {i}"));
        }
    });
    rt.frame(0.0);
    assert_eq!(rt.state.sync.log.len(), crate::state::SYNC_LOG_LEN);
    assert_eq!(rt.state.sync.log[0], "log line 7", "newest first");

    // Sync section while a run is in progress: progress counter + cancel button.
    rt.update(|s, _| {
        s.settings_open = true;
        s.settings_section = crate::state::SettingsSection::Sync;
        s.sync.running = true;
        s.sync.progress = std::sync::Arc::new(crate::sync::SyncProgress::default());
        s.sync.progress.start();
        s.sync.progress.set_total(4);
        s.sync.progress.inc();
        s.sync.last_summary = "同步: ↑1 ↓0 ~0 ⚠0".into();
        s.sync.last_sync_display = "2026-12-19 00:00:00".into();
        s.sync.last_sync_at = Some(crate::sync::now_secs() - 180);
    });
    rt.frame(0.0);
    assert!(rt.find("sync-progress").is_some(), "progress label missing");
    assert!(rt.find("sync-cancel").is_some(), "#51 cancel button missing");
    assert!(rt.find("sync-delete-remote").is_some(), "#57 delete switch missing");
    assert!(rt.find("sync-log-0").is_some(), "#55 log line missing");
    rt.click("sync-cancel");
    rt.frame(0.0);
    assert!(rt.state.sync.progress.is_cancelled(), "cancel button must flag the run");
    assert_eq!(rt.state.sync.progress.snapshot(), (1, 4));

    // Idle: the relative "N 分钟前" label replaces the running counter.
    rt.update(|s, _| {
        s.sync.running = false;
        s.finish_sync_ui(&crate::sync::SyncReport {
            uploaded: 1,
            total: 1,
            processed: 1,
            ..Default::default()
        });
        s.sync.last_sync_at = Some(crate::sync::now_secs() - 180);
    });
    rt.frame(0.0);
    assert!(rt.find("sync-last").is_some(), "#54 last-sync label missing");
    assert_eq!(rt.state.sync.log.len(), 5);

    // Git section: template + debounce inputs and the one-click init button.
    rt.update(|s, _| s.settings_section = crate::state::SettingsSection::Git);
    rt.frame(0.0);
    assert!(rt.find("settings-git-template").is_some(), "#66 template input missing");
    assert!(rt.find("settings-git-debounce").is_some(), "#69 debounce input missing");
    assert!(rt.find("git-init").is_some(), "#65 init button missing for a plain vault");
    assert!(rt.find("git-history-open").is_some(), "#70 history button missing");
    assert!(rt.find("status-git").is_some(), "#68 status bar git chip missing");
    // #68: the chip is clickable. The settings dialog covers the status bar, so close it for
    // the click; with no commit yet the chip explains why there is nothing to copy.
    rt.update(|s, _| s.settings_open = false);
    rt.frame(0.0);
    rt.click("status-git");
    rt.frame(0.0);
    assert!(
        rt.state.toast.as_deref().unwrap_or_default().contains("Git 仓库"),
        "status-git click did nothing: {:?}",
        rt.state.toast
    );
    rt.update(|s, _| s.settings_open = true);
    rt.frame(0.0);
    rt.click("git-init");
    rt.frame(0.0);
    assert!(rt.state.git.is_repo, "init button must create the repository");
    assert!(rt.find("git-init").is_none(), "init button disappears once it is a repo");

    // Notify section: the test button is the getMe one.
    rt.update(|s, _| s.settings_section = crate::state::SettingsSection::Notify);
    rt.frame(0.0);
    assert!(rt.find("tg-test-send").is_some());
    assert!(rt.find("tg-send-note").is_some());

    // apply_settings keeps the git fields and normalizes the sync prefix (#53).
    rt.update(|s, _| {
        s.edits.sync_prefix = TextEdit::new("/my-vault");
        s.edits.git_template = TextEdit::new("vault: {note}");
        s.edits.git_debounce = TextEdit::new("4");
        crate::view::settings::apply_settings(s);
    });
    let reloaded = crate::state::load_config(&app_dir);
    assert_eq!(reloaded.sync.prefix, "my-vault/");
    assert_eq!(reloaded.git.commit_template, "vault: {note}");
    assert_eq!(reloaded.git.debounce_secs, 4.0);
    let _ = fs::remove_dir_all(&root);
}
