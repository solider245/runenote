//! MCP server manager (mcp.json CRUD, stdio connection test, session-only enable toggle).

use rune::{El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Switch, TextInput};

use crate::mcp::McpStatus;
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
        let status_color = match &server.status {
            McpStatus::Connected(_) => hex_green(),
            McpStatus::Error(_) => k.c.danger.fg,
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
        let mut cmd = server.command.clone();
        if !server.args.is_empty() {
            cmd.push(' ');
            cmd.push_str(&server.args.join(" "));
        }
        card = card.child(text(cmd).font(k.ty.mono).color(c.text_muted).truncate());
        if let McpStatus::Connected(tools) = &server.status {
            card = card.child(
                text(format!("可用工具: {}", if tools.is_empty() { "（无）".into() } else { tools.join(", ") }))
                    .font(k.ty.small)
                    .color(c.text_base)
                    .wrap()
                    .wrap_anywhere()
                    .key(format!("mcp-tools-{name}")),
            );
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
                    Button::new("测试连接")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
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

fn hex_green() -> rune::Color {
    rune::hex("#4caf7d").unwrap_or(rune::Color::WHITE)
}

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let title = if s.mcp.iter().any(|x| x.name == s.mcp_form.name.text.trim()) && s.mcp_form.open && !s.mcp_form.command.text.is_empty() {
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
}

fn field(k: &Kit, label: &str, input: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(input)
}
