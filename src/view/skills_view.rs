//! Skill manager: scan/create/edit/delete/toggle skills persisted under skills/*.md.

use rune::{El, ScrollSpec, Tx, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Switch, TextArea, TextInput};

use crate::state::AppState;

/// Characters of the composed system prompt shown in the preview dialog.
const PREVIEW_CHARS: usize = 500;

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let dir = crate::state::skills_dir(&s.app_dir);
    let stats = crate::skills::stats(&s.skills);
    let header = col()
        .key("skills-header-wrap")
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .key("skills-header")
                .w_full()
                .h(48.0)
                .shrink_by(0.0)
                .px(20.0)
                .items_center()
                .gap(10.0)
                .child(text("Skill 管理器").font(k.ty.ui_medium).color(c.text_base))
                .child(text(format!("skills/: {}", dir.display())).font(k.ty.small).color(c.text_faint).truncate())
                .child(spacer())
                .child(
                    Button::new("+ 新建 Skill")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.new_skill())
                        .build(k)
                        .key("skill-new"),
                ),
        )
        .child(
            row()
                .key("skills-stats")
                .w_full()
                .px(20.0)
                .pb(6.0)
                .items_center()
                .gap(8.0)
                .child(
                    text(format!("已启用 {}/{}", stats.enabled, stats.total))
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .key("skill-stats-count"),
                )
                .child(
                    text(format!(
                        "启用正文 {} 字符 · 全部 {} 字符",
                        stats.enabled_chars, stats.total_chars
                    ))
                    .font(k.ty.small)
                    .color(c.text_faint)
                    .key("skill-stats-chars"),
                )
                .child(spacer())
                .child(
                    Button::new("预览 system prompt")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.open_skill_preview())
                        .build(k)
                        .key("skill-preview-open"),
                )
                .child(
                    Button::new("导入目录")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.open_skills_import())
                        .build(k)
                        .key("skill-import-open"),
                )
                .child(
                    Button::new("全部启用")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .disabled(stats.total > 0 && stats.enabled == stats.total)
                        .on_press(|s: &mut AppState| s.set_all_skills_enabled(true))
                        .build(k)
                        .key("skill-enable-all"),
                )
                .child(
                    Button::new("全部停用")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .disabled(stats.enabled == 0)
                        .on_press(|s: &mut AppState| s.set_all_skills_enabled(false))
                        .build(k)
                        .key("skill-disable-all"),
                ),
        );
    let mut list = col()
        .key("skill-list")
        .w(240.0)
        .shrink_by(0.0)
        .h_full()
        .scroll(ScrollSpec::default())
        .gap(4.0);
    if s.skills.is_empty() {
        list = list.child(text("还没有 skill").font(k.ty.small).color(c.text_muted).px(4.0));
    }
    for sk in &s.skills {
        let slug = sk.slug.clone();
        let slug_select = sk.slug.clone();
        let selected = s.skills_selected.as_deref() == Some(sk.slug.as_str());
        list = list.child(
            col()
                .key(format!("skill-item-{slug}"))
                .role("button")
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(2.0)
                .radius(6.0)
                .fill(if selected { c.layer_03 } else { c.layer_01 })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.select_skill(&slug_select))
                .child(
                    row().w_full().gap(6.0).items_center()
                        .child(
                            text(if sk.enabled { "●" } else { "○" })
                                .font(k.ty.small)
                                .color(if sk.enabled { c.text_accent } else { c.text_faint }),
                        )
                        .child(
                            text(sk.name.clone())
                                .font(if selected { k.ty.ui_medium } else { k.ty.ui })
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Switch::new(sk.enabled)
                                .control_size(ControlSize::Mini)
                                .on_toggle({
                                    let slug2 = sk.slug.clone();
                                    move |s: &mut AppState| s.toggle_skill_by_slug(&slug2)
                                })
                                .build(k)
                                .key(format!("skill-toggle-{slug}")),
                        ),
                )
                .child(
                    text(sk.description.clone())
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .truncate(),
                ),
        );
    }
    let editor: El = match s.skills_selected.as_ref().and_then(|slug| s.skills.iter().find(|x| &x.slug == slug)) {
        None => col()
            .w_full()
            .grow(1.0)
            .center()
            .child(text("选择或新建一个 skill").font(k.ty.ui).color(c.text_muted)),
        Some(_) => {
            let delete_label = if s.skill_delete_confirm { "再次点击确认删除" } else { "删除" };
            let dir_for_path = dir.clone();
            let selected_slug = s.skills_selected.clone().unwrap_or_default();
            let selected_path = crate::skills::skill_path(&dir, &selected_slug);
            col()
                .key("skill-editor")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .gap(10.0)
                .child(
                    row().w_full().gap(10.0).items_center()
                        .child(
                            Switch::new(s.skill_enabled)
                                .label("启用（追加到 AI 系统提示词）")
                                .on_toggle(|s: &mut AppState| s.toggle_selected_skill())
                                .build(k)
                                .key("skill-enabled"),
                        )
                        .child(spacer())
                        .child(
                            Button::new("保存 Skill")
                                .variant(ButtonVariant::Contrast)
                                .control_size(ControlSize::Small)
                                .on_press(|s: &mut AppState| s.save_selected_skill())
                                .build(k)
                                .key("skill-save"),
                        )
                        .child(
                            Button::new(delete_label)
                                .variant(ButtonVariant::Danger)
                                .control_size(ControlSize::Small)
                                .on_press(|s: &mut AppState| {
                                    if s.skill_delete_confirm {
                                        s.delete_selected_skill();
                                    } else {
                                        s.skill_delete_confirm = true;
                                    }
                                })
                                .build(k)
                                .key("skill-delete"),
                        ),
                )
                .child(
                    row().w_full().gap(8.0).items_center()
                        .child(
                            text(format!("文件: {}", selected_path.display()))
                                .font(k.ty.small)
                                .color(c.text_faint)
                                .truncate()
                                .key("skill-file-path"),
                        )
                        .child(spacer())
                        .child(
                            Button::new("复制路径")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Small)
                                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                                    let slug = s.skills_selected.clone().unwrap_or_default();
                                    let path = crate::skills::skill_path(&crate::state::skills_dir(&s.app_dir), &slug);
                                    tx.copy(path.display().to_string());
                                    s.set_toast(format!("已复制路径: {}", path.display()));
                                })
                                .build(k)
                                .key("skill-copy-path"),
                        )
                        .child(
                            Button::new("打开所在目录")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Small)
                                .on_press(move |s: &mut AppState| {
                                    let target = crate::skills::skill_path(&dir_for_path, &selected_slug)
                                        .parent()
                                        .map(|p| p.to_path_buf())
                                        .unwrap_or_else(|| dir_for_path.clone());
                                    match crate::state::open_in_file_manager(&target) {
                                        Ok(()) => s.set_toast("已在文件管理器中打开 skill 目录"),
                                        Err(e) => s.set_toast(e),
                                    }
                                })
                                .build(k)
                                .key("skill-open-dir"),
                        ),
                )
                .child(
                    col()
                        .key("skill-editor-scroll")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .gap(10.0)
                        .child(field(k, "slug（文件名；改动后保存会重命名文件）", TextInput::new(&s.skill_slug)
                            .width(None)
                            .placeholder("my-skill")
                            .on_edit(|s: &mut AppState| &mut s.skill_slug)
                            .build(k)
                            .key("skill-slug")))
                        .child(field(k, "名称", TextInput::new(&s.skill_name)
                            .width(None)
                            .on_edit(|s: &mut AppState| &mut s.skill_name)
                            .build(k)
                            .key("skill-name")))
                        .child(field(k, "描述", TextInput::new(&s.skill_desc)
                            .width(None)
                            .on_edit(|s: &mut AppState| &mut s.skill_desc)
                            .build(k)
                            .key("skill-desc")))
                        .child(field(k, "正文（Markdown，自动拼在系统提示词末尾）", TextArea::new(&s.skill_body)
                            .width(None)
                            .rows(14)
                            .return_inserts_newline(true)
                            .on_edit(|s: &mut AppState| &mut s.skill_body)
                            .build(k)
                            .key("skill-body")))
                        .child(
                            text("skill 以 Markdown + frontmatter（name / description / enabled）保存在 skills/<slug>.md，修改正文后点击保存。启用中的 skill 排在列表最前。")
                                .font(k.ty.small)
                                .color(c.text_muted)
                                .wrap()
                                .wrap_anywhere(),
                        ),
                )
        }
    };
    col()
        .key("skills-view")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(c.bg_base)
        .child(header)
        .child(
            row()
                .key("skills-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(20.0)
                .pb(16.0)
                .gap(12.0)
                .child(list)
                .child(el().w(1.0).h_full().fill(c.border_base))
                .child(editor),
        )
}

fn field(k: &Kit, label: &str, input: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(input)
}

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    build_preview_dialog(s, k, layer);
    build_import_dialog(s, k, layer);
}

/// Read-only look at what the AI actually receives: length + the first [`PREVIEW_CHARS`] chars.
fn build_preview_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let total = s.skill_preview_text.chars().count();
    let body = col()
        .w_full()
        .gap(8.0)
        .child(
            text(format!("system prompt 共 {total} 字符（前 {PREVIEW_CHARS} 字符预览）"))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .key("skill-preview-stats"),
        )
        .child(
            text(crate::skills::preview_excerpt(&s.skill_preview_text, PREVIEW_CHARS))
                .font(k.ty.mono)
                .color(k.c.text_base)
                .wrap()
                .wrap_anywhere()
                .key("skill-preview-text"),
        );
    let footer = row()
        .w_full()
        .padding(12.0)
        .justify_end()
        .child(
            Button::new("关闭")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.skill_preview_open = false)
                .build(k)
                .key("skill-preview-close"),
        );
    Dialog::new("skill-preview", "预览 system prompt")
        .open(s.skill_preview_open)
        .width(560.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| s.skill_preview_open = false)
        .child(body)
        .footer(footer)
        .build(k, layer);
}

/// Paste a directory path; every `SKILL.md` found under it (recursively) is imported.
fn build_import_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text("递归查找目录下的 SKILL.md / skill.md 并导入为 skill；内容相同的会被跳过，slug 冲突自动加后缀。")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap()
                .wrap_anywhere(),
        )
        .child(
            TextInput::new(&s.skills_import_dir)
                .width(None)
                .placeholder("/home/me/skills-backup")
                .on_edit(|s: &mut AppState| &mut s.skills_import_dir)
                .build(k)
                .key("skill-import-dir"),
        );
    let footer = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut AppState| s.skills_import_open = false)
                .build(k)
                .key("skill-import-cancel"),
        )
        .child(
            Button::new("导入")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut AppState| s.apply_skills_import())
                .build(k)
                .key("skill-import-apply"),
        );
    Dialog::new("skill-import", "从目录批量导入 Skill")
        .open(s.skills_import_open)
        .width(520.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut AppState| s.skills_import_open = false)
        .child(body)
        .footer(footer)
        .build(k, layer);
}
