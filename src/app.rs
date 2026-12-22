//! Application wiring: init, scenes, poll loop and keyboard shortcuts.

use std::path::PathBuf;

use rune::{AppSpec, Key, KeyEvent, TextEdit, Tx};

use crate::ai::AiMessage;
use crate::mcp::McpStatus;
use crate::notify::NotifyEvent;
use crate::state::{
    AiState, AppState, EDITOR_FONT_SIZE_STEP, EditorMode, RightTab, SearchMode, SettingsSection,
    ThemePref, View,
};
use crate::view;

pub const SCENES: &[(&str, fn(&mut AppState))] = &[
    ("home", scene_home),
    ("preview", scene_preview),
    ("light", scene_light),
    ("palette", scene_palette),
    ("settings", scene_settings),
    ("ai", scene_ai),
    ("mcp", scene_mcp),
    ("skills", scene_skills),
    ("sync-settings", scene_sync_settings),
    ("search", scene_search),
    ("daily", scene_daily),
    ("keys-help", scene_keys_help),
    ("focus-mode", scene_focus_mode),
    ("search-empty", scene_search_empty),
    ("plugins", scene_plugins),
];

pub fn spec() -> AppSpec<AppState> {
    // Saved content size for the first frame; headless snapshots stay deterministic.
    let size = if headless_scene_run() {
        crate::state::WINDOW_DEFAULT_SIZE
    } else {
        crate::state::load_config(&crate::state::app_dir())
            .window
            .size_or(crate::state::WINDOW_MIN_SIZE, None)
    };
    AppSpec {
        scenes: SCENES,
        min_size: Some(crate::state::WINDOW_MIN_SIZE),
        // The preview image cache decodes off-thread; this waker repaints when a
        // picture is ready. Headless runs never call setup and keep a no-op waker.
        setup: Some(|s: &mut AppState, waker: rune::Waker| s.install_image_waker(waker)),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("RuneNote", size, init, view::view)
    }
}

/// Connected display work areas in logical points (primary first): the space
/// [`rune::WindowPlacement::logical_position`] and `WindowHandle::set_logical_position` use.
pub fn logical_work_areas() -> Vec<[f32; 4]> {
    let displays = rune::displays();
    let mut areas: Vec<[f32; 4]> = displays
        .iter()
        .map(|d| {
            let ((x, y), (w, h)) = d.work_area();
            let scale = if d.scale.is_finite() && d.scale > 0.0 { d.scale as f32 } else { 1.0 };
            [x as f32 / scale, y as f32 / scale, w as f32 / scale, h as f32 / scale]
        })
        .collect();
    if let Some(i) = displays.iter().position(|d| d.primary) {
        areas.swap(0, i);
    }
    areas
}

/// Saved window origin, applied before the first frame so an on-screen window does not jump.
pub fn saved_window_position() -> Option<(f32, f32)> {
    crate::state::load_config(&crate::state::app_dir()).window.position()
}

/// #42: restore the saved frame, clamped to the connected displays' work areas.
pub fn restore_window(handle: &rune::WindowHandle) {
    let cfg = crate::state::load_config(&crate::state::app_dir());
    let areas = logical_work_areas();
    let max = areas.first().map(|a| (a[2], a[3]));
    let size = cfg.window.size_or(crate::state::WINDOW_MIN_SIZE, max);
    handle.resize_instant(size);
    if let Some([x, y, _, _]) = cfg.window.clamped_frame(crate::state::WINDOW_MIN_SIZE, &areas) {
        handle.set_logical_position((f64::from(x), f64::from(y)));
    }
}

/// #42: keep the latest normal placement in memory; `poll` persists it after a short
/// debounce. Maximized / full-screen / minimized frames must not overwrite the restore frame.
pub fn on_placement(s: &mut AppState, placement: rune::WindowPlacement, tx: &mut Tx) -> bool {
    if placement.maximized || placement.full_screen || placement.minimized {
        return false;
    }
    let (x, y) = placement.logical_position();
    let (w, h) = placement.logical_content_size();
    if s.config.window.record_frame([x as f32, y as f32, w, h]) {
        s.window_save_at = Some(f64::NEG_INFINITY);
        tx.wake_after(std::time::Duration::from_millis(1200));
    }
    false
}

pub fn init() -> AppState {
    let args = rune::extra_args();
    let mut vault: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--vault" && i + 1 < args.len() {
            vault = Some(PathBuf::from(&args[i + 1]));
            i += 1;
        } else if let Some(rest) = a.strip_prefix("--vault=") {
            vault = Some(PathBuf::from(rest));
        }
        i += 1;
    }
    if vault.is_none() {
        if let Ok(v) = std::env::var("RUNENOTE_VAULT") {
            if !v.trim().is_empty() {
                vault = Some(PathBuf::from(v));
            }
        }
    }
    let app_dir = crate::state::app_dir();
    // #71: the GUI builds the shell only and scans from `poll` once the first frame is up.
    // Headless scene renders scan right away so snapshots stay deterministic.
    let headless = headless_scene_run();
    let mut state = if headless {
        AppState::setup(app_dir.clone(), vault)
    } else {
        AppState::setup_shell(app_dir.clone(), vault)
    };
    // #90: tell the user about a crash from the previous run, once.
    if let Some(notice) = crate::log::take_crash_notice(&app_dir) {
        state.set_toast(notice);
    }
    // Startup auto-sync once when sync is enabled and configured (the shell path kicks it from
    // `poll` right after the deferred vault scan).
    startup_sync_kick(&mut state);
    // Startup update check (fires even before the first frame / while the window is occluded).
    if state.config.update.enabled && !state.config.update.url.trim().is_empty() && !state.update.checking {
        state.update.auto_started = true;
        state.start_update_check(false);
    }
    state
}

/// Kick the startup auto-sync once the vault is known, when sync is enabled and configured.
fn startup_sync_kick(s: &mut AppState) {
    if s.config.sync.enabled && s.config.sync.configured() && s.vault.is_some() {
        s.start_sync();
    }
}

/// True for a headless render (`--scene` / `--snap`): such runs must not leave a log file or a
/// single-instance lock behind in the app dir.
pub fn headless_scene_run() -> bool {
    std::env::args().skip(1).any(|a| {
        a == "--scene" || a == "--snap" || a.starts_with("--scene=") || a.starts_with("--snap=")
    })
}

fn reset_overlays(s: &mut AppState) {
    s.onboarding_open = false;
    s.palette_open = false;
    s.quick_open = false;
    s.settings_open = false;
    s.sidebar_menu_open = false;
    s.mcp_form.open = false;
    s.rename_open = false;
    s.delete_confirm = false;
    s.skill_delete_confirm = false;
    s.note_menu_open = false;
    s.note_menu_target = None;
    s.move_note_open = false;
    s.move_note_target = None;
    s.vault_switcher_open = false;
    s.vault_picker_pending = false;
    s.keys_help_open = false;
    s.tab_menu_open = false;
    s.tab_menu_target = None;
    s.focus_mode = false;
    s.toast = None;
    s.toast_until = None;
}

fn open_existing(s: &mut AppState, rel: &str) {
    let exists = s
        .vault
        .as_ref()
        .map(|v| v.notes.iter().any(|n| n.rel == rel))
        .unwrap_or(false);
    if exists {
        s.open_note(rel);
    } else if let Some(first) = s.vault.as_ref().and_then(|v| v.notes.first().map(|n| n.rel.clone())) {
        s.open_note(&first);
    }
}

fn scene_home(s: &mut AppState) {
    reset_overlays(s);
    // Scenes run straight after `init`, which defers the vault scan (#71): do it now so every
    // scene (and headless snapshot) sees a loaded vault deterministically.
    s.flush_pending_vault();
    s.view = View::Notes;
    s.theme = ThemePref::Dark;
    s.right_tab = RightTab::Ai;
    s.search = crate::state::SearchState::default();
    open_existing(s, "欢迎.md");
    if let Some(idx) = s.active_tab {
        if let Some(tab) = s.tabs.get_mut(idx) {
            tab.mode = EditorMode::Edit;
        }
        s.load_editor_for_active();
    }
}

fn scene_preview(s: &mut AppState) {
    scene_home(s);
    open_existing(s, "欢迎.md");
    s.set_mode(EditorMode::Preview);
}

fn scene_light(s: &mut AppState) {
    scene_home(s);
    s.theme = ThemePref::Light;
    s.right_tab = RightTab::Ai;
}

fn scene_palette(s: &mut AppState) {
    scene_home(s);
    s.palette_open = true;
    s.palette_query = TextEdit::new("");
    s.palette_index = 0;
    s.palette_query.focused = true;
}

fn scene_settings(s: &mut AppState) {
    scene_home(s);
    s.settings_open = true;
    s.settings_section = SettingsSection::Ai;
}

fn scene_ai(s: &mut AppState) {
    scene_home(s);
    s.right_tab = RightTab::Ai;
    s.ai.include_note = true;
    s.ai.streaming = false;
    s.ai.last_error = None;
    s.ai.notice = None;
    s.ai.usage = Some(crate::ai::TokenUsage { prompt_tokens: 812, completion_tokens: 96, total_tokens: 908 });
    s.ai.duration_ms = Some(2_450);
    s.ai.show_reasoning = true;
    s.ai.messages = vec![
        AiMessage::user("请总结这篇笔记的要点"),
        AiMessage::assistant(
            "## 欢迎使用 RuneNote\n\n- 兼容 Obsidian 的纯 Markdown vault，frontmatter 原样保留\n- 支持 `[[wikilink]]` 跳转，目标不存在时自动创建\n- 右侧 AI 面板支持改写、总结、翻译与自定义 Skill",
        )
        .with_reasoning("先看标题层级，再提取三条最常用的功能作为要点。"),
    ];
}

fn scene_mcp(s: &mut AppState) {
    scene_home(s);
    s.view = View::Mcp;
    s.reload_mcp_from_disk();
    if let Some(first) = s.mcp.first_mut() {
        first.enabled = true;
        first.status = McpStatus::Connected(vec!["read_file".into(), "write_file".into()]);
        first.last_ms = Some(124);
    }
}

fn scene_skills(s: &mut AppState) {
    scene_home(s);
    s.view = View::Skills;
    s.skills = crate::skills::scan_skills(&crate::state::skills_dir(&s.app_dir));
    if let Some(first) = s.skills.first().map(|x| x.slug.clone()) {
        s.select_skill(&first);
    }
}

fn scene_sync_settings(s: &mut AppState) {
    scene_home(s);
    s.settings_open = true;
    s.settings_section = SettingsSection::Sync;
    s.sync.last_summary = "同步: ↑2 ↓1 ~1 ⚠0".into();
    s.sync.last_sync_display = "2026-12-18 10:00:00".into();
    s.sync.status_short = "云: ↑2 ↓1".into();
    s.sync.test_result = Some("连接正常，找到 2 个对象".into());
    s.sync.running = false;
}

fn scene_search(s: &mut AppState) {
    scene_home(s);
    s.view = View::Notes;
    s.search.mode = SearchMode::Body;
    s.search.query = TextEdit::new("紫水晶");
    s.refresh_search();
    if let Some(idx) = s.active_tab {
        if let Some(tab) = s.tabs.get_mut(idx) {
            tab.mode = EditorMode::Preview;
        }
        s.load_editor_for_active();
    }
}

fn scene_daily(s: &mut AppState) {
    scene_home(s);
    s.view = View::Notes;
    s.open_daily();
}

fn scene_keys_help(s: &mut AppState) {
    scene_home(s);
    s.keys_help_open = true;
}

fn scene_focus_mode(s: &mut AppState) {
    scene_home(s);
    s.focus_mode = true;
}

fn scene_search_empty(s: &mut AppState) {
    scene_home(s);
    s.view = View::Notes;
    s.search.mode = SearchMode::Body;
    s.search.query = TextEdit::new("zzz-没有这个词");
    s.refresh_search();
}

fn scene_plugins(s: &mut AppState) {
    scene_home(s);
    s.settings_open = true;
    s.settings_section = SettingsSection::Plugins;
    s.reload_plugins();
}

pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    // 0a. Startup timeline: the first poll after `on_ready` is the first frame.
    s.note_first_frame();

    // 0. Flush a queued clipboard copy (commands and preview link clicks).
    if let Some(text) = s.clipboard_copy.take() {
        tx.copy(text);
        changed = true;
    }

    // 0c. ⌘⇧V / "从剪贴板新建笔记": 异步读取剪贴板，内容到齐后在下一帧的闭包里新建笔记。
    if s.clipboard_new_pending {
        s.clipboard_new_pending = false;
        tx.read_clipboard(|s: &mut AppState, content, _tx| {
            let text = content.text();
            if text.trim().is_empty() {
                s.set_toast("剪贴板为空");
                return;
            }
            match s.create_note_from_clipboard_text(text) {
                Ok(_) => {}
                Err(e) => s.set_toast(format!("从剪贴板新建失败: {e}")),
            }
        });
        changed = true;
    }

    // 0d. Vault 切换弹窗的「打开其他 Vault…」: 异步弹系统文件夹选择器，选中的目录在下一帧
    // 的闭包里切过去（不在这里直接调 tx，view 只置 pending）。
    if s.vault_picker_pending {
        s.vault_picker_pending = false;
        crate::log::log_line(&s.app_dir, "vault picker: 请求系统文件夹选择器");
        tx.open_folder(
            rune::FileDialogOptions {
                title: crate::state::VAULT_PICKER_TITLE.into(),
                ..Default::default()
            },
            |s: &mut AppState, res, _tx| match res {
                Ok(Some(path)) => {
                    crate::log::log_line(&s.app_dir, &format!("vault picker: 选中 {}", path.display()));
                    if let Err(e) = s.switch_vault(&path) {
                        s.set_toast(format!("切换 Vault 失败: {e}"));
                    }
                }
                Ok(None) => {
                    crate::log::log_line(&s.app_dir, "vault picker: 用户取消");
                }
                Err(e) => {
                    crate::log::log_line(&s.app_dir, &format!("vault picker: 失败: {e}"));
                    s.set_toast(format!("选择文件夹失败: {e}"));
                }
            },
        );
        changed = true;
    }

    // 0b. Deferred vault scan (#71, #69). Frame one paints the shell; the walk then runs in
    // budgeted slices here once the window is up (`on_ready`) or after a short fallback delay,
    // so a huge vault never blocks a frame and the sidebar can show 「扫描中… 已 N 个文件」.
    if s.vault_pending.is_some() || s.scan_session.is_some() || s.startup_work_pending() {
        if crate::state::ui_ready() || t >= 0.15 {
            if let Some(path) = s.vault_pending.take() {
                // Warm cache: the read/parse runs on a worker and installs on a later
                // frame; cold: the usual budgeted walk.
                match s.begin_vault_load_deferred(&path) {
                    Ok(()) => changed = true,
                    Err(e) => s.set_toast(format!("打开 vault 失败: {e}")),
                }
            }
            if s.poll_startup_work(t) {
                startup_sync_kick(s);
                changed = true;
            }
            if s.step_vault_scan(crate::state::SCAN_ENTRIES_PER_FRAME) {
                startup_sync_kick(s);
                changed = true;
            }
            if s.scan_session.is_some() {
                // More entries remain: keep frames coming until the walk finishes.
                tx.wake_after(std::time::Duration::from_millis(16));
            } else if s.startup_work_pending() {
                // Background tasks own their threads: poll them without forcing repaints.
                tx.wake_after(std::time::Duration::from_millis(100));
            }
        } else {
            tx.wake_after(std::time::Duration::from_millis(60));
        }
    }

    // 1. Editor buffer -> active tab draft.
    if let Some(id) = s.editor_tab {
        if let Some(idx) = s.tabs.iter().position(|tb| tb.id == id) {
            if s.tabs[idx].mode == EditorMode::Edit && s.tabs[idx].draft != s.editor.text {
                // Reuse the draft's allocation: same text, no per-poll allocation churn.
                s.tabs[idx].draft.clone_from(&s.editor.text);
                s.tabs[idx].dirty = true;
                s.last_edit_time = Some(t);
                changed = true;
            }
        }
    }

    // 1b. Find bar: refresh matches when the query or the note text changed.
    if s.find_poll(tx) {
        changed = true;
    }

    // 2. Autosave: 2s debounce, dirty only (when enabled in settings).
    if let Some(last) = s.last_edit_time.filter(|_| s.config.autosave) {
        if t - last >= 2.0 {
            if let Some(idx) = s.active_tab {
                if s.tabs.get(idx).is_some_and(|tb| tb.dirty) {
                    s.save_tab_if_dirty(idx);
                    changed = true;
                    // Saving sets `last_edit_time = None`.
                }
            }
            s.last_edit_time = None;
        }
    }

    // 2b. Body search: 150ms debounce, then a background request; the answer is polled
    // here while the UI keeps the last hits and stays responsive.
    if let Some(since) = s.search.pending_at {
        if since == f64::NEG_INFINITY {
            s.search.pending_at = Some(t);
            changed = true;
            tx.wake_after(std::time::Duration::from_millis(150));
        } else if t - since >= 0.15 {
            s.submit_search_query();
            changed = true;
        }
    }
    if s.poll_search_results() {
        changed = true;
    }
    // 2b2. Search index warm-up: debounced background pre-sync after an install,
    // rescan or save, so the first keystroke finds the index ready. Never blocks.
    if s.search.warm_at.is_some() {
        if s.poll_search_warm(t) {
            changed = true;
        }
        if s.search.warm_at.is_some() {
            tx.wake_after(std::time::Duration::from_millis(50));
        }
    }
    if s.search.searching {
        // Keep polling until the worker answers (cheap: one channel try_recv per frame).
        tx.wake_after(std::time::Duration::from_millis(16));
    }

    // 2c. External modification check after the window regains focus (#76): armed by `on_focus`,
    // debounced here so the scan never runs inside the focus event itself.
    if let Some(since) = s.focus_check_at {
        if since == f64::NEG_INFINITY {
            s.focus_check_at = Some(t);
            changed = true;
            tx.wake_after(std::time::Duration::from_millis(220));
        } else if t - since >= 0.2 {
            s.focus_check_at = None;
            if s.check_external_changes() {
                changed = true;
            }
        }
    }

    // 2c2. Window frame (#42): persist once a move/resize settles, so a crash keeps it too.
    if let Some(since) = s.window_save_at {
        if since == f64::NEG_INFINITY {
            s.window_save_at = Some(t);
        } else if t - since >= 1.0 {
            s.window_save_at = None;
            s.persist_config();
        }
    }

    // 2c3. v0.5 (#2): `last_note` is written once the open/switch settles instead of on
    // every note open. Close still persists immediately (`on_close`/`on_close_request`).
    if s.last_note_save_at.is_some() {
        s.poll_last_note_save(t);
        if s.last_note_save_at.is_some() {
            tx.wake_after(std::time::Duration::from_millis(
                (crate::state::LAST_NOTE_SAVE_DEBOUNCE_SECS * 1000.0) as u64,
            ));
        }
    }

    // 2d. Backlinks are computed on demand (#62): only while the right panel shows them.
    if s.backlinks_stale && s.right_tab == RightTab::Backlinks {
        s.refresh_backlinks();
        changed = true;
    }

    // 3. Git auto-commit: configurable debounce (default 2s) after save.
    if let Some((name, since)) = s.git.pending.clone() {
        let debounce = s.config.git.debounce_secs.max(0.5);
        if since == f64::NEG_INFINITY {
            s.git.pending = Some((name, t));
        } else if t - since >= debounce {
            if let Some(root) = s.vault.as_ref().map(|v| v.root.clone()) {
                let time = chrono::Local::now().format("%H:%M:%S").to_string();
                let msg = crate::git::render_template(&s.config.git.commit_template, &name, &time);
                if crate::git::missing_git_identity(&root) {
                    // Without user.name/user.email git refuses the commit: tell the user why.
                    s.git.missing_identity = true;
                    s.set_toast("未配置 git user.name / user.email，已跳过自动提交");
                } else {
                    match crate::git::commit_all(&root, &msg) {
                        Ok(sha) => {
                            s.git.last_commit = Some(sha);
                            s.set_toast(format!("Git 已提交: {msg}"));
                        }
                        Err(e) => {
                            s.set_toast(format!("Git 提交失败: {e}"));
                        }
                    }
                }
            }
            s.git.pending = None;
            changed = true;
        }
    }

    // 4. MCP connection test results (one task per server, see 「全部测试」).
    if s.drain_mcp_tasks() {
        changed = true;
    }

    // 4b. v0.4.0 embedding index build: collect the finished background job (it logs,
    // reloads the index from disk and drops the cached link graph).
    if s.poll_embedding_index() {
        changed = true;
    }
    if s.embed_index.building {
        // Keep frames coming so the 「构建中 N/M」 progress label stays live.
        tx.wake_after(std::time::Duration::from_millis(200));
    }
    // 4c. Background link-graph build (large vaults): never blocks the UI frame.
    if s.poll_link_build() {
        changed = true;
    }
    if s.link_building {
        tx.wake_after(std::time::Duration::from_millis(200));
    }

    // 5. AI streaming task.
    if s.ai.streaming {
        let outcome = poll_ai_task(&mut s.ai);
        if outcome.copied > 0 || outcome.done {
            changed = true;
        }
        if outcome.done {
            if let Some(err) = outcome.error {
                s.notify_event(NotifyEvent::AiError, err);
            }
            // Completed (or failed) reply: persist this note's conversation.
            s.flush_ai_chat();
        }
    }

    // 5b. Portable update check/download task (started from `init`, not tied to frames).
    if let Some(slot) = s.update.task.clone() {
        let taken = slot.lock().ok().and_then(|mut g| g.take());
        if let Some(ev) = taken {
            s.apply_update_event(ev);
            changed = true;
        }
    }

    // 6. S3 sync task.
    if let Some(slot) = s.sync.slot.take() {
        let taken = slot.lock().ok().and_then(|mut g| g.take());
        match taken {
            Some(Ok(report)) => {
                s.finish_sync_ui(&report);
                if report.errors.is_empty() {
                    let text = report.summary();
                    s.notify_event(NotifyEvent::SyncComplete, format!("RuneNote {text}"));
                } else if s.sync.alert_failure() {
                    // One alert per failure streak: later failures stay quiet until a clean
                    // run resets the counter (the batcher also merges bursts).
                    s.notify_event(NotifyEvent::SyncFailed, format!("RuneNote {}", report.summary()));
                }
                changed = true;
            }
            Some(Err(e)) => {
                s.finish_sync_error_ui(&e);
                if s.sync.alert_failure() {
                    s.notify_event(NotifyEvent::SyncFailed, format!("RuneNote 同步失败: {e}"));
                }
                changed = true;
            }
            None => s.sync.slot = Some(slot),
        }
    }

    // 7. S3 connection test.
    if let Some(slot) = s.sync.test_slot.take() {
        let taken = slot.lock().ok().and_then(|mut g| g.take());
        match taken {
            Some(Ok(n)) => {
                s.sync.test_result = Some(format!("连接正常，找到 {n} 个对象"));
                changed = true;
            }
            Some(Err(e)) => {
                s.sync.test_result = Some(format!("连接失败: {e}"));
                changed = true;
            }
            None => s.sync.test_slot = Some(slot),
        }
    }

    // 7b. AI connection test (GET /models).
    if let Some(slot) = s.ai_test_slot.take() {
        let taken = slot.lock().ok().and_then(|mut g| g.take());
        match taken {
            Some(Ok(models)) => {
                s.ai.models = models.clone();
                if models.is_empty() {
                    // Nothing to pick from: close the dropdown instead of showing "加载中".
                    s.ai.models_open = false;
                }
                let joined = if models.is_empty() { "（空列表）".to_string() } else { models.join(", ") };
                s.ai_test_result = Some(format!("连接正常，模型: {joined}"));
                changed = true;
            }
            Some(Err(e)) => {
                // Close the model dropdown so it never sits on "加载中" after a failure.
                s.ai.models_open = false;
                s.set_toast(format!("获取模型列表失败: {}", crate::ai::truncate_chars(&e, 120)));
                s.ai_test_result = Some(format!("连接失败: {e}"));
                changed = true;
            }
            None => s.ai_test_slot = Some(slot),
        }
    }

    // 8. Telegram notification result. A failure also raises a toast (the send had no
    // other visible feedback in the editor).
    let taken = s.notify_slot.lock().ok().and_then(|mut g| g.take());
    if let Some(res) = taken {
        match res {
            Ok(()) => s.notify_result = Some("发送成功".into()),
            Err(e) => {
                s.notify_result = Some(format!("失败: {e}"));
                s.set_toast(format!("Telegram 发送失败: {}", crate::ai::truncate_chars(&e, 120)));
            }
        }
        changed = true;
    }

    // 8b. Events merged inside the 60s Telegram window are flushed when it closes.
    if s.notify_tick(crate::sync::now_secs()) {
        changed = true;
    }

    // 9. Toast expiry.
    if s.toast.is_some() {
        let deadline = match s.toast_until {
            Some(d) => d,
            None => {
                s.toast_until = Some(t + 2.5);
                t + 2.5
            }
        };
        if t > deadline {
            s.toast = None;
            s.toast_until = None;
            changed = true;
        }
    }

    // 9b. 设置分区恢复默认：首次点击在 view 里置 `settings_reset_arm`，这里兑现为 5s 截止期；
    // 过期则自动取消二次确认，不做任何重置。
    if s.settings_reset_arm {
        s.settings_reset_arm = false;
        s.settings_reset_until = Some(t + 5.0);
        changed = true;
    }
    if let Some(deadline) = s.settings_reset_until {
        if t > deadline {
            s.settings_reset_section = None;
            s.settings_reset_until = None;
            changed = true;
        }
    }

    changed
}

/// What one poll of the AI streaming task did: bytes appended to the visible reply, the
/// terminal flag, and the error (if any) the caller must notify.
#[derive(Default)]
struct AiPoll {
    copied: usize,
    done: bool,
    error: Option<String>,
}

/// Copy only the text the writer published since the last frame into the streaming
/// message, then apply the terminal state. The task lock is taken once per poll and is
/// only held while appending the new tail, never while cloning the whole reply.
fn poll_ai_task(ai: &mut AiState) -> AiPoll {
    let Some(task) = ai.task.clone() else { return AiPoll::default() };
    let mut out = AiPoll::default();
    match task.lock() {
        Ok(g) => {
            if let Some(last) = ai.messages.last_mut() {
                if last.role == "assistant" && !last.error {
                    let (answer, trace) = g.sync_streamed(&mut last.content, &mut last.reasoning);
                    out.copied = answer + trace;
                }
            }
            if g.done {
                out.done = true;
                ai.streaming = false;
                ai.task = None;
                ai.usage = g.usage;
                ai.duration_ms = g.duration_ms;
                ai.notice = g.notice.clone();
                if let Some(err) = g.error.clone() {
                    // Drop the empty placeholder so the error bubble is the only reply shown.
                    if ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.error && m.content.is_empty()) {
                        ai.messages.pop();
                    }
                    ai.last_error = Some(err.clone());
                    ai.messages.push(AiMessage::error(err.clone()));
                    out.error = Some(err);
                }
            }
        }
        Err(_) => {
            // Same as before: discard the partial reply and surface one error bubble.
            if let Some(last) = ai.messages.last_mut() {
                if last.role == "assistant" && !last.error {
                    last.content.clear();
                    last.reasoning.clear();
                }
            }
            out.done = true;
            ai.streaming = false;
            ai.task = None;
            ai.last_error = Some("AI 任务状态异常".into());
            if ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.error && m.content.is_empty()) {
                ai.messages.pop();
            }
            ai.messages.push(AiMessage::error("AI 任务状态异常"));
            out.error = Some("AI 任务状态异常".into());
        }
    }
    out
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('k') || ev.is_command('p') {
        s.palette_open = true;
        s.palette_query = TextEdit::new("");
        s.palette_index = 0;
        return true;
    }
    // v0.3.8: ⌘⇧O 打开 Vault 切换弹窗（先于普通 ⌘O 的快速切换）。
    if ev.is_command('o') && ev.mods.shift {
        s.open_vault_switcher();
        return true;
    }
    if ev.is_command('o') {
        s.quick_open = true;
        s.quick_query = TextEdit::new("");
        s.quick_index = 0;
        return true;
    }
    if ev.is_command('d') {
        s.view = View::Notes;
        s.open_daily();
        return true;
    }
    if ev.is_command('s') {
        if s.save_active() {
            // keep quiet; save_active already toasts
        } else {
            s.set_toast("已保存");
        }
        return true;
    }
    // ⌘⇧M: send the current note to Telegram.
    if ev.is_command('m') && ev.mods.shift {
        s.send_current_note_to_telegram();
        return true;
    }
    // ⌘⇧V: create a new note from the clipboard (the async read runs in `poll`).
    if ev.is_command('v') && ev.mods.shift {
        s.clipboard_new_pending = true;
        return true;
    }
    if ev.is_command('t') {
        s.view = View::Notes;
        s.new_note();
        return true;
    }
    if ev.is_command('e') {
        s.view = View::Notes;
        s.toggle_mode();
        return true;
    }
    if ev.is_command('w') {
        if let Some(idx) = s.active_tab {
            s.close_tab(idx);
        }
        return true;
    }
    if ev.is_command(',') {
        s.open_settings(SettingsSection::General);
        return true;
    }
    // #75: ⌘+ / ⌘- 调整编辑器字号（10–28 pt，步长 1），⌘0 回到默认 13 pt。
    // 只在 `Key::Command`（带平台主修饰键）上触发：无修饰键的普通 `+`/`-`/`0` 输入不吞下。
    if ev.is_command('+') {
        s.adjust_editor_font_size(EDITOR_FONT_SIZE_STEP);
        return true;
    }
    if ev.is_command('-') {
        s.adjust_editor_font_size(-EDITOR_FONT_SIZE_STEP);
        return true;
    }
    if ev.is_command('0') {
        s.adjust_editor_font_size(0.0);
        return true;
    }
    // #79: ⌘1 / ⌘2 / ⌘3 切换右侧面板（AI / 大纲 / 反向链接）。
    // 设置面板、命令面板、快速切换、Vault 切换弹窗打开时不生效，避免和对话框内输入冲突。
    if !s.settings_open && !s.palette_open && !s.quick_open && !s.vault_switcher_open {
        if ev.is_command('1') {
            s.right_tab = RightTab::Ai;
            return true;
        }
        if ev.is_command('2') {
            s.right_tab = RightTab::Outline;
            return true;
        }
        if ev.is_command('3') {
            s.right_tab = RightTab::Backlinks;
            return true;
        }
    }
    // #82: ⌘\ toggles focus mode (hides the sidebar and right panel).
    if ev.is_command('\\') {
        s.toggle_focus_mode();
        return true;
    }
    // #83: ⌘/ opens the shortcut cheat sheet.
    if ev.is_command('/') {
        s.open_keys_help();
        return true;
    }
    // ⌘F: in-note find bar; Return steps forward and Shift+Return back while its input
    // has focus (a modal or the editor keeps its own Return).
    if ev.is_command('f') && s.open_find() {
        return true;
    }
    if s.find.open && s.find.query.focused && ev.key == Key::Enter {
        s.find_step(!ev.mods.shift, tx);
        return true;
    }
    if s.find.open && s.find.replace.focused && ev.key == Key::Enter {
        s.replace_current_match(tx);
        return true;
    }
    if ev.key == Key::Escape {
        let mut hit = false;
        if s.vault_switcher_open {
            s.close_vault_switcher();
            hit = true;
        } else if s.keys_help_open {
            s.keys_help_open = false;
            hit = true;
        } else if s.tab_menu_open {
            s.close_tab_menu();
            hit = true;
        } else if s.palette_open {
            s.palette_open = false;
            hit = true;
        } else if s.quick_open {
            s.quick_open = false;
            hit = true;
        } else if s.move_note_open {
            s.close_move_note();
            hit = true;
        } else if s.note_menu_open {
            s.note_menu_open = false;
            s.note_menu_target = None;
            hit = true;
        } else if s.mcp_form.open {
            s.mcp_form.open = false;
            hit = true;
        } else if s.rename_open {
            s.rename_open = false;
            hit = true;
        } else if s.delete_confirm {
            s.delete_confirm = false;
            hit = true;
        } else if s.settings_open {
            s.settings_open = false;
            hit = true;
        } else if s.skill_delete_confirm {
            s.skill_delete_confirm = false;
            hit = true;
        } else if s.find.open {
            s.close_find();
            hit = true;
        } else if s.git.history_open {
            s.close_git_history();
            hit = true;
        } else if s.mcp_import_open {
            s.mcp_import_open = false;
            hit = true;
        } else if s.skill_preview_open {
            s.skill_preview_open = false;
            hit = true;
        } else if s.skills_import_open {
            s.skills_import_open = false;
            hit = true;
        }
        return hit;
    }
    if s.palette_open {
        let count = crate::state::filtered_commands(&s.palette_query.text).len();
        match ev.key {
            Key::Down => {
                if count > 0 {
                    s.palette_index = (s.palette_index + 1).min(count - 1);
                }
                return true;
            }
            Key::Up => {
                s.palette_index = s.palette_index.saturating_sub(1);
                return true;
            }
            Key::Enter => {
                view::palette::run_selected_command(s);
                return true;
            }
            _ => {}
        }
    }
    if s.quick_open {
        let count = s.quick_open_matches().len();
        match ev.key {
            Key::Down => {
                if count > 0 {
                    s.quick_index = (s.quick_index + 1).min(count - 1);
                }
                return true;
            }
            Key::Up => {
                s.quick_index = s.quick_index.saturating_sub(1);
                return true;
            }
            Key::Enter => {
                view::palette::open_selected_quick(s);
                return true;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{AiTask, TokenUsage};
    use std::sync::{Arc, Mutex};

    fn streaming_ai() -> AiState {
        let mut ai = AiState::default();
        ai.messages.push(AiMessage::assistant(""));
        ai.streaming = true;
        ai.task = Some(Arc::new(Mutex::new(AiTask::default())));
        ai
    }

    // A long reply is consumed incrementally: every published byte is copied exactly once
    // (no per-frame clone of the whole delta), and the visible text stays in order.
    #[test]
    fn poll_ai_task_copies_each_streamed_byte_once() {
        let mut ai = streaming_ai();
        let task = ai.task.clone().unwrap();
        let mut expected = String::new();
        let mut copied = 0usize;
        for i in 0..4096 {
            let chunk = format!("{i:04}-{}", "z".repeat(1019)); // 1 KiB
            expected.push_str(&chunk);
            task.lock().unwrap().delta.push_str(&chunk);
            copied += poll_ai_task(&mut ai).copied;
        }
        assert_eq!(expected.len(), 4 * 1024 * 1024);
        assert_eq!(ai.messages.last().unwrap().content, expected);
        assert_eq!(copied, expected.len(), "each byte is copied exactly once");
        // Nothing new: no copy, no change.
        let idle = poll_ai_task(&mut ai);
        assert_eq!((idle.copied, idle.done, idle.error), (0, false, None));
    }

    // Finishing applies usage / duration / notice and stops streaming exactly once.
    #[test]
    fn poll_ai_task_applies_terminal_state_once() {
        let mut ai = streaming_ai();
        let task = ai.task.clone().unwrap();
        {
            let mut t = task.lock().unwrap();
            t.delta.push_str("完整回复");
            t.usage = Some(TokenUsage { prompt_tokens: 3, completion_tokens: 4, total_tokens: 7 });
            t.duration_ms = Some(42);
            t.notice = Some("被截断".into());
            t.done = true;
        }
        let out = poll_ai_task(&mut ai);
        assert_eq!(out.copied, "完整回复".len());
        assert!(out.done);
        assert!(out.error.is_none());
        assert!(!ai.streaming);
        assert!(ai.task.is_none());
        assert_eq!(ai.messages.last().unwrap().content, "完整回复");
        assert_eq!(ai.usage.unwrap().total_tokens, 7);
        assert_eq!(ai.duration_ms, Some(42));
        assert_eq!(ai.notice.as_deref(), Some("被截断"));
        let again = poll_ai_task(&mut ai);
        assert!(!again.done && again.copied == 0, "terminal state is applied once");
    }

    // Cancel keeps the partial reply and raises no error bubble.
    #[test]
    fn poll_ai_task_keeps_partial_reply_on_cancel() {
        let mut ai = streaming_ai();
        let task = ai.task.clone().unwrap();
        {
            let mut t = task.lock().unwrap();
            t.delta.push_str("半截回复");
            t.done = true;
        }
        let out = poll_ai_task(&mut ai);
        assert!(out.done && out.error.is_none());
        assert_eq!(ai.messages.len(), 1);
        assert_eq!(ai.messages.last().unwrap().content, "半截回复");
        assert!(!ai.messages.last().unwrap().error);
    }

    // An error with no answer drops the empty placeholder and shows only the error bubble.
    #[test]
    fn poll_ai_task_surfaces_errors_and_drops_the_empty_placeholder() {
        let mut ai = streaming_ai();
        let task = ai.task.clone().unwrap();
        {
            let mut t = task.lock().unwrap();
            t.error = Some("boom".into());
            t.done = true;
        }
        let out = poll_ai_task(&mut ai);
        assert!(out.done);
        assert_eq!(out.error.as_deref(), Some("boom"));
        assert_eq!(ai.messages.len(), 1);
        assert!(ai.messages[0].error);
        assert_eq!(ai.messages[0].content, "boom");
        assert_eq!(ai.last_error.as_deref(), Some("boom"));
    }

    // An error after some text keeps the partial answer and appends the error bubble.
    #[test]
    fn poll_ai_task_keeps_partial_answer_before_an_error() {
        let mut ai = streaming_ai();
        let task = ai.task.clone().unwrap();
        {
            let mut t = task.lock().unwrap();
            t.delta.push_str("已收到一半");
            t.error = Some("断线".into());
            t.done = true;
        }
        let out = poll_ai_task(&mut ai);
        assert!(out.done);
        assert_eq!(out.error.as_deref(), Some("断线"));
        assert_eq!(ai.messages.len(), 2);
        assert_eq!(ai.messages[0].content, "已收到一半");
        assert!(!ai.messages[0].error);
        assert!(ai.messages[1].error);
        assert_eq!(ai.messages[1].content, "断线");
    }
}
