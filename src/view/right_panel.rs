//! Right sidebar: AI chat panel, outline and backlinks.

use rune::{El, ScrollSpec, TextEdit, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, CopyButton, Kit, Markdown, SegmentedControl, Switch, TextArea};

use crate::state::{AppState, RightTab};
use crate::vault;

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let idx = match s.right_tab {
        RightTab::Ai => 0,
        RightTab::Outline => 1,
        RightTab::Backlinks => 2,
    };
    let tabs = SegmentedControl::new(&["AI", "大纲", "反向链接"], Some(idx))
        .segment_key(0, "right-ai")
        .segment_key(1, "right-outline")
        .segment_key(2, "right-backlinks")
        .on_pick(|s: &mut AppState, i, _| {
            s.right_tab = match i {
                0 => RightTab::Ai,
                1 => RightTab::Outline,
                _ => RightTab::Backlinks,
            };
        })
        .build(k)
        .key("right-tabs");
    let content = match s.right_tab {
        RightTab::Ai => ai_panel(s, k),
        RightTab::Outline => outline_panel(s, k),
        RightTab::Backlinks => backlinks_panel(s, k),
    };
    col()
        .key("right-panel")
        .w(s.right_width)
        .h_full()
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .px(8.0)
        .pt(8.0)
        .pb(8.0)
        .gap(8.0)
        .child(tabs)
        .child(content)
}

fn ai_panel(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let actions = row().w_full().gap(4.0).items_center()
        .child(
            Button::new("改写")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    let body = s.active_body();
                    if body.trim().is_empty() {
                        s.set_toast("当前笔记为空");
                    } else {
                        s.send_ai(crate::ai::rewrite_prompt(&body));
                    }
                })
                .build(k)
                .key("ai-rewrite"),
        )
        .child(
            Button::new("总结")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    let body = s.active_body();
                    if body.trim().is_empty() {
                        s.set_toast("当前笔记为空");
                    } else {
                        s.send_ai(crate::ai::summarize_prompt(&body));
                    }
                })
                .build(k)
                .key("ai-summarize"),
        )
        .child(
            Button::new("翻译")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    let body = s.active_body();
                    if body.trim().is_empty() {
                        s.set_toast("当前笔记为空");
                    } else {
                        s.send_ai(crate::ai::translate_prompt(&body));
                    }
                })
                .build(k)
                .key("ai-translate"),
        )
        .child(
            Button::new("检查笔记")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.send_ai_check_note())
                .build(k)
                .key("ai-check-note"),
        );
    // P0 查笔记：只读检索问答。关键词取下方输入框，命中 0 篇时不会调用 AI。
    let search_row = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            Button::new("查笔记")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.send_ai_search_notes())
                .build(k)
                .key("ai-search-notes"),
        )
        .child(
            text("在笔记库里检索，用输入框的关键词")
                .font(k.ty.small)
                .color(c.text_faint)
                .truncate()
                .key("ai-search-hint"),
        );
    let mut messages = col()
        .key("ai-messages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::stick_bottom())
        .gap(8.0)
        .py(4.0);
    if s.ai.messages.is_empty() {
        messages = messages.child(
            text("选择上方动作，或在下方输入问题。AI 只会返回文本，不会修改文件。")
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere()
                .px(4.0),
        );
    }
    for (i, m) in s.ai.messages.iter().enumerate() {
        if m.error {
            let mut bubble = col()
                .key(format!("ai-msg-{i}"))
                .w_full()
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .fill(c.danger.bg)
                .border(1.0, c.danger.border)
                .gap(6.0)
                .child(
                    text(m.content.clone())
                        .font(k.ty.ui)
                        .color(c.danger.fg)
                        .wrap()
                        .wrap_anywhere(),
                );
            // A failed request can be retried with the same prompt, without retyping it.
            if i + 1 == s.ai.messages.len() && s.ai.last_prompt.is_some() {
                bubble = bubble.child(
                    row().w_full().child(
                        Button::new("重试")
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Mini)
                            .on_press(|s: &mut AppState| s.retry_ai())
                            .build(k)
                            .key("ai-retry"),
                    ),
                );
            }
            messages = messages.child(bubble);
            continue;
        }
        messages = match m.role.as_str() {
            "user" => messages.child(
                row().w_full().justify_end().child(
                    col()
                        .key(format!("ai-msg-{i}"))
                        .max_w(268.0)
                        .px(10.0)
                        .py(6.0)
                        .radius(8.0)
                        .fill(c.layer_03)
                        .child(
                            text(m.content.clone())
                                .font(k.ty.ui)
                                .color(c.text_base)
                                .wrap()
                                .wrap_anywhere(),
                        ),
                ),
            ),
            _ => {
                let mut bubble = col()
                    .key(format!("ai-msg-{i}"))
                    .w_full()
                    .px(4.0)
                    .gap(2.0);
                // `reasoning_content` lives next to the answer, never mixed into it. The block
                // starts collapsed so long traces do not push the answer off screen.
                if s.ai.show_reasoning && !m.reasoning.is_empty() {
                    let expanded = s.ai.reasoning_expanded(i);
                    let mut block = col()
                        .key(format!("ai-reasoning-{i}"))
                        .w_full()
                        .px(8.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(c.layer_02)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .items_center()
                                .gap(4.0)
                                .child(text("推理过程").font(k.ty.small).color(c.text_faint))
                                .child(spacer())
                                .child(
                                    Button::new(if expanded { "收起" } else { "展开" })
                                        .variant(ButtonVariant::Ghost)
                                        .control_size(ControlSize::Mini)
                                        .on_press(move |s: &mut AppState| s.ai.toggle_reasoning(i))
                                        .build(k)
                                        .key(format!("ai-reasoning-toggle-{i}")),
                                )
                                .child(
                                    Button::new("复制")
                                        .variant(ButtonVariant::Ghost)
                                        .control_size(ControlSize::Mini)
                                        .on_press(move |s: &mut AppState| s.copy_ai_reasoning(i))
                                        .build(k)
                                        .key(format!("ai-reasoning-copy-{i}")),
                                ),
                        );
                    if expanded {
                        block = block.child(
                            text(m.reasoning.clone())
                                .font(k.ty.small)
                                .color(c.text_muted)
                                .wrap()
                                .wrap_anywhere(),
                        );
                    }
                    bubble = bubble.child(block);
                }
                if m.content.is_empty() {
                    bubble = bubble.child(
                        text(if s.ai.streaming { "生成中…" } else { "（空回复）" })
                            .font(k.ty.small)
                            .color(c.text_muted),
                    );
                } else {
                    // `[[rel]]` in an answer (a 「查笔记」 citation) becomes a clickable link;
                    // clicking only opens notes that exist, never creates one.
                    bubble = bubble.child(
                        Markdown::new(vault::wikilinks_to_markdown(&m.content))
                            .on_link(|s: &mut AppState, url| s.handle_ai_link(url))
                            .build(k),
                    );
                    // An error bubble is handled above and an empty reply has no
                    // content to append, so this row only exists for real answers.
                    bubble = bubble.child(
                        row()
                            .key(format!("ai-actions-{i}"))
                            .w_full()
                            .items_center()
                            .gap(4.0)
                            .child(spacer())
                            .child(
                                Button::new("追加到笔记")
                                    .variant(ButtonVariant::Ghost)
                                    .control_size(ControlSize::Mini)
                                    .on_press(move |s: &mut AppState| {
                                        s.append_ai_message_to_note(i);
                                    })
                                    .build(k)
                                    .key(format!("ai-append-{i}")),
                            )
                            .child(
                                CopyButton::new(m.content.clone())
                                    .show_label(true)
                                    .label("复制")
                                    .control_size(ControlSize::Mini)
                                    .variant(ButtonVariant::Ghost)
                                    .build(k)
                                    .key(format!("ai-copy-{i}")),
                            ),
                    );
                }
                messages.child(bubble)
            }
        };
    }
    if let Some(err) = &s.ai.last_error {
        let _ = err;
    }
    let has_reasoning = s.ai.messages.iter().any(|m| !m.reasoning.is_empty());
    let stats = crate::ai::stats_line(s.ai.usage, s.ai.duration_ms);
    let mut input_row = row().w_full().gap(6.0).items_center().child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .child(
                TextArea::new(&s.ai.input)
                    .placeholder("向 AI 提问…（⌘Return 发送）")
                    .width(None)
                    .rows(2)
                    .auto_grow(2, 6)
                    .return_inserts_newline(true)
                    .on_edit(|s: &mut AppState| &mut s.ai.input)
                    .on_submit(|s: &mut AppState, _| submit_ai(s))
                    .build(k)
                    .key("ai-input"),
            ),
    );
    if s.ai.streaming {
        input_row = input_row.child(
            Button::new("停止")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.stop_ai())
                .build(k)
                .key("ai-stop"),
        );
    } else {
        input_row = input_row.child(
            Button::new("发送")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| submit_ai(s))
                .build(k)
                .key("ai-send"),
        );
    }
    let mut panel = col()
        .key("ai-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .child(actions)
        .child(search_row)
        .child(
            row().w_full().items_center().gap(6.0)
                .child(
                    text(format!("模型: {}", if s.config.ai.model.trim().is_empty() { "（未设置）" } else { s.config.ai.model.trim() }))
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .truncate()
                        .key("ai-model-label"),
                )
                .child(spacer())
                .child(
                    Button::new(if s.ai.models.is_empty() { "获取模型" } else { "模型列表" })
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|s: &mut AppState| s.toggle_ai_models())
                        .build(k)
                        .key("ai-models-toggle"),
                )
                .child(
                    Button::new("复制对话")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|s: &mut AppState| s.copy_ai_conversation())
                        .build(k)
                        .key("ai-copy-chat"),
                )
                .child(
                    Button::new("导出对话")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|s: &mut AppState| {
                            s.export_ai_conversation_to_note();
                        })
                        .build(k)
                        .key("ai-export-chat"),
                )
                .child(
                    Button::new("清空")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|s: &mut AppState| s.clear_ai())
                        .build(k)
                        .key("ai-clear"),
                ),
        );
    // `/models` dropdown: reuse the connection test to fetch the model ids.
    if s.ai.models_open {
        let mut list = col()
            .key("ai-models-list")
            .w_full()
            .gap(2.0)
            .px(4.0)
            .py(4.0)
            .radius(6.0)
            .fill(c.layer_02);
        if s.ai.models.is_empty() {
            list = list.child(
                text("正在获取 /models …").font(k.ty.small).color(c.text_muted).px(4.0),
            );
        }
        for (mi, model) in s.ai.models.iter().enumerate() {
            let picked = model.clone();
            list = list.child(
                row()
                    .key(format!("ai-model-{mi}"))
                    .role("button")
                    .w_full()
                    .py(3.0)
                    .px(5.0)
                    .radius(4.0)
                    .hover(c.hover)
                    .on_press(move |s: &mut AppState| s.select_ai_model(&picked))
                    .child(text(model.clone()).font(k.ty.small).color(c.text_base).truncate()),
            );
        }
        panel = panel.child(list);
    }
    panel = panel.child(
        row().w_full().items_center().gap(6.0).child(
            Switch::new(s.ai.include_note)
                .label("附加当前笔记")
                .control_size(ControlSize::Small)
                .on_toggle(|s: &mut AppState| s.ai.include_note = !s.ai.include_note)
                .build(k)
                .key("ai-include-note"),
        ),
    );
    if has_reasoning {
        panel = panel.child(
            row().w_full().items_center().gap(6.0).child(
                Switch::new(s.ai.show_reasoning)
                    .label("显示推理过程")
                    .control_size(ControlSize::Small)
                    .on_toggle(|s: &mut AppState| s.ai.show_reasoning = !s.ai.show_reasoning)
                    .build(k)
                    .key("ai-show-reasoning"),
            ),
        );
    }
    // 「查笔记」默认把当前笔记排除在检索结果之外；打开这个开关才让它回到候选里。
    panel = panel.child(
        row().w_full().items_center().gap(6.0).child(
            Switch::new(s.ai.search_include_current)
                .label("查笔记包含当前笔记")
                .control_size(ControlSize::Small)
                .on_toggle(|s: &mut AppState| {
                    s.ai.search_include_current = !s.ai.search_include_current
                })
                .build(k)
                .key("ai-search-include-current"),
        ),
    );
    panel = panel.child(messages);
    if !s.ai.sources.is_empty() {
        panel = panel.child(sources_list(s, k));
    }
    if !stats.is_empty() {
        panel = panel.child(
            text(stats)
                .font(k.ty.small)
                .color(c.text_faint)
                .wrap()
                .wrap_anywhere()
                .key("ai-stats"),
        );
    }
    if let Some(notice) = &s.ai.notice {
        panel = panel.child(
            text(notice.clone())
                .font(k.ty.small)
                .color(c.text_accent)
                .wrap()
                .wrap_anywhere()
                .key("ai-notice"),
        );
    }
    // #23 how much of the history budget the next request would use.
    if !s.ai.messages.is_empty() {
        let (count, chars) = crate::ai::history_budget(&s.ai.messages);
        panel = panel.child(
            text(format!(
                "下次请求历史：{count}/{} 条 · {chars}/{} 字符",
                crate::ai::HISTORY_MAX_MESSAGES,
                crate::ai::HISTORY_CHAR_LIMIT
            ))
            .font(k.ty.small)
            .color(c.text_faint)
            .key("ai-history-budget"),
        );
    }
    panel.child(input_row)
}

/// 底部「来源」列表：本次「查笔记」真实附给 AI 的笔记（rel + 命中行 + 片段摘要）。
/// 引用由 AI 生成，可能不实，所以每条都能点开原笔记核对。
fn sources_list(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut header = format!("来源（{} 篇", s.ai.sources.len());
    if let Some(q) = &s.ai.sources_query {
        header.push_str(&format!("，关键词「{}」", crate::ai::truncate_chars(q, 30)));
    }
    header.push('）');
    let mut list = col()
        .key("ai-sources")
        .w_full()
        .gap(2.0)
        .px(4.0)
        .py(4.0)
        .radius(6.0)
        .fill(c.layer_02)
        .child(text(header).font(k.ty.small).color(c.text_muted).truncate().key("ai-sources-header"));
    if s.ai.sources_truncated {
        list = list.child(
            text(format!(
                "片段超过 {} 字符，已截断（仅附上前 {} 篇）",
                crate::ai::RELATED_TOTAL_CHARS,
                s.ai.sources.len()
            ))
            .font(k.ty.small)
            .color(c.text_accent)
            .wrap()
            .wrap_anywhere()
            .key("ai-sources-truncated"),
        );
    }
    for (i, src) in s.ai.sources.iter().enumerate() {
        let rel = src.rel.clone();
        let preview: String = src
            .snippet
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| crate::ai::truncate_chars(l, 60).to_string())
            .unwrap_or_default();
        list = list.child(
            col()
                .key(format!("ai-source-{i}"))
                .role("button")
                .w_full()
                .py(3.0)
                .px(5.0)
                .radius(4.0)
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.open_note(&rel))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .child(
                            text(format!("[[{}]]", src.rel))
                                .font(k.ty.small)
                                .color(c.text_accent)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            text(format!("第 {} 行", src.line))
                                .font(k.ty.small)
                                .color(c.text_faint),
                        ),
                )
                .child(
                    text(preview)
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .truncate(),
                ),
        );
    }
    list = list.child(
        text("引用由 AI 生成，请点击核对")
            .font(k.ty.small)
            .color(c.text_faint)
            .wrap()
            .wrap_anywhere()
            .key("ai-sources-hint"),
    );
    list
}

fn submit_ai(s: &mut AppState) {
    let prompt = s.ai.input.text.clone();
    if prompt.trim().is_empty() || s.ai.streaming {
        return;
    }
    s.ai.input = TextEdit::new("");
    s.send_ai(prompt);
}

fn outline_panel(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut list = col()
        .key("outline-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(2.0);
    let items = vault::outline(&s.active_body());
    if items.is_empty() {
        list = list.child(text("当前笔记没有标题").font(k.ty.small).color(c.text_muted).px(4.0));
    }
    for (i, item) in items.iter().enumerate() {
        let line = item.line;
        list = list.child(
            row()
                .key(format!("outline-{i}"))
                .role("button")
                .w_full()
                .py(4.0)
                .pl(4.0 + (item.level.saturating_sub(1)) as f32 * 12.0)
                .radius(4.0)
                .hover(c.hover)
                .on_press(move |s: &mut AppState| {
                    s.set_mode(crate::state::EditorMode::Edit);
                    let _ = line;
                })
                .child(
                    text(item.text.clone())
                        .font(if item.level == 1 { k.ty.ui_medium } else { k.ty.ui })
                        .color(if item.level == 1 { c.text_base } else { c.text_muted })
                        .truncate(),
                ),
        );
    }
    list
}

fn backlinks_panel(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut list = col()
        .key("backlinks-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(4.0);
    if s.active_tab().is_none() {
        return list.child(text("没有打开的笔记").font(k.ty.small).color(c.text_muted));
    }
    if s.backlinks.is_empty() {
        list = list.child(text("没有反向链接").font(k.ty.small).color(c.text_muted).px(4.0));
    }
    for (i, b) in s.backlinks.iter().enumerate() {
        let rel = b.rel.clone();
        list = list.child(
            row()
                .key(format!("backlink-{i}"))
                .role("button")
                .w_full()
                .py(5.0)
                .px(6.0)
                .radius(5.0)
                .hover(c.hover)
                .on_press(move |s: &mut AppState| s.open_note(&rel))
                .child(text(b.title.clone()).font(k.ty.ui).color(c.text_base).truncate())
                .child(spacer())
                .child(text(b.rel.clone()).font(k.ty.small).color(c.text_faint).truncate()),
        );
    }
    list
}

