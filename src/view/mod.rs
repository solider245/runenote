//! Root view: Obsidian-style shell (ribbon, sidebar, tabs, editor, right panel, status bar)
//! plus overlays.

pub mod editor;
pub mod icons;
pub mod mcp_view;
pub mod palette;
pub mod right_panel;
pub mod settings;
pub mod sidebar;
pub mod skills_view;

use rune::{Cx, El, Icon, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Toast, ToastRegion};

use crate::state::{AppState, RightTab, View};
use crate::theme;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.theme.resolve(cx.system_dark());
    let k = theme::kit_for(dark);
    let c = &k.c;
    let mut layer: Vec<El> = Vec::new();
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
    let body = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(c.bg_base)
        .child(tab_bar(s, &k))
        .child(
            row()
                .key("main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(ribbon(s, &k))
                .child(sidebar::build(s, &k))
                .child(el().w(1.0).h_full().fill(c.border_base))
                .child(editor::build(s, &k))
                .child(el().w(1.0).h_full().fill(c.border_base))
                .child(right_panel::build(s, &k)),
        )
        .child(status_bar(s, &k));
    rune_kit::root(body, layer)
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
        for (i, tab) in s.tabs.iter().enumerate() {
            let active = s.active_tab == Some(i);
            let title = if tab.dirty { format!("● {}", tab.title) } else { tab.title.clone() };
            let tab_el = row()
                .key(format!("tab-{i}"))
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(if active { c.bg_base } else { c.bg_deep })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.switch_tab(i))
                .child(
                    text(title)
                        .font(if active { k.ty.ui_medium } else { k.ty.ui })
                        .color(if active { c.text_base } else { c.text_muted }),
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
            bar = bar.child(tab_el);
        }
        bar = bar.child(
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
    } else {
        bar = bar.child(
            text(match s.view {
                View::Mcp => "MCP 管理器",
                View::Skills => "Skill 管理器",
                View::Notes => "笔记",
            })
            .font(k.ty.ui_medium)
            .color(c.text_muted),
        );
    }
    bar = bar.child(spacer()).child(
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
            .on_press(|s: &mut AppState| s.settings_open = true)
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
            item("ribbon-ai", &icons::SLIDERS, notes_active && s.right_tab == RightTab::Ai, s, k).on_press(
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
            item("ribbon-settings", &icons::SLIDERS, false, s, k).on_press(|s: &mut AppState| s.settings_open = true),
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
    let sync_color = if s.sync.running { c.text_accent } else { c.text_muted };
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
                .on_press(|s: &mut AppState| {
                    if !s.sync.running {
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
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.copy_short_sha(tx))
                .child(text(git).font(k.ty.small).color(c.text_muted)),
        )
        .child(text(ai).font(k.ty.small).color(c.text_muted).key("status-ai"))
        .child(
            row()
                .key("status-theme")
                .role("button")
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .hover(c.hover)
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
