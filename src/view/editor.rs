//! Center pane: note header, mode switch, editor text area, Markdown preview and
//! rename/delete confirmation dialogs.

use rune::{El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Markdown, SegmentedControl, TextArea, TextInput};

use crate::state::{AppState, EditorMode};
use crate::vault::wikilinks_to_markdown;

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut pane = col()
        .key("center")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .fill(c.bg_base);
    match s.view {
        crate::state::View::Mcp => return crate::view::mcp_view::build(s, k),
        crate::state::View::Skills => return crate::view::skills_view::build(s, k),
        crate::state::View::Notes => {}
    }
    match s.active_tab() {
        None => {
            pane = pane.child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .gap(10.0)
                    .child(text("没有打开的笔记").font(k.ty.ui_medium).color(c.text_muted))
                    .child(
                        Button::new("新建笔记")
                            .variant(ButtonVariant::Contrast)
                            .on_press(|s: &mut AppState| {
                                s.new_note();
                            })
                            .build(k)
                            .key("empty-new-note"),
                    ),
            );
        }
        Some(tab) => {
            let mode_idx = if tab.mode == EditorMode::Preview { 1 } else { 0 };
            let header = row()
                .key("editor-header")
                .w_full()
                .h(40.0)
                .shrink_by(0.0)
                .px(16.0)
                .gap(8.0)
                .items_center()
                .child(text(tab.title.clone()).font(k.ty.ui_medium).color(c.text_base).key("active-title"))
                .child(text(tab.note_path.clone()).font(k.ty.small).color(c.text_faint).key("active-path"))
                .child(spacer())
                .child(
                    Button::new("重命名")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.begin_rename_active())
                        .build(k)
                        .key("editor-rename"),
                )
                .child(
                    Button::new("删除")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.begin_delete_active())
                        .build(k)
                        .key("editor-delete"),
                )
                .child(
                    SegmentedControl::new(&["编辑", "预览"], Some(mode_idx))
                        .segment_key(0, "mode-edit")
                        .segment_key(1, "mode-preview")
                        .on_pick(|s: &mut AppState, i, _| {
                            s.set_mode(if i == 0 { EditorMode::Edit } else { EditorMode::Preview });
                        })
                        .build(k)
                        .key("mode-toggle"),
                );
            pane = pane.child(header);
            match tab.mode {
                EditorMode::Edit => {
                    let area = TextArea::new(&s.editor)
                        .width(None)
                        .rows(36)
                        .plain()
                        .return_inserts_newline(true)
                        .placeholder("开始写 Markdown…")
                        .on_edit(|s: &mut AppState| &mut s.editor)
                        .build(k)
                        .key("editor");
                    pane = pane.child(
                        col()
                            .key("editor-scroll")
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .scroll(ScrollSpec::default())
                            .px(12.0)
                            .py(4.0)
                            .child(area),
                    );
                }
                EditorMode::Preview => {
                    let md = wikilinks_to_markdown(&tab.draft);
                    let rendered = Markdown::new(md)
                        .on_link(|s: &mut AppState, url| {
                            if let Some(target) = url.strip_prefix("runenote://wikilink/") {
                                s.open_wikilink(target);
                            }
                        })
                        .build(k)
                        .key("preview");
                    pane = pane.child(
                        col()
                            .key("preview-scroll")
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .scroll(ScrollSpec::default())
                            .px(24.0)
                            .py(16.0)
                            .child(rendered),
                    );
                }
            }
        }
    }
    pane
}

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let footer_rename = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| {
                    s.rename_open = false;
                })
                .build(k)
                .key("rename-cancel"),
        )
        .child(
            Button::new("确定")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut AppState| s.confirm_rename())
                .build(k)
                .key("rename-confirm"),
        );
    Dialog::new("rename", "重命名笔记")
        .open(s.rename_open)
        .width(420.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| {
            s.rename_open = false;
        })
        .child(
            TextInput::new(&s.rename_edit)
                .placeholder("新的名称")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.rename_edit)
                .on_submit(|s: &mut AppState, _| s.confirm_rename())
                .build(k)
                .key("rename-input"),
        )
        .footer(footer_rename)
        .build(k, layer);

    let target = s.delete_target.clone().unwrap_or_default();
    let footer_delete = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| {
                    s.delete_confirm = false;
                })
                .build(k)
                .key("delete-cancel"),
        )
        .child(
            Button::new("移入回收站")
                .variant(ButtonVariant::Danger)
                .on_press(|s: &mut AppState| s.confirm_delete())
                .build(k)
                .key("delete-confirm"),
        );
    Dialog::new("delete", "删除笔记")
        .description(format!("将 {target} 移入 .trash/（不会永久删除）"))
        .open(s.delete_confirm)
        .width(440.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| {
            s.delete_confirm = false;
        })
        .footer(footer_delete)
        .build(k, layer);
}
