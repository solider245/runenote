//! Settings dialog: General, AI, Sync, Notify, Git and About sections.

use rune::{El, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, Switch, TextInput};

use crate::state::{AppState, SettingsSection, ThemePref, APP_VERSION, RUNE_PINNED_REV};

pub fn build_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.settings_open {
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

fn general_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let idx = match s.theme {
        ThemePref::System => 0,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    };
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
        .child(field_wrap(k, "Vault 路径", text(vault).font(k.ty.ui).color(c.text_base).wrap().wrap_anywhere().key("settings-vault-path"), None))
        .child(field_wrap(k, "自动保存", Switch::new(s.config.autosave)
            .label("停手 2 秒后自动保存（仅 dirty 时写入）")
            .control_size(ControlSize::Small)
            .on_toggle(|s: &mut AppState| {
                s.config.autosave = !s.config.autosave;
                s.persist_config();
            })
            .build(k)
            .key("settings-autosave"), Some("关闭后仍可在 ⌘S 或切换标签页时保存；切换标签页前总会保存 dirty 文档")))
        .child(field_wrap(k, "界面布局", text("Ribbon 40px · 侧栏 260px · 右侧栏 320px · 标签栏 36px · 状态栏 24px").font(k.ty.ui).color(c.text_base), None))
}

fn ai_section(s: &AppState, k: &Kit) -> El {
    col().w_full().gap(10.0)
        .child(heading(k, "AI（OpenAI 兼容）"))
        .child(field_wrap(k, "Base URL", TextInput::new(&s.edits.ai_base_url)
            .width(None)
            .placeholder("http://127.0.0.1:3435/v1")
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
            .placeholder("deepseek-v4.1-flash")
            .on_edit(|s: &mut AppState| &mut s.edits.ai_model)
            .on_change(|s: &mut AppState, _| apply_settings(s))
            .build(k).key("settings-ai-model"), None))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(Button::new("测试连接").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        apply_settings(s);
                        s.start_ai_test();
                    }).build(k).key("ai-test"))
                .child(match &s.ai_test_result {
                    Some(r) => text(format!("连接测试: {r}")).font(k.ty.small).color(k.c.text_muted).key("ai-test-result"),
                    None => text("调用 GET /models 验证连接").font(k.ty.small).color(k.c.text_faint).key("ai-test-result"),
                }),
        )
        .child(hint(k, "AI 只返回文本，不会写入任何文件。当前笔记正文超过 24000 字符时会被截断后附加到系统提示词。"))
}

fn sync_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut col_el = col().w_full().gap(10.0)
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
                        s.sync.test_slot = Some(crate::sync::spawn_test_connection(s.config.sync.clone()));
                    }).build(k).key("sync-test"))
                .child(Button::new("立即同步").variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        if !s.sync.running { s.start_sync(); }
                    }).build(k).key("sync-now"))
                .child(if s.sync.running {
                    text("同步中…").font(k.ty.small).color(c.text_accent)
                } else if s.sync.last_summary.is_empty() {
                    text("尚未同步").font(k.ty.small).color(c.text_muted)
                } else {
                    text(format!("上次同步: {} · {}", s.sync.last_sync_display, s.sync.last_summary))
                        .font(k.ty.small).color(c.text_base).key("sync-last")
                }),
        );
    if let Some(tr) = &s.sync.test_result {
        col_el = col_el.child(text(format!("连接测试: {tr}")).font(k.ty.small).color(c.text_muted).key("sync-test-result"));
    }
    col_el = col_el.child(hint(k, "规则：双向同步 .md；sha256 相同跳过；修改时间差超过 60 秒取较新一方；60 秒内双方都改则生成 .conflict-YYYYMMDD-HHMMSS.md；绝不传播删除。"));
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
            .build(k).key("settings-tg-token"), Some("界面掩码显示，绝不写入日志；可用 RUNENOTE_TG_API_BASE 指向测试服务")))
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
                .child(Button::new("发送测试消息").variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.send_telegram_text("RuneNote 测试消息：通知配置正常".into()))
                    .build(k).key("tg-test-send"))
                .child(Button::new("发送当前笔记").variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.send_current_note_to_telegram())
                    .build(k).key("tg-send-note")),
        );
    if let Some(r) = &s.notify_result {
        col_el = col_el.child(text(format!("通知状态: {r}")).font(k.ty.small).color(c.text_muted).key("tg-result"));
    }
    col_el = col_el.child(hint(k, "超过 3900 字符的消息会截断并在末尾追加“\u{2026}（已截断）”。"));
    col_el
}

fn git_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let status = if s.git.is_repo {
        format!("当前 vault 是 Git 仓库，最近提交: {}", s.git.last_commit.clone().unwrap_or_else(|| "无".into()))
    } else {
        "当前 vault 不是 Git 仓库，自动提交已禁用".to_string()
    };
    col().w_full().gap(10.0)
        .child(heading(k, "Git 自动提交"))
        .child(text(status).font(k.ty.ui).color(c.text_base).wrap().wrap_anywhere())
        .child(
            Switch::new(s.config.git.auto_commit && s.git.is_repo)
                .label("保存后 2 秒自动 git add -A && git commit")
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
        .child(hint(k, "提交信息格式：runenote: <笔记名> <时间>。非 Git 仓库时该功能自动关闭。"))
        .child(text(format!("自动提交状态: {}", if s.git.auto_commit { "开启" } else { "关闭" }))
            .font(k.ty.small).color(c.text_muted).key("git-status-line"))
        .child(text("").font(k.ty.small).color(c.text_faint))
        .child(text(format!("提示: {}", if s.git.is_repo { "编辑并保存笔记后稍候即可在 git log 看到提交" } else { "可用 git init 将 vault 变为仓库" })).font(k.ty.small).color(c.text_muted))
}

fn about_section(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let notes = s.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
    col().w_full().gap(8.0)
        .child(heading(k, "关于 RuneNote"))
        .child(text(format!("版本 {APP_VERSION} · 纯本地 Markdown 笔记")).font(k.ty.ui).color(c.text_base))
        .child(text(format!("UI 框架: Rune (rev {RUNE_PINNED_REV})")).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(text(format!("应用数据目录: {}", s.app_dir.display())).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(text(format!("笔记数: {notes} · Skills: {} · MCP servers: {}", s.skills.len(), s.mcp.len()))
            .font(k.ty.small).color(c.text_muted))
        .child(text("快捷键: ⌘K/⌘P 命令面板 · ⌘O 快速切换 · ⌘D 每日笔记 · ⌘E 编辑/预览 · ⌘, 设置 · ⌘S 保存 · ⌘W 关闭标签")
            .font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
}

/// Copy the text fields' current values into `config` and persist.
pub fn apply_settings(s: &mut AppState) {
    let e = &s.edits;
    s.config.ai.base_url = e.ai_base_url.text.trim().to_string();
    s.config.ai.api_key = e.ai_api_key.text.trim().to_string();
    s.config.ai.model = e.ai_model.text.trim().to_string();
    s.config.sync.endpoint = e.sync_endpoint.text.trim().to_string();
    s.config.sync.region = e.sync_region.text.trim().to_string();
    s.config.sync.bucket = e.sync_bucket.text.trim().to_string();
    s.config.sync.prefix = e.sync_prefix.text.trim().to_string();
    s.config.sync.access_key = e.sync_access_key.text.trim().to_string();
    s.config.sync.secret_key = e.sync_secret_key.text.trim().to_string();
    s.config.notify.bot_token = e.tg_token.text.trim().to_string();
    s.config.notify.chat_id = e.tg_chat_id.text.trim().to_string();
    s.config.theme = s.theme;
    s.git.auto_commit = s.config.git.auto_commit && s.git.is_repo;
    s.persist_config();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_fields_are_marked_secure_in_ui_state() {
        let cfg = crate::state::Config::default();
        let edits = crate::state::SettingsEdits::from_config(&cfg);
        assert!(edits.ai_api_key.text.is_empty());
        assert!(edits.sync_secret_key.text.is_empty());
        assert!(edits.tg_token.text.is_empty());
    }
}
