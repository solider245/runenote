//! MCP server manager (mcp.json CRUD, stdio connection test, session-only enable toggle).

use rune::{El, ScrollSpec, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Switch, TextArea, TextInput};

use crate::mcp::{command_preview, McpStatus, TOOL_CHIP_LIMIT};
use crate::state::{AppState, View};

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mcp_path = crate::state::mcp_path(&s.app_dir);
    let header = row()
        .key("mcp-header")
        .w_full()
        .h(48.0)
        .shrink_by(0.0)
        .px(20.0)
        .items_center()
        .gap(10.0)
        .child(text("MCP 管理器").font(k.ty.ui_medium).color(c.text_base))
        .child(text(format!("mcp.json: {}", mcp_path.display())).font(k.ty.small).color(c.text_faint).truncate())
        .child(spacer())
        .child(
            Button::new("打开目录")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| match crate::state::open_in_file_manager(&s.app_dir) {
                    Ok(()) => s.set_toast("已在文件管理器中打开应用目录"),
                    Err(e) => s.set_toast(e),
                })
                .build(k)
                .key("mcp-open-dir"),
        )
        .child(
            Button::new("粘贴 JSON 导入")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.open_mcp_import())
                .build(k)
                .key("mcp-import"),
        )
        .child(
            Button::new("全部测试")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.test_all_mcp())
                .build(k)
                .key("mcp-test-all"),
        )
        .child(
            Button::new("重新加载")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.reload_mcp_from_disk();
                    s.set_toast("已重新加载 mcp.json");
                })
                .build(k)
                .key("mcp-reload"),
        )
        .child(
            Button::new("+ 新建 Server")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.open_mcp_form(None))
                .build(k)
                .key("mcp-add"),
        );
    let mut list = col()
        .key("mcp-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(10.0);
    if s.mcp.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(30.0)
                .center()
                .gap(8.0)
                .child(text("还没有配置 MCP server").font(k.ty.ui_medium).color(c.text_muted))
                .child(text("点击右上角“新建 Server”写入 mcp.json，stdin/stdout JSON-RPC 测试连接（5 秒超时）").font(k.ty.small).color(c.text_faint)),
        );
    }
    for server in &s.mcp {
        let name = server.name.clone();
        let status_label = server.status.label().to_string();
        let testing = server.status.is_testing();
        let status_color = match &server.status {
            McpStatus::Connected(_) => hex_green(),
            McpStatus::Error(_) => k.c.danger.fg,
            McpStatus::Testing => k.c.text_accent,
            McpStatus::Untested => k.c.text_muted,
        };
        let mut card = col()
            .key(format!("mcp-card-{name}"))
            .w_full()
            .fill(c.layer_01)
            .border(1.0, c.border_base)
            .radius(8.0)
            .px(14.0)
            .py(12.0)
            .gap(6.0);
        let name_for_switch = name.clone();
        let name_for_edit = name.clone();
        let name_for_test = name.clone();
        let name_for_delete = name.clone();
        let edit_server = server.clone();
        card = card.child(
            row()
                .w_full()
                .items_center()
                .gap(10.0)
                .child(text(name.clone()).font(k.ty.ui_medium).color(c.text_base))
                .child(
                    text(status_label)
                        .font(k.ty.small)
                        .color(status_color)
                        .key(format!("mcp-status-{name}")),
                )
                .child(spacer())
                .child(
                    Switch::new(server.enabled)
                        .label("本次会话启用")
                        .control_size(ControlSize::Small)
                        .on_toggle(move |s: &mut AppState| {
                            if let Some(srv) = s.mcp.iter_mut().find(|x| x.name == name_for_switch) {
                                srv.enabled = !srv.enabled;
                            }
                        })
                        .build(k)
                        .key(format!("mcp-enabled-{name}")),
                ),
        );
        // Subtitle: command + args, capped so same-named servers stay distinguishable.
        let preview = command_preview(&server.command, &server.args, 80);
        let mut cmd = if preview.is_empty() { "（未配置命令）".to_string() } else { preview };
        if let Some(cwd) = &server.cwd {
            cmd.push_str(&format!("  ·  cwd: {cwd}"));
        }
        card = card.child(
            text(cmd)
                .font(k.ty.mono)
                .color(c.text_muted)
                .truncate()
                .key(format!("mcp-command-{name}")),
        );
        if let Some(ms) = server.last_ms {
            card = card.child(
                text(format!("上次测试 {ms} ms"))
                    .font(k.ty.small)
                    .color(c.text_faint)
                    .key(format!("mcp-latency-{name}")),
            );
        }
        if let McpStatus::Connected(tools) = &server.status {
            card = card.child(tool_chips(k, &name, tools, server.tools_expanded));
        }
        if let McpStatus::Error(err) = &server.status {
            card = card.child(
                text(format!("错误: {err}"))
                    .font(k.ty.small)
                    .color(k.c.danger.fg)
                    .wrap()
                    .wrap_anywhere()
                    .key(format!("mcp-error-{name}")),
            );
        }
        card = card.child(
            row().w_full().gap(8.0).items_center()
                .child(
                    Button::new(if testing { "测试中…" } else { "测试连接" })
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .disabled(testing)
                        .on_press(move |s: &mut AppState| s.test_mcp(&name_for_test))
                        .build(k)
                        .key(format!("mcp-test-{name}")),
                )
                .child(
                    Button::new("编辑")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut AppState| s.open_mcp_form(Some(&edit_server)))
                        .build(k)
                        .key(format!("mcp-edit-{name_for_edit}")),
                )
                .child(
                    Button::new("删除")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut AppState| s.delete_mcp(&name_for_delete))
                        .build(k)
                        .key(format!("mcp-delete-{name}")),
                ),
        );
        list = list.child(card);
    }
    col()
        .key("mcp-view")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(c.bg_base)
        .child(header)
        .child(
            col()
                .key("mcp-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(20.0)
                .pb(16.0)
                .child(list),
        )
}

/// Tool names as wrapping chips; past `TOOL_CHIP_LIMIT` the rest collapse behind a toggle.
fn tool_chips(k: &Kit, name: &str, tools: &[String], expanded: bool) -> El {
    let c = &k.c;
    let mut chips = row()
        .key(format!("mcp-tools-{name}"))
        .w_full()
        .gap(6.0)
        .items_center()
        .flex_wrap();
    if tools.is_empty() {
        return chips.child(text("可用工具: （无）").font(k.ty.small).color(c.text_muted));
    }
    let shown = if expanded { tools.len() } else { tools.len().min(TOOL_CHIP_LIMIT) };
    for tool in tools.iter().take(shown) {
        chips = chips.child(
            text(tool.clone())
                .font(k.ty.small)
                .color(c.text_base)
                .px(6.0)
                .py(2.0)
                .fill(c.layer_03)
                .radius(4.0),
        );
    }
    if tools.len() > TOOL_CHIP_LIMIT {
        let target = name.to_string();
        chips = chips.child(
            Button::new(if expanded { "折叠".to_string() } else { format!("+{} 更多", tools.len() - TOOL_CHIP_LIMIT) })
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |s: &mut AppState| {
                    if let Some(srv) = s.mcp.iter_mut().find(|x| x.name == target) {
                        srv.tools_expanded = !srv.tools_expanded;
                    }
                })
                .build(k)
                .key(format!("mcp-tools-more-{name}")),
        );
    }
    chips
}

fn hex_green() -> rune::Color {
    rune::hex("#4caf7d").unwrap_or(rune::Color::WHITE)
}

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let title = if s.mcp_form.editing.is_some() {
        "编辑 MCP Server"
    } else {
        "新建 MCP Server"
    };
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            field(k, "名称 (name)", TextInput::new(&s.mcp_form.name)
                .width(None)
                .placeholder("mock")
                .on_edit(|s: &mut AppState| &mut s.mcp_form.name)
                .build(k)
                .key("mcp-form-name")),
        )
        .child(
            field(k, "命令 (command)", TextInput::new(&s.mcp_form.command)
                .width(None)
                .placeholder("python3")
                .on_edit(|s: &mut AppState| &mut s.mcp_form.command)
                .build(k)
                .key("mcp-form-command")),
        )
        .child(
            field(k, "参数 (args，空格分隔)", TextInput::new(&s.mcp_form.args)
                .width(None)
                .placeholder("tests/mock_mcp.py")
                .on_edit(|s: &mut AppState| &mut s.mcp_form.args)
                .build(k)
                .key("mcp-form-args")),
        )
        .child(
            field(k, "工作目录 (cwd，可留空)", TextInput::new(&s.mcp_form.cwd)
                .width(None)
                .placeholder("/home/me/projects/foo")
                .on_edit(|s: &mut AppState| &mut s.mcp_form.cwd)
                .build(k)
                .key("mcp-form-cwd")),
        )
        .child(
            field(k, "环境变量 (KEY=VALUE，每行一个)", TextInput::new(&s.mcp_form.env)
                .width(None)
                .placeholder("TOKEN=abc")
                .on_edit(|s: &mut AppState| &mut s.mcp_form.env)
                .build(k)
                .key("mcp-form-env")),
        );
    let footer = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.mcp_form.open = false)
                .build(k)
                .key("mcp-form-cancel"),
        )
        .child(
            Button::new("保存")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut AppState| {
                    s.view = View::Mcp;
                    s.add_or_update_mcp_from_form();
                })
                .build(k)
                .key("mcp-form-save"),
        );
    Dialog::new("mcp-form", title)
        .open(s.mcp_form.open)
        .width(520.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| s.mcp_form.open = false)
        .child(body)
        .footer(footer)
        .build(k, layer);

    build_import_dialog(s, k, layer);
}

fn build_import_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text("粘贴 {\"mcpServers\": {…}}、name → server 的映射，或单个带 name 的 server 对象。同名的 server 会被更新，新的会追加。")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap()
                .wrap_anywhere(),
        )
        .child(
            TextArea::new(&s.mcp_import_text)
                .width(None)
                .rows(12)
                .on_edit(|s: &mut AppState| &mut s.mcp_import_text)
                .build(k)
                .key("mcp-import-text"),
        );
    let footer = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.mcp_import_open = false)
                .build(k)
                .key("mcp-import-cancel"),
        )
        .child(
            Button::new("导入并合并")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut AppState| s.apply_mcp_import())
                .build(k)
                .key("mcp-import-apply"),
        );
    Dialog::new("mcp-import", "粘贴 JSON 导入 MCP Server")
        .open(s.mcp_import_open)
        .width(560.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| s.mcp_import_open = false)
        .child(body)
        .footer(footer)
        .build(k, layer);
}

fn field(k: &Kit, label: &str, input: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(input)
}
