//! Settings dialog: General, AI, Sync, Notify, Git, Plugins and About sections.

use rune::{El, TextEdit, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, Switch, TextInput};

use crate::state::{AppState, SettingsSection, SyncMode, ThemePref, APP_VERSION, RUNE_PINNED_REV};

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
    let body = row()
        .key("settings-body")
        .w_full()
        .h_full()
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
        .height(620.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| {
            s.settings_open = false;
        })
        .child(body)
        .footer(footer)
        .build(k, layer);
    git_history_dialog(s, k, layer);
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
    let sec_key = match sec {
        SettingsSection::General => "general",
        SettingsSection::Ai => "ai",
        SettingsSection::Sync => "sync",
        SettingsSection::Notify => "notify",
        SettingsSection::Git => "git",
        SettingsSection::Plugins => "plugins",
        SettingsSection::About => "about",
    };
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
        .child(field_wrap(k, "界面布局", text(format!("Ribbon 40px · 侧栏 {:.0}px · 右侧栏 {:.0}px · 标签栏 36px · 状态栏 24px（侧栏宽度在 config.json 的 left_width / right_width）", s.left_width, s.right_width)).font(k.ty.ui).color(c.text_base), None))
        .child(settings_reset_button(s, k, SettingsSection::General))
}

fn ai_section(s: &AppState, k: &Kit) -> El {
    let mut page = col().w_full().gap(10.0)
        .child(heading(k, "AI（OpenAI 兼容）"))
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
        .child(hint(k, "AI 只返回文本，不会写入任何文件。当前笔记正文超过 24000 字符时会被截断后附加到系统提示词，聊天历史只保留最近 12 条且总长不超过 24000 字符。"))
        .child(settings_reset_button(s, k, SettingsSection::Ai))
}

fn sync_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut col_el = col().w_full().gap(10.0);
    // #51: a failed run stays pinned at the top until the next clean one overwrites it.
    if let Some(err) = s.sync.last_error() {
        let full = err.to_string();
        let copy = full.clone();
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
                        .child(text("上次同步失败").font(k.ty.ui_medium).color(c.text_accent))
                        .child(spacer())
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
pub fn apply_settings(s: &mut AppState) {
    let e = &s.edits;
    s.config.ai.base_url = e.ai_base_url.text.trim().to_string();
    s.config.ai.api_key = e.ai_api_key.text.trim().to_string();
    s.config.ai.model = e.ai_model.text.trim().to_string();
    s.config.ai.max_tokens = e
        .ai_max_tokens
        .text
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .unwrap_or(4096);
    s.config.ai.temperature = crate::ai::clamp_temperature(
        e.ai_temperature
            .text
            .trim()
            .parse::<f32>()
            .unwrap_or(crate::ai::DEFAULT_TEMPERATURE),
    );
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
    s.persist_config();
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
}
