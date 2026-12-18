//! Skill manager: scan/create/edit/delete/toggle skills persisted under skills/*.md.

use rune::{El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Switch, TextArea, TextInput};

use crate::state::{AppState, View};

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let dir = crate::state::skills_dir(&s.app_dir);
    let header = row()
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
                    col()
                        .key("skill-editor-scroll")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .gap(10.0)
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
                            text("skill 以 Markdown + frontmatter（name / description / enabled）保存在 skills/<slug>.md，修改正文后点击保存。")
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
