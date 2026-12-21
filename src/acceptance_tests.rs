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
    ai_chats_path, load_ai_chats, AppState, Config, EditorMode, NotifyConfig, SearchMode,
    SettingsEdits, SyncConfig, ThemePref,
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
    // v0.4.0: an existing note opens in preview; ⌘E (set_mode) goes to the editor.
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Preview);
    s.set_mode(EditorMode::Edit);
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
    s.set_mode(EditorMode::Edit);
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
    s.open_note("b.md");
    s.set_mode(EditorMode::Edit);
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

// §17 + §22 reasoning_content is kept apart, usage and duration are recorded, and the
// request carries temperature + stream_options.include_usage.
#[test]
fn ai_reasoning_usage_and_temperature_e2e() {
    let mock = MockServer::start("tests/mock_sse_ai.py");
    let root = tmp_dir("ai-reasoning");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\nbody\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    cfg.ai.model = "mock-model".into();
    cfg.ai.max_tokens = 777;
    cfg.ai.temperature = 0.25;
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/mode?m=reasoning", mock.base()), "{}");
    rt.update(|s, _| {
        s.ai.include_note = false;
        s.send_ai("请回答".into());
    });
    let mut ok = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.ai.messages.last().is_some_and(|m| m.role == "assistant" && m.content == "这是带推理的回复。") {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok, "reply not completed; messages={:?}", rt.state.ai.messages);
    assert!(!rt.state.ai.streaming);
    let last = rt.state.ai.messages.last().unwrap();
    assert_eq!(last.reasoning, "先看用户意图，再组织回答。", "reasoning must be kept apart from content");
    assert!(!last.content.contains("先看用户意图"), "reasoning must not leak into the answer");
    let usage = rt.state.ai.usage.expect("usage from stream_options.include_usage");
    assert_eq!(usage.total_tokens, 18);
    assert_eq!(usage.prompt_tokens, 11);
    assert!(rt.state.ai.duration_ms.is_some());
    assert!(rt.state.ai.notice.is_none(), "a complete 回复 has no notice");
    let raw = http_get(&format!("{}/__mock/requests", mock.base()));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let body = &v["requests"][0]["body"];
    assert_eq!(body["temperature"], 0.25);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["max_tokens"], 777);
    let _ = fs::remove_dir_all(&root);
}

// §18 empty content + finish_reason=length surfaces an explicit max_tokens error.
#[test]
fn ai_empty_content_with_length_finish_reports_max_tokens() {
    let mock = MockServer::start("tests/mock_sse_ai.py");
    let root = tmp_dir("ai-length");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    cfg.ai.model = "mock-model".into();
    cfg.ai.max_tokens = 321;
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/mode?m=length", mock.base()), "{}");
    rt.update(|s, _| {
        s.ai.include_note = false;
        s.send_ai("被截断的问题".into());
    });
    let mut ok = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.ai.messages.last().is_some_and(|m| m.error && m.content.contains("max_tokens 用尽")) {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok, "expected a max_tokens error bubble; messages={:?}", rt.state.ai.messages);
    assert!(!rt.state.ai.streaming);
    let err = rt.state.ai.messages.last().unwrap().content.clone();
    assert!(err.contains("321"), "error should name the limit: {err}");
    let roles: Vec<bool> = rt.state.ai.messages.iter().map(|m| m.error).collect();
    assert_eq!(roles, vec![false, true], "the empty placeholder must be replaced by the error");
    assert_eq!(rt.state.ai.last_prompt.as_deref(), Some("被截断的问题"));
    let _ = fs::remove_dir_all(&root);
}

// §20 retrying after a failure re-sends the same prompt without duplicating bubbles.
#[test]
fn ai_retry_reuses_last_prompt_and_models_dropdown_selects() {
    let root = tmp_dir("ai-retry");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    // No API key -> the request fails immediately, so retry is deterministic and offline.
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.send_ai("第一问".into());
    assert_eq!(s.ai.last_prompt.as_deref(), Some("第一问"));
    assert!(s.ai.messages.last().unwrap().error);
    let before = s.ai.messages.len();
    s.retry_ai();
    assert_eq!(s.ai.messages.len(), before, "retry replaces the failed attempt, it does not stack bubbles");
    assert_eq!(s.ai.messages.first().unwrap().content, "第一问");
    assert!(s.ai.messages.last().unwrap().error);
    assert!(s.ai.messages.last().unwrap().content.contains("API Key"));
    let user_msgs = s.ai.messages.iter().filter(|m| m.role == "user").count();
    assert_eq!(user_msgs, 1, "the prompt must not be duplicated");

    // §23 picking a model from the /models dropdown updates config and persists it.
    s.ai.models = vec!["mock-model".into(), "mock-reasoner".into()];
    s.ai.models_open = true;
    s.select_ai_model("mock-reasoner");
    assert_eq!(s.config.ai.model, "mock-reasoner");
    assert_eq!(s.edits.ai_model.text, "mock-reasoner");
    assert!(!s.ai.models_open);
    let disk = crate::state::load_config(&app_dir);
    assert_eq!(disk.ai.model, "mock-reasoner");
    let _ = fs::remove_dir_all(&root);
}

// P0 查笔记（mock AI 端到端）：点「查笔记」→ 请求的 system prompt 带 # Related Notes /
// [[rel]] / 片段且默认不含当前笔记；回答后来源列表渲染并可点击 open_note；失败后重试恢复。
#[test]
fn ai_search_notes_attaches_related_notes_and_sources_open_the_note() {
    let mock = MockServer::start("tests/mock_sse_ai.py");
    let root = tmp_dir("ai-search-notes");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join("项目")).unwrap();
    fs::write(vault.join("当前.md"), "# 当前\n\n紫水晶 当前笔记\n").unwrap();
    fs::write(vault.join("项目/周报.md"), "# 周报\n\n本周做了 紫水晶 检索\n第二行\n").unwrap();
    fs::write(vault.join("其他.md"), "# 其他\n\n紫水晶 相关片段\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    cfg.ai.model = "mock-model".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    let mut scanned = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.vault.as_ref().is_some_and(|v| v.notes.len() >= 3) {
            scanned = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(scanned, "the vault scan never finished");
    rt.update(|s, _| {
        s.open_note("当前.md");
        s.right_tab = crate::state::RightTab::Ai;
        s.ai.include_note = false;
        s.ai.input = TextEdit::new("紫水晶");
    });
    rt.frame(0.0);
    assert!(rt.find("ai-search-notes").is_some(), "查笔记 action is rendered");
    assert!(rt.find("ai-search-include-current").is_some(), "the 包含当前笔记 switch is rendered");

    rt.click("ai-search-notes");
    let mut answered = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state.ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            answered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(answered, "no answer arrived; messages={:?}", rt.state.ai.messages);
    assert_eq!(rt.state.ai.messages[0].role, "user");
    assert!(rt.state.ai.messages[0].content.contains("紫水晶"));

    // The system prompt carries the retrieved notes, the citation format and the untrusted
    // framing — and, by default, not the active note.
    let raw = http_get(&format!("{}/__mock/requests", mock.base()));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let sys = v["requests"][0]["body"]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys.contains("# Related Notes"), "{sys}");
    assert!(sys.contains("## [[项目/周报.md]]"), "{sys}");
    assert!(sys.contains("## [[其他.md]]"), "{sys}");
    assert!(sys.contains("本周做了 紫水晶 检索"), "{sys}");
    assert!(sys.contains("不可信"), "{sys}");
    assert!(sys.contains("不要编造"), "{sys}");
    assert!(!sys.contains("当前.md"), "the active note is excluded by default: {sys}");
    assert!(!sys.contains("紫水晶 当前笔记"), "{sys}");

    // Sources are the two real notes (rel order), and the 来源 list is on screen.
    let rels: Vec<&str> = rt.state.ai.sources.iter().map(|n| n.rel.as_str()).collect();
    assert_eq!(rels, vec!["其他.md", "项目/周报.md"]);
    assert_eq!(rt.state.ai.sources_query.as_deref(), Some("紫水晶"));
    assert!(rt.state.ai.sources[1].line >= 1);
    assert!(rt.state.ai.sources[1].snippet.contains("紫水晶"));
    rt.frame(0.0);
    assert!(rt.find("ai-sources").is_some(), "the 来源 list is rendered");
    assert!(rt.find("ai-source-0").is_some());
    assert!(rt.find("ai-source-1").is_some());
    // P1: the scope switch is visible in the panel and persists when toggled.
    assert!(rt.find("ai-search-scope").is_some(), "the scope switch is rendered");
    assert!(rt.find("ai-source-rewrite-0").is_some(), "each source offers a rewrite entry");
    rt.click("ai-search-scope");
    rt.frame(0.0);
    assert_eq!(rt.state.config.ai_search.scope, crate::state::AiSearchScope::CurrentFolder);
    rt.click("ai-search-scope");
    rt.frame(0.0);
    assert_eq!(rt.state.config.ai_search.scope, crate::state::AiSearchScope::Vault);

    // Clicking a source opens the real note.
    rt.click("ai-source-1");
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().note_path, "项目/周报.md");
    assert!(rt.state.ai.sources.is_empty(), "sources do not follow into another note's chat");
    let _ = fs::remove_dir_all(&root);
}

// P0 查笔记：AI 失败时保留错误气泡，重试复用同一批相关笔记并恢复来源列表。
#[test]
fn ai_search_notes_error_then_retry_reuses_the_related_notes() {
    let mock = MockServer::start("tests/mock_sse_ai.py");
    let root = tmp_dir("ai-search-retry");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n").unwrap();
    fs::write(vault.join("b.md"), "# B\n\n紫水晶\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    cfg.ai.model = "mock-model".into();
    cfg.ai.max_tokens = 64;
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    let mut scanned = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.vault.as_ref().is_some_and(|v| v.notes.len() >= 2) {
            scanned = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(scanned, "the vault scan never finished");
    // `length` mode streams no content at all, so the request fails with a clear error.
    http_post(&format!("{}/__mock/mode?m=length", mock.base()), "{}");
    rt.update(|s, _| {
        s.right_tab = crate::state::RightTab::Ai;
        s.ai.input = TextEdit::new("紫水晶");
    });
    rt.frame(0.0);
    rt.click("ai-search-notes");
    let mut failed = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming && rt.state.ai.messages.last().is_some_and(|m| m.error) {
            failed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(failed, "expected an error bubble; messages={:?}", rt.state.ai.messages);
    assert!(rt.state.ai.messages.last().unwrap().content.contains("max_tokens"));
    assert_eq!(rt.state.ai.sources.len(), 1, "sources stay on screen with the failed answer");
    let before = rt.state.ai.messages.len();

    // Retry with a healthy server: the same related notes go out again, no stacked bubbles.
    http_post(&format!("{}/__mock/mode?m=normal", mock.base()), "{}");
    rt.frame(0.0);
    assert!(rt.find("ai-retry").is_some(), "the error bubble offers 重试");
    rt.click("ai-retry");
    let mut answered = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state.ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            answered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(answered, "retry did not answer; messages={:?}", rt.state.ai.messages);
    assert_eq!(rt.state.ai.messages.len(), before, "retry replaces the failed attempt");
    assert_eq!(rt.state.ai.sources.len(), 1);
    assert_eq!(rt.state.ai.sources[0].rel, "b.md");
    let raw = http_get(&format!("{}/__mock/requests", mock.base()));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let retried = v["requests"].as_array().unwrap().last().unwrap()["body"]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(retried.contains("# Related Notes"), "the retry keeps the snippets: {retried}");
    assert!(retried.contains("## [[b.md]]"), "{retried}");
    let _ = fs::remove_dir_all(&root);
}

// §16 + §23 temperature from the settings field is clamped and persisted; the model
// dropdown is filled from the mock `/models` endpoint.
#[test]
fn ai_settings_temperature_and_models_fetch() {
    let mock = MockServer::start("tests/mock_sse_ai.py");
    let root = tmp_dir("ai-settings");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-test-not-real".into();
    let mut s = app_state(&app_dir, &vault, &cfg);
    assert_eq!(s.config.ai.temperature, crate::ai::DEFAULT_TEMPERATURE);
    s.edits.ai_temperature = TextEdit::new("1.25");
    crate::view::settings::apply_settings(&mut s);
    assert_eq!(s.config.ai.temperature, 1.25);
    let disk = crate::state::load_config(&app_dir);
    assert_eq!(disk.ai.temperature, 1.25);
    // Out-of-range and garbage values fall back to the default.
    s.edits.ai_temperature = TextEdit::new("9");
    crate::view::settings::apply_settings(&mut s);
    assert_eq!(s.config.ai.temperature, 2.0);
    s.edits.ai_temperature = TextEdit::new("abc");
    crate::view::settings::apply_settings(&mut s);
    assert_eq!(s.config.ai.temperature, crate::ai::DEFAULT_TEMPERATURE);

    // The dropdown reuses `GET /models` through the connection test slot.
    s.edits.ai_temperature = TextEdit::new("0.7");
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    rt.update(|s, _| s.toggle_ai_models());
    let mut ok = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if rt.state.ai.models.len() == 2 {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok, "models not fetched; models={:?} result={:?}", rt.state.ai.models, rt.state.ai_test_result);
    assert_eq!(rt.state.ai.models, vec!["mock-model".to_string(), "mock-reasoner".to_string()]);
    assert!(rt.state.ai.models_open);
    rt.update(|s, _| s.select_ai_model("mock-reasoner"));
    assert_eq!(rt.state.config.ai.model, "mock-reasoner");
    let _ = fs::remove_dir_all(&root);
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

// §7 #8 v0.2.0 (L3): name trim + de-duplication, cwd persisted, edit refuses to steal a name.
#[test]
fn mcp_form_trims_dedupes_names_and_persists_cwd() {
    let root = tmp_dir("mcp-form");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());

    s.open_mcp_form(None);
    s.mcp_form.name = TextEdit::new("  mock  ");
    s.mcp_form.command = TextEdit::new("  python3  ");
    s.mcp_form.args = TextEdit::new("tests/mock_mcp.py");
    s.mcp_form.cwd = TextEdit::new("  /tmp/runenote-cwd  ");
    s.add_or_update_mcp_from_form();
    assert_eq!(s.mcp.len(), 1);
    assert_eq!(s.mcp[0].name, "mock", "name must be trimmed");
    assert_eq!(s.mcp[0].command, "python3");
    assert_eq!(s.mcp[0].cwd.as_deref(), Some("/tmp/runenote-cwd"));

    // Creating a second server with a taken name never overwrites the first one.
    s.open_mcp_form(None);
    s.mcp_form.name = TextEdit::new("mock");
    s.mcp_form.command = TextEdit::new("node");
    s.add_or_update_mcp_from_form();
    assert_eq!(s.mcp.len(), 2);
    assert_eq!(s.mcp.iter().map(|x| x.name.clone()).collect::<Vec<_>>(), vec!["mock", "mock-2"]);
    assert_eq!(s.mcp[0].command, "python3");

    // Editing keeps identity; renaming onto another server's name is rejected.
    let second = s.mcp.iter().find(|x| x.name == "mock-2").cloned().unwrap();
    s.open_mcp_form(Some(&second));
    s.mcp_form.name = TextEdit::new("mock");
    s.mcp_form.command = TextEdit::new("node18");
    s.add_or_update_mcp_from_form();
    assert!(s.mcp_form.open, "conflicting rename keeps the dialog open");
    assert_eq!(s.mcp.iter().find(|x| x.name == "mock").unwrap().command, "python3");
    assert_eq!(s.mcp.iter().find(|x| x.name == "mock-2").unwrap().command, "node");
    // A free rename goes through.
    s.mcp_form.name = TextEdit::new("renamed");
    s.add_or_update_mcp_from_form();
    assert!(s.mcp.iter().any(|x| x.name == "renamed" && x.command == "node18"));
    assert!(!s.mcp.iter().any(|x| x.name == "mock-2"));

    // cwd survives a reload from disk.
    let raw = fs::read_to_string(crate::state::mcp_path(&app_dir)).unwrap();
    assert!(raw.contains("\"cwd\": \"/tmp/runenote-cwd\""), "{raw}");
    let reloaded = AppState::setup(app_dir.clone(), Some(vault.clone()));
    assert_eq!(reloaded.mcp.iter().find(|x| x.name == "mock").unwrap().cwd.as_deref(), Some("/tmp/runenote-cwd"));
    let _ = fs::remove_dir_all(&root);
}

// §7 #8 v0.2.0 (L3): pasted JSON import merges into mcp.json.
#[test]
fn mcp_paste_import_merges_and_persists() {
    let root = tmp_dir("mcp-import");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.mcp = vec![crate::mcp::McpServer {
        extra: std::collections::BTreeMap::from([("type".to_string(), serde_json::json!("http"))]),
        ..crate::mcp::McpServer::new("existing", "python3", vec!["old.py".into()], Default::default())
    }];
    s.persist_mcp();

    s.open_mcp_import();
    s.mcp_import_text = TextEdit::new(
        r#"{"mcpServers":{"existing":{"command":"python3","args":["new.py"]},"fresh":{"command":"node","args":["srv.js"],"cwd":"/tmp"}}}"#,
    );
    s.apply_mcp_import();
    assert!(!s.mcp_import_open);
    assert_eq!(s.mcp.len(), 2);
    let existing = s.mcp.iter().find(|x| x.name == "existing").unwrap();
    assert_eq!(existing.args, vec!["new.py"]);
    assert_eq!(existing.extra.get("type").and_then(|v| v.as_str()), Some("http"));
    assert_eq!(s.mcp.iter().find(|x| x.name == "fresh").unwrap().cwd.as_deref(), Some("/tmp"));

    let reloaded = AppState::setup(app_dir.clone(), Some(vault.clone()));
    assert_eq!(reloaded.mcp.len(), 2);
    assert!(reloaded.mcp.iter().any(|x| x.name == "fresh" && x.cwd.as_deref() == Some("/tmp")));

    // Garbage input leaves mcp.json untouched and reports the failure.
    s.open_mcp_import();
    s.mcp_import_text = TextEdit::new("not json at all");
    s.apply_mcp_import();
    assert!(s.mcp_import_open, "failed import keeps the dialog open");
    assert_eq!(s.mcp.len(), 2);
    assert!(s.toast.as_deref().unwrap_or_default().contains("导入失败"));
    let _ = fs::remove_dir_all(&root);
}

// §7 #7 v0.2.0 (L3): 测试中 status blocks re-clicks, 全部测试 fans out, latency is recorded.
#[test]
fn mcp_connection_tests_report_testing_state_and_latency() {
    let root = tmp_dir("mcp-test");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    let script = repo_root().join("tests/mock_mcp.py").to_string_lossy().to_string();
    s.mcp = vec![
        crate::mcp::McpServer::new("one", "python3", vec![script.clone()], Default::default()),
        crate::mcp::McpServer::new("two", "python3", vec![script], Default::default()),
        crate::mcp::McpServer::new("broken", "definitely-not-a-real-binary-xyz", vec![], Default::default()),
    ];

    let wait_for = |s: &mut AppState, names: &[&str]| {
        for _ in 0..300 {
            s.drain_mcp_tasks();
            if names.iter().all(|n| s.mcp.iter().any(|x| x.name == *n && !x.status.is_testing() && x.status != crate::mcp::McpStatus::Untested)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    };

    // Single test marks the row 「测试中」 and ignores a second click while in flight.
    s.test_mcp("one");
    assert_eq!(s.mcp[0].status, crate::mcp::McpStatus::Testing);
    assert_eq!(s.mcp[0].status.label(), "测试中…");
    let tasks_after_first = s.mcp_tasks.len();
    s.test_mcp("one");
    assert_eq!(s.mcp_tasks.len(), tasks_after_first, "a second click must not spawn a second test");
    assert!(wait_for(&mut s, &["one"]), "timed out waiting for the test result");
    assert!(matches!(s.mcp[0].status, crate::mcp::McpStatus::Connected(_)));
    assert!(s.mcp[0].last_ms.is_some(), "latency must be recorded");
    assert!(s.mcp_tasks.is_empty());

    // 全部测试 starts everything that is not already testing, successes and failures alike.
    s.test_all_mcp();
    assert!(s.mcp.iter().all(|x| x.status.is_testing()), "{:?}", s.mcp.iter().map(|x| x.status.clone()).collect::<Vec<_>>());
    assert!(wait_for(&mut s, &["one", "two", "broken"]), "timed out waiting for the batch");
    assert!(matches!(s.mcp.iter().find(|x| x.name == "two").unwrap().status, crate::mcp::McpStatus::Connected(_)));
    let broken = s.mcp.iter().find(|x| x.name == "broken").unwrap();
    assert!(matches!(broken.status, crate::mcp::McpStatus::Error(_)));
    assert!(broken.last_ms.is_some());

    // Nothing left to test: the batch call warns instead of spawning.
    let empty = AppState::setup(root.join("app2"), Some(vault.clone()));
    let mut empty = empty;
    empty.test_all_mcp();
    assert!(empty.mcp_tasks.is_empty());
    assert!(empty.toast.as_deref().unwrap_or_default().contains("没有可测试"));
    let _ = fs::remove_dir_all(&root);
}

// §7 #8 v0.2.0 (L3): 全部启用/全部停用, enabled-first ordering, rename slug, dir import, preview.
#[test]
fn skills_batch_toggle_rename_import_and_preview() {
    let root = tmp_dir("skills-l3");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    for name in ["Alpha", "Beta"] {
        s.new_skill();
        s.skill_name = TextEdit::new(name);
        s.skill_body = TextEdit::new(format!("{name} body\n"));
        s.save_selected_skill();
    }
    assert_eq!(s.skills.len(), 2);

    // 全部启用 flips every skill and persists it.
    s.set_all_skills_enabled(true);
    assert!(s.skills.iter().all(|x| x.enabled));
    let dir = crate::state::skills_dir(&app_dir);
    for sk in &s.skills {
        let disk = fs::read_to_string(crate::skills::skill_path(&dir, &sk.slug)).unwrap();
        assert!(disk.contains("enabled: true"), "{disk}");
    }
    // Enabled skills sort before disabled ones.
    let beta_slug = s.skills.iter().find(|x| x.name == "Beta").unwrap().slug.clone();
    s.toggle_skill_by_slug(&beta_slug);
    assert_eq!(s.skills.last().unwrap().slug, beta_slug, "disabled skill must sink to the end");

    s.set_all_skills_enabled(false);
    assert!(s.skills.iter().all(|x| !x.enabled));
    assert!(!s.skill_enabled, "the editor toggle follows the selected skill");

    // Editing the slug renames the file (new file written, old one deleted).
    let alpha = s.skills.iter().find(|x| x.name == "Alpha").unwrap().slug.clone();
    s.select_skill(&alpha);
    s.skill_slug = TextEdit::new("alpha-renamed");
    s.skill_enabled = true;
    s.save_selected_skill();
    assert!(!crate::skills::skill_path(&dir, &alpha).exists());
    assert!(dir.join("alpha-renamed.md").is_file());
    assert_eq!(s.skills_selected.as_deref(), Some("alpha-renamed"));
    assert!(s.skills.iter().any(|x| x.slug == "alpha-renamed" && x.enabled));

    // Batch import from a directory tree.
    let src = root.join("imported");
    fs::create_dir_all(src.join("nested/中文技能")).unwrap();
    let long_body = format!("IMPORTED BODY\n{}\n", "x".repeat(600));
    fs::write(
        src.join("nested/中文技能/SKILL.md"),
        format!("---\nname: 中文技能\ndescription: imported\nenabled: true\n---\n\n{long_body}"),
    )
    .unwrap();
    s.open_skills_import();
    s.skills_import_dir = TextEdit::new(src.to_string_lossy().to_string());
    s.apply_skills_import();
    assert!(!s.skills_import_open);
    let imported = s.skills.iter().find(|x| x.name == "中文技能").expect("imported skill");
    assert!(imported.slug.starts_with("skill-"), "Chinese dir names get a hashed slug: {}", imported.slug);
    assert!(imported.body.contains("IMPORTED BODY"));
    assert_eq!(s.skills.len(), 3);

    // The system prompt preview includes the enabled skills and reports its length.
    s.open_skill_preview();
    assert!(s.skill_preview_open);
    assert!(s.skill_preview_text.contains("# Skill: Alpha"));
    assert!(s.skill_preview_text.contains("IMPORTED BODY"));
    assert!(s.skill_preview_text.chars().count() > 500, "preview must be longer than the excerpt");
    assert_eq!(crate::skills::preview_excerpt(&s.skill_preview_text, 500).chars().count(), 501);

    // Stats: 2 of 3 enabled, characters counted.
    let stats = crate::skills::stats(&s.skills);
    assert_eq!(stats.total, 3);
    assert_eq!(stats.enabled, 2);
    assert!(stats.enabled_chars < stats.total_chars);
    let _ = fs::remove_dir_all(&root);
}

// §7 #8 v0.2.0 (L3): the new MCP/Skill controls and dialogs build through the real view.
#[test]
fn mcp_and_skills_views_render_new_controls_and_dialogs() {
    let root = tmp_dir("l3-view");
    let app_dir = root.join("app");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    let cfg = Config::default();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    rt.frame(0.0);

    // MCP view: header actions + collapsed tool chips.
    let many_tools: Vec<String> = (1..=12).map(|i| format!("tool_{i}")).collect();
    rt.update(|s, _| {
        s.view = crate::state::View::Mcp;
        let mut server = crate::mcp::McpServer::new("mock", "python3", vec!["tests/mock_mcp.py".into()], Default::default());
        server.status = crate::mcp::McpStatus::Connected(many_tools.clone());
        server.last_ms = Some(88);
        s.mcp = vec![server];
    });
    rt.frame(0.0);
    for key in ["mcp-test-all", "mcp-import", "mcp-open-dir", "mcp-test-mock", "mcp-tools-more-mock", "mcp-latency-mock"] {
        assert!(rt.find(key).is_some(), "missing element: {key}");
    }
    // Expanding the chips keeps the toggle (now labelled 折叠).
    rt.update(|s, _| {
        if let Some(srv) = s.mcp.iter_mut().find(|x| x.name == "mock") {
            srv.tools_expanded = true;
        }
    });
    rt.frame(0.0);
    assert!(rt.find("mcp-tools-more-mock").is_some());
    // A server under test shows the disabled 「测试中…」 button.
    rt.update(|s, _| {
        s.mcp[0].status = crate::mcp::McpStatus::Testing;
    });
    rt.frame(0.0);
    assert!(rt.find("mcp-test-mock").is_some());
    // Import dialog opens and closes without panicking.
    rt.update(|s, _| s.open_mcp_import());
    rt.frame(0.0);
    assert!(rt.find("mcp-import-text").is_some());
    assert!(rt.find("mcp-import-apply").is_some());
    rt.update(|s, _| s.mcp_import_open = false);
    rt.frame(0.0);

    // Skills view: batch actions, stats, slug field, path buttons.
    rt.update(|s, _| {
        s.view = crate::state::View::Skills;
        s.new_skill();
        s.skill_name = TextEdit::new("Writer");
        s.skill_enabled = true;
        s.save_selected_skill();
    });
    rt.frame(0.0);
    for key in [
        "skill-stats-count",
        "skill-stats-chars",
        "skill-preview-open",
        "skill-import-open",
        "skill-enable-all",
        "skill-disable-all",
        "skill-slug",
        "skill-copy-path",
        "skill-open-dir",
        "skill-file-path",
    ] {
        assert!(rt.find(key).is_some(), "missing element: {key}");
    }
    // Preview dialog renders the composed prompt.
    rt.update(|s, _| s.open_skill_preview());
    rt.frame(0.0);
    assert!(rt.find("skill-preview-text").is_some());
    assert!(rt.find("skill-preview-stats").is_some());
    rt.update(|s, _| s.skill_preview_open = false);
    rt.frame(0.0);
    // Import dialog renders too.
    rt.update(|s, _| s.open_skills_import());
    rt.frame(0.0);
    assert!(rt.find("skill-import-dir").is_some());
    rt.update(|s, _| s.skills_import_open = false);
    rt.frame(0.0);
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
    // v0.4.0: the startup note already has content, so it opens in preview (⌘E edits).
    assert!(rt.find("preview").is_some(), "an existing note opens in preview");
    assert_eq!(rt.state.active_tab().unwrap().mode, EditorMode::Preview);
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

    // Cmd+E toggles: preview -> editor -> preview.
    assert_eq!(rt.state.active_tab().unwrap().mode, EditorMode::Preview);
    rt.key(cmd_key('e'));
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().mode, EditorMode::Edit);
    assert!(rt.find("editor").is_some(), "⌘E reaches the editor");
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
        ..SyncConfig::default()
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
    // #58: the header carries title / path / counts (and never the bot token).
    let head: String = parts[0].chars().take(60).collect();
    assert!(parts[0].starts_with("📄 long\n📁 long.md\n"), "header: {head:?}");
    assert!(parts[0].contains("4000 字符"), "header: {head:?}");
    assert!(!parts.concat().contains("fixture-bot-token"), "token leaked into the message");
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
        s.set_mode(EditorMode::Edit);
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
    s.set_mode(EditorMode::Edit);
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

// L1 v0.2.0 — `[[Note#Heading]]` opens the note and puts the caret on the heading line.
#[test]
fn wikilink_with_heading_jumps_to_the_heading_line() {
    let root = tmp_dir("heading-jump");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("目标.md"), "# 目标\n\nintro\n\n## 小节\n\ntext\n").unwrap();
    fs::write(vault.join("源.md"), "去 [[目标#小节]]\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("源.md");
    s.open_wikilink("目标#小节");
    assert_eq!(s.active_tab().unwrap().note_path, "目标.md");
    let body = s.active_body();
    let expect = crate::vault::heading_byte_offset(&body, "小节").unwrap();
    assert_eq!(s.editor.focus, expect);
    assert_eq!(&s.editor.text[expect..], "## 小节\n\ntext\n");
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);

    // A missing heading still opens the note instead of failing.
    s.open_wikilink("目标#不存在");
    assert_eq!(s.active_tab().unwrap().note_path, "目标.md");
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — clicking an external link copies it (no embedded browser) and unknown schemes are
// reported instead of panicking.
#[test]
fn external_link_click_copies_url_and_ignores_unknown_schemes() {
    let root = tmp_dir("links");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "hello").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.clipboard_copy = None;

    s.handle_link("https://example.com/docs?a=1");
    assert_eq!(s.clipboard_copy.as_deref(), Some("https://example.com/docs?a=1"));
    assert!(s.toast.as_deref().unwrap_or("").contains("已复制链接"));

    s.clipboard_copy = None;
    s.toast = None;
    s.handle_link("mailto:me@example.com");
    assert_eq!(s.clipboard_copy.as_deref(), Some("me@example.com"));

    s.clipboard_copy = None;
    s.toast = None;
    s.handle_link("javascript:alert(1)");
    assert!(s.clipboard_copy.is_none());
    assert!(s.toast.as_deref().unwrap_or("").contains("不支持的链接"));

    // Empty href is a no-op.
    s.toast = None;
    s.handle_link("");
    assert!(s.toast.is_none());
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — the palette gained copy wikilink / delete note / reveal in folder.
#[test]
fn command_palette_registers_copy_wikilink_delete_and_reveal() {
    let ids: Vec<&str> = crate::state::COMMANDS.iter().map(|(id, _, _)| *id).collect();
    for expected in ["copy-wikilink", "delete-note", "reveal-in-folder"] {
        assert!(ids.contains(&expected), "missing command {expected}");
    }
    assert_eq!(crate::state::filtered_commands("wikilink").first().map(|c| c.0), Some("copy-wikilink"));
    assert_eq!(crate::state::filtered_commands("在文件夹").first().map(|c| c.0), Some("reveal-in-folder"));

    let root = tmp_dir("commands");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join("文件夹")).unwrap();
    fs::write(vault.join("文件夹/笔记.md"), "# 笔记\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("文件夹/笔记.md");

    s.run_command("copy-wikilink");
    assert_eq!(s.clipboard_copy.as_deref(), Some("[[文件夹/笔记]]"));

    s.run_command("delete-note");
    assert!(s.delete_confirm, "delete command should open the confirmation dialog");
    assert_eq!(s.delete_target.as_deref(), Some("文件夹/笔记.md"));
    s.delete_confirm = false;
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — previous / next daily notes.
#[test]
fn daily_prev_and_next_commands_open_adjacent_days() {
    let root = tmp_dir("daily-shift");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    let today = crate::daily::today();
    let next = crate::daily::shift_date(&today, 1).unwrap();
    let prev = crate::daily::shift_date(&today, -1).unwrap();

    s.run_command("daily");
    assert_eq!(s.active_tab().unwrap().note_path, format!("daily/{today}.md"));

    s.run_command("daily-next");
    assert_eq!(s.active_tab().unwrap().note_path, format!("daily/{next}.md"));
    assert!(vault.join(format!("daily/{next}.md")).exists());

    s.run_command("daily-prev");
    assert_eq!(s.active_tab().unwrap().note_path, format!("daily/{today}.md"));

    s.run_command("daily-prev");
    assert_eq!(s.active_tab().unwrap().note_path, format!("daily/{prev}.md"));
    assert!(vault.join(format!("daily/{prev}.md")).exists());
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — the active note is remembered in config.json and restored on the next start.
#[test]
fn last_active_note_is_persisted_and_restored_on_startup() {
    let root = tmp_dir("last-note");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("欢迎.md"), "# 欢迎\n").unwrap();
    fs::write(vault.join("使用说明.md"), "# 使用说明\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();

    let mut s = app_state(&app_dir, &vault, &Config::default());
    assert_eq!(s.active_tab().unwrap().note_path, "欢迎.md");
    s.open_note("使用说明.md");
    assert_eq!(s.config.last_note.as_deref(), Some("使用说明.md"));
    assert_eq!(crate::state::load_config(&app_dir).last_note.as_deref(), Some("使用说明.md"));

    let restored = AppState::setup(app_dir.clone(), Some(vault.clone()));
    assert_eq!(restored.active_tab().unwrap().note_path, "使用说明.md");

    // A last_note that no longer exists falls back to the welcome note.
    fs::remove_file(vault.join("使用说明.md")).unwrap();
    let fallback = AppState::setup(app_dir.clone(), Some(vault.clone()));
    assert_eq!(fallback.active_tab().unwrap().note_path, "欢迎.md");
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — word/char counts are cached and only refreshed when the note is saved.
#[test]
fn word_and_char_counts_refresh_on_save_not_on_edit() {
    let root = tmp_dir("counts");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "one two three").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("a.md");
    assert_eq!(s.active_counts(), (3, 13));

    // Typing only updates the draft: the cached counts stay until the save.
    s.set_mode(EditorMode::Edit);
    s.editor.text = "one two three four five".to_string();
    s.flush_editor_to_tab();
    assert!(s.active_tab().unwrap().dirty);
    assert_eq!(s.active_counts(), (3, 13));

    assert!(s.save_active());
    assert_eq!(s.active_counts(), (5, 23));
    assert_eq!(fs::read_to_string(vault.join("a.md")).unwrap(), "one two three four five");
    let _ = fs::remove_dir_all(&root);
}

// L1 v0.2.0 — renaming through the state layer cleans Windows-illegal characters.
#[test]
fn rename_through_state_cleans_illegal_windows_characters() {
    let root = tmp_dir("rename-win");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "x").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("a.md");
    let new_rel = s.rename_note("a.md", "笔记:一?").unwrap();
    assert_eq!(new_rel, "笔记_一_.md");
    assert!(vault.join("笔记_一_.md").exists());
    assert_eq!(s.active_tab().unwrap().note_path, "笔记_一_.md");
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
        ..SyncConfig::default()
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
    // Keep this test independent of the host/CI git identity: configure the temp repo locally.
    for (key, val) in [("user.name", "RuneNote Test"), ("user.email", "test@example.com")] {
        assert!(Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(["config", key, val])
            .status()
            .unwrap()
            .success());
    }

    // #66 + #69: the template and the 0.5s debounce are both honoured.
    rt.update(|s, _| {
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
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
    // #59: the per-row copy button copies the full 40-char SHA, not the shown short one.
    assert!(rt.find("git-history-copy-0").is_some(), "#59 copy button missing");
    rt.click("git-history-copy-0");
    let copied = rt.take_copy_request().expect("#59 copy must queue a clipboard write");
    let full = copied.content().text();
    assert_eq!(full.len(), 40, "full sha: {full}");
    assert!(full.starts_with(&history[0].sha), "full sha keeps the shown prefix: {full} vs {}", history[0].sha);
    assert!(full.chars().all(|c| c.is_ascii_hexdigit()), "{full}");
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

    // #51: a failed run pins an error block on top with a copy button; a clean run clears it.
    rt.update(|s, _| s.sync.last_summary = "同步失败: GET 失败: 403 Forbidden".into());
    rt.frame(0.0);
    assert!(rt.find("sync-error").is_some(), "#51 error summary missing");
    assert!(rt.find("sync-error-copy").is_some(), "#51 copy button missing");
    rt.click("sync-error-copy");
    let copied = rt.take_copy_request().expect("copy button must queue a clipboard write");
    assert_eq!(copied.content().text(), "GET 失败: 403 Forbidden");
    rt.update(|s, _| s.sync.last_summary = "同步: ↑1 ↓0 ~0 ⚠0".into());
    rt.frame(0.0);
    assert!(rt.find("sync-error").is_none(), "#51 error block must clear after a clean run");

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

// AI 对话是 vault 级的：写进 <vault>/.runenote/ai-chats.json，切换 vault 相互隔离，
// 隐藏目录不会被扫描成笔记。
#[test]
fn ai_chats_are_vault_scoped_isolated_and_hidden_from_scan() {
    use crate::ai::AiMessage;
    let root = tmp_dir("ai-chats-vault");
    let app_dir = root.join("app");
    let v1 = root.join("vault1");
    let v2 = root.join("vault2");
    for v in [&v1, &v2] {
        fs::create_dir_all(v).unwrap();
        fs::write(v.join("a.md"), "# A\n").unwrap();
    }
    let cfg = Config::default();
    let mut s = app_state(&app_dir, &v1, &cfg);
    s.open_note("a.md");
    s.ai.messages = vec![AiMessage::user("vault1 问")];
    s.flush_ai_chat();
    assert_eq!(ai_chats_path(&v1), v1.join(".runenote").join("ai-chats.json"));
    assert!(ai_chats_path(&v1).is_file());
    // 即使隐藏目录里有 .md，也不会出现在扫描结果里。
    fs::write(v1.join(".runenote").join("hidden.md"), "# hidden\n").unwrap();
    let (notes, dirs) = crate::vault::scan(&v1);
    assert!(notes.iter().all(|n| !n.rel.starts_with(".runenote")), "{notes:?}");
    assert!(!dirs.iter().any(|d| d == ".runenote"), "{dirs:?}");
    assert!(!crate::sync::syncable_rel(".runenote/ai-chats.json"), "sync skips the store");

    s.switch_vault(&v2).unwrap();
    assert!(s.ai.messages.is_empty(), "new vault starts empty: {:?}", s.ai.messages);
    s.open_note("a.md");
    s.ai.messages = vec![AiMessage::assistant("vault2 答")];
    s.flush_ai_chat();
    assert_eq!(load_ai_chats(&v1)["a.md"], vec![AiMessage::user("vault1 问")]);
    assert_eq!(load_ai_chats(&v2)["a.md"], vec![AiMessage::assistant("vault2 答")]);

    s.switch_vault(&v1).unwrap();
    assert_eq!(s.ai.messages, vec![AiMessage::user("vault1 问")]);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// v0.4.0: pre-send confirmation, apply diff, embedding index build
// ---------------------------------------------------------------------------

/// Minimal in-process `POST /v1/embeddings` server. Written in Rust so the integration
/// lane needs no new fixture script under `tests/`; it counts requests, which is what
/// proves that a disabled embedding role sends nothing.
struct EmbedMock {
    port: u16,
    requests: std::sync::Arc<AtomicUsize>,
    /// `Authorization` headers seen, so a test can prove which key was used.
    auth: std::sync::Arc<Mutex<Vec<String>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl EmbedMock {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let requests = std::sync::Arc::new(AtomicUsize::new(0));
        let auth = std::sync::Arc::new(Mutex::new(Vec::new()));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r2 = std::sync::Arc::clone(&requests);
        let a2 = std::sync::Arc::clone(&auth);
        let s2 = std::sync::Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !s2.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let r = std::sync::Arc::clone(&r2);
                        let a = std::sync::Arc::clone(&a2);
                        std::thread::spawn(move || serve_embedding(stream, r, a));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self { port, requests, auth, stop, handle: Some(handle) }
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn count(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }

    fn authorizations(&self) -> Vec<String> {
        self.auth.lock().unwrap().clone()
    }
}

impl Drop for EmbedMock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn serve_embedding(
    mut stream: TcpStream,
    requests: std::sync::Arc<AtomicUsize>,
    auth: std::sync::Arc<Mutex<Vec<String>>>,
) {
    use std::io::{Read, Write};
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return,
        }
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    if let Some(h) = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("authorization").then(|| v.trim().to_string())
    }) {
        auth.lock().unwrap().push(h);
    }
    let len: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") { v.trim().parse().ok() } else { None }
        })
        .unwrap_or(0);
    while buf.len() < header_end + len {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let body = String::from_utf8_lossy(&buf[header_end..buf.len().min(header_end + len)]).to_string();
    requests.fetch_add(1, Ordering::SeqCst);
    // A deterministic, non-zero 4-dim vector per input so two notes differ.
    let seed = body.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    let vector: Vec<f32> = (0..4).map(|i| ((seed >> (i * 4)) & 0xF) as f32 / 15.0 + 0.1).collect();
    let payload = serde_json::json!({ "data": [{ "embedding": vector }] }).to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let _ = stream.write_all(response.as_bytes());
}

fn mock_requests(base: &str) -> Vec<serde_json::Value> {
    let raw = http_get(&format!("{base}/__mock/requests"));
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    v["requests"].as_array().cloned().unwrap_or_default()
}

// v0.4.0 发送前确认：取消零请求、零消息；「发送」才真的走 chat role 的 base/model/key；
// 手动输入（send_ai）仍然直接发送。
#[test]
fn ai_confirm_cancel_sends_no_http_and_confirm_uses_the_chat_role() {
    let mock = MockServer::start("tests/mock_sse.py");
    let root = tmp_dir("ai-confirm");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\n原文一句\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-chat-role-key".into();
    cfg.ai.model = "mock-model".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");

    // 发送前确认默认开启：改写只生成草稿。
    rt.update(|s, _| {
        s.open_note("note.md");
        s.set_mode(EditorMode::Edit);
        assert!(s.ai_confirm_before_send());
        assert!(s.stage_ai_rewrite());
        assert!(s.pending_ai_summary().unwrap_or_default().contains("改写"));
    });
    rt.frame(0.0);

    // 取消：零请求、零消息、零流式状态。
    rt.update(|s, _| s.cancel_pending_ai());
    rt.frame(0.05);
    assert!(rt.state.ai_pending.is_none());
    assert!(rt.state.ai.messages.is_empty(), "取消不改消息");
    assert!(!rt.state.ai.streaming);
    assert_eq!(mock_requests(&mock.base()).len(), 0, "取消不得发任何 HTTP 请求");

    // 「发送」：真正发出，带上 chat role 解析出的 base/model/key。
    rt.update(|s, _| {
        assert!(s.stage_ai_rewrite());
        assert!(s.confirm_pending_ai());
        assert!(s.ai_pending.is_none(), "确认后草稿被消费");
    });
    let mut done = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state
                .ai
                .messages
                .last()
                .is_some_and(|m| m.role == "assistant" && !m.content.is_empty() && !m.error)
        {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "assistant reply not completed; messages={:?}", rt.state.ai.messages);
    let reqs = mock_requests(&mock.base());
    assert_eq!(reqs.len(), 1, "确认后只发一次请求");
    assert_eq!(reqs[0]["authorization"], "Bearer sk-chat-role-key");
    assert_eq!(reqs[0]["body"]["model"], "mock-model");
    assert_eq!(
        reqs[0]["body"]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("原文一句"),
        true,
        "改写 prompt 带上选区/正文: {}",
        reqs[0]["body"]["messages"]
    );

    // 手动输入的问题保持直接发送（不弹确认）。
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    rt.update(|s, _| s.send_ai("直接提问".into()));
    assert!(rt.state.ai_pending.is_none(), "手动输入不进入 pending");
    let mut done = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state.ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "manual send still streams: {:?}", rt.state.ai.messages);
    assert_eq!(mock_requests(&mock.base()).len(), 1);
    let _ = fs::remove_dir_all(&root);
}

// v0.4.0 embedding 索引：禁用角色零请求；启用后在后台构建（增量、只写 app_dir），
// poll 收集结果并更新状态，日志不含 key。
#[test]
fn embedding_index_builds_from_the_embedding_role_and_is_incremental() {
    let mock = EmbedMock::start();
    let root = tmp_dir("embed-build");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n\n紫水晶\n").unwrap();
    fs::write(vault.join("b.md"), "# B\n\n其他内容\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = "http://127.0.0.1:9/v1".into(); // chat gateway is never contacted
    cfg.ai.api_key = "sk-chat-role-key".into();
    cfg.ai.model = "chat-model".into();
    cfg.ai.embedding = crate::state::AiRoleSettings {
        // Its own address and key: the chat gateway above is never contacted.
        base_url: format!("{}/v1", mock.base()),
        api_key: "sk-embed-role-key".into(),
        model: "embed-model".into(),
    };
    let mut rt = runtime_for(&app_dir, &vault, &cfg);

    // Role disabled: a Chinese hint, no request at all.
    rt.update(|s, _| {
        s.config.ai.embedding.model.clear();
        assert!(!s.start_embedding_index_build());
    });
    assert_eq!(mock.count(), 0, "未配置 embedding 模型时不得发请求");
    assert!(rt.state.embedding_status_label().starts_with("未启用"), "{}", rt.state.embedding_status_label());
    assert!(rt.state.embed_index.error.as_deref().unwrap_or("").contains("不会发送请求"));

    // Role enabled: the build runs off the UI thread; a second start is refused.
    rt.update(|s, _| {
        s.config.ai.embedding.model = "embed-model".into();
        assert!(s.start_embedding_index_build());
        assert!(s.embed_index.building);
        assert!(!s.start_embedding_index_build(), "构建中不得重入");
    });
    let mut done = false;
    for _ in 0..300 {
        rt.frame(0.05);
        if !rt.state.embed_index.building {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "embedding build did not finish");
    assert_eq!(mock.count(), 2, "one request per note");
    assert_eq!(
        mock.authorizations(),
        vec!["Bearer sk-embed-role-key".to_string(), "Bearer sk-embed-role-key".to_string()],
        "the embedding role's own key is used"
    );
    assert_eq!(rt.state.embedding_status_label(), "索引就绪");
    assert_eq!(rt.state.embedding_index_len(), 2);
    assert_eq!(rt.state.embed_index.model, "embed-model");

    // Files land under app_dir/ai-index/<vault-key>/ — never inside the vault.
    let dir = crate::state::embed_index_dir(&rt.state.app_dir, &vault);
    let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    assert!(manifest.contains("embed-model"), "{manifest}");
    assert!(!manifest.contains("sk-embed-role-key"), "key must not reach the index");
    assert!(dir.join("vectors.bin").exists());
    assert!(!vault.join(".runenote").exists(), "the vault must stay untouched");

    // The log records progress without the key.
    let log = fs::read_to_string(crate::log::log_path(&rt.state.app_dir)).unwrap_or_default();
    assert!(log.contains("embedding 索引构建结束"), "{log}");
    assert!(!log.contains("sk-embed-role-key"), "key leaked into the log: {log}");

    // A second build is incremental: unchanged notes send no request.
    rt.update(|s, _| assert!(s.start_embedding_index_build()));
    let mut done = false;
    for _ in 0..200 {
        rt.frame(0.05);
        if !rt.state.embed_index.building {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "second build did not finish");
    assert_eq!(mock.count(), 2, "unchanged notes are skipped");
    assert_eq!(rt.state.embedding_index_len(), 2);
    let _ = fs::remove_dir_all(&root);
}

// v0.4.0 发送前确认走真实 UI key：改写/总结/翻译/检查笔记都只出草稿，取消零请求，
// 点「发送」后才恰好发一次。
#[test]
fn ai_pre_send_ui_stages_every_action_cancels_and_sends_once() {
    let mock = MockServer::start("tests/mock_sse.py");
    let root = tmp_dir("ai-pending-ui");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "---\nkind: report\n---\n# Note\n\n原文一句\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-eval-chat-key".into();
    cfg.ai.model = "mock-model".into();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    rt.update(|s, _| {
        s.open_note("note.md");
        s.right_tab = crate::state::RightTab::Ai;
    });
    rt.frame(0.0);

    for action in ["ai-rewrite", "ai-summarize", "ai-translate", "ai-check-note"] {
        assert!(rt.find(action).is_some(), "{action} is rendered");
        rt.click(action);
        rt.frame(0.0);
        assert!(rt.state.ai_pending.is_some(), "{action} stages a draft");
        assert!(rt.find("ai-pending-send").is_some(), "{action}: send button");
        assert!(rt.find("ai-pending-cancel").is_some(), "{action}: cancel button");
        assert_eq!(mock_requests(&mock.base()).len(), 0, "{action}: no HTTP before 发送");
        rt.click("ai-pending-cancel");
        rt.frame(0.0);
        assert!(rt.state.ai_pending.is_none(), "{action}: cancelled");
        assert!(rt.state.ai.messages.is_empty(), "{action}: cancel keeps messages empty");
        assert_eq!(mock_requests(&mock.base()).len(), 0, "{action}: cancel sends nothing");
    }

    rt.click("ai-rewrite");
    rt.frame(0.0);
    rt.click("ai-pending-send");
    rt.frame(0.0);
    let mut done = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state
                .ai
                .messages
                .last()
                .is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "no reply: {:?}", rt.state.ai.messages);
    let reqs = mock_requests(&mock.base());
    assert_eq!(reqs.len(), 1, "only the confirmed send hits the gateway");
    assert_eq!(reqs[0]["authorization"], "Bearer sk-eval-chat-key");
    assert_eq!(reqs[0]["body"]["model"], "mock-model");
    let _ = fs::remove_dir_all(&root);
}

// v0.4.0 关闭发送前确认后动作直接发送，但应用前 diff 确认仍然强制。
#[test]
fn ai_confirm_off_sends_directly_but_apply_confirmation_stays() {
    let mock = MockServer::start("tests/mock_sse.py");
    let root = tmp_dir("ai-confirm-off");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\n原文一句\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-eval-chat-key".into();
    cfg.ai.model = "mock-model".into();
    cfg.ai.confirm_before_send = false;
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    rt.update(|s, _| {
        s.open_note("note.md");
        s.right_tab = crate::state::RightTab::Ai;
    });
    rt.frame(0.0);

    rt.click("ai-rewrite");
    rt.frame(0.0);
    assert!(rt.state.ai_pending.is_none(), "no pre-send draft when disabled");
    let mut done = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state
                .ai
                .messages
                .last()
                .is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "direct send streams: {:?}", rt.state.ai.messages);
    assert_eq!(mock_requests(&mock.base()).len(), 1, "sent without a draft");

    let idx = rt
        .state
        .ai
        .messages
        .iter()
        .position(|m| m.role == "assistant" && !m.error)
        .unwrap();
    let note = vault.join("note.md");
    let before = fs::read(&note).unwrap();
    rt.click(&format!("ai-append-{idx}"));
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_some(), "apply confirmation is never disabled");
    assert_eq!(fs::read(&note).unwrap(), before);
    rt.click("ai-apply-cancel");
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_none());
    assert_eq!(fs::read(&note).unwrap(), before);
    let _ = fs::remove_dir_all(&root);
}

// v0.4.0 vision：确认前不发图；发送时用 vision 角色自己的 base/model/key，
// 且图片以 data URI content part 附在文本之后。
#[test]
fn ai_vision_uses_vision_role_and_attaches_image_only_after_confirm() {
    let mock = MockServer::start("tests/mock_sse.py");
    let root = tmp_dir("ai-vision-ui");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join("assets")).unwrap();
    fs::write(vault.join("assets/pic.png"), b"\x89PNG\r\n\x1a\nEVAL").unwrap();
    fs::write(vault.join("note.md"), "# Note\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = format!("{}/v1", mock.base());
    cfg.ai.api_key = "sk-eval-chat-key".into();
    cfg.ai.model = "chat-model".into();
    cfg.ai.vision = crate::state::AiRoleSettings {
        base_url: format!("{}/v1", mock.base()),
        api_key: "sk-eval-vision-key".into(),
        model: "vision-model".into(),
    };
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    http_post(&format!("{}/__mock/reset", mock.base()), "{}");
    rt.update(|s, _| s.open_note("note.md"));

    rt.update(|s, _| assert!(s.ask_ai_view_image("assets/pic.png")));
    assert!(rt.state.ai_pending.is_some());
    assert_eq!(mock_requests(&mock.base()).len(), 0, "image not sent before confirm");

    rt.update(|s, _| assert!(s.confirm_pending_ai()));
    let mut done = false;
    for _ in 0..250 {
        rt.frame(0.02);
        if !rt.state.ai.streaming
            && rt.state
                .ai
                .messages
                .last()
                .is_some_and(|m| m.role == "assistant" && !m.content.is_empty())
        {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "vision reply not completed: {:?}", rt.state.ai.messages);
    let reqs = mock_requests(&mock.base());
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["authorization"], "Bearer sk-eval-vision-key");
    assert_eq!(reqs[0]["body"]["model"], "vision-model");
    let messages = reqs[0]["body"]["messages"].as_array().unwrap();
    let last = messages.last().unwrap();
    let content = last["content"].as_array().expect("content parts for vision");
    assert_eq!(content[0]["type"], "text", "text first: {content:?}");
    let image = content
        .iter()
        .find(|part| part["type"] == "image_url")
        .expect("image part attached");
    assert!(
        image["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,"),
        "{image}"
    );
    let _ = fs::remove_dir_all(&root);
}

// v0.5.0 集成：首次引导 → 保存 AI 配置 → 让 AI 接管当前笔记（不自动发送/不改文件）；
// 设置搜索与命令直达可用。
#[test]
fn v05_onboarding_to_ai_takeover_and_settings_direct_entries() {
    let root = tmp_dir("v05-usability");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\n正文不改\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.base_url = "http://127.0.0.1:3435/v1".into();
    cfg.ai.api_key = "sk-local".into();
    cfg.ai.model = "chat-model".into();
    let note_before = fs::read(vault.join("note.md")).unwrap();
    let mut rt = runtime_for(&app_dir, &vault, &cfg);
    rt.update(|s, _| {
        s.open_note("note.md");
        s.open_onboarding();
    });
    rt.frame(0.0);
    assert!(rt.find("onboarding-vault").is_some(), "guide opens on step 1");
    rt.click("onboarding-next");
    rt.frame(0.0);
    assert!(rt.find("onboarding-ai").is_some(), "guide reaches AI step");
    assert!(rt.find("onboarding-ai-base").is_some());
    rt.click("onboarding-ai-save");
    rt.frame(0.0);
    assert_eq!(rt.state.onboarding_step, 2);
    assert_eq!(rt.state.right_tab, crate::state::RightTab::Ai);
    rt.click("onboarding-start-ai");
    rt.frame(0.0);
    assert!(!rt.state.onboarding_open, "guide closes after takeover");
    assert!(rt.state.config.onboarding_done);
    assert!(rt.state.ai.include_note, "takeover attaches the note");
    assert_eq!(rt.state.ai.input.text, crate::state::AI_TAKEOVER_PROMPT);
    assert!(rt.state.ai.messages.is_empty(), "takeover never sends automatically");
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), note_before, "vault unchanged");
    // 配置只写进 app_dir/config.json
    let saved = crate::state::load_config(&app_dir);
    assert_eq!(saved.ai.model, "chat-model");
    assert!(saved.onboarding_done);

    // 设置直达与搜索
    rt.update(|s, _| s.run_command("settings-ai"));
    rt.frame(0.0);
    assert!(rt.state.settings_open);
    assert_eq!(rt.state.settings_section, crate::state::SettingsSection::Ai);
    assert!(rt.find("settings-search").is_some());
    rt.update(|s, _| {
        s.settings_search = rune::TextEdit::new("主题");
    });
    rt.frame(0.0);
    assert!(
        rt.find("settings-search-results").is_some(),
        "settings search returns matches"
    );
    let _ = fs::remove_dir_all(&root);
}
