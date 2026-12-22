//! Root view: Obsidian-style shell (ribbon, sidebar, tabs, editor, right panel, status bar)
//! plus overlays.

pub mod editor;
pub mod icons;
pub mod mcp_view;
pub mod onboarding;
pub mod palette;
pub mod right_panel;
pub mod settings;
pub mod sidebar;
pub mod skills_view;

use rune::{Cx, El, Icon, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Toast, ToastRegion};

use crate::state::{AppState, RightTab, SettingsSection, View};
use crate::theme;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.theme.resolve(cx.system_dark());
    let window_width = cx.window_size().0;
    let k = theme::kit_for(dark);
    let c = &k.c;
    let mut layer: Vec<El> = Vec::new();
    // First-run guide sits under the other overlays so 「切换 Vault」 / 设置 opened from it
    // stay on top.
    onboarding::build_overlays(s, &k, &mut layer);
    palette::build_overlays(s, &k, &mut layer);
    editor::build_overlays(s, &k, &mut layer);
    mcp_view::build_overlays(s, &k, &mut layer);
    skills_view::build_overlays(s, &k, &mut layer);
    sidebar::build_overlays(s, &k, &mut layer);
    settings::build_dialog(s, &k, &mut layer);
    if let Some(msg) = &s.toast {
        let toast = Toast::new("toast", msg.clone()).build(&k);
        layer.push(
            ToastRegion::new()
                .pin(None, None, Some(20.0), Some(40.0))
                .toast(toast)
                .build(&k),
        );
    }
    // v0.4.0: the active layout decides whether the tab bar is part of the shell.
    let mut body = col().key("app").w_full().h_full().fill(c.bg_base);
    if s.effective_layout().tabs {
        body = body.child(tab_bar(s, &k));
    }
    let body = body
        .child(main_row(s, &k, window_width, dark))
        .child(status_bar(s, &k));
    // With no text field focused, a pasted clipboard image still becomes a vault asset.
    // Text-only pastes keep their existing behaviour (this handler ignores them).
    rune_kit::root(body, layer)
        .on_paste_content(
            |s: &mut AppState, content: &rune::ClipboardContent, _tx: &mut rune::Tx| {
                // Catch image pastes at the root as the fallback for every view/focus state.
                // The focused editor also runs `on_input_paste`; `paste_image_bytes` suppresses an
                // identical image within 6 seconds, so platform double delivery still produces one
                // asset + one Markdown link. Previously this skipped whenever an Edit tab was open,
                // so an unfocused editor hook let the paste vanish silently.
                if let Some(image) = content.image() {
                    s.paste_image_bytes(image.png());
                }
            },
        )
        // Esc cancels a staged AI request / diff preview, but only when nothing
        // else owns Esc and no text field has focus (dialogs are handled in `app`).
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx| {
            if ev.key != rune::Key::Escape {
                return false;
            }
            let overlay_open = s.settings_open
                || s.onboarding_open
                || s.palette_open
                || s.quick_open
                || s.vault_switcher_open
                || s.keys_help_open
                || s.tab_menu_open
                || s.move_note_open
                || s.note_menu_open
                || s.sidebar_menu_open
                || s.mcp_form.open
                || s.rename_open
                || s.delete_confirm
                || s.find.open
                || s.git.history_open
                || s.mcp_import_open
                || s.skill_preview_open
                || s.skills_import_open
                || s.skill_delete_confirm;
            if overlay_open || s.editor.focused || s.ai.input.focused || s.search.query.focused {
                return false;
            }
            if s.ai_pending.is_some() {
                s.cancel_pending_ai();
                return true;
            }
            if s.apply_preview.is_some() {
                s.cancel_apply_preview();
                return true;
            }
            false
        })
}

/// Sidebar + editor + right panel. Focus mode (#82) keeps only the editor; the active
/// layout (v0.4.0) additionally hides panes and the ribbon per preset.
fn main_row(s: &AppState, k: &Kit, window_width: f32, dark: bool) -> El {
    let c = &k.c;
    let layout = s.effective_layout();
    let show_left = layout.left.visible && !s.focus_mode;
    let show_right = layout.right.visible && !s.focus_mode;
    let mut main = row().key("main").w_full().grow(1.0).min_h(0.0);
    if layout.ribbon {
        main = main.child(ribbon(s, k));
    }
    if show_left {
        main = main.child(sidebar::build(s, k)).child(el().w(1.0).h_full().fill(c.border_base));
    }
    main = main.child(editor::build(s, k, window_width, dark));
    if show_right {
        main = main
            .child(el().w(1.0).h_full().fill(c.border_base))
            .child(right_panel::build(s, k));
    }
    main
}

fn tab_bar(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut bar = row()
        .key("tab-bar")
        .w_full()
        .h(36.0)
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .items_center()
        .px(8.0)
        .gap(4.0);
    if s.view == View::Notes {
        // v0.5.0 Lane A: tabs live in a horizontal strip that scrolls instead of pushing
        // the command/settings buttons off the bar. Each tab is width-capped and truncated.
        let mut strip = row()
            .key("tab-strip")
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(4.0)
            .scroll_x();
        for (i, tab) in s.tabs.iter().enumerate() {
            let active = s.active_tab == Some(i);
            let title = if tab.dirty { format!("● {}", tab.title) } else { tab.title.clone() };
            let truncated = title.chars().count() > 20;
            let label = crate::state::truncate_title(&title, 20);
            let mut tab_el = row()
                .key(format!("tab-{i}"))
                .h(28.0)
                .max_w(180.0)
                .min_w(0.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(if active { c.bg_base } else { c.bg_deep })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.switch_tab(i))
                .on_secondary_press({
                    let id = tab.id;
                    move |s: &mut AppState, _p, _tx| s.open_tab_menu(id)
                });
            if truncated {
                tab_el = tab_el.help(title.clone());
            }
            let tab_el = tab_el
                .child(
                    text(label)
                        .key(format!("tab-label-{i}"))
                        .font(if active { k.ty.ui_medium } else { k.ty.ui })
                        .color(if active { c.text_base } else { c.text_muted })
                        .truncate(),
                )
                .child(
                    row()
                        .key(format!("tab-close-{i}"))
                        .size(18.0, 18.0)
                        .center()
                        .radius(4.0)
                        .hover(c.pressed)
                        .on_press(move |s: &mut AppState| s.close_tab(i))
                        .child(text("×").font(k.ty.small).color(c.text_muted)),
                );
            strip = strip.child(tab_el);
        }
        strip = strip.child(
            Button::new("+")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.view = View::Notes;
                    s.new_note();
                })
                .build(k)
                .key("tab-new"),
        );
        bar = bar.child(strip);
    } else {
        bar = bar
            .child(
                text(match s.view {
                    View::Mcp => "MCP 管理器",
                    View::Skills => "Skill 管理器",
                    View::Notes => "笔记",
                })
                .font(k.ty.ui_medium)
                .color(c.text_muted),
            )
            .child(spacer());
    }
    bar = bar.child(
        Button::new("命令 ⌘K")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut AppState| {
                s.palette_open = true;
                s.palette_index = 0;
                s.palette_query = rune::TextEdit::new("");
            })
            .build(k)
            .key("open-palette"),
    );
    bar = bar.child(
        Button::new("设置 ⌘,")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut AppState| s.open_settings(SettingsSection::General))
            .build(k)
            .key("open-settings"),
    );
    bar
}

fn ribbon(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut col_el = col()
        .key("ribbon")
        .w(40.0)
        .h_full()
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .items_center()
        .py(8.0)
        .gap(4.0);
    let item = |key: &str, glyph: &'static Icon, active: bool, _s: &AppState, k: &Kit| -> El {
        let c = &k.c;
        el()
            .key(key)
            .role("button")
            .size(28.0, 28.0)
            .center()
            .radius(6.0)
            .fill(if active { c.layer_03 } else { c.bg_deep })
            .hover(c.hover)
            .child(icon(glyph, 16.0).color(if active { c.text_accent } else { c.text_muted }))
    };
    let notes_active = s.view == View::Notes;
    col_el = col_el
        .child(item("ribbon-notes", &icons::NOTES, notes_active, s, k).on_press(|s: &mut AppState| s.view = View::Notes))
        .child(
            item("ribbon-new", &icons::PLUS, false, s, k).on_press(|s: &mut AppState| {
                s.view = View::Notes;
                s.new_note();
            }),
        )
        .child(
            item("ribbon-search", &icons::SEARCH, false, s, k).on_press(|s: &mut AppState| {
                s.view = View::Notes;
                s.search.mode = crate::state::SearchMode::Body;
            }),
        )
        .child(
            item("ribbon-daily", &icons::CALENDAR, false, s, k).on_press(|s: &mut AppState| {
                s.view = View::Notes;
                s.open_daily();
            }),
        )
        .child(
            item("ribbon-sync", &icons::CLOUD, false, s, k).on_press(|s: &mut AppState| s.start_sync()),
        )
        .child(
            item("ribbon-ai", &icons::AI, notes_active && s.right_tab == RightTab::Ai, s, k).on_press(
                |s: &mut AppState| {
                    s.view = View::Notes;
                    s.right_tab = RightTab::Ai;
                },
            ),
        )
        .child(
            item("ribbon-mcp", &icons::MCP, s.view == View::Mcp, s, k).on_press(|s: &mut AppState| s.view = View::Mcp),
        )
        .child(
            item("ribbon-skills", &icons::SKILL, s.view == View::Skills, s, k)
                .on_press(|s: &mut AppState| s.view = View::Skills),
        )
        .child(spacer())
        .child(
            item("ribbon-settings", &icons::SLIDERS, false, s, k)
                .on_press(|s: &mut AppState| s.open_settings(SettingsSection::General)),
        );
    col_el
}

fn status_bar(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    // Counts are cached on the tab and refreshed on open/save (no per-keystroke work).
    let (word_count, char_count) = s.active_counts();
    let vault_name = s
        .vault
        .as_ref()
        .and_then(|v| v.root.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Vault".into());
    let mode = match s.active_tab().map(|t| t.mode) {
        Some(crate::state::EditorMode::Preview) => "预览",
        _ => "编辑",
    };
    let git = if s.git.is_repo {
        let sha = s.git.last_commit.as_deref().unwrap_or("-");
        if s.git.auto_commit { format!("Git: {sha} · 自动提交") } else { format!("Git: {sha}") }
    } else {
        "Git: 非仓库".to_string()
    };
    let sync = if s.sync.running {
        "同步中…".to_string()
    } else if let Some(chip) = s.sync.failure_chip() {
        chip
    } else if !s.sync.last_summary.is_empty() {
        s.sync.status_short.clone()
    } else {
        "云: 未同步".to_string()
    };
    let ai_model = if s.config.ai.model.trim().is_empty() { "未设置模型" } else { s.config.ai.model.trim() };
    let ai = if s.ai.streaming {
        format!("AI: {ai_model} · 生成中")
    } else if s.config.ai.api_key.trim().is_empty() {
        format!("AI: {ai_model} · 未配置 Key")
    } else {
        format!("AI: {ai_model}")
    };
    let sync_color = if s.sync.running || s.sync.failing() { c.text_accent } else { c.text_muted };
    row()
        .key("status-bar")
        .w_full()
        .h(24.0)
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .items_center()
        .px(10.0)
        .gap(14.0)
        .child(
            text(format!("RuneNote {} · {vault_name} · {word_count} 词 · {char_count} 字 · {mode}", crate::state::APP_VERSION))
                .font(k.ty.small)
                .color(c.text_muted)
                .truncate(),
        )
        .child(spacer())
        .child(update_chip(s, k))
        .child(
            row()
                .key("status-sync")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
                .help(s.sync_status_full())
                .on_press(|s: &mut AppState| {
                    // v0.5.0: an unconfigured sync chip is a door into 设置 → 同步;
                    // once configured it keeps its original "sync now" behaviour.
                    if !s.config.sync.configured() {
                        s.open_settings(SettingsSection::Sync);
                    } else if !s.sync.running {
                        s.start_sync();
                    }
                })
                .child(text(sync).font(k.ty.small).color(sync_color)),
        )
        .child(
            row()
                .key("status-git")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
                .help(s.git_status_full())
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.copy_short_sha(tx))
                .child(text(git).font(k.ty.small).color(c.text_muted)),
        )
        .child(
            row()
                .key("status-ai")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
                .help("打开 AI 设置")
                .on_press(|s: &mut AppState| s.open_settings(SettingsSection::Ai))
                .child(
                    text(ai)
                        .font(k.ty.small)
                        .color(if s.config.ai.api_key.trim().is_empty() {
                            c.text_accent
                        } else {
                            c.text_muted
                        })
                        .key("status-ai-label"),
                ),
        )
        .child(
            text(s.last_saved_label())
                .font(k.ty.small)
                .color(c.text_muted)
                .key("status-saved"),
        )
        .child(
            row()
                .key("status-focus")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
                .on_press(|s: &mut AppState| s.toggle_focus_mode())
                .child(
                    text(if s.focus_mode { "专注: 开" } else { "专注: 关" })
                        .font(k.ty.small)
                        .color(if s.focus_mode { c.text_accent } else { c.text_muted }),
                ),
        )
        .child(
            row()
                .key("status-theme")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
                .help(format!("主题: {}（点击切换）", s.theme.label()))
                .on_press(|s: &mut AppState| {
                    s.theme = match s.theme {
                        crate::state::ThemePref::Dark => crate::state::ThemePref::Light,
                        crate::state::ThemePref::Light => crate::state::ThemePref::Dark,
                        crate::state::ThemePref::System => crate::state::ThemePref::Dark,
                    };
                    s.config.theme = s.theme;
                    s.persist_config();
                })
                .child(
                    text(format!("主题: {}", s.theme.label()))
                        .font(k.ty.small)
                        .color(c.text_muted),
                ),
        )
}

fn update_chip(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    if let Some(r) = &s.update.ready {
        let ver = r.version.clone();
        return row()
            .key("status-update")
            .role("button")
            .h(20.0)
            .px(6.0)
            .radius(4.0)
            .center_y()
            .hover(c.hover)
            .on_press(move |s: &mut AppState| s.restart_into_version(&ver))
            .child(text(format!("重启更新 {}", r.version)).font(k.ty.small).color(c.text_accent));
    }
    if s.update.checking {
        return text("检查更新中…").font(k.ty.small).color(c.text_muted).key("status-update");
    }
    if let Some(av) = &s.update.available {
        return text(format!("发现新版本 {}", av.version))
            .font(k.ty.small)
            .color(c.text_accent)
            .key("status-update");
    }
    el()
}

#[cfg(test)]
mod tests {
    //! Rendered-tree checks for the ui-robust lane (#71 #79 #80 #81 #82 #83).

    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Runtime};

    use crate::state::{AppState, Config, EditorMode, SearchMode, ThemePref};

    fn runtime(name: &str) -> (PathBuf, Runtime<AppState>) {
        let root = std::env::temp_dir().join(format!("runenote-view-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# A\n\n紫水晶\n").unwrap();
        fs::write(vault.join("b.md"), "# B\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        (root, rt)
    }

    #[test]
    fn focus_mode_hides_both_sidebars() {
        let (root, mut rt) = runtime("focus-mode");
        // v0.4.0 opens existing notes in preview; the focus-mode contract is about the
        // editor pane staying visible, so pin edit mode explicitly.
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        rt.frame(0.0);
        assert!(rt.find("sidebar").is_some());
        assert!(rt.find("right-panel").is_some());

        // ⌘\ is the shortcut wired in `app::on_key`.
        rt.key(rune::KeyEvent { key: rune::Key::Command('\\'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.focus_mode);
        assert!(rt.find("editor").is_some(), "the editor stays");
        assert!(rt.find("sidebar").is_none(), "focus mode hides the sidebar");
        assert!(rt.find("right-panel").is_none(), "focus mode hides the right panel");
        assert!(rt.find("status-focus").is_some());

        rt.key(rune::KeyEvent { key: rune::Key::Command('\\'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.find("sidebar").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    // v0.4.0: the active layout drives ribbon/tab bar/sidebar/right panel visibility and
    // the center display mode (reading column, split editor+preview).
    #[test]
    fn layout_presets_reconfigure_the_shell() {
        let (root, mut rt) = runtime("layouts");
        // workbench (default): full chrome, no forced split.
        assert!(rt.find("ribbon").is_some());
        assert!(rt.find("tab-bar").is_some());
        assert!(rt.find("sidebar").is_some());
        assert!(rt.find("right-panel").is_some());
        assert!(rt.find("center-split").is_none());

        // reading: chrome hidden, centered reading column, explicit way back.
        rt.update(|s, _| assert!(s.set_layout("reading")));
        rt.frame(0.0);
        assert!(rt.find("ribbon").is_none());
        assert!(rt.find("tab-bar").is_none());
        assert!(rt.find("sidebar").is_none());
        assert!(rt.find("right-panel").is_none());
        assert!(rt.find("preview-column").is_some());
        assert_eq!(
            crate::view::editor::preview_width(&rt.state, 1280.0),
            760,
            "reading centers a 760px column"
        );
        assert!(rt.find("leave-reading").is_some());
        rt.click("leave-reading");
        rt.frame(0.0);
        assert_eq!(rt.state.active_layout_name(), "workbench");
        assert!(rt.find("sidebar").is_some(), "退出沉浸 returns to the workbench");

        // studio: split editor/preview in the center.
        rt.update(|s, _| assert!(s.set_layout("studio")));
        rt.frame(0.0);
        assert!(rt.find("ribbon").is_some());
        assert!(rt.find("sidebar").is_some());
        assert!(rt.find("right-panel").is_some());
        assert!(rt.find("center-split").is_some());
        assert!(rt.find("editor").is_some(), "left half is the editor");
        assert!(rt.find("preview").is_some(), "right half is the preview");
        assert_eq!(rt.state.effective_layout().left.width, 220, "studio uses the compact tree");

        // Switching back restores the default single-pane shell.
        rt.update(|s, _| assert!(s.set_layout("workbench")));
        rt.frame(0.0);
        assert!(rt.find("center-split").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // v0.4.0: the palette exposes the three layout commands and applies them.
    #[test]
    fn palette_offers_the_three_layout_commands() {
        let (root, mut rt) = runtime("palette-layouts");
        rt.key(rune::KeyEvent { key: rune::Key::Command('k'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.palette_open);
        for name in ["workbench", "reading", "studio"] {
            assert!(
                rt.find(&format!("palette-layout-{name}")).is_some(),
                "{name} command is listed"
            );
        }
        rt.click("palette-layout-reading");
        rt.frame(0.0);
        assert_eq!(rt.state.active_layout_name(), "reading");
        assert!(!rt.state.palette_open, "picking a layout closes the palette");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cmd_slash_opens_the_shortcut_cheat_sheet() {
        let (root, mut rt) = runtime("cmd-slash");
        rt.key(rune::KeyEvent { key: rune::Key::Command('/'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.keys_help_open);
        assert!(rt.find("keys-help-dialog").is_some());
        // Esc closes it again.
        rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::NONE });
        rt.frame(0.0);
        assert!(!rt.state.keys_help_open);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_help_dialog_renders_every_shortcut() {
        let (root, mut rt) = runtime("keys-help");
        rt.update(|s, _| s.open_keys_help());
        rt.frame(0.0);
        assert!(rt.find("keys-help-dialog").is_some());
        assert!(rt.find("keys-help-list").is_some());
        rt.update(|s, _| s.close_keys_help());
        rt.frame(0.0);
        assert!(rt.find("keys-help-dialog").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_search_offers_a_clear_button() {
        let (root, mut rt) = runtime("search-empty");
        rt.update(|s, _| {
            s.search.mode = SearchMode::Body;
            s.search.query = rune::TextEdit::new("紫水晶");
            s.refresh_search();
        });
        rt.frame(0.0);
        assert_eq!(rt.state.search.body_hits.len(), 1);
        assert!(rt.find("search-clear").is_none(), "no clear button while there are hits");

        rt.update(|s, _| {
            s.search.query = rune::TextEdit::new("绝对没有这个词");
            s.refresh_search();
        });
        rt.frame(0.0);
        assert!(rt.state.search.body_hits.is_empty());
        assert!(rt.find("search-empty").is_some());
        assert!(rt.find("search-clear").is_some(), "empty result offers 清空搜索");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn note_menu_offers_copy_actions_and_tab_menu_close_actions() {
        let (root, mut rt) = runtime("menus");
        rt.update(|s, _| s.open_note_menu("a.md"));
        rt.frame(0.0);
        assert!(rt.find("note-menu-wikilink").is_some());
        assert!(rt.find("note-menu-copy-path").is_some());

        let id = rt.state.tabs[0].id;
        rt.update(|s, _| {
            s.close_note_menu();
            s.open_tab_menu(id);
        });
        rt.frame(0.0);
        assert!(rt.find("tab-menu-close-others").is_some());
        assert!(rt.find("tab-menu-close-right").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn shell_state_renders_a_scanning_placeholder() {
        let root = std::env::temp_dir().join(format!("runenote-view-shell-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        // #71: `init` builds this shape; the first frame must paint without the scan.
        let state = AppState::setup_shell(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("sidebar").is_some(), "the shell is painted");
        assert!(rt.find("vault-scanning").is_some(), "placeholder while the scan is pending");
        let _ = fs::remove_dir_all(&root);
    }

    // #63: the preview tree is reused across frames and rebuilt when theme or draft changes.
    #[test]
    fn preview_cache_hits_and_invalidates_in_the_real_view() {
        let (root, mut rt) = runtime("preview-cache");
        rt.update(|s, _| s.set_mode(EditorMode::Preview));
        rt.frame(0.0);
        assert_eq!(rt.state.preview_cache.borrow().len(), 1);

        // Headless frames are skipped while nothing changes, so nudge an unrelated field.
        rt.update(|s, _| s.last_saved_at = Some("t".into()));
        rt.frame(0.0);
        assert!(rt.state.preview_cache.borrow().hits() >= 1, "second frame reuses the render");
        assert_eq!(rt.state.preview_cache.borrow().len(), 1);

        // Theme change: System resolves dark in the test Env, Light does not.
        let misses = rt.state.preview_cache.borrow().misses();
        rt.update(|s, _| s.theme = ThemePref::Light);
        rt.frame(0.0);
        assert!(rt.state.preview_cache.borrow().misses() > misses, "theme change re-renders");

        let misses = rt.state.preview_cache.borrow().misses();
        rt.update(|s, _| s.tabs[0].draft.push_str("\nmore\n"));
        rt.frame(0.0);
        assert!(rt.state.preview_cache.borrow().misses() > misses, "draft edit re-renders");
        let _ = fs::remove_dir_all(&root);
    }

    // v23 open-fast: the first preview frame after an open paints a skeleton (no Markdown
    // parse) and the next frame renders; ≥256KB notes stay on the loading skeleton.
    #[test]
    fn first_preview_frame_after_open_is_a_skeleton_then_renders() {
        let (root, mut rt) = runtime("preview-first-frame");
        let vault_dir = rt.state.vault.as_ref().unwrap().root.clone();
        let medium = format!("# 中篇\n\n{}", "正文段落，带 **强调** 和 `代码`。\n".repeat(500));
        assert!(medium.len() > crate::state::PREVIEW_FIRST_PAINT_DEFER_BYTES);
        fs::write(vault_dir.join("medium.md"), &medium).unwrap();
        rt.update(|s, _| {
            // The one-frame defer only happens when a repaint can follow.
            s.repaint_waker = Some(std::sync::Arc::new(|| {}));
            s.refresh_vault();
            s.open_note("medium.md");
        });
        let cached_len = rt.state.preview_cache.borrow().len();
        rt.frame(0.0);
        assert!(rt.find("preview-skeleton-title").is_some(), "skeleton paints first");
        assert_eq!(rt.state.preview_cache.borrow().len(), cached_len, "no Markdown parse on the first frame");

        // Any later frame settles the deferred render.
        rt.update(|s, _| s.last_saved_at = Some("t".into()));
        rt.frame(0.0);
        assert!(rt.find("preview-skeleton-title").is_none());
        assert!(rt.state.preview_cache.borrow().len() > cached_len, "the next frame renders");

        // ≥256KB: no auto render, the loading card offers the explicit action.
        let huge = format!("# 超长\n\n{}", "很长的正文。\n".repeat(15_000));
        assert!(huge.len() >= crate::state::PREVIEW_LARGE_BYTES);
        fs::write(vault_dir.join("huge.md"), &huge).unwrap();
        rt.update(|s, _| {
            s.refresh_vault();
            s.open_note("huge.md");
        });
        rt.frame(0.0);
        assert!(rt.find("preview-render-large").is_some(), "large note shows the loading action");
        let cached_len = rt.state.preview_cache.borrow().len();
        rt.update(|s, _| s.last_saved_at = Some("t2".into()));
        rt.frame(0.0);
        assert!(rt.find("preview-render-large").is_some(), "still deferred on later frames");
        assert_eq!(rt.state.preview_cache.borrow().len(), cached_len, "no parse until asked");
        let _ = fs::remove_dir_all(&root);
    }

    // #44: ⌘O 空查询列最近笔记（最新在前），无最近时回退全部笔记；回车选中索引与共享列表对齐。
    #[test]
    fn quick_open_empty_query_lists_recent_notes_and_enter_opens() {
        let (root, mut rt) = runtime("quick-open-recent");
        let vault_dir = rt.state.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("旧笔记.md"), "# 旧笔记\n").unwrap();
        fs::write(vault_dir.join("最近笔记.md"), "# 最近笔记\n").unwrap();
        rt.update(|s, _| {
            s.refresh_vault();
            s.open_note("旧笔记.md");
            s.open_note("最近笔记.md");
        });
        rt.frame(0.0);
        let matches = rt.state.quick_open_matches();
        let recents: Vec<&str> = matches.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(recents, vec!["最近笔记.md", "旧笔记.md", "a.md"], "启动时已打开的 a.md 也在最近列表内");

        rt.key(rune::KeyEvent {
            key: rune::Key::Command('o'),
            mods: rune::Mods::CMD,
        });
        rt.frame(0.0);
        assert!(rt.state.quick_open);
        assert!(rt.find("quick-input").is_some());
        assert!(rt.find("quick-note-最近笔记.md").is_some(), "最近笔记排在列表第一");

        // ↓ 选第二条，回车打开：索引必须与 quick_open_matches 共享列表对齐，不能锯齿。
        rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::NONE,
        });
        rt.frame(0.0);
        assert_eq!(rt.state.quick_index, 1);
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::NONE,
        });
        rt.frame(0.0);
        assert!(!rt.state.quick_open);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "旧笔记.md");
        let _ = fs::remove_dir_all(&root);
    }

    // #45 / v0.5.0: 无历史不显示 chips；有历史但搜索框未聚焦也不显示；聚焦且查询为空时
    // 展示，点击 chip 填入查询并触发搜索。
    #[test]
    fn search_recent_chips_render_and_fill_query() {
        let (root, mut rt) = runtime("search-chips");
        rt.frame(0.0);
        assert!(
            rt.find("search-recent-chips").is_none(),
            "无历史时不显示最近搜索 chips"
        );

        rt.update(|s, _| {
            s.search.mode = SearchMode::Body;
            s.search.record_recent_search("紫水晶");
            s.search.record_recent_search("石英");
        });
        rt.frame(0.0);
        assert!(
            rt.find("search-recent-chips").is_none(),
            "搜索框未聚焦时不显示 chips（不常驻挤占侧栏）"
        );

        rt.update(|s, _| s.search.query.focused = true);
        rt.frame(0.0);
        assert!(rt.find("search-recent-chips").is_some());
        assert!(rt.find("search-chip-紫水晶").is_some());
        assert!(rt.find("search-chip-石英").is_some());

        // 点击 chip：查询框被填入，并立即触发正文搜索（紫水晶命中 a.md）。
        rt.click("search-chip-紫水晶");
        rt.frame(0.0);
        assert_eq!(rt.state.search.query.text, "紫水晶");
        assert!(
            !rt.state.search.body_hits.is_empty(),
            "chip 点击应触发搜索并产生命中"
        );
        assert!(
            rt.find("search-recent-chips").is_none(),
            "查询非空时 chips 收起"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn element_text(rt: &Runtime<AppState>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    // L1 ⌘F: the find bar shows current/total, Enter/Shift+Enter cycle with wrap-around,
    // Esc closes it and switching notes clears the state.
    #[test]
    fn find_bar_counts_cycles_and_clears_on_note_switch() {
        let (root, mut rt) = runtime("find-bar");
        rt.update(|s, _| {
            s.tabs[0].draft = "甲甲甲\n".into();
            s.load_editor_for_active();
        });
        rt.frame(0.0);

        rt.key(rune::KeyEvent { key: rune::Key::Command('f'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.find.open);
        assert!(rt.find("find-bar").is_some());
        assert!(rt.find("find-input").is_some());
        assert_eq!(element_text(&rt, "find-count"), "0/0");

        // Typing into the query model (the field is focused) recomputes matches in poll.
        rt.update(|s, _| {
            s.find.query.text = "甲".into();
            s.find.query.anchor = s.find.query.text.len();
            s.find.query.focus = s.find.query.text.len();
        });
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "1/3");
        assert_eq!(rt.state.editor.range(), (0, 3), "第一个命中被选中");

        let enter = || rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::NONE };
        rt.key(enter());
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "2/3");
        assert_eq!(rt.state.editor.range(), (3, 6));

        // Enter wraps from the last match back to the first.
        rt.key(enter());
        rt.frame(0.0);
        rt.key(enter());
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "1/3");

        // Shift+Enter goes backwards, wrapping from the first to the last.
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::SHIFT });
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "3/3");

        // No match shows 0/0 instead of crashing.
        rt.update(|s, _| {
            s.find.query.text = "zzz".into();
            s.find.query.anchor = 3;
            s.find.query.focus = 3;
        });
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "0/0");

        // Esc closes the bar and hands focus back to the editor.
        rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::NONE });
        rt.frame(0.0);
        assert!(!rt.state.find.open);
        assert!(rt.find("find-bar").is_none());

        // Reopening and switching notes clears the find state (no bleed into another note).
        rt.key(rune::KeyEvent { key: rune::Key::Command('f'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.find.open);
        rt.update(|s, _| s.open_note("b.md"));
        rt.frame(0.0);
        assert!(!rt.state.find.open, "切换笔记后查找状态被清空");
        assert!(rt.find("find-bar").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // L3 ⌘F: the find bar also offers a replacement field and 替换 / 全部替换 buttons;
    // empty queries and no-match presses are harmless.
    #[test]
    fn find_bar_has_replace_input_and_buttons() {
        let (root, mut rt) = runtime("find-replace-ui");
        rt.key(rune::KeyEvent { key: rune::Key::Command('f'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        assert!(rt.find("find-bar").is_some());
        assert!(rt.find("find-replace-input").is_some());
        assert!(rt.find("find-replace").is_some());
        assert!(rt.find("find-replace-all").is_some());

        // Empty query: both buttons are no-ops.
        rt.click("find-replace");
        rt.click("find-replace-all");
        rt.frame(0.0);
        assert_eq!(rt.state.tabs[0].draft, "# A\n\n紫水晶\n");
        assert!(!rt.state.tabs[0].dirty);

        // No match: still no crash, the buffer stays and a toast explains it.
        rt.update(|s, _| {
            s.find.query.text = "zzz".into();
            s.find.query.anchor = 3;
            s.find.query.focus = 3;
        });
        rt.frame(0.0);
        rt.click("find-replace");
        rt.frame(0.0);
        assert_eq!(rt.state.tabs[0].draft, "# A\n\n紫水晶\n");
        assert_eq!(rt.state.toast.as_deref(), Some("没有可替换的匹配"));
        let _ = fs::remove_dir_all(&root);
    }

    // L3: replace-current then replace-all edit the buffer, keep the tab dirty and keep the
    // counter in step (the normal save path is untouched).
    #[test]
    fn find_replace_current_and_all_update_the_editor_buffer() {
        let (root, mut rt) = runtime("find-replace-apply");
        rt.update(|s, _| {
            s.tabs[0].draft = "foo foo\n".into();
            s.load_editor_for_active();
        });
        rt.frame(0.0);
        rt.key(rune::KeyEvent { key: rune::Key::Command('f'), mods: rune::Mods::CMD });
        rt.frame(0.0);
        rt.update(|s, _| {
            s.find.query.text = "foo".into();
            s.find.query.anchor = 3;
            s.find.query.focus = 3;
            s.find.replace.text = "bar".into();
            s.find.replace.anchor = 3;
            s.find.replace.focus = 3;
        });
        rt.frame(0.0);
        assert_eq!(element_text(&rt, "find-count"), "1/2");

        rt.click("find-replace");
        rt.frame(0.0);
        assert_eq!(rt.state.editor.text, "bar foo\n");
        assert_eq!(rt.state.tabs[0].draft, "bar foo\n");
        assert!(rt.state.tabs[0].dirty, "替换后标签标记为 dirty");
        assert_eq!(element_text(&rt, "find-count"), "1/1");

        rt.click("find-replace-all");
        rt.frame(0.0);
        assert_eq!(rt.state.editor.text, "bar bar\n");
        assert_eq!(rt.state.tabs[0].draft, "bar bar\n");
        assert!(rt.state.find.matches.is_empty());
        assert_eq!(element_text(&rt, "find-count"), "0/0");
        let _ = fs::remove_dir_all(&root);
    }

    fn popup_item_ids(rt: &Runtime<AppState>) -> Vec<String> {
        rt.popup_menu()
            .map(|menu| {
                menu.entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        rune::PopupEntry::Item(item) => Some(item.id().to_string()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    // L1: the editor field menu carries the selection actions and both picks reach AppState.
    #[test]
    fn editor_field_menu_selection_actions_drive_state() {
        use crate::view::editor::{FIELD_MENU_ASK_AI, FIELD_MENU_INSERT_MARGINALIA};
        let (root, mut rt) = runtime("field-menu");
        // The field menu lives on the TextArea, which only exists in edit mode.
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        rt.frame(0.0);
        let select = |rt: &mut Runtime<AppState>, needle: &str| {
            let start = rt.state.editor.text.find(needle).expect(needle);
            let end = start + needle.len();
            rt.update(|s, _| {
                s.editor.focused = true;
                s.ai.input.focused = false;
                s.editor.set_selection(start, end);
            });
            rt.frame(0.0);
        };
        select(&mut rt, "紫水晶");

        // The context menu lists both actions while text is selected.
        rt.key(rune::KeyEvent::from(rune::Key::ContextMenu));
        rt.frame(0.0);
        let ids = popup_item_ids(&rt);
        assert!(ids.iter().any(|id| id == FIELD_MENU_INSERT_MARGINALIA), "{ids:?}");
        assert!(ids.iter().any(|id| id == FIELD_MENU_ASK_AI), "{ids:?}");

        // 插入旁注块 replaces the selection with a quote + 旁注： line.
        rt.resolve_popup(Some(FIELD_MENU_INSERT_MARGINALIA)).unwrap();
        rt.frame(0.0);
        assert!(rt.state.editor.text.contains("> 紫水晶\n\n旁注："), "{}", rt.state.editor.text);
        assert!(rt.state.editor.text.contains("# A"), "original content kept");

        // 问 AI brings the next selection into the AI input.
        select(&mut rt, "旁注：");
        rt.key(rune::KeyEvent::from(rune::Key::ContextMenu));
        rt.frame(0.0);
        rt.resolve_popup(Some(FIELD_MENU_ASK_AI)).unwrap();
        rt.frame(0.0);
        assert!(rt.state.ai.input.text.starts_with("关于以下内容："), "{}", rt.state.ai.input.text);
        assert!(rt.state.ai.input.text.contains("旁注："));
        let _ = fs::remove_dir_all(&root);
    }

    // L1: only non-error, non-empty assistant messages get 追加到笔记; clicking it now
    // only stages a diff preview (apply-before-write confirmation), and the note changes
    // only after 应用并保存.
    #[test]
    fn ai_append_button_renders_only_for_real_answers_and_appends() {
        let (root, mut rt) = runtime("ai-append");
        rt.update(|s, _| {
            s.right_tab = crate::state::RightTab::Ai;
            s.ai.messages = vec![
                crate::ai::AiMessage::user("问"),
                crate::ai::AiMessage::assistant("第一段回答"),
                crate::ai::AiMessage::assistant(""),
                crate::ai::AiMessage::error("失败"),
            ];
        });
        rt.frame(0.0);
        assert!(rt.find("ai-append-1").is_some(), "real answer gets the button");
        assert!(rt.find("ai-append-2").is_none(), "empty reply has nothing to append");
        assert!(rt.find("ai-append-3").is_none(), "error bubbles cannot be appended");

        let before = rt.state.tabs[0].draft.clone();
        rt.click("ai-append-1");
        rt.frame(0.0);
        assert_eq!(rt.state.tabs[0].draft, before, "append only builds the preview first");
        assert!(rt.state.apply_preview.is_some(), "a diff preview is staged");

        // The right-panel lane owns the confirm card; until it lands, the state entry
        // point is the same contract (apply only on explicit confirmation).
        if rt.find("ai-apply-confirm").is_some() {
            rt.click("ai-apply-confirm");
        } else {
            rt.update(|s, _| assert!(s.confirm_apply_preview()));
        }
        rt.frame(0.0);
        assert!(rt.state.tabs[0].draft.contains("第一段回答"), "{}", rt.state.tabs[0].draft);
        assert!(rt.state.tabs[0].draft.contains("# A"), "original content kept");
        assert!(rt.state.tabs[0].draft.ends_with('\n'), "appended block ends with a newline");
        let _ = fs::remove_dir_all(&root);
    }

    // Cancel keeps the note byte-identical (the always-on half of the double confirm).
    #[test]
    fn ai_append_cancel_leaves_the_note_untouched() {
        let (root, mut rt) = runtime("ai-append-cancel");
        rt.update(|s, _| {
            s.right_tab = crate::state::RightTab::Ai;
            s.ai.messages = vec![crate::ai::AiMessage::assistant("不要写入")];
        });
        rt.frame(0.0);
        let before = rt.state.tabs[0].draft.clone();
        rt.click("ai-append-0");
        rt.frame(0.0);
        assert!(rt.state.apply_preview.is_some());
        if rt.find("ai-apply-cancel").is_some() {
            rt.click("ai-apply-cancel");
        } else {
            rt.update(|s, _| s.cancel_apply_preview());
        }
        rt.frame(0.0);
        assert!(rt.state.apply_preview.is_none());
        assert_eq!(rt.state.tabs[0].draft, before, "cancel writes nothing");
        let _ = fs::remove_dir_all(&root);
    }

    // L2: the AI panel offers 检查笔记 / 导出对话 and both drive AppState for real.
    #[test]
    fn ai_panel_check_note_and_export_actions_work() {
        let (root, mut rt) = runtime("ai-first-actions");
        rt.update(|s, _| s.right_tab = crate::state::RightTab::Ai);
        rt.frame(0.0);
        assert!(rt.find("ai-check-note").is_some(), "检查笔记 action is rendered");
        assert!(rt.find("ai-export-chat").is_some(), "导出对话 action is rendered");

        // Empty conversation: export only toasts and writes nothing.
        rt.click("ai-export-chat");
        rt.frame(0.0);
        assert_eq!(rt.state.toast.as_deref(), Some("当前对话为空，无法导出"));

        // A report note makes 检查笔记 stage the kind + hints prompt for confirmation
        // (no API key keeps the existing error path instead of hitting the network).
        rt.update(|s, _| {
            s.tabs[0].frontmatter = "---\nkind: report\n---\n".into();
            s.tabs[0].draft = "# A\n".into();
            s.load_editor_for_active();
        });
        rt.frame(0.0);
        rt.click("ai-check-note");
        rt.frame(0.0);
        let pending = rt.state.pending_ai().expect("pre-send confirmation staged").action.prompt.clone();
        assert!(pending.contains("kind: report"), "{pending}");
        assert!(pending.contains("一句话结论"), "{pending}");
        assert!(rt.state.ai.messages.is_empty(), "nothing is sent before 发送");
        if rt.find("ai-pending-send").is_some() {
            rt.click("ai-pending-send");
        } else {
            // `confirm_pending_ai` returns false when the role is disabled, but it still
            // records the error bubble we assert on below.
            rt.update(|s, _| {
                s.confirm_pending_ai();
            });
        }
        rt.frame(0.0);
        assert!(rt.state.ai.messages.iter().any(|m| m.error), "missing AI config stays an error bubble");

        // With a conversation present, export writes the plain Markdown note.
        rt.click("ai-export-chat");
        rt.frame(0.0);
        let exported = root.join("vault/AI对话/a.md");
        assert!(exported.exists(), "export wrote {}", exported.display());
        let content = fs::read_to_string(&exported).unwrap();
        assert!(content.starts_with("# AI 对话 · a\n\n"), "{content}");
        // The disabled role records an error bubble (no user turn is sent).
        assert!(content.contains("## Assistant"), "{content}");
        assert!(content.contains("未配置"), "{content}");
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：AI 回答里的 [[rel]] 渲染成可点击链接，点开就跳到那篇笔记；来源列表同理。
    #[test]
    fn ai_answer_citations_and_sources_are_clickable() {
        let (root, mut rt) = runtime("ai-citations");
        rt.update(|s, _| {
            s.right_tab = crate::state::RightTab::Ai;
            s.open_note("b.md");
            s.ai.messages = vec![
                crate::ai::AiMessage::user("查笔记：紫水晶"),
                crate::ai::AiMessage::assistant("依据 [[a.md]] 的说明，见下。"),
            ];
            s.ai.sources = vec![crate::ai::RelatedNote {
                rel: "a.md".into(),
                title: "a".into(),
                line: 3,
                snippet: "紫水晶".into(),
            }];
            s.ai.sources_query = Some("紫水晶".into());
        });
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "b.md");
        // The citation became a link the renderer can route back to the vault.
        let (x, y) = rt.find("runenote://wikilink/a.md").expect("[[a.md]] rendered as a link");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.link_hover, None, "internal citations get no hover target");
        rt.click("runenote://wikilink/a.md");
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "a.md", "the citation opened the note");

        // The 来源 list renders rel + line + snippet and clicking it opens the note too.
        rt.update(|s, _| {
            s.open_note("b.md");
            s.ai.sources = vec![crate::ai::RelatedNote {
                rel: "a.md".into(),
                title: "a".into(),
                line: 3,
                snippet: "紫水晶".into(),
            }];
        });
        rt.frame(0.0);
        assert!(rt.find("ai-sources-header").is_some());
        assert!(rt.find("ai-source-0").is_some());
        assert!(rt.find("ai-sources-hint").is_some(), "引用由 AI 生成，请点击核对");
        rt.click("ai-source-0");
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "a.md");
        let _ = fs::remove_dir_all(&root);
    }

    // #77: empty vault 首屏显示「新建第一篇笔记」CTA，点它能新建笔记。
    #[test]
    fn empty_vault_shows_new_first_note_cta() {
        let root = std::env::temp_dir().join(format!("runenote-view-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        assert!(rt.find("empty-no-note").is_some(), "empty vault shows the CTA heading");
        assert!(rt.find("empty-cta").is_some(), "empty vault shows the CTA line");
        assert!(rt.find("empty-new-note").is_some(), "empty vault shows the new-note button");

        // Clicking the CTA creates the first note and the empty state goes away.
        rt.click("empty-new-note");
        rt.frame(0.0);
        assert!(rt.find("empty-new-note").is_none(), "empty state replaced after new note");
        assert_eq!(rt.state.tabs.len(), 1, "a note was created");
        let _ = fs::remove_dir_all(&root);
    }

    // #74: Esc 统一关闭所有弹窗/菜单（不误关输入）。
    #[test]
    fn esc_closes_all_overlays_and_not_the_editor_input() {
        let (root, mut rt) = runtime("esc-all");
        let esc = || rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::NONE };

        // Each overlay closes with Esc on its own; a single press unwinds one layer.
        rt.update(|s, _| {
            s.view = crate::state::View::Mcp;
            s.mcp_import_open = true;
        });
        rt.frame(0.0);
        assert!(rt.find("mcp-import-apply").is_some(), "MCP import dialog rendered");
        rt.key(esc());
        rt.frame(0.0);
        assert!(!rt.state.mcp_import_open, "Esc closes the MCP import dialog");
        assert!(rt.find("mcp-import-apply").is_none(), "MCP import dialog removed");

        for (open, close_check) in [
            (0u8, "git history"),
            (1, "skill preview"),
            (2, "skills import"),
        ] {
            rt.update(|s, _| match open {
                0 => s.git.history_open = true,
                1 => s.skill_preview_open = true,
                _ => s.skills_import_open = true,
            });
            rt.frame(0.0);
            match open {
                0 => assert!(rt.state.git.history_open),
                1 => assert!(rt.state.skill_preview_open),
                _ => assert!(rt.state.skills_import_open),
            }
            rt.key(esc());
            rt.frame(0.0);
            match open {
                0 => assert!(!rt.state.git.history_open, "Esc closes {close_check}"),
                1 => assert!(!rt.state.skill_preview_open, "Esc closes {close_check}"),
                _ => assert!(!rt.state.skills_import_open, "Esc closes {close_check}"),
            }
        }

        // The editor input itself is not closed by Esc while nothing is open.
        rt.update(|s, _| {
            s.view = crate::state::View::Notes;
            // Notes open in preview by default; the input only exists in edit mode.
            s.set_mode(EditorMode::Edit);
        });
        rt.frame(0.0);
        assert!(rt.find("editor").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    // #78: 长标签标题省略，hover（help）显示完整名。
    #[test]
    fn long_tab_title_is_truncated_with_full_name_in_help() {
        let long = "这是一个非常非常长的笔记标题，肯定超过二十六个字符.md";
        let (_root, mut rt) = runtime("tab-truncate");
        rt.update(|s, _| {
            s.tabs[0].title = long.to_string();
            s.tabs[0].note_path = long.to_string();
        });
        rt.frame(0.0);
        let expected = long.to_string();
        let help = rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("tab-0"))
            .and_then(|e| e.help.clone())
            .unwrap_or_default();
        assert_eq!(help, expected, "tab carries full-name help tooltip");
        let visible = rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("tab-label-0"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert!(visible.ends_with('…'), "visible title is truncated: {visible}");
        assert_ne!(visible, expected);
    }

    // v0.5.0 Lane A: many long tabs must not push the command/settings buttons off the bar.
    #[test]
    fn many_long_tabs_keep_the_bar_actions() {
        let (root, mut rt) = runtime("tab-overflow");
        rt.update(|s, _| {
            for i in 0..8 {
                s.new_note();
                if let Some(idx) = s.active_tab {
                    s.tabs[idx].title = format!("这是一个非常长的标签标题 {i} 用来撑爆标签栏宽度");
                }
            }
        });
        rt.frame(0.0);

        assert!(rt.find("tab-strip").is_some(), "tabs live in their own scrollable strip");
        assert!(rt.find("open-palette").is_some(), "命令按钮 stays in the bar");
        assert!(rt.find("open-settings").is_some(), "设置按钮 stays in the bar");
        for i in 0..8 {
            assert!(rt.find(&format!("tab-label-{i}")).is_some(), "tab {i} still renders");
        }
        let _ = fs::remove_dir_all(&root);
    }

    // #50: hovering a preview link records an external URL in AppState; internal wikilinks
    // and leaving the window clear it. Click behaviour stays on `on_link`.
    #[test]
    fn preview_link_hover_records_external_url_only() {
        let (root, mut rt) = runtime("link-hover");
        rt.update(|s, _| {
            let idx = s.active_tab.expect("a note is open after the first scan");
            s.tabs[idx].mode = EditorMode::Preview;
            s.tabs[idx].draft = "[外链](https://example.com/docs) 与 [[b]]\n".into();
        });
        rt.frame(0.0);

        let (x, y) = rt.find("https://example.com/docs").expect("external link rendered");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.link_hover.as_deref(), Some("https://example.com/docs"));

        // Moving to the internal wikilink clears the external hover.
        let (x, y) = rt.find("runenote://wikilink/b").expect("wikilink rendered");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.link_hover, None, "internal links get no hover target");

        // ...and so does leaving the window.
        let (x, y) = rt.find("https://example.com/docs").unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert!(rt.state.link_hover.is_some());
        rt.pointer_leave();
        rt.frame(0.0);
        assert_eq!(rt.state.link_hover, None);
        let _ = fs::remove_dir_all(&root);
    }

    // L2: a clipboard image pasted into the editor becomes a vault asset + Markdown link.
    #[test]
    fn pasting_an_image_saves_an_asset_and_inserts_markdown() {
        let (root, mut rt) = runtime("image-paste");
        rt.update(|s, _| {
            s.open_note("a.md");
            // The TextArea only exists in edit mode (notes open in preview by default).
            s.set_mode(EditorMode::Edit);
            s.editor.focused = true;
            s.editor.set_selection(0, 0);
        });
        rt.frame(0.0);
        let image = rune::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        rt.paste_content(rune::ClipboardContent::new("").with_image(image));
        rt.frame(0.0);

        assert!(rt.state.editor.text.starts_with("![pasted image](assets/pasted-"), "{}", rt.state.editor.text);
        let tab = rt.state.active_tab().unwrap();
        assert!(tab.draft.starts_with("![pasted image](assets/pasted-"), "{}", tab.draft);
        assert!(!tab.dirty, "the paste triggers a save");
        let files: Vec<_> = fs::read_dir(root.join("vault/assets")).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "one asset file");
        let disk = fs::read_to_string(root.join("vault/a.md")).unwrap();
        assert!(disk.contains("![pasted image](assets/pasted-"), "{disk}");
        let _ = fs::remove_dir_all(&root);
    }

    // L2: only images are intercepted; an ordinary text paste still edits the field.
    #[test]
    fn pasting_text_keeps_the_editor_insertion() {
        let (root, mut rt) = runtime("text-paste");
        rt.update(|s, _| {
            s.open_note("a.md");
            // The TextArea only exists in edit mode (notes open in preview by default).
            s.set_mode(EditorMode::Edit);
            s.editor.focused = true;
            s.editor.set_selection(0, 0);
        });
        rt.frame(0.0);
        rt.paste_content(rune::ClipboardContent::new("hello"));
        rt.frame(0.0);
        assert!(rt.state.editor.text.starts_with("hello"), "{}", rt.state.editor.text);
        assert!(rt.state.active_tab().unwrap().draft.starts_with("hello"));
        let _ = fs::remove_dir_all(&root);
    }

    // Edge: an Edit tab can be open while the editor is not focused (AI input / menus / after
    // clicking outside). The root handler must still save the image asset and insert Markdown.
    #[test]
    fn pasting_an_image_with_unfocused_open_editor_still_saves_asset() {
        let (root, mut rt) = runtime("image-paste-unfocused");
        rt.update(|s, _| {
            s.open_note("a.md");
            s.set_mode(crate::state::EditorMode::Edit);
            s.editor.focused = false;
        });
        rt.frame(0.0);
        let image = rune::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        rt.paste_content(rune::ClipboardContent::new("").with_image(image));
        rt.frame(0.0);

        let draft = rt.state.active_tab().unwrap().draft.clone();
        assert!(
            draft.contains("![pasted image](assets/pasted-"),
            "draft: {draft:?}; editor: {:?}",
            rt.state.editor.text
        );
        // 编辑器缓冲区与草稿/磁盘一致，焦点回到编辑器，光标落在链接后，toast 带资源路径与预览提示。
        assert!(
            rt.state.editor.text.contains("![pasted image](assets/pasted-"),
            "editor: {:?}",
            rt.state.editor.text
        );
        assert_eq!(rt.state.editor.text, draft);
        assert!(rt.state.editor.focused, "editor should regain focus after paste");
        let caret = rt.state.editor.range();
        assert_eq!(caret.0, caret.1, "selection collapsed: {caret:?}");
        let msg = rt.state.toast.as_deref().unwrap();
        assert!(msg.contains("已粘贴图片 assets/pasted-"), "{msg}");
        assert!(msg.contains("切换预览 ⌘E 可看图"), "{msg}");
        let files: Vec<_> = fs::read_dir(root.join("vault/assets")).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "one asset file");
        let disk = fs::read_to_string(root.join("vault/a.md")).unwrap();
        assert!(disk.contains("![pasted image](assets/pasted-"), "{disk}");
        let _ = fs::remove_dir_all(&root);
    }

    // L3: 预览模式下的根粘贴不切入编辑模式，只把资源+链接写进草稿与磁盘。
    #[test]
    fn pasting_an_image_in_preview_mode_saves_asset_without_switching_mode() {
        let (root, mut rt) = runtime("image-paste-preview");
        rt.update(|s, _| {
            s.open_note("a.md");
            s.set_mode(crate::state::EditorMode::Preview);
            s.editor.focused = false;
        });
        rt.frame(0.0);
        let image = rune::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        rt.paste_content(rune::ClipboardContent::new("").with_image(image));
        rt.frame(0.0);

        assert_eq!(
            rt.state.active_tab().unwrap().mode,
            crate::state::EditorMode::Preview,
            "paste in preview must not switch to edit"
        );
        let tab = rt.state.active_tab().unwrap();
        assert!(
            tab.draft.contains("![pasted image](assets/pasted-"),
            "draft: {:?}",
            tab.draft
        );
        let disk = fs::read_to_string(root.join("vault/a.md")).unwrap();
        assert!(disk.contains("![pasted image](assets/pasted-"), "{disk}");
        let files: Vec<_> = fs::read_dir(root.join("vault/assets")).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "one asset file");
        let _ = fs::remove_dir_all(&root);
    }

    fn image_runtime(
        name: &str,
        note_rel: &str,
        body: &str,
        asset: Option<(&str, &[u8])>,
    ) -> (PathBuf, Runtime<AppState>) {
        let root = std::env::temp_dir().join(format!("runenote-view-image-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let note = vault.join(note_rel);
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, body).unwrap();
        if let Some((rel, bytes)) = asset {
            let path = vault.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let mut state = AppState::setup(app_dir, Some(vault));
        state.open_note(note_rel);
        state.set_mode(EditorMode::Preview);
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        (root, rt)
    }

    /// Drive frames until the preview shows a decoded picture (not the full-width broken
    /// row): decoding is asynchronous even for local files.
    fn frame_until_image(rt: &mut Runtime<AppState>) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if rt
                .elements()
                .into_iter()
                .any(|e| e.role == "image" && e.rect[2] <= 40.0 && e.rect[3] <= 24.0)
            {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            rt.frame(0.0);
        }
    }

    // L2: preview loads a local vault image through Markdown::images (no network).
    #[test]
    fn preview_renders_a_local_vault_image() {
        let rgba: Vec<u8> = (0..32 * 16 * 4).map(|i| (i % 251) as u8).collect();
        let png = rune::ClipboardImage::from_rgba(32, 16, &rgba).unwrap();
        let (root, mut rt) = image_runtime(
            "ready",
            "sub/note.md",
            "![pic](../assets/pic.png)\n",
            Some(("assets/pic.png", png.png())),
        );
        assert!(frame_until_image(&mut rt), "the local vault image decodes and renders");
        let img = rt.elements().into_iter().find(|e| e.role == "image").expect("image element");
        assert_eq!(img.label.as_deref(), Some("pic"));
        assert!((img.rect[2] - 32.0).abs() < 0.5 && (img.rect[3] - 16.0).abs() < 0.5, "ready size {:?}", img.rect);
        assert!(
            rt.elements().iter().all(|e| e.text.as_deref() != Some("pic")),
            "a ready image draws no broken-image alt text"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // L2: a missing/invalid source falls back to the default missing glyph, no crash.
    #[test]
    fn preview_missing_image_keeps_the_default_glyph() {
        let (root, rt) = image_runtime("missing", "note.md", "![gone](missing.png)\n", None);
        let img = rt.elements().into_iter().find(|e| e.role == "image").expect("image element");
        assert_eq!(img.label.as_deref(), Some("gone"));
        assert!(
            rt.elements().iter().any(|e| e.text.as_deref() == Some("gone")),
            "the missing-image glyph is followed by the alt text"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // v22 sync-status: the cloud chip turns into a failure state and its tooltip carries the
    // error and the failure streak.
    #[test]
    fn status_sync_chip_shows_failure_state_and_tooltip() {
        let (root, mut rt) = runtime("sync-failure-chip");
        rt.update(|s, _| {
            s.sync.record_failure(1_700_000_000, "Hub 连接超时");
            s.sync.record_failure(1_700_000_100, "Hub 连接超时");
            s.sync.last_summary = "同步失败: Hub 连接超时".into();
            s.sync.status_short = "云: 失败 ×2".into();
        });
        rt.frame(0.0);
        let chip = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("status-sync"))
            .expect("sync chip");
        let help = chip.help.clone().unwrap_or_default();
        assert!(help.contains("连续 2 次失败"), "tooltip: {help}");
        assert!(help.contains("Hub 连接超时"), "tooltip: {help}");
        assert!(
            rt.elements().iter().any(|e| e.text.as_deref() == Some("云: 失败 ×2")),
            "failure label is rendered"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Micro-benchmark for the last-mile search smoothness work, run manually:
    /// `cargo test --release bench_search_typing_frames -- --ignored --nocapture`
    ///
    /// Types short queries into an 8000-note vault (three repetitions each, answer
    /// cache cleared) and prints the median peak frame time, median total frame time,
    /// the peak rebuilt-subtree count from the retained runtime and the synchronous
    /// query+apply time. Compare the numbers before/after a change (absolute values
    /// include the test harness; the ratios are what matter).
    #[test]
    #[ignore]
    fn bench_search_typing_frames() {
        use std::time::{Duration, Instant};
        let root = std::env::temp_dir()
            .join(format!("runenote-bench-search-silky-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        for i in 0..8000 {
            let body = format!(
                "# 笔记 {i}\n\n这是第 {i} 篇笔记，包含 数据库 备份 紫水晶 项目 中文测试 等内容。\n\
                 普通行 {i} lorem ipsum dolor sit amet\n\
                 另一行 今天天气不错 我们在做性能优化 搜索要丝滑\n"
            );
            fs::write(vault.join(format!("n{i:04}.md")), body).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt.update(|s, _| {
            s.search.mode = SearchMode::Body;
            s.search.query.focused = true;
        });
        rt.frame(0.0);

        // Settle one query first so the measured ones do not include the index sync.
        let settle = |rt: &mut Runtime<AppState>| {
            let mut frames = 0;
            let deadline = Instant::now() + Duration::from_secs(180);
            while rt.state.search.pending_at.is_some() || rt.state.search.searching {
                rt.frame(0.016);
                frames += 1;
                assert!(Instant::now() < deadline, "query never settled");
            }
            frames
        };
        rt.update(|s, _| {
            s.search.query = rune::TextEdit::new("中");
            s.schedule_refresh_search();
        });
        let warm_frames = settle(&mut rt);
        println!("warm-up query settled after {warm_frames} frames");

        for q in ["中", "中文", "中文测", "数", "数据", "数据库"] {
            let mut peaks = Vec::new();
            let mut totals = Vec::new();
            let mut rebuilds = Vec::new();
            for _ in 0..3 {
                // Clear the answer cache so every repetition really asks the worker.
                rt.update(|s, _| {
                    s.search.cache_clear();
                    s.search.query = rune::TextEdit::new(q);
                    s.schedule_refresh_search();
                });
                let mut total = Duration::ZERO;
                let mut peak = Duration::ZERO;
                let mut rebuilt_peak = 0usize;
                let deadline = Instant::now() + Duration::from_secs(60);
                loop {
                    let started = Instant::now();
                    rt.frame(0.016);
                    let dt = started.elapsed();
                    total += dt;
                    peak = peak.max(dt);
                    rebuilt_peak = rebuilt_peak.max(rt.frame_damage().rebuilt.len());
                    if rt.state.search.pending_at.is_none() && !rt.state.search.searching {
                        break;
                    }
                    assert!(Instant::now() < deadline, "{q:?} never settled");
                }
                peaks.push(peak);
                totals.push(total);
                rebuilds.push(rebuilt_peak);
            }
            peaks.sort();
            totals.sort();
            rebuilds.sort();
            // Query + UI-side apply, measured synchronously (the index is already warm).
            let started = Instant::now();
            rt.update(|s, _| s.refresh_search());
            let sync = started.elapsed();
            println!(
                "query {q:?}: peak median {:?} (min {:?} max {:?}) rebuilt median {} total median {:?} sync query+apply {:?} hits {}",
                peaks[1],
                peaks[0],
                peaks[2],
                rebuilds[1],
                totals[1],
                sync,
                rt.state.search.body_hits.len()
            );
        }
        // Idle frame cost with the result page on screen.
        let started = Instant::now();
        rt.frame(0.016);
        println!("idle frame after results: {:?}", started.elapsed());
        let _ = fs::remove_dir_all(&root);
    }

    // #78: 标签标题本身不超过上限时不加省略号，help 为空。
    #[test]
    fn short_tab_title_keeps_whole_and_no_help() {
        let (root, mut rt) = runtime("tab-short");
        rt.update(|s, _| s.tabs[0].title = "笔记.md".to_string());
        rt.frame(0.0);
        let visible = rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("tab-label-0"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert_eq!(visible, "笔记.md");
        let help = rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("tab-0"))
            .and_then(|e| e.help.clone())
            .unwrap_or_default();
        assert!(help.is_empty(), "short title has no tooltip: {help:?}");
        let _ = fs::remove_dir_all(&root);
    }
}
