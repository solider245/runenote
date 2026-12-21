//! Settings dialog: General, AI, Sync, Notify, Git, Plugins and About sections.

use rune::{El, TextEdit, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, Switch, TextInput};

use crate::state::{
    AiSearchScope, AppState, SettingsSection, SyncMode, ThemePref, APP_VERSION, RUNE_PINNED_REV,
};

pub fn build_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.settings_open {
        git_history_dialog(s, k, layer);
        return;
    }
    let c = &k.c;
    let mut nav = col().key("settings-nav").w(150.0).shrink_by(0.0).gap(2.0);
    for (i, sec) in SettingsSection::ALL.iter().enumerate() {
        let sec = *sec;
        let selected = s.settings_section == sec;
        nav = nav.child(
            row()
                .key(format!("settings-nav-{i}"))
                .role("button")
                .w_full()
                .h(30.0)
                .px(10.0)
                .center_y()
                .radius(6.0)
                .fill(if selected { c.layer_03 } else { rune::Color::TRANSPARENT })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.settings_section = sec)
                .child(
                    text(sec.label())
                        .font(if selected { k.ty.ui_medium } else { k.ty.ui })
                        .color(if selected { c.text_base } else { c.text_muted }),
                ),
        );
    }
    let content = match s.settings_section {
        SettingsSection::General => general_section(s, k),
        SettingsSection::Ai => ai_section(s, k),
        SettingsSection::Sync => sync_section(s, k),
        SettingsSection::Notify => notify_section(s, k),
        SettingsSection::Git => git_section(s, k),
        SettingsSection::Plugins => plugins_section(s, k),
        SettingsSection::About => about_section(s, k),
    };
    let body = col()
        .key("settings-body")
        .w_full()
        .h_full()
        .gap(10.0)
        .child(settings_search_box(s, k))
        .child(
            row()
                .key("settings-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(14.0)
                .child(nav)
                .child(el().w(1.0).h_full().fill(c.border_base))
                .child(
                    col()
                        .key("settings-content")
                        .grow(1.0)
                        .min_w(0.0)
                        .min_h(0.0)
                        .scroll(rune::ScrollSpec::default())
                        .gap(10.0)
                        .child(content),
                ),
        );
    let footer = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("关闭")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| {
                    s.settings_open = false;
                })
                .build(k)
                .key("settings-close"),
        )
        .child(
            Button::new("保存设置")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut AppState| {
                    apply_settings(s);
                    s.set_toast("设置已保存");
                })
                .build(k)
                .key("settings-save"),
        );
    Dialog::new("settings", "设置")
        .open(s.settings_open)
        .width(780.0)
        // v0.5.0: +60 for the search row so the longest sections (Sync) keep every
        // control inside the visible viewport.
        .height(680.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| {
            s.settings_open = false;
        })
        .child(body)
        .footer(footer)
        .build(k, layer);
    git_history_dialog(s, k, layer);
}

/// v0.5.0 settings-center search: the query matches section keywords
/// ([`crate::state::settings_search_matches`]); each result jumps straight to that
/// section and clears the box. An empty query renders only the input.
fn settings_search_box(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let query = s.settings_search.text.trim();
    let box_el = col().w_full().gap(6.0).child(
        TextInput::new(&s.settings_search)
            .placeholder("搜索设置…（模型 / 主题 / 同步 / 插件）")
            .width(None)
            .on_edit(|s: &mut AppState| &mut s.settings_search)
            .build(k)
            .key("settings-search"),
    );
    if query.is_empty() {
        return box_el;
    }
    let matches = crate::state::settings_search_matches(query);
    if matches.is_empty() {
        return box_el.child(
            text("没有匹配的设置项").font(k.ty.small).color(c.text_muted).key("settings-search-empty"),
        );
    }
    let mut results = row().key("settings-search-results").w_full().gap(4.0).items_center();
    for sec in matches {
        results = results.child(
            Button::new(format!("跳到：{}", sec.label()))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    s.settings_section = sec;
                    s.settings_search = TextEdit::new("");
                })
                .build(k)
                .key(format!("settings-search-result-{}", sec.key())),
        );
    }
    box_el.child(results)
}

fn heading(k: &Kit, title: &str) -> El {
    text(title).font(k.ty.ui_medium).color(k.c.text_base)
}

fn hint(k: &Kit, msg: &str) -> El {
    text(msg).font(k.ty.small).color(k.c.text_muted).wrap().wrap_anywhere()
}

fn field_wrap(k: &Kit, label: &str, el: El, help: Option<&str>) -> El {
    let mut c = col().w_full().gap(4.0).child(text(label).font(k.ty.small).color(k.c.text_muted)).child(el);
    if let Some(h) = help {
        c = c.child(text(h).font(k.ty.small).color(k.c.text_faint).wrap().wrap_anywhere());
    }
    c
}

/// 同步模式徽标（#76）：Hub / S3 / 未配置，与 `SyncConfig::sync_mode`（即 `configured`）
/// 同一套判定，只展示不做网络决策。
fn sync_mode_badge(k: &Kit, mode: SyncMode) -> El {
    let (label, color) = match mode {
        SyncMode::Hub => (format!("{} · 已配置", mode.label()), k.c.text_accent),
        SyncMode::S3 => (format!("{} 兼容 · 已配置", mode.label()), k.c.text_base),
        SyncMode::Unconfigured => (mode.label().to_string(), k.c.text_faint),
    };
    row().gap(4.0).items_center()
        .child(text("同步模式").font(k.ty.small).color(k.c.text_muted))
        .child(
            el()
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .fill(k.c.layer_01)
                .center_y()
                .child(text(label).font(k.ty.small).color(color)),
        )
}

/// 设置各分区底部的「恢复此分区默认」：首次点击进入 5 s 二次确认（按钮文案变
/// 「再点一次确认」），再点才重置该分区的 Config 字段与同步的 SettingsEdits 并 persist；
/// `app::poll` 过期后自动取消。只重置该分区，不删 vault 笔记和插件数据。key 稳定，
/// 便于 GUI 测试（如 `settings-reset-general`）。
fn settings_reset_button(s: &AppState, k: &Kit, sec: SettingsSection) -> El {
    let pending = s.settings_reset_section == Some(sec);
    let label = if pending { "再点一次确认" } else { "恢复此分区默认" };
    let sec_key = sec.key();
    let sec_for_move = sec;
    row()
        .w_full()
        .gap(8.0)
        .child(
            Button::new(label)
                .variant(if pending {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Ghost
                })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    if pending {
                        s.reset_settings_section(sec_for_move);
                        s.settings_reset_section = None;
                        s.settings_reset_until = None;
                    } else {
                        s.settings_reset_section = Some(sec_for_move);
                        s.settings_reset_arm = true;
                        s.set_toast(format!(
                            "再点一次「{}」将恢复 {} 默认（5 秒后自动取消）",
                            label,
                            sec_for_move.label()
                        ));
                    }
                })
                .build(k)
                .key(format!("settings-reset-{sec_key}")),
        )
}

fn general_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let idx = match s.theme {
        ThemePref::System => 0,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    };
    let font_idx = crate::state::EDITOR_FONT_PRESETS
        .iter()
        .position(|(_, size, _)| (*size - s.config.editor_font_size).abs() < 0.01);
    let font_labels: Vec<&str> = crate::state::EDITOR_FONT_PRESETS.iter().map(|(l, _, _)| *l).collect();
    let font_hint = format!(
        "当前 {:.0}pt / 行高 {:.1}pt（config.json 的 editor_font_size / editor_line_height）",
        s.config.editor_font_size, s.config.editor_line_height
    );
    let vault = s
        .vault
        .as_ref()
        .map(|v| v.root.to_string_lossy().to_string())
        .unwrap_or_else(|| "(未打开)".into());
    col().w_full().gap(12.0)
        .child(heading(k, "通用"))
        .child(field_wrap(k, "主题", SegmentedControl::new(&["跟随系统", "浅色", "深色"], Some(idx))
            .on_pick(|s: &mut AppState, i, _| {
                s.theme = match i { 0 => ThemePref::System, 1 => ThemePref::Light, _ => ThemePref::Dark };
                s.config.theme = s.theme;
                s.persist_config();
            })
            .build(k)
            .key("settings-theme"), None))
        .child(field_wrap(k, "编辑器字号", SegmentedControl::new(&font_labels, font_idx)
            .on_pick(|s: &mut AppState, i, _| {
                if let Some((_, size, line)) = crate::state::EDITOR_FONT_PRESETS.get(i) {
                    s.config.editor_font_size = *size;
                    s.config.editor_line_height = *line;
                    s.persist_config();
                }
            })
            .build(k)
            .key("settings-editor-font"), Some(font_hint.as_str())))
        .child(field_wrap(k, "Vault 路径", row().w_full().gap(8.0).items_center()
            .child(text(vault).font(k.ty.ui).color(c.text_base).wrap().wrap_anywhere().shrink().key("settings-vault-path"))
            .child(Button::new("切换 Vault…")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.open_vault_switcher())
                .build(k)
                .key("settings-vault-switch")), None))
        .child(field_wrap(k, "自动保存", Switch::new(s.config.autosave)
            .label("停手 2 秒后自动保存（仅 dirty 时写入）")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.config.autosave = !s.config.autosave;
                s.persist_config();
            })
            .build(k)
            .key("settings-autosave"), Some("关闭后仍可在 ⌘S 或切换标签页时保存；切换标签页前总会保存 dirty 文档")))
        .child(field_wrap(k, "搜索命中上限", TextInput::new(&s.edits.search_max_hits)
            .width(None)
            .placeholder("100")
            .on_edit(|s: &mut AppState| &mut s.edits.search_max_hits)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-search-max-hits"), Some("正文搜索最多返回多少条命中（1–1000，越界自动收敛）")))
        .child(layout_settings_group(s, k))
        .child(views_settings_group(s, k))
        .child(config_paths_group(s, k))
        .child(settings_reset_button(s, k, SettingsSection::General))
}

/// The three hand-editable config files: `(key suffix, label, path)`. The app config always
/// exists; the two vault files are only known once a vault is open.
fn config_file_paths(s: &AppState) -> [(&'static str, &'static str, Option<String>); 3] {
    let vault = s.vault.as_ref().map(|v| v.root.clone());
    [
        ("config", "应用配置", Some(s.app_dir.join("config.json").display().to_string())),
        (
            "layouts",
            "布局覆盖",
            vault.as_ref().map(|r| r.join(".runenote/layouts.json").display().to_string()),
        ),
        (
            "views",
            "虚拟视图",
            vault.as_ref().map(|r| r.join(".runenote/views.json").display().to_string()),
        ),
    ]
}

/// v0.5.0 (#4): make the scattered config files visible from the settings page instead of
/// hiding them. The page stays the central entry; JSON is the advanced escape hatch.
fn config_paths_group(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut group = col()
        .key("settings-config-paths")
        .w_full()
        .gap(4.0)
        .child(heading(k, "配置文件位置"))
        .child(
            text("以下 JSON 是高级入口；日常修改请用本页设置。")
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere(),
        );
    for (key, label, path) in config_file_paths(s) {
        let value = match path {
            Some(p) => text(p).font(k.ty.mono).color(c.text_base),
            None => text("打开 Vault 后显示").font(k.ty.small).color(c.text_faint),
        };
        group = group.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(text(label).font(k.ty.small).color(c.text_muted).w(64.0).shrink_by(0.0))
                .child(value.wrap().wrap_anywhere().key(format!("settings-config-path-{key}"))),
        );
    }
    group.child(
        Button::new("打开应用数据目录")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut AppState| s.open_app_dir())
            .build(k)
            .key("settings-open-app-dir"),
    )
}

// ---------------------------------------------------------------------------
// 布局：三套预设 + 当前布局自定义（写入 app_dir/layouts.json）
// ---------------------------------------------------------------------------

/// Width step of the left/right pane steppers (logical pixels).
const LAYOUT_WIDTH_STEP: u32 = 20;
/// Reading-column step.
const LAYOUT_READING_STEP: u32 = 20;
/// Editor/preview split-ratio step.
const LAYOUT_SPLIT_STEP: f32 = 0.05;

fn step_u32(current: u32, up: bool, step: u32) -> u32 {
    if up { current.saturating_add(step) } else { current.saturating_sub(step) }
}

fn step_f32(current: f32, up: bool, step: f32) -> f32 {
    let next = if up { current + step } else { current - step };
    (next * 100.0).round() / 100.0
}

/// Apply `change` to the active preset, then persist `layouts.json`. On a write
/// failure the in-memory config is rolled back and a toast explains why; on
/// success the panel widths are re-synced and a toast confirms the save.
fn mutate_active_layout(
    s: &mut AppState,
    change: impl FnOnce(&mut crate::layout::LayoutPreset),
) {
    let name = s.active_layout_name().to_string();
    let before = s.layout_config.clone();
    let mut preset = s.effective_layout().clone();
    change(&mut preset);
    if !s.layout_config.set_preset(&name, preset) {
        s.set_toast("布局修改失败：无效的布局名");
        return;
    }
    persist_layout(s, before, "布局已保存");
}

fn persist_layout(
    s: &mut AppState,
    before: crate::layout::LayoutConfig,
    success: &str,
) -> bool {
    if let Err(e) = s.layout_config.save(&s.app_dir) {
        s.layout_config = before;
        s.set_toast(format!("保存布局失败：{e}"));
        return false;
    }
    // Re-read (also re-syncs the panel widths); the direct copy keeps the widths
    // right even when the file signature happens to match.
    s.reload_layout_config();
    let preset = s.effective_layout();
    let (left, right) = (preset.left.width as f32, preset.right.width as f32);
    s.left_width = left;
    s.right_width = right;
    s.set_toast(success.to_string());
    true
}

fn reset_active_layout(s: &mut AppState) {
    let name = s.active_layout_name().to_string();
    let before = s.layout_config.clone();
    s.layout_config.reset_preset(&name);
    persist_layout(s, before, &format!("已重置布局「{name}」"));
}

/// One clickable preset card; the active one is highlighted.
fn layout_preset_card(s: &AppState, k: &Kit, id: crate::layout::PresetId) -> El {
    let name = id.as_str();
    let active = s.active_layout_name() == name;
    let preset = s.layout_config.preset(name).cloned().unwrap_or_else(|| id.preset());
    let center = match preset.center.mode {
        crate::layout::CenterMode::Preview => "预览",
        crate::layout::CenterMode::Edit => "编辑",
        crate::layout::CenterMode::Split => "分栏",
    };
    let summary = format!(
        "左{} {}px · 中{} · 右{} {}px",
        if preset.left.visible { "显示" } else { "隐藏" },
        preset.left.width,
        center,
        if preset.right.visible { "显示" } else { "隐藏" },
        preset.right.width,
    );
    col()
        .key(format!("layout-preset-{name}"))
        .role("button")
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .padding(8.0)
        .radius(6.0)
        .fill(if active { k.c.layer_03 } else { k.c.layer_01 })
        .hover(k.c.hover)
        .on_press(move |s: &mut AppState| {
            s.set_layout(name);
        })
        .child(
            text(id.label())
                .font(if active { k.ty.ui_medium } else { k.ty.ui })
                .color(if active { k.c.text_base } else { k.c.text_muted }),
        )
        .child(text(summary).font(k.ty.small).color(k.c.text_faint).wrap().wrap_anywhere())
}

fn layout_visible_switch(
    k: &Kit,
    label: &str,
    on: bool,
    key: &str,
    flip: fn(&mut crate::layout::LayoutPreset),
) -> El {
    Switch::new(on)
        .label(label)
        .control_size(ControlSize::Small)
        .on_toggle(move |s: &mut AppState| mutate_active_layout(s, flip))
        .build(k)
        .key(key)
}

/// `label  −  value  +` row; `dec` / `inc` change the active preset.
fn layout_number_row(
    k: &Kit,
    label: &str,
    value: &str,
    key: &str,
    dec: fn(&mut crate::layout::LayoutPreset),
    inc: fn(&mut crate::layout::LayoutPreset),
) -> El {
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(spacer())
        .child(
            Button::new("−")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |s: &mut AppState| mutate_active_layout(s, dec))
                .build(k)
                .key(format!("{key}-dec")),
        )
        .child(
            text(value.to_string())
                .font(k.ty.small)
                .color(k.c.text_base)
                .key(key),
        )
        .child(
            Button::new("+")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |s: &mut AppState| mutate_active_layout(s, inc))
                .build(k)
                .key(format!("{key}-inc")),
        )
}

fn layout_preset_controls(preset: &crate::layout::LayoutPreset, k: &Kit) -> El {
    let mode_idx = crate::layout::CenterMode::ALL
        .iter()
        .position(|m| *m == preset.center.mode)
        .unwrap_or(0);
    col()
        .w_full()
        .gap(6.0)
        .child(text("当前布局自定义").font(k.ty.ui_medium).color(k.c.text_base))
        .child(
            col().w_full().gap(4.0)
                .child(layout_visible_switch(k, "左栏", preset.left.visible, "layout-left-visible", |p| {
                    p.left.visible = !p.left.visible
                }))
                .child(layout_number_row(
                    k,
                    "左栏宽度",
                    &format!("{}px", preset.left.width),
                    "layout-left-width",
                    |p| p.left.width = step_u32(p.left.width, false, LAYOUT_WIDTH_STEP),
                    |p| p.left.width = step_u32(p.left.width, true, LAYOUT_WIDTH_STEP),
                )),
        )
        .child(
            col().w_full().gap(4.0)
                .child(layout_visible_switch(k, "右栏", preset.right.visible, "layout-right-visible", |p| {
                    p.right.visible = !p.right.visible
                }))
                .child(layout_number_row(
                    k,
                    "右栏宽度",
                    &format!("{}px", preset.right.width),
                    "layout-right-width",
                    |p| p.right.width = step_u32(p.right.width, false, LAYOUT_WIDTH_STEP),
                    |p| p.right.width = step_u32(p.right.width, true, LAYOUT_WIDTH_STEP),
                )),
        )
        .child(
            row().w_full().gap(8.0).items_center()
                .child(text("中栏模式").font(k.ty.small).color(k.c.text_muted))
                .child(
                    SegmentedControl::new(&["预览", "编辑", "分栏"], Some(mode_idx))
                        .on_pick(|s: &mut AppState, i, _| {
                            mutate_active_layout(s, |p| {
                                p.center.mode = crate::layout::CenterMode::ALL[i.min(2)]
                            })
                        })
                        .build(k)
                        .key("layout-center-mode"),
                ),
        )
        .child(layout_number_row(
            k,
            "分栏比例",
            &format!("{:.0}%", preset.center.split_ratio * 100.0),
            "layout-split-ratio",
            |p| p.center.split_ratio = step_f32(p.center.split_ratio, false, LAYOUT_SPLIT_STEP),
            |p| p.center.split_ratio = step_f32(p.center.split_ratio, true, LAYOUT_SPLIT_STEP),
        ))
        .child(layout_number_row(
            k,
            "阅读列宽",
            &format!("{}px", preset.center.reading_width),
            "layout-reading-width",
            |p| p.center.reading_width = step_u32(p.center.reading_width, false, LAYOUT_READING_STEP),
            |p| p.center.reading_width = step_u32(p.center.reading_width, true, LAYOUT_READING_STEP),
        ))
}

fn layout_settings_group(s: &AppState, k: &Kit) -> El {
    let active = s.active_layout_name().to_string();
    let preset = s.effective_layout().clone();
    let mut cards = row().w_full().gap(6.0);
    for id in crate::layout::PresetId::ALL {
        cards = cards.child(layout_preset_card(s, k, id));
    }
    let custom: Vec<String> = s
        .layout_preset_names()
        .into_iter()
        .filter(|n| crate::layout::PresetId::from_name(n).is_none())
        .collect();
    let mut group = col().w_full().gap(8.0)
        .child(
            row().w_full().gap(6.0).items_center()
                .child(text("布局").font(k.ty.ui_medium).color(k.c.text_base))
                .child(spacer())
                .child(
                    text(format!("当前：{active}"))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .key("layout-active"),
                ),
        )
        .child(cards);
    if !custom.is_empty() {
        let mut row_el = row().w_full().gap(6.0).items_center()
            .child(text("自定义").font(k.ty.small).color(k.c.text_muted));
        for name in custom {
            let label = s
                .layout_config
                .preset(&name)
                .map(|p| p.label.clone())
                .unwrap_or_else(|| name.clone());
            let picked = name.clone();
            row_el = row_el.child(
                Button::new(label)
                    .variant(if active == name {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut AppState| {
                        s.set_layout(&picked);
                    })
                    .build(k)
                    .key(format!("layout-custom-{name}")),
            );
        }
        group = group.child(row_el);
    }
    group
        .child(layout_preset_controls(&preset, k))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(
                    Button::new("重置当前布局")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| reset_active_layout(s))
                        .build(k)
                        .key("layout-reset"),
                )
                .child(
                    text(format!("layouts.json：{}", crate::layout::layout_path(&s.app_dir).display()))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .wrap()
                        .wrap_anywhere()
                        .key("layout-path"),
                ),
        )
        .child(hint(k, "可手动编辑 layouts.json 新增命名布局（custom）；回到窗口后自动重载。宽度范围：左右栏 160–560，阅读列 480–1200，分栏比例 20–80%。"))
}

// ---------------------------------------------------------------------------
// 虚拟视图（保存的搜索）：列表 + 打开/删除
// ---------------------------------------------------------------------------

fn views_settings_group(s: &AppState, k: &Kit) -> El {
    let path = s
        .views_store
        .as_ref()
        .map(|st| st.path().display().to_string())
        .unwrap_or_else(|| "（未打开 Vault）".to_string());
    let views = s.saved_views();
    let mut page = col().w_full().gap(6.0)
        .child(
            row().w_full().gap(6.0).items_center()
                .child(text("虚拟视图（保存的搜索）").font(k.ty.ui_medium).color(k.c.text_base))
                .child(spacer())
                .child(
                    text(format!("{} 个", views.len()))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .key("views-count"),
                ),
        )
        .child(hint(k, &format!("保存在 {path}（vault 内隐藏目录，不参与笔记扫描/同步）；可手动编辑，此处支持新建、打开与删除。")));
    if views.is_empty() {
        page = page.child(
            col()
                .key("views-empty")
                .w_full()
                .padding(10.0)
                .gap(4.0)
                .radius(6.0)
                .fill(k.c.layer_01)
                .child(text("还没有保存的视图").font(k.ty.small).color(k.c.text_muted))
                .child(
                    text("视图 = 名称 + 关键词/标题/文件夹/标签；用下方表单新建，或直接手写 views.json。")
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .wrap()
                        .wrap_anywhere(),
                ),
        );
    }
    for view in views {
        let id = view.id.clone();
        let open_id = id.clone();
        let delete_id = id.clone();
        let mut detail = Vec::new();
        if !view.query.trim().is_empty() {
            detail.push(format!("关键词「{}」", view.query.trim()));
        }
        if let Some(folder) = &view.folder {
            if !folder.trim().is_empty() {
                detail.push(format!("文件夹 {folder}"));
            }
        }
        if let Some(tags) = &view.tags {
            if !tags.is_empty() {
                detail.push(format!("标签 {}", tags.join(", ")));
            }
        }
        let detail = if detail.is_empty() {
            "匹配全部笔记".to_string()
        } else {
            detail.join(" · ")
        };
        let active = s.active_view_id.as_deref() == Some(id.as_str());
        page = page.child(
            row()
                .key(format!("settings-view-{id}"))
                .w_full()
                .gap(6.0)
                .items_center()
                .padding(6.0)
                .radius(4.0)
                .fill(if active { k.c.layer_03 } else { k.c.layer_01 })
                .child(text(view.name.clone()).font(k.ty.ui).color(k.c.text_base))
                .child(
                    text(detail)
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    Button::new("打开")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(move |s: &mut AppState| {
                            s.open_saved_view(&open_id);
                        })
                        .build(k)
                        .key(format!("settings-view-open-{id}")),
                )
                .child(
                    Button::new("删除")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(move |s: &mut AppState| {
                            s.remove_saved_view(&delete_id);
                        })
                        .build(k)
                        .key(format!("settings-view-delete-{id}")),
                ),
        );
    }
    page.child(views_new_form(s, k))
}

/// Compact 「新建视图」 form: name, keyword/title query, folder and comma-separated
/// tags, plus the 「添加视图」 button. Editing an existing view stays JSON-only.
fn views_new_form(s: &AppState, k: &Kit) -> El {
    col().w_full().gap(4.0)
        .child(text("新建视图").font(k.ty.small).color(k.c.text_muted))
        .child(
            row().w_full().gap(6.0).items_center()
                .child(col().grow(1.2).min_w(0.0).child(
                    TextInput::new(&s.edits.view_new_name)
                        .width(None)
                        .placeholder("名称（必填）")
                        .on_edit(|s: &mut AppState| &mut s.edits.view_new_name)
                        .build(k)
                        .key("view-add-name"),
                ))
                .child(col().grow(1.0).min_w(0.0).child(
                    TextInput::new(&s.edits.view_new_query)
                        .width(None)
                        .placeholder("关键词/标题")
                        .on_edit(|s: &mut AppState| &mut s.edits.view_new_query)
                        .build(k)
                        .key("view-add-query"),
                ))
                .child(col().grow(0.8).min_w(0.0).child(
                    TextInput::new(&s.edits.view_new_folder)
                        .width(None)
                        .placeholder("文件夹（可选）")
                        .on_edit(|s: &mut AppState| &mut s.edits.view_new_folder)
                        .build(k)
                        .key("view-add-folder"),
                ))
                .child(col().grow(0.8).min_w(0.0).child(
                    TextInput::new(&s.edits.view_new_tags)
                        .width(None)
                        .placeholder("tags（逗号分隔）")
                        .on_edit(|s: &mut AppState| &mut s.edits.view_new_tags)
                        .build(k)
                        .key("view-add-tags"),
                ))
                .child(
                    Button::new("添加视图")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .on_press(add_view_from_form)
                        .build(k)
                        .key("view-add-save"),
                ),
        )
        .child(hint(k, "名称必填；关键词/标题按空格分词；文件夹为 vault 相对前缀；tags 用逗号分隔。编辑已有视图暂未接入，可手改 views.json。"))
}

/// Read the 「新建视图」 form, save through the state layer and clear the inputs on
/// success. Validation errors (empty/duplicate name, save failure) stay in the form
/// and are shown as a toast.
fn add_view_from_form(s: &mut AppState) {
    let name = s.edits.view_new_name.text.trim().to_string();
    let query = s.edits.view_new_query.text.trim().to_string();
    let folder = s.edits.view_new_folder.text.trim().to_string();
    let folder = (!folder.is_empty()).then_some(folder);
    let tags: Vec<String> = s
        .edits
        .view_new_tags
        .text
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    let tags = (!tags.is_empty()).then_some(tags);
    match s.add_saved_view(&name, &query, folder, tags) {
        Ok(_) => {
            s.edits.view_new_name = TextEdit::new("");
            s.edits.view_new_query = TextEdit::new("");
            s.edits.view_new_folder = TextEdit::new("");
            s.edits.view_new_tags = TextEdit::new("");
        }
        Err(e) => s.set_toast(e),
    }
}

fn ai_section(s: &AppState, k: &Kit) -> El {
    let mut page = col().w_full().gap(10.0)
        .child(heading(k, "AI（OpenAI 兼容）"))
        .child(hint(k, "三个角色共用 OpenAI 兼容协议：Chat 是默认网关与 key；Embedding / Vision 的地址、key 留空即继承，model 留空表示不启用。"))
        .child(text("Chat（对话）").font(k.ty.ui_medium).color(k.c.text_base))
        .child(field_wrap(k, "Base URL", TextInput::new(&s.edits.ai_base_url)
            .width(None)
            .placeholder("https://api.openai.com/v1")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_base_url)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-base-url"), Some("接口根地址，请求会发往 {base}/chat/completions；使用 SSE 流式接收")))
        .child(field_wrap(k, "API Key", TextInput::new(&s.edits.ai_api_key)
            .width(None)
            .secure()
            .placeholder("sk-…")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_api_key)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-key"), Some("仅保存在本机应用目录的 config.json；界面以圆点掩码显示，日志不输出")))
        .child(field_wrap(k, "模型", TextInput::new(&s.edits.ai_model)
            .width(None)
            .placeholder("gpt-4o-mini")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_model)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-model"), None))
        .child(ai_role_status(s, k, crate::ai_config::AiRole::Chat))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("从 /models 选择").variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        apply_settings(s);
                        s.toggle_ai_models();
                    }).build(k).key("settings-ai-models-toggle"))
                .child(text(format!("共 {} 个可选模型", s.ai.models.len()))
                    .font(k.ty.small).color(k.c.text_faint).key("settings-ai-models-count")),
        );
    // Dropdown filled from `GET /models` (the same call the connection test uses).
    if s.ai.models_open {
        let mut list = col().key("settings-ai-models").w_full().gap(2.0).px(6.0).py(6.0).radius(6.0)
            .fill(k.c.layer_02);
        if s.ai.models.is_empty() {
            list = list.child(text("正在获取 /models …").font(k.ty.small).color(k.c.text_muted));
        }
        for (i, model) in s.ai.models.iter().enumerate() {
            let picked = model.clone();
            list = list.child(
                row()
                    .key(format!("settings-ai-model-{i}"))
                    .role("button")
                    .w_full()
                    .py(3.0)
                    .px(5.0)
                    .radius(4.0)
                    .hover(k.c.hover)
                    .on_press(move |s: &mut AppState| s.select_ai_model(&picked))
                    .child(text(model.clone()).font(k.ty.small).color(k.c.text_base).truncate()),
            );
        }
        page = page.child(list);
    }
    page
        .child(field_wrap(k, "Max tokens", TextInput::new(&s.edits.ai_max_tokens)
            .width(None)
            .placeholder("4096")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_max_tokens)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-max-tokens"), Some("单次回复上限；推理模型建议 4096 以上，填 0/非数字会回落 4096")))
        .child(field_wrap(k, "Temperature", TextInput::new(&s.edits.ai_temperature)
            .width(None)
            .placeholder("0.7")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_temperature)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-temperature"), Some("采样温度 0–2：越小越稳定、越大越发散；留空或越界回落到 0.7")))
        .child(temperature_chips(k))
        .child(text("相关笔记检索（多笔记 P1）").font(k.ty.ui_medium).color(k.c.text_base))
        .child(hint(k, "普通自定义提问会自动附上本地检索到的相关笔记；「查笔记」按钮共用同一套范围与预算。没有任何命中时按原样提问，不阻塞。"))
        .child(field_wrap(k, "自动附相关笔记", Switch::new(s.edits.ai_search_auto_attach)
            .label("提问时自动附带检索到的相关笔记")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.edits.ai_search_auto_attach = !s.edits.ai_search_auto_attach;
                apply_settings(s);
                s.set_toast(if s.edits.ai_search_auto_attach {
                    "自动附相关笔记：开启"
                } else {
                    "自动附相关笔记：关闭（「查笔记」按钮仍可用）"
                });
            })
            .build(k).key("settings-ai-search-auto"), Some("关闭后只有显式点「查笔记」才检索；来源列表与日志只记元数据，不记正文。")))
        .child(field_wrap(k, "只检索当前文件夹", Switch::new(s.edits.ai_search_current_folder)
            .label("范围 = 当前笔记所在目录及子树（关闭 = 全库）")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.edits.ai_search_current_folder = !s.edits.ai_search_current_folder;
                apply_settings(s);
                s.set_toast(format!(
                    "相关笔记检索范围：{}",
                    if s.edits.ai_search_current_folder {
                        AiSearchScope::CurrentFolder.label()
                    } else {
                        AiSearchScope::Vault.label()
                    }
                ));
            })
            .build(k).key("settings-ai-search-folder"), Some("没有打开的笔记时自动回退全库，并在来源列表/AI 面板标明。")))
        .child(field_wrap(k, "附带笔记数（top-k）", TextInput::new(&s.edits.ai_search_top_k)
            .width(None)
            .placeholder("6")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_search_top_k)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-search-top-k"), Some("一次请求最多附几篇，范围 1–20；填 0/非数字会夹到下限。")))
        .child(field_wrap(k, "每篇片段字符", TextInput::new(&s.edits.ai_search_snippet_chars)
            .width(None)
            .placeholder("600")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_search_snippet_chars)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-search-snippet"), Some("每篇相关笔记保留的字符数，范围 100–4000。")))
        .child(field_wrap(k, "总字符预算", TextInput::new(&s.edits.ai_search_total_chars)
            .width(None)
            .placeholder("4000")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_search_total_chars)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-search-total"), Some("整个「相关笔记」段的字符上限，范围 200–20000；超出会截断并在提示里说明。")))
        .child(field_wrap(k, "发送前确认（推荐开启）", Switch::new(s.edits.ai_confirm_before_send)
            .label("AI 动作先出草稿，点「发送」才请求网关")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.edits.ai_confirm_before_send = !s.edits.ai_confirm_before_send;
                apply_settings(s);
                s.set_toast(if s.edits.ai_confirm_before_send {
                    "发送前确认：开启"
                } else {
                    "发送前确认：关闭（应用前 diff 确认仍强制）"
                });
            })
            .build(k).key("settings-ai-confirm-before-send"),
            Some("关掉它只会跳过发送前草稿；AI 写回笔记前的 diff 确认始终保留，不可关闭。")))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("测试连接").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        apply_settings(s);
                        s.start_ai_test();
                    }).build(k).key("ai-test"))
                .child(match &s.ai_test_result {
                    Some(r) => text(crate::ai::test_connection_line(r, s.ai_test_duration_ms())).font(k.ty.small).color(k.c.text_muted).key("ai-test-result"),
                    None => text("调用 GET /models 验证连接").font(k.ty.small).color(k.c.text_faint).key("ai-test-result"),
                }),
        )
        .child(ai_role_group(s, k, crate::ai_config::AiRole::Embedding))
        .child(ai_role_group(s, k, crate::ai_config::AiRole::Vision))
        .child(ai_validation(s, k))
        .child(hint(k, "AI 只返回文本，不会写入任何文件。当前笔记正文超过 24000 字符时会被截断后附加到系统提示词，聊天历史只保留最近 12 条且总长不超过 24000 字符。"))
        .child(settings_reset_button(s, k, SettingsSection::Ai))
}

/// One editable role slot (Embedding / Vision): base URL, key and model plus the
/// effective status. Empty address/key inherit the Chat defaults; an empty model
/// disables the capability. The key input is secure and the status only ever
/// shows whether a key is configured (and its length).
fn ai_role_group(s: &AppState, k: &Kit, role: crate::ai_config::AiRole) -> El {
    use crate::ai_config::AiRole;
    let prefix = role.as_str();
    let (title, intro, base, key, model) = match role {
        AiRole::Embedding => (
            "Embedding（向量 / 相关笔记）",
            "用于本地语义索引与「相关笔记」排序。",
            &s.edits.ai_embedding_base_url,
            &s.edits.ai_embedding_api_key,
            &s.edits.ai_embedding_model,
        ),
        AiRole::Vision => (
            "Vision（看图）",
            "只在明确点「让 AI 看这张图」时使用。",
            &s.edits.ai_vision_base_url,
            &s.edits.ai_vision_api_key,
            &s.edits.ai_vision_model,
        ),
        AiRole::Chat => unreachable!("chat fields are rendered inline"),
    };
    let base_edit: fn(&mut AppState) -> &mut TextEdit = match role {
        AiRole::Embedding => |s| &mut s.edits.ai_embedding_base_url,
        AiRole::Vision => |s| &mut s.edits.ai_vision_base_url,
        AiRole::Chat => unreachable!(),
    };
    let key_edit: fn(&mut AppState) -> &mut TextEdit = match role {
        AiRole::Embedding => |s| &mut s.edits.ai_embedding_api_key,
        AiRole::Vision => |s| &mut s.edits.ai_vision_api_key,
        AiRole::Chat => unreachable!(),
    };
    let model_edit: fn(&mut AppState) -> &mut TextEdit = match role {
        AiRole::Embedding => |s| &mut s.edits.ai_embedding_model,
        AiRole::Vision => |s| &mut s.edits.ai_vision_model,
        AiRole::Chat => unreachable!(),
    };
    let mut group = col().w_full().gap(6.0)
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_base))
        .child(hint(k, intro))
        .child(ai_text_field(k, "Base URL", base, format!("settings-ai-{prefix}-base-url"),
            "留空继承默认网关（上方 Chat 的 Base URL）", None, false, base_edit))
        .child(ai_text_field(k, "API Key", key, format!("settings-ai-{prefix}-key"),
            "留空继承默认 key", Some("只显示是否已配置与长度；内容绝不打印"), true, key_edit))
        .child(ai_text_field(k, "模型", model, format!("settings-ai-{prefix}-model"),
            "留空=不启用", None, false, model_edit))
        .child(ai_role_status(s, k, role));
    if role == AiRole::Embedding {
        group = group.child(embedding_index_group(s, k));
    }
    group
}

/// Embedding index controls under the Embedding role: status/count, build (or
/// rebuild), progress + cancel while a build runs, and a guarded reset. With the
/// role disabled only a hint is shown, never a clickable build button.
fn embedding_index_group(s: &AppState, k: &Kit) -> El {
    let mut group = col()
        .w_full()
        .gap(4.0)
        .child(text("相关笔记索引").font(k.ty.small).color(k.c.text_muted));
    if !s.embedding_role_enabled() {
        return group.child(
            text("先在 Embedding 配置 model 后启用（model 留空表示不启用）。")
                .font(k.ty.small)
                .color(k.c.text_faint)
                .wrap()
                .wrap_anywhere()
                .key("embedding-index-disabled"),
        );
    }
    let building = s.embed_index.building;
    let len = s.embedding_index_len();
    let processed = s.embed_index.processed.load(std::sync::atomic::Ordering::Relaxed);
    let total = s.embed_index.total;
    group = group.child(
        row().w_full().gap(6.0).items_center()
            .child(
                text(s.embedding_status_label())
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .key("embedding-index-status"),
            )
            .child(
                text(format!("已索引 {len} 篇"))
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .key("embedding-index-count"),
            ),
    );
    if building {
        group = group.child(
            row().w_full().gap(8.0).items_center()
                .child(
                    text(format!("进度 {processed}/{total}"))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .key("embedding-index-progress"),
                )
                .child(
                    Button::new("取消")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.cancel_embedding_index_build())
                        .build(k)
                        .key("embedding-index-cancel"),
                ),
        );
    } else {
        let mut actions = row().w_full().gap(8.0).items_center().child(
            Button::new(if len == 0 { "建立相关笔记索引" } else { "重建相关笔记索引" })
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.start_embedding_index_build();
                })
                .build(k)
                .key("embedding-index-build"),
        );
        // Reset drops every stored vector, so it is only offered when idle and
        // there is something to drop (no second-confirm UI yet).
        if len > 0 {
            actions = actions.child(
                Button::new("重置索引")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        s.reset_embedding_index();
                    })
                    .build(k)
                    .key("embedding-index-reset"),
            );
        }
        group = group.child(actions);
    }
    if let Some(err) = &s.embed_index.error {
        group = group.child(
            text(err)
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .wrap()
                .wrap_anywhere()
                .key("embedding-index-error"),
        );
    }
    if let Some(summary) = &s.embed_index.last_summary {
        group = group.child(
            text(summary)
                .font(k.ty.small)
                .color(k.c.text_faint)
                .wrap()
                .wrap_anywhere()
                .key("embedding-index-summary"),
        );
    }
    group.child(hint(k, "构建会按笔记批量发送 embedding 请求（消耗额度；使用免费额度时请注意隐私与限额）。向量只保存在本机应用目录，不写入 vault。"))
}

/// A settings text field bound to one `SettingsEdits` field.
fn ai_text_field(
    k: &Kit,
    label: &str,
    value: &TextEdit,
    key: String,
    placeholder: &str,
    help: Option<&str>,
    secure: bool,
    edit: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    let mut input = TextInput::new(value)
        .width(None)
        .placeholder(placeholder)
        .on_edit(edit)
        .on_change(|s: &mut AppState, _| apply_settings(s));
    if secure {
        input = input.secure();
    }
    field_wrap(k, label, input.build(k).key(key), help)
}

/// Effective status of one AI role, rendered without ever touching the key content.
fn ai_role_status(s: &AppState, k: &Kit, role: crate::ai_config::AiRole) -> El {
    let resolved = s.config.ai.role(role);
    let enabled = resolved.is_enabled();
    col().w_full().gap(2.0)
        .child(
            row().w_full().gap(6.0).items_center()
                .child(
                    el().h(18.0).px(5.0).radius(4.0).center_y()
                        .fill(if enabled { k.c.layer_02 } else { k.c.layer_01 })
                        .child(text(if enabled { "已启用" } else { "未启用" }).font(k.ty.small)
                            .color(if enabled { k.c.text_accent } else { k.c.text_faint })),
                )
                .child(text(format!("{} 有效状态", role.label())).font(k.ty.small).color(k.c.text_muted)),
        )
        .child(
            text(ai_role_status_text(role, &resolved))
                .font(k.ty.small)
                .color(k.c.text_faint)
                .wrap()
                .wrap_anywhere()
                .key(format!("settings-ai-{}-status", role.as_str())),
        )
}

/// Plain-text status of a resolved role: state, effective address/model, key state
/// (configured + length only) and where each value came from. Never the key itself.
fn ai_role_status_text(
    role: crate::ai_config::AiRole,
    resolved: &crate::ai_config::ResolvedRole,
) -> String {
    use crate::ai_config::{AiRole, FieldSource};
    let source = |src: FieldSource| match src {
        FieldSource::Role => "独立",
        FieldSource::TopLevel if role == AiRole::Chat => "顶层",
        FieldSource::TopLevel => "继承默认",
        FieldSource::Unset => "未配置",
    };
    let base = if resolved.base_url().is_empty() {
        "（未配置）".to_string()
    } else {
        resolved.base_url().to_string()
    };
    let model = if resolved.model().is_empty() {
        "（未配置 → 禁用）".to_string()
    } else {
        resolved.model().to_string()
    };
    let key = resolved.key_status();
    let key = if key.configured {
        format!("已配置（{} 字符）", key.len)
    } else {
        "未配置".to_string()
    };
    let mut line = format!(
        "{} · 地址 {base}（{}） · 模型 {model} · key {key}（{}）",
        if resolved.is_enabled() { "已启用" } else { "未启用" },
        source(resolved.base_url_source()),
        source(resolved.api_key_source()),
    );
    if let Some(reason) = resolved.disabled_reason() {
        line.push_str(" · ");
        line.push_str(reason.message());
    }
    line
}

/// Validation summary of the AI config (errors first, keys never included).
fn ai_validation(s: &AppState, k: &Kit) -> El {
    let report = s.config.ai.validate();
    let mut page = col().w_full().gap(2.0)
        .child(text("配置校验").font(k.ty.ui_medium).color(k.c.text_base));
    if report.is_empty() {
        return page.child(
            text("校验通过：没有发现问题")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .key("settings-ai-validation-ok"),
        );
    }
    let mut issues: Vec<_> = report.issues().iter().collect();
    issues.sort_by_key(|i| std::cmp::Reverse(i.severity));
    for (i, issue) in issues.iter().enumerate() {
        let color = match issue.severity {
            crate::ai_config::Severity::Error => k.c.text_accent,
            crate::ai_config::Severity::Warning => k.c.text_muted,
            crate::ai_config::Severity::Info => k.c.text_faint,
        };
        let role = issue.role.map(|r| format!("{}: ", r.label())).unwrap_or_default();
        page = page.child(
            text(format!("[{}] {role}{}", issue.severity, issue.message))
                .font(k.ty.small)
                .color(color)
                .wrap()
                .wrap_anywhere()
                .key(format!("settings-ai-validation-{i}")),
        );
    }
    page
}

fn sync_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut col_el = col().w_full().gap(10.0);
    // #51: a failed run stays pinned at the top until the next clean one overwrites it.
    if let Some(err) = s.sync.last_error() {
        let full = err.to_string();
        let copy = full.clone();
        let failures = s.sync.consecutive_failures;
        let last_success = s.sync.last_success_at.map(crate::state::SyncState::stamp);
        let title = if failures > 1 {
            format!("上次同步失败（连续 {failures} 次）")
        } else {
            "上次同步失败".to_string()
        };
        col_el = col_el.child(
            col()
                .w_full()
                .gap(6.0)
                .padding(10.0)
                .radius(8.0)
                .fill(c.layer_02)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(
                            text(title)
                                .font(k.ty.ui_medium)
                                .color(c.text_accent)
                                .key("sync-error-failures"),
                        )
                        .child(spacer())
                        .child(
                            Button::new("重试同步")
                                .variant(ButtonVariant::Contrast)
                                .control_size(ControlSize::Mini)
                                .on_press(|s: &mut AppState| {
                                    if !s.sync.running {
                                        s.start_sync();
                                    }
                                })
                                .build(k)
                                .key("sync-error-retry"),
                        )
                        .child(
                            Button::new("复制错误")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |s: &mut AppState| s.copy_text(copy.clone(), "同步错误"))
                                .build(k)
                                .key("sync-error-copy"),
                        ),
                )
                .child(
                    text(crate::sync::truncate_error(&full, 240))
                        .font(k.ty.small)
                        .color(c.text_accent)
                        .wrap()
                        .wrap_anywhere()
                        .key("sync-error"),
                )
                .child(
                    text(match last_success {
                        Some(ts) => format!("上次成功: {ts}"),
                        None => "还没有成功过".to_string(),
                    })
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .key("sync-error-last-success"),
                ),
        );
    }
    col_el = col_el
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(heading(k, "同步中心（runenote serve）"))
                .child(spacer())
                .child(sync_mode_badge(k, s.config.sync.sync_mode())),
        )
        .child(field_wrap(k, "Hub URL", TextInput::new(&s.edits.sync_hub_url)
            .width(None)
            .placeholder("http://127.0.0.1:8787")
            .on_edit(|s: &mut AppState| &mut s.edits.sync_hub_url)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-hub-url"), Some("填写后使用 Hub 同步（不使用下面的 S3 配置）；留空则保持 S3 模式")))
        .child(field_wrap(k, "Hub Token", TextInput::new(&s.edits.sync_hub_token)
            .width(None)
            .secure()
            .on_edit(|s: &mut AppState| &mut s.edits.sync_hub_token)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-hub-token"), Some("与 `runenote serve --token` 一致；界面掩码显示，可用 RUNENOTE_HUB_TOKEN 覆盖")))
        .child(heading(k, "同步（S3 兼容）"))
        .child(Switch::new(s.config.sync.enabled)
            .label("启用同步（启动时自动同步一次，并提供手动同步）")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.config.sync.enabled = !s.config.sync.enabled;
                s.persist_config();
            })
            .build(k)
            .key("sync-enabled"))
        .child(field_wrap(k, "Endpoint", TextInput::new(&s.edits.sync_endpoint)
            .width(None)
            .placeholder("http://127.0.0.1:9000")
            .on_edit(|s: &mut AppState| &mut s.edits.sync_endpoint)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-endpoint"), Some("留空时使用环境变量 RUNENOTE_S3_ENDPOINT 覆盖")))
        .child(
            row().w_full().gap(10.0)
                .child(col().grow(1.0).min_w(0.0).child(field_wrap(k, "Region", TextInput::new(&s.edits.sync_region)
                    .width(None)
                    .on_edit(|s: &mut AppState| &mut s.edits.sync_region)
                    .on_change(|s: &mut AppState, _| apply_settings(s))
                    .build(k).key("settings-sync-region"), None)))
                .child(col().grow(1.0).min_w(0.0).child(field_wrap(k, "Bucket", TextInput::new(&s.edits.sync_bucket)
                    .width(None)
                    .on_edit(|s: &mut AppState| &mut s.edits.sync_bucket)
                    .on_change(|s: &mut AppState, _| apply_settings(s))
                    .build(k).key("settings-sync-bucket"), None))),
        )
        .child(field_wrap(k, "前缀", TextInput::new(&s.edits.sync_prefix)
            .width(None)
            .on_edit(|s: &mut AppState| &mut s.edits.sync_prefix)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-prefix"), None))
        .child(
            row().w_full().gap(10.0)
                .child(col().grow(1.0).min_w(0.0).child(field_wrap(k, "Access Key", TextInput::new(&s.edits.sync_access_key)
                    .width(None)
                    .secure()
                    .on_edit(|s: &mut AppState| &mut s.edits.sync_access_key)
                    .on_change(|s: &mut AppState, _| apply_settings(s))
                    .build(k).key("settings-sync-access-key"), None)))
                .child(col().grow(1.0).min_w(0.0).child(field_wrap(k, "Secret Key", TextInput::new(&s.edits.sync_secret_key)
                    .width(None)
                    .secure()
                    .on_edit(|s: &mut AppState| &mut s.edits.sync_secret_key)
                    .on_change(|s: &mut AppState, _| apply_settings(s))
                    .build(k).key("settings-sync-secret-key"), None))),
        )
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("测试连接").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        apply_settings(s);
                        s.sync.test_result = Some("测试中…".into());
                        let detail = std::sync::Arc::new(std::sync::Mutex::new(None));
                        s.sync.test_detail_slot = Some(detail.clone());
                        s.sync.test_slot = Some(crate::sync::spawn_test_connection_with_detail(
                            s.config.sync.clone(),
                            detail,
                        ));
                    }).build(k).key("sync-test"))
                .child(Button::new("立即同步").variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        if !s.sync.running { s.start_sync(); }
                    }).build(k).key("sync-now"))
                .child(if s.sync.running {
                    row().gap(6.0).items_center()
                        .child(text(s.sync.progress.label()).font(k.ty.small).color(c.text_accent).key("sync-progress"))
                        .child(Button::new("取消同步").variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                            .on_press(|s: &mut AppState| s.cancel_sync()).build(k).key("sync-cancel"))
                } else if s.sync.last_summary.is_empty() {
                    row().child(text("尚未同步").font(k.ty.small).color(c.text_muted))
                } else {
                    let ago = s
                        .sync
                        .last_sync_at
                        .map(|ts| crate::sync::humanize_ago(crate::sync::now_secs(), ts))
                        .unwrap_or_else(|| s.sync.last_sync_display.clone());
                    row().child(
                        text(format!("上次同步: {ago} · {}", s.sync.last_summary))
                            .font(k.ty.small).color(c.text_base).key("sync-last"),
                    )
                }),
        );
    // The detailed S3 result (object count / first key) wins over the plain count from the
    // poll loop; both come from the same background request.
    let detail = s
        .sync
        .test_detail_slot
        .as_ref()
        .and_then(|m| m.lock().ok())
        .and_then(|g| g.clone());
    if let Some(d) = detail {
        let (msg, color) = match d {
            Ok(info) => (format!("连接测试: {}", info.summary()), c.text_muted),
            Err(e) => (format!("连接测试失败: {e}"), c.text_accent),
        };
        col_el = col_el.child(text(msg).font(k.ty.small).color(color).wrap().wrap_anywhere().key("sync-test-result"));
    } else if let Some(tr) = &s.sync.test_result {
        col_el = col_el.child(text(format!("连接测试: {tr}")).font(k.ty.small).color(c.text_muted).key("sync-test-result"));
    }
    col_el = col_el.child(Switch::new(s.config.sync.delete_remote)
        .label("删除也同步到远端（本地删除笔记时一并删除 bucket 里的副本）")
        .control_size(ControlSize::Small)
        .on_toggle(|s: &mut AppState| {
            s.config.sync.delete_remote = !s.config.sync.delete_remote;
            s.persist_config();
        })
        .build(k)
        .key("sync-delete-remote"));
    col_el = col_el.child(Switch::new(s.config.sync.hub_delete)
            .label("传播删除（默认关：删除只在本地生效，不删远端也不删本地）")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.config.sync.hub_delete = !s.config.sync.hub_delete;
                s.persist_config();
            })
            .build(k)
            .key("sync-hub-delete"));
    // Kept below the action row so the buttons stay inside the dialog viewport.
    col_el = col_el
        .child(field_wrap(k, "忽略路径（sync.ignore）", TextInput::new(&s.edits.sync_ignore)
            .width(None)
            .placeholder("*.tmp, .trash/, drafts/**")
            .on_edit(|s: &mut AppState| &mut s.edits.sync_ignore)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-ignore"),
            Some("按行或逗号分隔；支持 *、?、**（如 *.tmp、.trash/、drafts/**）。命中的路径在上传、下载和删除判定中都被忽略，非法模式不会崩溃")))
        .child(field_wrap(k, "自动同步间隔（分钟）", TextInput::new(&s.edits.sync_interval)
            .width(None)
            .placeholder("0")
            .on_edit(|s: &mut AppState| &mut s.edits.sync_interval)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-sync-interval"),
            Some("0 = 关闭（仅启动时和手动同步）；非 0 时每 N 分钟自动同步一次。同步进行中不会重叠，失败后等到下一个周期再试")));
    if !s.sync.log.is_empty() {
        let mut log_col = col().w_full().gap(2.0).child(text("最近同步记录").font(k.ty.small).color(k.c.text_muted));
        for (i, line) in s.sync.log.iter().enumerate() {
            log_col = log_col.child(
                text(line.clone()).font(k.ty.small).color(k.c.text_faint).key(format!("sync-log-{i}")),
            );
        }
        col_el = col_el.child(log_col);
    }
    col_el = col_el.child(hint(k, "规则：双向同步 .md；sha256 相同跳过；Hub 模式按 seq 拉增量；双方都改则生成 .conflict-YYYYMMDD-HHMMSS.md（冲突副本不参与同步）；S3 模式下绝不传播删除，Hub 模式的删除需要打开上面的「传播删除」。"));
    col_el = col_el.child(settings_reset_button(s, k, SettingsSection::Sync));
    col_el
}

fn notify_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut col_el = col().w_full().gap(10.0)
        .child(heading(k, "通知（Telegram）"))
        .child(Switch::new(s.config.notify.enabled)
            .label("启用 Telegram 通知")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.config.notify.enabled = !s.config.notify.enabled;
                s.persist_config();
            })
            .build(k)
            .key("notify-enabled"))
        .child(field_wrap(k, "Bot Token", TextInput::new(&s.edits.tg_token)
            .width(None)
            .secure()
            .placeholder("123456:ABC…")
            .on_edit(|s: &mut AppState| &mut s.edits.tg_token)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-tg-token"), Some("界面掩码显示，绝不写入日志；RUNENOTE_TG_BOT_TOKEN 非空时优先；可用 RUNENOTE_TG_API_BASE 指向测试服务")))
        .child(field_wrap(k, "Chat ID", TextInput::new(&s.edits.tg_chat_id)
            .width(None)
            .on_edit(|s: &mut AppState| &mut s.edits.tg_chat_id)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-tg-chat-id"), None));
    let switches = [
        ("tg-on-sync", "同步完成时通知", s.config.notify.on_sync, 0u8),
        ("tg-on-sync-fail", "同步失败时通知", s.config.notify.on_sync_fail, 1u8),
        ("tg-on-ai-error", "AI 出错时通知", s.config.notify.on_ai_error, 2u8),
    ];
    let mut sw_row = row().w_full().gap(14.0).items_center();
    for (key, label, on, which) in switches {
        sw_row = sw_row.child(
            Switch::new(on)
                .label(label)
                .control_size(ControlSize::Small)
                .on_toggle(move |s: &mut AppState| {
                    let v = match which {
                        0 => { s.config.notify.on_sync = !s.config.notify.on_sync; s.config.notify.on_sync }
                        1 => { s.config.notify.on_sync_fail = !s.config.notify.on_sync_fail; s.config.notify.on_sync_fail }
                        _ => { s.config.notify.on_ai_error = !s.config.notify.on_ai_error; s.config.notify.on_ai_error }
                    };
                    let _ = v;
                    s.persist_config();
                })
                .build(k)
                .key(key),
        );
    }
    col_el = col_el
        .child(text("通知事件（默认只开启同步完成）").font(k.ty.small).color(c.text_muted))
        .child(sw_row)
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("测试发送（显示 bot 名）").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.send_telegram_test())
                    .build(k).key("tg-test-send"))
                .child(Button::new("发送当前笔记 ⌘⇧M").variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.send_current_note_to_telegram())
                    .build(k).key("tg-send-note")),
        );
    if let Some(r) = &s.notify_result {
        col_el = col_el.child(text(format!("通知状态: {r}")).font(k.ty.small).color(c.text_muted).key("tg-result"));
    }
    col_el = col_el.child(hint(k, "超过 3900 字符的消息会拆成多条发送；60 秒内的多条事件合并成一条；失败自动重试 1 次，请求超时 10 秒。"));
    col_el = col_el.child(settings_reset_button(s, k, SettingsSection::Notify));
    col_el
}

fn git_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let status = if s.git.is_repo {
        format!("当前 vault 是 Git 仓库，最近提交: {}", s.git.last_commit.clone().unwrap_or_else(|| "无".into()))
    } else {
        "当前 vault 不是 Git 仓库，自动提交已禁用".to_string()
    };
    let debounce = s.config.git.debounce_secs.max(0.5);
    let mut page = col().w_full().gap(10.0)
        .child(heading(k, "Git 自动提交"))
        .child(text(status).font(k.ty.ui).color(c.text_base).wrap().wrap_anywhere());
    if !s.git.is_repo {
        page = page.child(
            Button::new("初始化 Git 仓库（git init）")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.git_init_vault())
                .build(k)
                .key("git-init"),
        );
    }
    if s.git.missing_identity {
        page = page.child(
            text("未配置 git user.name / user.email，提交会被拒绝：请先运行 git config --global user.email 你的邮箱")
                .font(k.ty.small)
                .color(c.text_accent)
                .wrap()
                .wrap_anywhere()
                .key("git-identity-warning"),
        );
    }
    page = page
        .child(
            Switch::new(s.config.git.auto_commit && s.git.is_repo)
                .label(format!("保存后 {debounce:.0} 秒自动 git add -A && git commit"))
                .on_toggle(|s: &mut AppState| {
                    if !s.git.is_repo {
                        return;
                    }
                    s.config.git.auto_commit = !s.config.git.auto_commit;
                    s.git.auto_commit = s.config.git.auto_commit && s.git.is_repo;
                    s.persist_config();
                })
                .build(k)
                .disabled(!s.git.is_repo)
                .key("git-auto-commit"),
        )
        .child(field_wrap(k, "提交信息模板", TextInput::new(&s.edits.git_template)
            .width(None)
            .placeholder(crate::git::DEFAULT_COMMIT_TEMPLATE)
            .on_edit(|s: &mut AppState| &mut s.edits.git_template)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-git-template"), Some("占位符 {note} 笔记名、{time} 时间；留空回到 runenote: {note} {time}")))
        .child(field_wrap(k, "自动提交防抖（秒）", TextInput::new(&s.edits.git_debounce)
            .width(None)
            .placeholder("2")
            .on_edit(|s: &mut AppState| &mut s.edits.git_debounce)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-git-debounce"), Some("保存后等待这么久再提交，连续保存只提交一次（最小 0.5 秒）")))
        .child(hint(k, "非 Git 仓库时自动提交自动关闭；状态栏的短 SHA 点击即可复制。"))
        .child(text(format!("自动提交状态: {}", if s.git.auto_commit { "开启" } else { "关闭" }))
            .font(k.ty.small).color(c.text_muted).key("git-status-line"))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("最近 5 个提交").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.open_git_history())
                    .build(k).key("git-history-open"))
                .child(text(format!("提示: {}", if s.git.is_repo { "编辑并保存笔记后稍候即可在 git log 看到提交" } else { "点上方按钮即可 git init 把 vault 变为仓库" }))
                    .font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere()),
        );
    page = page.child(settings_reset_button(s, k, SettingsSection::Git));
    page
}

/// Recent-commits popup (5 commits), built next to the settings dialog.
fn git_history_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.git.history_open {
        return;
    }
    let c = &k.c;
    let mut body = col().w_full().gap(6.0).child(heading(k, "最近 5 个提交"));
    if s.git.history.is_empty() {
        body = body.child(text("还没有提交，或当前 vault 不是 Git 仓库").font(k.ty.small).color(c.text_muted));
    }
    for (i, cm) in s.git.history.iter().enumerate() {
        body = body.child(
            row().w_full().gap(8.0).items_center()
                .child(text(cm.sha.clone()).font(k.ty.small).color(c.text_accent).key(format!("git-history-sha-{i}")))
                .child(text(cm.subject.clone()).font(k.ty.small).color(c.text_base).truncate().grow(1.0).min_w(0.0))
                .child(text(cm.when.clone()).font(k.ty.small).color(c.text_faint))
                // #59: copy the full (40-char) SHA of this row.
                .child(
                    Button::new("复制")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.copy_history_sha(i, tx))
                        .build(k)
                        .key(format!("git-history-copy-{i}")),
                ),
        );
    }
    let footer = row().w_full().padding(12.0).gap(8.0).justify_end().child(
        Button::new("关闭")
            .variant(ButtonVariant::Ghost)
            .on_press(|s: &mut AppState| s.close_git_history())
            .build(k)
            .key("git-history-close"),
    );
    Dialog::new("git-history", "Git 历史")
        .open(s.git.history_open)
        .width(520.0)
        .height(320.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| s.close_git_history())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

/// Plugin manager: each plugin is a card with id/version/types/permissions and an
/// enable switch; invalid manifests show every validation error instead.
fn plugins_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let dir = crate::plugins::plugins_dir(&s.app_dir);
    let plugin_state = crate::plugins::load_plugins_state(&s.app_dir).unwrap_or_default();
    let mut page = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(heading(k, "插件"))
                .child(spacer())
                .child(
                    Button::new("刷新")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| {
                            s.reload_plugins();
                            s.set_toast("插件列表已刷新");
                        })
                        .build(k)
                        .key("plugins-refresh"),
                ),
        )
        .child(hint(
            k,
            &format!(
                "{} · 安装 = 把插件目录复制到 plugins/；启用状态保存在 plugins.json",
                dir.display()
            ),
        ));
    if s.plugins.is_empty() {
        return page.child(
            col()
                .key("plugins-empty")
                .w_full()
                .padding(16.0)
                .gap(6.0)
                .radius(8.0)
                .fill(c.layer_01)
                .child(text("还没有安装插件").font(k.ty.ui_medium).color(c.text_base))
                .child(
                    text(format!(
                        "把插件目录复制到 {}（每个插件一个子目录，内含 plugin.json），然后点右上角「刷新」。",
                        dir.display()
                    ))
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .wrap()
                    .wrap_anywhere(),
                )
                        .child(
                            text("支持三种类型：recipe（模板）/ publish（发布）/ command（命令）；仓库 fixtures/plugins 下有 3 个示例。")
                                .font(k.ty.small)
                                .color(c.text_faint)
                                .wrap()
                                .wrap_anywhere(),
                        )
                        .child(settings_reset_button(s, k, SettingsSection::Plugins)),
                );
    }
    for entry in &s.plugins {
        let id = entry.id();
        let dir_name = entry
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| id.clone());
        let enabled = crate::plugins::plugin_enabled(&plugin_state, &id);
        let mut card = col()
            .key(format!("plugin-card-{dir_name}"))
            .w_full()
            .padding(10.0)
            .gap(4.0)
            .radius(6.0)
            .fill(c.layer_01);
        match &entry.manifest {
            Some(manifest) => {
                let name = if manifest.name.trim().is_empty() {
                    id.clone()
                } else {
                    manifest.name.clone()
                };
                let version = if manifest.version.trim().is_empty() {
                    "?".to_string()
                } else {
                    manifest.version.clone()
                };
                let types = if manifest.types.is_empty() {
                    "未声明".to_string()
                } else {
                    manifest.types.join(", ")
                };
                let toggle_id = id.clone();
                card = card
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .child(
                                text(if enabled { "●" } else { "○" })
                                    .font(k.ty.small)
                                    .color(if enabled { c.text_accent } else { c.text_faint }),
                            )
                            .child(text(name).font(k.ty.ui_medium).color(c.text_base).truncate())
                            .child(text(format!("v{version}")).font(k.ty.small).color(c.text_faint))
                            .child(spacer())
                            .child(
                                Button::new(if enabled { "停用" } else { "启用" })
                                    .variant(if enabled {
                                        ButtonVariant::Ghost
                                    } else {
                                        ButtonVariant::Contrast
                                    })
                                    .control_size(ControlSize::Small)
                                    .on_press(move |s: &mut AppState| {
                                        s.request_plugin_toggle(&toggle_id, !enabled)
                                    })
                                    .build(k)
                                    .key(format!("plugin-toggle-{dir_name}")),
                            ),
                    )
                    .child(
                        text(format!("id: {id} · 类型: {types}"))
                            .font(k.ty.small)
                            .color(c.text_muted)
                            .wrap()
                            .wrap_anywhere(),
                    );
                if !manifest.description.trim().is_empty() {
                    card = card.child(
                        text(manifest.description.clone())
                            .font(k.ty.small)
                            .color(c.text_muted)
                            .wrap()
                            .wrap_anywhere(),
                    );
                }
                let permissions = if manifest.permissions.is_empty() {
                    "无（只能读写自己的目录）".to_string()
                } else {
                    manifest.permissions.join(", ")
                };
                let risky = crate::plugins::requires_permission_confirmation(
                    &manifest.permissions,
                );
                card = card.child(
                    text(format!("权限: {permissions}"))
                        .font(k.ty.small)
                        .color(if risky { c.text_accent } else { c.text_faint })
                        .wrap()
                        .wrap_anywhere(),
                );
                if s.plugin_enable_confirm.as_deref() == Some(id.as_str()) {
                    card = card.child(
                        col()
                            .key(format!("plugin-enable-confirm-{dir_name}"))
                            .w_full()
                            .padding(8.0)
                            .gap(6.0)
                            .radius(6.0)
                            .fill(c.layer_02)
                            .child(
                                text(format!("启用 {id} 前请确认权限"))
                                    .font(k.ty.ui_medium)
                                    .color(c.text_base),
                            )
                            .child(
                                text(format!(
                                    "该插件声明了敏感权限: {permissions}。确认后它才能在运行时使用这些能力；取消则保持停用。"
                                ))
                                .font(k.ty.small)
                                .color(c.text_muted)
                                .wrap()
                                .wrap_anywhere(),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .gap(8.0)
                                    .child(
                                        Button::new("确认启用")
                                            .variant(ButtonVariant::Contrast)
                                            .control_size(ControlSize::Small)
                                            .on_press(|s: &mut AppState| {
                                                s.confirm_plugin_enable()
                                            })
                                            .build(k)
                                            .key(format!(
                                                "plugin-enable-confirm-ok-{dir_name}"
                                            )),
                                    )
                                    .child(
                                        Button::new("取消")
                                            .variant(ButtonVariant::Ghost)
                                            .control_size(ControlSize::Small)
                                            .on_press(|s: &mut AppState| {
                                                s.cancel_plugin_enable()
                                            })
                                            .build(k)
                                            .key(format!(
                                                "plugin-enable-confirm-cancel-{dir_name}"
                                            )),
                                    ),
                            ),
                    );
                }
                if !manifest.config.is_empty() {
                    for field in &manifest.config {
                        let label = if field.label.trim().is_empty() {
                            field.key.clone()
                        } else {
                            field.label.clone()
                        };
                        let kind = if field.kind.trim().is_empty() {
                            "string".to_string()
                        } else {
                            field.kind.clone()
                        };
                        let default_str = match &field.default {
                            Some(d) => d.to_string(),
                            None => "无".to_string(),
                        };
                        let edit_key = format!("{id}:{}", field.key);
                        let edit_key_for_edit = edit_key.clone();
                        let empty_edit = TextEdit::new("");
                        let edit_ref = s.plugin_config_edits.get(&edit_key).unwrap_or(&empty_edit);
                        let hint_text = format!(
                            "类型 {kind} · 默认 {default_str} · 存 {config_path}",
                            config_path = crate::plugins::plugin_config_path(
                                &s.app_dir,
                                &manifest.id
                            )
                            .display()
                        );
                        card = card.child(
                            field_wrap(
                                k,
                                &label,
                                TextInput::new(edit_ref)
                                    .width(None)
                                    .on_edit(move |s: &mut AppState| {
                                        s.plugin_config_edits
                                            .entry(edit_key_for_edit.clone())
                                            .or_insert_with(|| TextEdit::new(""))
                                    })
                                    .build(k)
                                    .key(format!("plugin-config-{dir_name}-{}", field.key)),
                                Some(&hint_text),
                            ),
                        );
                    }
                    let save_id = manifest.id.clone();
                    card = card.child(
                        Button::new("保存配置")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut AppState| {
                                s.save_plugin_config_for(&save_id)
                            })
                            .build(k)
                            .key(format!("plugin-config-save-{dir_name}")),
                    );
                }
            }
            None => {
                card = card
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .child(text("!").font(k.ty.ui_medium).color(c.text_accent))
                            .child(
                                text(format!("{dir_name} 清单无效"))
                                    .font(k.ty.ui_medium)
                                    .color(c.text_base)
                                    .truncate(),
                            )
                            .child(spacer())
                            .child(text("无法启用").font(k.ty.small).color(c.text_faint)),
                    )
                    .child(
                        text(format!("id: {id}"))
                            .font(k.ty.small)
                            .color(c.text_muted),
                    );
            }
        }
        for (i, error) in entry.errors.iter().enumerate() {
            card = card.child(
                text(format!("✗ {error}"))
                    .font(k.ty.small)
                    .color(c.text_accent)
                    .wrap()
                    .wrap_anywhere()
                    .key(format!("plugin-error-{dir_name}-{i}")),
            );
        }
        page = page.child(card);
    }
    page = page.child(settings_reset_button(s, k, SettingsSection::Plugins));
    page
}

fn about_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let notes = s.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
    let status = if s.update.checking {
        "正在检查更新…".to_string()
    } else if let Some(e) = &s.update.error {
        format!("更新检查失败: {e}")
    } else if let Some(r) = &s.update.ready {
        format!("新版本 {} 已下载（{}）", r.version, r.path.display())
    } else if let Some(n) = &s.update.last_note {
        n.clone()
    } else if s.config.update.url.trim().is_empty() {
        "未配置更新源（填 https://.../latest.json 后启动自动检查）".to_string()
    } else if !s.config.update.enabled {
        "自动检查已关闭".to_string()
    } else {
        "启动约 2 秒后自动检查更新".to_string()
    };
    let mut actions = row()
        .w_full()
        .gap(8.0)
        .child(
            Button::new(if s.update.checking { "检查中…" } else { "检查更新" })
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.start_update_check(true))
                .build(k)
                .disabled(s.update.checking)
                .key("update-check"),
        );
    if let Some(r) = &s.update.ready {
        let ver = r.version.clone();
        actions = actions.child(
            Button::new(format!("重启更新 {}", r.version))
                .variant(ButtonVariant::Contrast)
                .on_press(move |s: &mut AppState| s.restart_into_version(&ver))
                .build(k)
                .key("update-restart"),
        );
    }
    if s.update.available.is_some() {
        actions = actions.child(
            Button::new("忽略此版本")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.ignore_available_version())
                .build(k)
                .key("update-ignore"),
        );
    }
    let mut page = col().w_full().gap(8.0)
        .child(heading(k, "关于 RuneNote"))
        .child(text(format!("版本 {APP_VERSION} · 纯本地 Markdown 笔记")).font(k.ty.ui).color(c.text_base))
        .child(text(format!("UI 框架: Rune (rev {RUNE_PINNED_REV})")).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(text(format!("应用数据目录: {}", s.app_dir.display())).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(text(format!("日志文件: {}（1 MiB 轮转，错误也会记录）", crate::log::log_path(&s.app_dir).display())).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(
            row().w_full().gap(8.0)
                .child(
                    Button::new("打开应用数据目录（含日志）")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut AppState| s.open_app_dir())
                        .build(k)
                        .key("about-open-app-dir"),
                )
                .child(
                    Button::new("打开 Vault 目录")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut AppState| s.open_vault_dir())
                        .build(k)
                        .disabled(s.vault.is_none())
                        .key("about-open-vault-dir"),
                ),
        )
        .child(text(format!("笔记数: {notes} · Skills: {} · MCP servers: {}", s.skills.len(), s.mcp.len()))
            .font(k.ty.small).color(c.text_muted))
        .child(text("快捷键: ⌘K/⌘P 命令面板 · ⌘O 快速切换 · ⌘D 每日笔记 · ⌘E 编辑/预览 · ⌘+ / ⌘- / ⌘0 调整字号 · ⌘1/2/3 右侧面板 · ⌘, 设置 · ⌘S 保存 · ⌘W 关闭标签")
            .font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(heading(k, "更新（便携版）"))
        .child(text("更新源 URL（latest.json，https；本机测试可用 http://127.0.0.1）").font(k.ty.small).color(c.text_muted))
        .child(
            TextInput::new(&s.edits.update_url)
                .placeholder("https://…/runenote/latest.json")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.edits.update_url)
                .on_change(|s: &mut AppState, _| apply_settings(s))
                .build(k)
                .key("settings-update-url"),
        )
        .child(actions)
        .child(
            text(status)
                .font(k.ty.small)
                .color(if s.update.error.is_some() { c.text_accent } else { c.text_muted })
                .wrap()
                .wrap_anywhere()
                .key("update-status"),
        )
        .child(text("新版本下载到 app_dir/bin/，点「重启更新」→ 旧进程退出、新版本启动；不满意可在下方切回旧版本。")
            .font(k.ty.small).color(c.text_faint).wrap().wrap_anywhere());
    if let Some(t) = &s.update.last_check {
        page = page.child(
            text(format!("上次检查: {t}"))
                .font(k.ty.small)
                .color(c.text_faint)
                .key("update-last-check"),
        );
    }
    let versions = crate::update::installed_versions(&s.app_dir);
    if !versions.is_empty() {
        page = page.child(heading(k, "已下载的版本（bin/）"));
        for v in versions {
            let is_running = v == APP_VERSION;
            let label = if is_running { format!("v{v}（当前运行版本）") } else { format!("v{v}") };
            let ver_for_btn = v.clone();
            let btn_label = if is_running { "重新启动" } else { "切换并重启" };
            page = page.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(text(label).font(k.ty.ui).color(c.text_base).key(format!("update-ver-{v}")))
                    .child(
                        Button::new(btn_label)
                            .variant(ButtonVariant::Ghost)
                            .on_press(move |s: &mut AppState| s.restart_into_version(&ver_for_btn))
                            .build(k)
                            .key(format!("update-switch-{v}")),
                    ),
            );
        }
    }
    page = page.child(settings_reset_button(s, k, SettingsSection::About));
    page
}

/// Copy the text fields' current values into `config` and persist.
///
/// The AI fields (chat + embedding + vision + 发送前确认) are owned by the state
/// layer: [`AppState::apply_ai_settings_from_edits`] copies every one of them and
/// persists the config, so it is the final write of this function.
pub fn apply_settings(s: &mut AppState) {
    let e = &s.edits;
    s.config.sync.endpoint = e.sync_endpoint.text.trim().to_string();
    s.config.sync.region = e.sync_region.text.trim().to_string();
    s.config.sync.bucket = e.sync_bucket.text.trim().to_string();
    s.config.sync.prefix = crate::sync::normalize_prefix(&e.sync_prefix.text);
    s.config.sync.access_key = e.sync_access_key.text.trim().to_string();
    s.config.sync.secret_key = e.sync_secret_key.text.trim().to_string();
    s.config.sync.hub_url = e.sync_hub_url.text.trim().to_string();
    s.config.sync.hub_token = e.sync_hub_token.text.trim().to_string();
    s.config.sync.ignore = crate::sync::parse_ignore_patterns(&e.sync_ignore.text);
    s.config.sync.interval_minutes = crate::sync::parse_interval_minutes(&e.sync_interval.text);
    s.config.notify.bot_token = e.tg_token.text.trim().to_string();
    s.config.notify.chat_id = e.tg_chat_id.text.trim().to_string();
    s.config.update.url = e.update_url.text.trim().to_string();
    s.config.git.commit_template = e.git_template.text.trim().to_string();
    s.config.git.debounce_secs = e
        .git_debounce
        .text
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| *v >= 0.5)
        .unwrap_or(2.0);
    s.config.search.max_hits = e
        .search_max_hits
        .text
        .trim()
        .parse::<usize>()
        .unwrap_or(crate::state::DEFAULT_SEARCH_MAX_HITS)
        .clamp(1, crate::state::SEARCH_MAX_HITS_LIMIT);
    s.config.theme = s.theme;
    s.git.auto_commit = s.config.git.auto_commit && s.git.is_repo;
    // AI fields last: this also persists everything written above.
    s.apply_ai_settings_from_edits();
}

/// `0.2 / 0.7 / 1.0` chips next to the Temperature field.
fn temperature_chips(k: &Kit) -> El {
    let mut chips = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(text("预设").font(k.ty.small).color(k.c.text_faint));
    for (i, preset) in crate::ai::TEMPERATURE_PRESETS.iter().enumerate() {
        let preset = *preset;
        chips = chips.child(
            Button::new(preset.to_string())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |s: &mut AppState| apply_temperature_preset(s, preset))
                .build(k)
                .key(format!("settings-ai-temp-{i}")),
        );
    }
    chips
}

/// Quick-pick chips: write the value into the Temperature field and run the normal
/// apply/persist path (`apply_settings`), so behavior matches typing the number.
pub fn apply_temperature_preset(s: &mut AppState, value: f32) {
    let value = crate::ai::clamp_temperature(value);
    s.edits.ai_temperature = TextEdit::new(value.to_string());
    apply_settings(s);
    s.set_toast(format!("Temperature 已设为 {value}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_vault(name: &str) -> (std::path::PathBuf, AppState) {
        let root = std::env::temp_dir().join(format!("runenote-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let app = root.join("app");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        (root, AppState::setup(app, Some(vault)))
    }

    // #30 the preset chips write the field and persist through apply_settings.
    #[test]
    fn temperature_presets_write_through_apply_and_persist() {
        let (root, mut s) = state_with_vault("temperature-presets");
        for preset in crate::ai::TEMPERATURE_PRESETS {
            apply_temperature_preset(&mut s, preset);
            assert_eq!(s.config.ai.temperature, preset);
            assert_eq!(s.edits.ai_temperature.text, preset.to_string());
            assert_eq!(crate::state::load_config(&s.app_dir).ai.temperature, preset);
            assert!(s.toast.as_deref().unwrap_or("").contains(&preset.to_string()));
        }
        // Out-of-range presets still go through the clamp.
        apply_temperature_preset(&mut s, 9.0);
        assert_eq!(s.config.ai.temperature, crate::ai::MAX_TEMPERATURE);
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.4.0: the Settings form saves chat + embedding + vision + the confirm switch
    // through the state layer, and the section reset covers every new field.
    #[test]
    fn ai_settings_apply_covers_chat_embedding_vision_and_confirm() {
        use crate::ai_config::AiRole;
        let (root, mut s) = state_with_vault("ai-apply-all");
        s.edits.ai_base_url = TextEdit::new("http://127.0.0.1:3435/v1");
        s.edits.ai_api_key = TextEdit::new("chat-secret");
        s.edits.ai_model = TextEdit::new("chat-model");
        s.edits.ai_max_tokens = TextEdit::new("2048");
        s.edits.ai_temperature = TextEdit::new("0.3");
        s.edits.ai_confirm_before_send = false;
        s.edits.ai_embedding_model = TextEdit::new("embed-model");
        s.edits.ai_embedding_api_key = TextEdit::new("embed-secret");
        s.edits.ai_vision_base_url = TextEdit::new("http://127.0.0.1:3437/v1");
        s.edits.ai_vision_model = TextEdit::new("vision-model");
        apply_settings(&mut s);

        let disk = crate::state::load_config(&s.app_dir);
        assert_eq!(disk.ai.model, "chat-model");
        assert_eq!(disk.ai.api_key, "chat-secret");
        assert_eq!(disk.ai.max_tokens, 2048);
        assert_eq!(disk.ai.temperature, 0.3);
        assert!(!disk.ai.confirm_before_send);
        assert_eq!(disk.ai.embedding.model, "embed-model");
        assert_eq!(disk.ai.embedding.api_key, "embed-secret");
        assert!(disk.ai.embedding.base_url.is_empty(), "空 → 继承");
        assert_eq!(disk.ai.role(AiRole::Embedding).base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(disk.ai.vision.base_url, "http://127.0.0.1:3437/v1");
        assert_eq!(disk.ai.role(AiRole::Vision).api_key(), "chat-secret", "空 key 继承顶层");
        assert_eq!(s.config.ai, disk.ai);

        // The section reset restores the new fields too.
        s.reset_settings_section(SettingsSection::Ai);
        assert!(s.edits.ai_confirm_before_send, "重置后回到默认开启");
        assert_eq!(s.edits.ai_embedding_model.text, "");
        assert_eq!(s.edits.ai_vision_base_url.text, "");
        let _ = std::fs::remove_dir_all(&root);
    }

    // The status line may name the key state and length, never the key itself.
    #[test]
    fn ai_role_status_text_redacts_keys_and_marks_sources() {
        use crate::ai_config::{AiConfig, AiRole, ApiKey, RoleConfig};
        let mut cfg = AiConfig::default();
        cfg.api_key = ApiKey::new("sk-top-secret-value");
        cfg.embedding = RoleConfig::new("", "sk-embed-secret-value", "embed-model");
        cfg.vision = RoleConfig::new("http://127.0.0.1:3437/v1", "", "");
        let embedding = cfg.role(AiRole::Embedding);
        let line = ai_role_status_text(AiRole::Embedding, &embedding);
        assert!(line.contains("已启用"), "{line}");
        assert!(line.contains("继承默认"), "address inherits: {line}");
        assert!(line.contains("独立"), "key is role-owned: {line}");
        assert!(line.contains("embed-model"), "{line}");
        assert!(line.contains("已配置"), "{line}");
        assert!(!line.contains("sk-top-secret-value"), "top key leaked: {line}");
        assert!(!line.contains("sk-embed-secret-value"), "embed key leaked: {line}");

        let vision = cfg.role(AiRole::Vision);
        let line = ai_role_status_text(AiRole::Vision, &vision);
        assert!(line.contains("未启用"), "{line}");
        assert!(line.contains("独立"), "{line}");
        assert!(line.contains("继承默认"), "key inherits: {line}");
        assert!(!line.contains("sk-top-secret-value"), "{line}");
    }

    // v0.4.0 layout controls: preset switch, width/visibility/mode changes persist to
    // layouts.json and reset restores the factory preset.
    #[test]
    fn layout_preset_and_controls_persist() {
        let (root, mut s) = state_with_vault("layout-controls");
        assert_eq!(s.active_layout_name(), "workbench");
        assert!(s.set_layout("reading"));
        assert_eq!(s.active_layout_name(), "reading");

        let before = s.effective_layout().left.width;
        mutate_active_layout(&mut s, |p| {
            p.left.width = step_u32(p.left.width, true, LAYOUT_WIDTH_STEP)
        });
        let widened = s.effective_layout().left.width;
        assert_eq!(widened, before + LAYOUT_WIDTH_STEP);
        assert_eq!(s.left_width, widened as f32, "panel width re-synced");

        let right_before = s.effective_layout().right.visible;
        mutate_active_layout(&mut s, |p| p.right.visible = !p.right.visible);
        assert_eq!(s.effective_layout().right.visible, !right_before);
        mutate_active_layout(&mut s, |p| {
            p.center.mode = crate::layout::CenterMode::Split;
            p.center.split_ratio = 0.95;
            p.center.reading_width = 9999;
        });
        assert_eq!(s.effective_layout().center.mode, crate::layout::CenterMode::Split);
        assert_eq!(s.effective_layout().center.split_ratio, 0.8, "clamped on save");
        assert_eq!(s.effective_layout().center.reading_width, 1200, "clamped on save");

        let disk = crate::layout::LayoutConfig::load(&s.app_dir);
        assert_eq!(disk.active_name(), "reading");
        assert_eq!(disk.effective_preset(), s.effective_layout());

        reset_active_layout(&mut s);
        assert_eq!(s.effective_layout(), &crate::layout::PresetId::Reading.preset());
        let disk = crate::layout::LayoutConfig::load(&s.app_dir);
        assert_eq!(disk.effective_preset(), &crate::layout::PresetId::Reading.preset());
        let _ = std::fs::remove_dir_all(&root);
    }

    // The settings page renders the stable keys for the layout and views management.
    #[test]
    fn settings_general_renders_layout_and_views_keys() {
        use rune::{Env, Runtime};
        let (root, mut s) = state_with_vault("layout-keys");
        let id = s.add_saved_view("会议笔记", "会议", None, None).unwrap();
        let mut rt = Runtime::new(s, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::General;
        });
        rt.frame(0.0);
        let mut keys: Vec<String> = [
            "layout-preset-workbench",
            "layout-preset-reading",
            "layout-preset-studio",
            "layout-left-visible",
            "layout-left-width",
            "layout-left-width-dec",
            "layout-left-width-inc",
            "layout-right-visible",
            "layout-center-mode",
            "layout-split-ratio",
            "layout-reading-width",
            "layout-reset",
            "layout-path",
        ]
        .iter()
        .map(|k| k.to_string())
        .collect();
        keys.push(format!("settings-view-{id}"));
        keys.push(format!("settings-view-open-{id}"));
        keys.push(format!("settings-view-delete-{id}"));
        for key in &keys {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        // The preset cards are real buttons: clicking one switches the active layout.
        rt.click("layout-preset-reading");
        rt.frame(0.0);
        assert_eq!(rt.state.active_layout_name(), "reading");
        // Deleting (the button's action) empties the list and shows the empty state.
        rt.update(|s, _| {
            s.remove_saved_view(&id);
        });
        rt.frame(0.0);
        assert!(rt.state.saved_views().is_empty());
        assert!(rt.find("views-empty").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    // search.max_hits: roundtrip through SettingsEdits and clamp on apply + persist.
    #[test]
    fn search_max_hits_roundtrips_and_clamps() {
        let (root, mut s) = state_with_vault("search-max-hits");
        s.edits.search_max_hits = TextEdit::new("250");
        apply_settings(&mut s);
        assert_eq!(s.config.search.max_hits, 250);
        assert_eq!(crate::state::load_config(&s.app_dir).search.max_hits, 250);
        for (input, want) in [("0", 1), ("5000", 1000), ("abc", 100), ("1", 1), ("1000", 1000)] {
            s.edits.search_max_hits = TextEdit::new(input);
            apply_settings(&mut s);
            assert_eq!(s.config.search.max_hits, want, "input {input}");
            assert_eq!(
                crate::state::load_config(&s.app_dir).search.max_hits,
                want,
                "persisted {input}"
            );
        }
        // The edit field is seeded from the stored config.
        s.config.search.max_hits = 42;
        assert_eq!(crate::state::SettingsEdits::from_config(&s.config).search_max_hits.text, "42");
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.3.8: 设置 → 通用「Vault 路径」旁的「切换 Vault…」打开 Vault 切换弹窗。
    #[test]
    fn settings_vault_switch_button_opens_the_vault_switcher() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("vault-switch-button");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::General;
        });
        rt.frame(0.0);
        assert!(rt.find("settings-vault-switch").is_some());
        rt.click("settings-vault-switch");
        rt.frame(0.0);
        assert!(rt.state.vault_switcher_open);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn secret_fields_are_marked_secure_in_ui_state() {
        let cfg = crate::state::Config::default();
        let edits = crate::state::SettingsEdits::from_config(&cfg);
        assert!(edits.ai_api_key.text.is_empty());
        assert!(edits.sync_secret_key.text.is_empty());
        assert!(edits.tg_token.text.is_empty());
    }

    #[test]
    fn sync_ignore_and_interval_edits_come_from_config() {
        let mut cfg = crate::state::Config::default();
        cfg.sync.ignore = vec!["*.tmp".into(), "drafts/**".into()];
        cfg.sync.interval_minutes = 15;
        let edits = crate::state::SettingsEdits::from_config(&cfg);
        assert_eq!(edits.sync_ignore.text, "*.tmp, drafts/**");
        assert_eq!(edits.sync_interval.text, "15");
        // Editing helpers feed the same config fields back.
        assert_eq!(
            crate::sync::parse_ignore_patterns(&edits.sync_ignore.text),
            vec!["*.tmp".to_string(), "drafts/**".to_string()]
        );
        assert_eq!(crate::sync::parse_interval_minutes(&edits.sync_interval.text), 15);
    }

    #[test]
    fn hub_sync_fields_are_read_from_config_and_round_trip() {
        let mut cfg = crate::state::Config::default();
        cfg.sync.hub_url = "http://127.0.0.1:8787".into();
        cfg.sync.hub_token = "hub-secret-token".into();
        cfg.sync.hub_delete = true;
        let edits = crate::state::SettingsEdits::from_config(&cfg);
        assert_eq!(edits.sync_hub_url.text, "http://127.0.0.1:8787");
        assert_eq!(edits.sync_hub_token.text, "hub-secret-token");
        assert!(cfg.sync.hub_mode());
        assert!(cfg.sync.configured());

        let dir = std::env::temp_dir().join(format!("runenote-hubcfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::state::save_config(&dir, &cfg).unwrap();
        let back = crate::state::load_config(&dir);
        assert_eq!(back.sync, cfg.sync);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // v0.4.0 embedding index controls: the build button only exists while the
    // Embedding role is enabled; a running build swaps it for progress + cancel.
    #[test]
    fn embedding_index_controls_follow_role_and_build_state() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("embedding-index-ui");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::Ai;
        });
        rt.frame(0.0);
        // Role disabled (default): hint only, no clickable build button.
        assert!(rt.find("embedding-index-disabled").is_some());
        assert!(rt.find("embedding-index-build").is_none());

        // Enabling the role (model set, address inherited) reveals the build row.
        rt.update(|s, _| s.config.ai.embedding.model = "embed-model".into());
        rt.frame(0.0);
        assert!(rt.state.embedding_role_enabled());
        assert!(rt.find("embedding-index-disabled").is_none());
        assert!(rt.find("embedding-index-build").is_some());
        assert!(rt.find("embedding-index-status").is_some());
        assert!(rt.find("embedding-index-count").is_some());
        assert!(rt.find("embedding-index-reset").is_none(), "空索引无需重置");

        // A running build shows processed/total plus 取消 and hides 建立/重建.
        rt.update(|s, _| {
            s.embed_index.building = true;
            s.embed_index.total = 4;
            s.embed_index
                .processed
                .store(2, std::sync::atomic::Ordering::Relaxed);
        });
        rt.frame(0.0);
        assert!(rt.find("embedding-index-progress").is_some());
        assert!(rt.find("embedding-index-cancel").is_some());
        assert!(rt.find("embedding-index-build").is_none());
        assert!(rt.state.embedding_status_label().contains("构建中 2/4"));
        let _ = std::fs::remove_dir_all(&root);
    }

    // The new-view form saves through the state layer into the vault's
    // .runenote/views.json, clears itself on success, and the view can be deleted.
    #[test]
    fn views_form_add_persists_and_delete_removes() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("views-form");
        let vault = state.vault.as_ref().unwrap().root.clone();
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::General;
            s.edits.view_new_name = TextEdit::new("会议笔记");
            s.edits.view_new_query = TextEdit::new("会议");
            s.edits.view_new_folder = TextEdit::new("工作");
            s.edits.view_new_tags = TextEdit::new("工作, 重要");
        });
        rt.frame(0.0);
        for key in [
            "view-add-name",
            "view-add-query",
            "view-add-folder",
            "view-add-tags",
            "view-add-save",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }

        rt.update(|s, _| add_view_from_form(s));
        rt.frame(0.0);
        let views = rt.state.saved_views();
        assert_eq!(views.len(), 1);
        let view = &views[0];
        assert_eq!(view.name, "会议笔记");
        assert_eq!(view.query, "会议");
        assert_eq!(view.folder.as_deref(), Some("工作"));
        assert_eq!(view.tags, Some(vec!["工作".to_string(), "重要".to_string()]));
        let id = view.id.clone();
        // Success clears every form field.
        assert!(rt.state.edits.view_new_name.text.is_empty());
        assert!(rt.state.edits.view_new_query.text.is_empty());
        assert!(rt.state.edits.view_new_folder.text.is_empty());
        assert!(rt.state.edits.view_new_tags.text.is_empty());

        // It really landed in the vault's views.json.
        let path = vault.join(crate::views::VIEWS_FILE);
        let saved: crate::views::ViewsFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.views.len(), 1);
        assert_eq!(saved.views[0].name, "会议笔记");

        // Deleting through the state layer (the list's 删除 button) persists too.
        rt.update(|s, _| {
            s.remove_saved_view(&id);
        });
        rt.frame(0.0);
        assert!(rt.state.saved_views().is_empty());
        let saved: crate::views::ViewsFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.views.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    // P1: the ai_search form fields roundtrip into config.json, clamp bad input, and the
    // AI section reset restores the defaults.
    #[test]
    fn ai_search_settings_roundtrip_clamp_and_reset() {
        let (root, mut s) = state_with_vault("ai-search");
        s.edits.ai_search_auto_attach = false;
        s.edits.ai_search_current_folder = true;
        s.edits.ai_search_top_k = TextEdit::new("3");
        s.edits.ai_search_snippet_chars = TextEdit::new("250");
        s.edits.ai_search_total_chars = TextEdit::new("900");
        apply_settings(&mut s);
        assert_eq!(
            s.config.ai_search,
            crate::state::AiSearchConfig {
                auto_attach: false,
                scope: AiSearchScope::CurrentFolder,
                top_k: 3,
                snippet_chars: 250,
                total_chars: 900,
            }
        );
        assert_eq!(crate::state::load_config(&s.app_dir).ai_search, s.config.ai_search);

        // Out-of-range input is clamped; a non-number falls back to the default.
        s.edits.ai_search_top_k = TextEdit::new("0");
        s.edits.ai_search_snippet_chars = TextEdit::new("999999");
        s.edits.ai_search_total_chars = TextEdit::new("-5");
        apply_settings(&mut s);
        assert_eq!(s.config.ai_search.top_k, crate::state::AI_SEARCH_TOP_K_MIN);
        assert_eq!(s.config.ai_search.snippet_chars, crate::state::AI_SEARCH_SNIPPET_MAX);
        assert_eq!(s.config.ai_search.total_chars, crate::state::AiSearchConfig::default().total_chars);

        s.reset_settings_section(SettingsSection::Ai);
        assert_eq!(s.config.ai_search, crate::state::AiSearchConfig::default());
        assert!(s.edits.ai_search_auto_attach);
        assert!(!s.edits.ai_search_current_folder);
        assert_eq!(s.edits.ai_search_top_k.text, "6");
        assert_eq!(s.edits.ai_search_snippet_chars.text, "600");
        assert_eq!(s.edits.ai_search_total_chars.text, "4000");
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.5.0 (#5): the settings search box matches section keywords and jumps on click.
    #[test]
    fn settings_search_matches_and_jumps_to_section() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("settings-search-jump");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::General;
            s.settings_search = TextEdit::new("模型");
        });
        rt.frame(0.0);
        assert!(rt.find("settings-search").is_some());
        assert!(rt.find("settings-search-result-ai").is_some());
        assert!(rt.find("settings-search-result-general").is_none(), "模型 only matches AI");

        rt.click("settings-search-result-ai");
        rt.frame(0.0);
        assert_eq!(rt.state.settings_section, SettingsSection::Ai);
        assert!(rt.state.settings_search.text.is_empty(), "clicking a result clears the box");

        // 主题 → General, 同步 → Sync, 插件 → Plugins, 关于 → About.
        for (query, want) in [
            ("主题", SettingsSection::General),
            ("同步", SettingsSection::Sync),
            ("插件", SettingsSection::Plugins),
            ("关于", SettingsSection::About),
        ] {
            rt.update(|s, _| s.settings_search = TextEdit::new(query));
            rt.frame(0.0);
            let key = format!("settings-search-result-{}", want.key());
            assert!(rt.find(&key).is_some(), "{query} should offer {key}");
            rt.click(&key);
            rt.frame(0.0);
            assert_eq!(rt.state.settings_section, want, "{query}");
        }

        // An unmatched query explains itself instead of showing an empty row.
        rt.update(|s, _| s.settings_search = TextEdit::new("zzz-没有这个词"));
        rt.frame(0.0);
        assert!(rt.find("settings-search-empty").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.5.0 (#5): the top button and the ribbon button both open 设置 → 通用.
    #[test]
    fn settings_entry_buttons_open_general_by_default() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("settings-entry-default");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        // A previous visit left the dialog on AI; the entry must still land on General.
        rt.update(|s, _| s.settings_section = SettingsSection::Ai);
        rt.frame(0.0);
        rt.click("open-settings");
        rt.frame(0.0);
        assert!(rt.state.settings_open);
        assert_eq!(rt.state.settings_section, SettingsSection::General);

        rt.update(|s, _| s.settings_open = false);
        rt.frame(0.0);
        rt.click("ribbon-settings");
        rt.frame(0.0);
        assert_eq!(rt.state.settings_section, SettingsSection::General);
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.5.0 (#5): the status-bar AI chip is a door into 设置 → AI.
    #[test]
    fn status_ai_chip_opens_ai_settings() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("status-ai-chip");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.state.config.ai.api_key.trim().is_empty());
        assert!(rt.find("status-ai").is_some());
        rt.click("status-ai");
        rt.frame(0.0);
        assert!(rt.state.settings_open);
        assert_eq!(rt.state.settings_section, SettingsSection::Ai);
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.5.0 (#5): an unconfigured sync chip opens 设置 → 同步 instead of doing nothing.
    #[test]
    fn status_sync_chip_opens_sync_settings_when_unconfigured() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("status-sync-chip");
        assert!(!state.config.sync.configured());
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("status-sync");
        rt.frame(0.0);
        assert!(rt.state.settings_open);
        assert_eq!(rt.state.settings_section, SettingsSection::Sync);
        let _ = std::fs::remove_dir_all(&root);
    }

    // v0.5.0 (#4): the General section names the three hand-editable config files.
    #[test]
    fn general_section_lists_config_file_locations() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("config-paths");
        let paths = config_file_paths(&state);
        assert_eq!(paths[0].0, "config");
        assert_eq!(
            paths[0].2.as_deref().unwrap(),
            state.app_dir.join("config.json").display().to_string()
        );
        assert!(paths[1].2.as_deref().unwrap().ends_with(".runenote/layouts.json"));
        assert!(paths[2].2.as_deref().unwrap().ends_with(".runenote/views.json"));

        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::General;
        });
        rt.frame(0.0);
        for key in [
            "settings-config-path-config",
            "settings-config-path-layouts",
            "settings-config-path-views",
            "settings-open-app-dir",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }

        // Without a vault the app config is still listed; the vault files say why not.
        let mut no_vault = AppState::setup(root.join("app-no-vault"), None);
        no_vault.vault = None;
        let paths = config_file_paths(&no_vault);
        assert!(paths[0].2.is_some());
        assert!(paths[1].2.is_none());
        assert!(paths[2].2.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    // v22 sync-status: a failed run shows the streak, the error, the last success and a
    // retry button in the sync center.
    #[test]
    fn sync_section_shows_failure_details_and_retry() {
        use rune::{Env, Runtime};
        let (root, state) = state_with_vault("sync-failure-settings");
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.settings_open = true;
            s.settings_section = SettingsSection::Sync;
            s.sync.record_failure(1_700_000_000, "Hub 连接超时");
            s.sync.record_failure(1_700_000_100, "Hub 连接超时");
            s.sync.last_success_at = Some(1_699_999_000);
            s.sync.last_summary = "同步失败: Hub 连接超时".into();
            s.sync.status_short = "云: 失败 ×2".into();
        });
        rt.frame(0.0);
        for key in
            ["sync-error", "sync-error-failures", "sync-error-retry", "sync-error-last-success"]
        {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
