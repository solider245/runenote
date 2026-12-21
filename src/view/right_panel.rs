//! Right sidebar: AI chat panel (with the two confirmations), outline and links.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use rune::{El, ScrollSpec, TextEdit, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, CopyButton, Kit, Markdown, SegmentedControl, Switch, TextArea};

use crate::ai_confirm::{ApplyKind, DiffKind};
use crate::links::{MAX_RELATED, RelatedNote, RelatedSource};
use crate::state::{AiSearchScope, AppState, EditorMode, RightTab, SettingsSection};
use crate::vault;

/// Smallest width the panel is drawn at, whatever the layout preset says.
const PANEL_MIN_WIDTH: f32 = 160.0;
/// Rows rendered per link section before the rest is collapsed into a count.
const LINK_ROWS_LIMIT: usize = 40;
/// Lines of a diff shown at once (unchanged stretches are folded around changes).
const DIFF_LINES_LIMIT: usize = 120;
/// Characters per diff line before it is truncated.
const DIFF_LINE_CHARS: usize = 160;

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let idx = match s.right_tab {
        RightTab::Ai => 0,
        RightTab::Outline => 1,
        RightTab::Backlinks => 2,
    };
    let tabs = SegmentedControl::new(&["AI", "大纲", "链接"], Some(idx))
        .segment_key(0, "right-ai")
        .segment_key(1, "right-outline")
        .segment_key(2, "right-backlinks")
        .on_pick(|s: &mut AppState, i, _| {
            s.right_tab = match i {
                0 => RightTab::Ai,
                1 => RightTab::Outline,
                _ => RightTab::Backlinks,
            };
            // Large vaults build the link graph in the background; the frame never blocks.
            if s.right_tab == RightTab::Backlinks {
                s.request_links_build();
            }
        })
        .build(k)
        .key("right-tabs");
    let content = match s.right_tab {
        RightTab::Ai => ai_panel(s, k),
        RightTab::Outline => outline_panel(s, k),
        RightTab::Backlinks => links_panel(s, k),
    };
    // The apply confirmation belongs to the whole panel, not just the AI tab: a
    // preview staged earlier must stay visible (and cancellable) from 链接 / 大纲.
    let mut panel = col()
        .key("right-panel")
        .w(s.right_width.max(PANEL_MIN_WIDTH))
        .h_full()
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .px(8.0)
        .pt(8.0)
        .pb(8.0)
        .gap(8.0)
        .child(tabs);
    if let Some(card) = apply_preview_card(s, k) {
        panel = panel.child(card);
    }
    // P1: the cross-note diff is independent of the active tab, so it stays visible from
    // every right-panel tab until confirmed or cancelled.
    if let Some(card) = cross_apply_card(s, k) {
        panel = panel.child(card);
    }
    panel.child(content)
}

fn ai_panel(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let actions = row().w_full().gap(4.0).items_center()
        .child(
            Button::new("改写")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                // Stages the request when 发送前确认 is on; sends directly when it is off.
                .on_press(|s: &mut AppState| {
                    s.stage_ai_rewrite();
                })
                .build(k)
                .key("ai-rewrite"),
        )
        .child(
            Button::new("总结")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.stage_ai_summarize();
                })
                .build(k)
                .key("ai-summarize"),
        )
        .child(
            Button::new("翻译")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.stage_ai_translate();
                })
                .build(k)
                .key("ai-translate"),
        )
        .child(
            Button::new("检查笔记")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                // `send_ai_check_note` is the UI entry point; it stages the request
                // (`stage_ai_check_note`) instead of sending it directly.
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
    // Vision entry: only an image the current note already references can be sent,
    // and only when the user presses this button (never with a text action).
    let image_rel = first_local_image(s);
    let vision_hint = match &image_rel {
        Some(rel) => format!("将发送：{rel}"),
        None => "笔记里没有本地图片引用".to_string(),
    };
    let vision_row = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            Button::new("让 AI 看图片")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press({
                    let image_rel = image_rel.clone();
                    move |s: &mut AppState| match image_rel.as_deref() {
                        Some(rel) => {
                            s.ask_ai_view_image(rel);
                        }
                        None => s.set_toast(
                            "先在笔记里粘贴或引用一张图片（assets/… 或 _attachments/…）",
                        ),
                    }
                })
                .build(k)
                .key("ai-view-image"),
        )
        .child(
            text(vision_hint)
                .font(k.ty.small)
                .color(if image_rel.is_some() { c.text_muted } else { c.text_faint })
                .truncate()
                .key("ai-view-image-hint"),
        );
    let mut messages = col()
        .key("ai-messages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::stick_bottom())
        .gap(8.0)
        .py(4.0);
    // 「替换选区」 only makes sense against the live editor buffer of the active tab.
    let editing_active = s
        .active_tab()
        .is_some_and(|tab| s.editor_tab == Some(tab.id) && tab.mode == EditorMode::Edit);
    if s.ai.messages.is_empty() {
        messages = messages.child(ai_empty_card(s, k));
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
                    // The last message changes while streaming; everything above it is
                    // stable, so only that tail is re-rendered every frame (B4).
                    let cacheable = !(s.ai.streaming && i + 1 == s.ai.messages.len());
                    bubble = bubble.child(ai_markdown(s, k, &m.content, cacheable, i));
                    // An error bubble is handled above and an empty reply has no
                    // content to append, so this row only exists for real answers.
                    let cross_preview = !s.ai.streaming
                        && s.ai.cross_target.as_ref().is_some_and(|t| t.message_index == i);
                    bubble = bubble.child(
                        row()
                            .key(format!("ai-actions-{i}"))
                            .w_full()
                            .items_center()
                            .gap(4.0)
                            .child(spacer())
                            .child(
                                // Never writes directly: the public entry point builds
                                // the diff preview (`preview_append_ai_message`).
                                Button::new("追加到笔记")
                                    .variant(ButtonVariant::Ghost)
                                    .control_size(ControlSize::Mini)
                                    .on_press(move |s: &mut AppState| {
                                        s.append_ai_message_to_note(i);
                                    })
                                    .build(k)
                                    .key(format!("ai-append-{i}")),
                            )
                            .children(cross_preview.then(|| {
                                // Read-only until confirmed: builds the cross-note diff.
                                Button::new("预览改写")
                                    .variant(ButtonVariant::Ghost)
                                    .control_size(ControlSize::Mini)
                                    .on_press(move |s: &mut AppState| {
                                        s.preview_cross_note_rewrite(i);
                                    })
                                    .build(k)
                                    .key(format!("ai-cross-preview-{i}"))
                            }))
                            .children(editing_active.then(|| {
                                Button::new("替换选区")
                                    .variant(ButtonVariant::Ghost)
                                    .control_size(ControlSize::Mini)
                                    .on_press(move |s: &mut AppState| {
                                        s.preview_replace_selection_ai_message(i);
                                    })
                                    .build(k)
                                    .key(format!("ai-replace-{i}"))
                            }))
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
        .child(vision_row)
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
    // P1: retrieval scope for both 「查笔记」 and auto attach; persisted in config.json.
    let folder_scope = s.config.ai_search.scope == AiSearchScope::CurrentFolder;
    let scope_label = if folder_scope {
        match s.active_tab() {
            Some(tab) => format!("检索：当前文件夹（{}）", folder_of(&tab.note_path)),
            None => "检索：当前文件夹（没有打开的笔记，回退全库）".to_string(),
        }
    } else {
        "检索：全库".to_string()
    };
    panel = panel.child(
        row().w_full().items_center().gap(6.0).child(
            Switch::new(folder_scope)
                .label(scope_label)
                .control_size(ControlSize::Small)
                .on_toggle(|s: &mut AppState| {
                    let folder = s.config.ai_search.scope == AiSearchScope::Vault;
                    s.config.ai_search.scope =
                        if folder { AiSearchScope::CurrentFolder } else { AiSearchScope::Vault };
                    s.edits.ai_search_current_folder = folder;
                    s.persist_config();
                    s.set_toast(format!("相关笔记检索范围：{}", s.config.ai_search.scope.label()));
                })
                .build(k)
                .key("ai-search-scope"),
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
    // Pre-send confirmation sits right above the input, always visible while staged.
    if let Some(card) = pending_ai_card(s, k) {
        panel = panel.child(card);
    }
    panel.child(input_row)
}

/// Empty-conversation guidance (v0.5.0, #6): an unconfigured AI gets a Settings CTA,
/// a configured one gets the same actions as quick buttons plus a takeover entry.
/// Every button routes through the existing staging/confirmation entry points.
fn ai_empty_card(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut card = col()
        .key("ai-empty")
        .w_full()
        .gap(6.0)
        .px(8.0)
        .py(8.0)
        .radius(8.0)
        .fill(c.layer_02);
    if !s.ai_chat_ready() {
        return card
            .child(
                text("AI 未配置")
                    .font(k.ty.ui_medium)
                    .color(c.text_base)
                    .key("ai-empty-title"),
            )
            .child(
                text("填好 Base URL、API Key 与模型后就能在这里对话。")
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .wrap()
                    .wrap_anywhere(),
            )
            .child(
                Button::new("去设置 AI")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        s.settings_open = true;
                        s.settings_section = SettingsSection::Ai;
                    })
                    .build(k)
                    .key("ai-empty-settings"),
            );
    }
    card = card
        .child(
            text("可以这样用 AI")
                .font(k.ty.ui_medium)
                .color(c.text_base)
                .key("ai-empty-title"),
        )
        .child(
            text("快捷动作只会准备请求，发送和写回都要你确认。")
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere(),
        );
    let action = |key: &str, label: &str, press: fn(&mut AppState)| -> El {
        Button::new(label)
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(press)
            .build(k)
            .key(key)
    };
    card.child(
        row()
            .w_full()
            .gap(4.0)
            .items_center()
            .child(action("ai-quick-summarize", "总结当前笔记", |s| {
                s.stage_ai_summarize();
            }))
            .child(action("ai-quick-check", "检查笔记", |s| s.send_ai_check_note()))
            .child(action("ai-quick-rewrite", "改写当前笔记", |s| {
                s.stage_ai_rewrite();
            })),
    )
    .child(action("ai-quick-takeover", "让 AI 接管当前笔记", |s| {
        s.begin_ai_takeover();
    }))
}

/// Pre-send confirmation card (`ai-pending-send` / `ai-pending-cancel`).
/// Renders only the sanitized summary from [`crate::ai_confirm::PendingAction`]:
/// action, target, scope, size, role/model and base host, never the key.
fn pending_ai_card(s: &AppState, k: &Kit) -> Option<El> {
    let c = &k.c;
    let pending = s.pending_ai()?;
    let action = &pending.action;
    let mut card = col()
        .key("ai-pending")
        .w_full()
        .px(8.0)
        .py(6.0)
        .radius(8.0)
        .fill(c.warning.bg)
        .border(1.0, c.warning.border)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(
                    text(format!("待发送确认 · {}", action.kind.label()))
                        .font(k.ty.ui_medium)
                        .color(c.warning.fg),
                )
                .child(spacer())
                .child(
                    text(if s.ai.streaming { "发送中…" } else { "确认后才会请求" })
                        .font(k.ty.small)
                        .color(c.text_muted),
                ),
        );
    for line in action.summary_lines() {
        card = card.child(
            text(line)
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere(),
        );
    }
    let busy = s.ai.streaming || action.is_empty();
    card = card.child(
        row()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(spacer())
            .child(
                Button::new("本次不发送")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| s.cancel_pending_ai())
                    .build(k)
                    .key("ai-pending-cancel"),
            )
            .child(
                Button::new("发送")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Mini)
                    .disabled(busy)
                    .on_press(|s: &mut AppState| {
                        s.confirm_pending_ai();
                    })
                    .build(k)
                    .key("ai-pending-send"),
            ),
    );
    Some(card)
}

/// Apply-before-write diff card (`ai-apply-confirm` / `ai-apply-copy` / `ai-apply-cancel`).
/// Colors: additions green `+`, removals red `-`, unchanged context muted.
fn apply_preview_card(s: &AppState, k: &Kit) -> Option<El> {
    let c = &k.c;
    let state = s.pending_apply()?;
    let preview = &state.preview;
    let mut card = col()
        .key("ai-apply")
        .w_full()
        .px(8.0)
        .py(6.0)
        .radius(8.0)
        .fill(c.layer_02)
        .border(1.0, c.border_strong)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(
                    text(format!("待应用修改 · {}", apply_kind_label(&preview.kind)))
                        .font(k.ty.ui_medium)
                        .color(c.text_base),
                )
                .child(spacer())
                .child(
                    text(format!(
                        "+{} / -{} 行",
                        preview.added_lines, preview.removed_lines
                    ))
                    .font(k.ty.small)
                    .color(c.text_muted),
                ),
        )
        .child(
            text(format!("目标笔记：{}", state.rel))
                .font(k.ty.small)
                .color(c.text_accent)
                .truncate(),
        )
        .child(
            text(format!(
                "{} → {} 字符 · 确认前不会写入",
                preview.original_len, preview.new_len
            ))
            .font(k.ty.small)
            .color(c.text_faint),
        );
    // Diff excerpt: changed lines plus two lines of context, capped and scrollable.
    let excerpt = diff_excerpt(&preview.diff, DIFF_LINES_LIMIT);
    let shown = excerpt.len();
    let mut diff = col()
        .key("ai-apply-diff")
        .w_full()
        .max_h(180.0)
        .scroll(ScrollSpec::default())
        .gap(0.0)
        .px(4.0)
        .py(2.0)
        .radius(4.0)
        .fill(c.bg_deep);
    for (n, line) in excerpt.into_iter().enumerate() {
        let (prefix, color) = match line.kind {
            DiffKind::Add => ('+', c.success.fg),
            DiffKind::Del => ('-', c.danger.fg),
            DiffKind::Same => (' ', c.text_faint),
        };
        diff = diff.child(
            text(format!(
                "{prefix}{}",
                crate::ai::truncate_chars(&line.text, DIFF_LINE_CHARS)
            ))
            .key(format!("ai-apply-line-{n}"))
            .font(k.ty.mono)
            .color(color)
            .truncate(),
        );
    }
    if preview.diff.len() > shown {
        diff = diff.child(
            text(format!("… 已折叠 {} 行未显示", preview.diff.len() - shown))
                .font(k.ty.small)
                .color(c.text_faint),
        );
    }
    card = card.child(diff).child(
        row()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(spacer())
            .child(
                Button::new("取消")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| s.cancel_apply_preview())
                    .build(k)
                    .key("ai-apply-cancel"),
            )
            .child(
                Button::new("仅复制")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| {
                        s.copy_apply_preview_text();
                    })
                    .build(k)
                    .key("ai-apply-copy"),
            )
            .child(
                Button::new("应用并保存")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| {
                        s.confirm_apply_preview();
                    })
                    .build(k)
                    .key("ai-apply-confirm"),
            ),
    );
    Some(card)
}

/// P1 cross-note rewrite diff card (`ai-cross-confirm` / `ai-cross-copy` / `ai-cross-cancel`).
/// Same diff rendering as [`apply_preview_card`], plus the target's before/after sha so the
/// optimistic lock is visible before the user confirms.
fn cross_apply_card(s: &AppState, k: &Kit) -> Option<El> {
    let c = &k.c;
    let state = s.cross_apply.as_ref()?;
    let preview = &state.preview;
    let after_sha = crate::sync::sha256_hex(preview.proposed().as_bytes());
    let mut card = col()
        .key("ai-cross")
        .w_full()
        .px(8.0)
        .py(6.0)
        .radius(8.0)
        .fill(c.layer_02)
        .border(1.0, c.border_strong)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(
                    text("待应用修改 · 跨笔记改写")
                        .font(k.ty.ui_medium)
                        .color(c.text_base),
                )
                .child(spacer())
                .child(
                    text(format!("+{} / -{} 行", preview.added_lines, preview.removed_lines))
                        .font(k.ty.small)
                        .color(c.text_muted),
                ),
        )
        .child(
            text(format!("目标笔记：{}", state.rel))
                .font(k.ty.small)
                .color(c.text_accent)
                .truncate()
                .key("ai-cross-target"),
        )
        .child(
            text(format!(
                "sha {} → {} · {} → {} 字符 · 确认前不会写入",
                crate::state::short_sha(&state.base_sha),
                crate::state::short_sha(&after_sha),
                preview.original_len,
                preview.new_len
            ))
            .font(k.ty.small)
            .color(c.text_faint)
            .key("ai-cross-sha"),
        );
    let excerpt = diff_excerpt(&preview.diff, DIFF_LINES_LIMIT);
    let shown = excerpt.len();
    let mut diff = col()
        .key("ai-cross-diff")
        .w_full()
        .max_h(180.0)
        .scroll(ScrollSpec::default())
        .gap(0.0)
        .px(4.0)
        .py(2.0)
        .radius(4.0)
        .fill(c.bg_deep);
    for (n, line) in excerpt.into_iter().enumerate() {
        let (prefix, color) = match line.kind {
            DiffKind::Add => ('+', c.success.fg),
            DiffKind::Del => ('-', c.danger.fg),
            DiffKind::Same => (' ', c.text_faint),
        };
        diff = diff.child(
            text(format!("{prefix}{}", crate::ai::truncate_chars(&line.text, DIFF_LINE_CHARS)))
                .key(format!("ai-cross-line-{n}"))
                .font(k.ty.mono)
                .color(color)
                .truncate(),
        );
    }
    if preview.diff.len() > shown {
        diff = diff.child(
            text(format!("… 已折叠 {} 行未显示", preview.diff.len() - shown))
                .font(k.ty.small)
                .color(c.text_faint),
        );
    }
    card = card.child(diff).child(
        row()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(spacer())
            .child(
                Button::new("取消")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| s.cancel_cross_apply())
                    .build(k)
                    .key("ai-cross-cancel"),
            )
            .child(
                Button::new("仅复制")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| {
                        s.copy_cross_apply_text();
                    })
                    .build(k)
                    .key("ai-cross-copy"),
            )
            .child(
                Button::new("应用并保存")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| {
                        s.confirm_cross_apply();
                    })
                    .build(k)
                    .key("ai-cross-confirm"),
            ),
    );
    Some(card)
}

/// Directory of a vault-relative note, for the scope switch label.
fn folder_of(rel: &str) -> &str {
    match rel.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "（根目录）",
    }
}

fn apply_kind_label(kind: &ApplyKind) -> String {
    match kind {
        ApplyKind::AppendToNote => "追加到末尾".to_string(),
        ApplyKind::ReplaceSelection { start, end } => format!("替换选区 {start}..{end}"),
        ApplyKind::InsertLink { target, .. } => format!("插入链接 [[{target}]]"),
    }
}

/// Changed lines with two lines of context around each change, capped at `limit`.
/// Everything unchanged outside those windows is dropped so a big note's diff
/// still starts at the actual edit.
fn diff_excerpt(lines: &[crate::ai_confirm::DiffLine], limit: usize) -> Vec<&crate::ai_confirm::DiffLine> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind != DiffKind::Same)
        .map(|(i, _)| i)
        .collect();
    if changed.is_empty() {
        return lines.iter().take(limit).collect();
    }
    let mut keep = std::collections::BTreeSet::new();
    for idx in changed {
        let start = idx.saturating_sub(2);
        let end = (idx + 2).min(lines.len().saturating_sub(1));
        for i in start..=end {
            keep.insert(i);
        }
        if keep.len() >= limit {
            break;
        }
    }
    keep.into_iter().take(limit).map(|i| &lines[i]).collect()
}

/// 底部「来源」列表：本次「查笔记」真实附给 AI 的笔记（rel + 命中行 + 片段摘要）。
/// 引用由 AI 生成，可能不实，所以每条都能点开原笔记核对。
fn sources_list(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut header = format!(
        "来源（{} 篇，范围 {}",
        s.ai.sources.len(),
        s.config.ai_search.scope.label()
    );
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
                s.config.ai_search.effective_total_chars(),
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
        let rewrite_rel = src.rel.clone();
        list = list.child(
            row()
                .key(format!("ai-source-wrap-{i}"))
                .w_full()
                .items_center()
                .gap(4.0)
                .py(3.0)
                .px(5.0)
                .radius(4.0)
                .child(
                    col()
                        .key(format!("ai-source-{i}"))
                        .role("button")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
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
                )
                .child(
                    // P1: pick this note as the cross-note rewrite target. Goes through
                    // the pre-send confirmation like every other AI action.
                    Button::new("改写")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .disabled(s.ai.streaming)
                        .on_press(move |s: &mut AppState| {
                            s.stage_cross_note_rewrite(&rewrite_rel);
                        })
                        .build(k)
                        .key(format!("ai-source-rewrite-{i}")),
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

/// 链接页签: 出链 / 反向链接 / 未链接提及 / 相关笔记.
///
/// Reads the cached [`crate::links::LinkGraph`] directly (the render path only has
/// `&AppState`); `on_mount` builds it lazily when the tab appears, so a frame never
/// rescans the vault. A stale graph (note saved while the tab stays open) shows 待更新
/// and the 刷新 button.
fn links_panel(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut list = col()
        .key("links-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(10.0)
        .on_mount(|s: &mut AppState, _tx| {
            s.request_links_build();
            // Warms the local embedding index (when configured); no network.
            let _ = s.ensure_embed_index();
        });
    if s.vault.is_none() {
        return list.child(
            text("没有打开的笔记库").font(k.ty.small).color(c.text_muted).px(4.0),
        );
    }
    let Some(rel) = s.active_tab().map(|t| t.note_path.clone()) else {
        return list.child(text("没有打开的笔记").font(k.ty.small).color(c.text_muted).px(4.0));
    };
    let stale = s.links_stale();
    let graph_ms = s.link_graph_ms;
    list = list.child(
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(text(format!("[[{rel}]]")).font(k.ty.small).color(c.text_accent).truncate())
            .child(spacer())
            .children(
                (stale && s.link_building)
                    .then(|| text("后台更新中…").font(k.ty.small).color(c.warning.fg)),
            )
            .children(
                (stale && !s.link_building)
                    .then(|| text("待更新").font(k.ty.small).color(c.warning.fg)),
            )
            .children(
                (!stale && graph_ms > 0)
                    .then(|| text(format!("{graph_ms} ms")).font(k.ty.small).color(c.text_faint)),
            )
            .child(
                Button::new("刷新")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|s: &mut AppState| {
                        s.request_links_refresh();
                    })
                    .build(k)
                    .key("links-refresh"),
            ),
    );
    if s.link_graph.is_none() {
        let msg = if s.link_building {
            "正在后台建立链接索引…（可继续阅读，不会卡住）".to_string()
        } else if let Some(err) = &s.link_build_error {
            format!("建立链接索引失败：{err}（可点刷新重试）")
        } else {
            "正在准备链接索引…".to_string()
        };
        return list.child(text(msg).font(k.ty.small).color(c.text_muted).px(4.0));
    }
    let links = links_view(s, &rel);
    let semantic = semantic_related_view(s, &rel);
    let related = related_view(s, &rel, &semantic);

    // --- 出链 -------------------------------------------------------------
    list = list.child(section_header("出链", links.outgoing.len(), k));
    if links.outgoing.is_empty() {
        list = list.child(empty_section("这篇笔记没有链接到其他笔记", k));
    }
    for (i, link) in links.outgoing.iter().take(LINK_ROWS_LIMIT).enumerate() {
        let line = link.line;
        let display = if link.display.trim().is_empty() {
            link.target.clone()
        } else {
            link.display.clone()
        };
        match &link.resolved {
            Some(resolved) => {
                let target = resolved.clone();
                list = list.child(
                    row()
                        .key(format!("links-out-{i}"))
                        .role("button")
                        .w_full()
                        .py(4.0)
                        .px(6.0)
                        .radius(5.0)
                        .hover(c.hover)
                        .gap(4.0)
                        .on_press(move |s: &mut AppState| s.open_note(&target))
                        .child(text(display).font(k.ty.ui).color(c.text_base).truncate())
                        .child(spacer())
                        .child(
                            text(format!("第 {line} 行"))
                                .font(k.ty.small)
                                .color(c.text_faint),
                        ),
                );
            }
            None => {
                list = list.child(
                    col()
                        .key(format!("links-out-{i}"))
                        .w_full()
                        .py(4.0)
                        .px(6.0)
                        .radius(5.0)
                        .gap(1.0)
                        .child(
                            row()
                                .w_full()
                                .items_center()
                                .gap(4.0)
                                .child(
                                    text(format!("→ {display}"))
                                        .font(k.ty.ui)
                                        .color(c.warning.fg)
                                        .truncate(),
                                )
                                .child(spacer())
                                .child(text("未找到").font(k.ty.small).color(c.warning.fg))
                                .child(
                                    text(format!("第 {line} 行"))
                                        .font(k.ty.small)
                                        .color(c.text_faint),
                                ),
                        )
                        .child(
                            text("目标笔记不存在，不会自动创建")
                                .font(k.ty.small)
                                .color(c.text_faint),
                        ),
                );
            }
        }
    }
    list = list.children(overflow_row(links.outgoing.len(), LINK_ROWS_LIMIT, k));

    // --- 反向链接 ---------------------------------------------------------
    list = list.child(section_header("反向链接", links.backlinks.len(), k));
    if links.backlinks.is_empty() {
        list = list.child(empty_section("没有笔记链接到这篇", k));
    }
    for (i, backlink) in links.backlinks.iter().take(LINK_ROWS_LIMIT).enumerate() {
        let target = backlink.rel.clone();
        list = list.child(
            col()
                .key(format!("links-backlink-{i}"))
                .role("button")
                .w_full()
                .py(4.0)
                .px(6.0)
                .radius(5.0)
                .hover(c.hover)
                .gap(1.0)
                .on_press(move |s: &mut AppState| s.open_note(&target))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .child(
                            text(backlink.title.clone())
                                .font(k.ty.ui)
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            text(backlink.rel.clone())
                                .font(k.ty.small)
                                .color(c.text_faint)
                                .truncate(),
                        )
                        .child(
                            text(format!("第 {} 行", backlink.line))
                                .font(k.ty.small)
                                .color(c.text_faint),
                        ),
                )
                .child(
                    text(backlink.snippet.clone())
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .truncate(),
                ),
        );
    }
    list = list.children(overflow_row(links.backlinks.len(), LINK_ROWS_LIMIT, k));

    // --- 未链接提及 -------------------------------------------------------
    list = list.child(section_header("未链接提及", links.unlinked_mentions.len(), k));
    if links.unlinked_mentions.is_empty() {
        list = list.child(empty_section("没有未链接的提及", k));
    }
    for (i, mention) in links.unlinked_mentions.iter().take(LINK_ROWS_LIMIT).enumerate() {
        let source = mention.rel.clone();
        let open = mention.rel.clone();
        let needle = mention.matched.clone();
        let line = mention.line;
        let target = rel.clone();
        list = list.child(
            col()
                .key(format!("links-mention-{i}"))
                .w_full()
                .py(4.0)
                .px(6.0)
                .radius(5.0)
                .gap(1.0)
                .child(
                    row()
                        .key(format!("links-mention-open-{i}"))
                        .role("button")
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .hover(c.hover)
                        .on_press(move |s: &mut AppState| s.open_note(&open))
                        .child(
                            text(mention.title.clone())
                                .font(k.ty.ui)
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            text(format!("第 {line} 行"))
                                .font(k.ty.small)
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .child(
                            text(format!("匹配：{}", mention.matched))
                                .font(k.ty.small)
                                .color(c.text_accent)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Button::new("转为链接")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(move |s: &mut AppState| {
                                    convert_mention_to_link(s, &source, line, &needle, &target);
                                })
                                .build(k)
                                .key(format!("links-mention-link-{i}")),
                        ),
                )
                .child(
                    text(mention.snippet.clone())
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .truncate(),
                ),
        );
    }
    list = list.children(overflow_row(
        links.unlinked_mentions.len(),
        LINK_ROWS_LIMIT,
        k,
    ));

    // --- 相关笔记 ---------------------------------------------------------
    list = list.child(section_header("相关笔记", related.len(), k));
    if related.is_empty() {
        list = list.child(empty_section("没有相关笔记", k));
    }
    for (i, note) in related.iter().enumerate() {
        let open = note.rel.clone();
        let target = note.rel.clone();
        let (source_label, source_color) = match note.source {
            RelatedSource::Semantic => ("语义", c.text_accent),
            RelatedSource::Keyword => ("关键词", c.text_muted),
        };
        list = list.child(
            col()
                .key(format!("links-related-{i}"))
                .w_full()
                .py(4.0)
                .px(6.0)
                .radius(5.0)
                .gap(1.0)
                .child(
                    row()
                        .key(format!("links-related-open-{i}"))
                        .role("button")
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .hover(c.hover)
                        .on_press(move |s: &mut AppState| s.open_note(&open))
                        .child(
                            text(note.title.clone())
                                .font(k.ty.ui)
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            text(format!("{source_label} {:.2}", note.score))
                                .font(k.ty.small)
                                .color(source_color),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(4.0)
                        .child(
                            text(note.rel.clone())
                                .font(k.ty.small)
                                .color(c.text_faint)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Button::new("插入链接")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(move |s: &mut AppState| {
                                    insert_related_link(s, &target);
                                })
                                .build(k)
                                .key(format!("links-related-insert-{i}")),
                        ),
                ),
        );
    }
    list
}

fn section_header(title: &str, count: usize, k: &Kit) -> El {
    row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(text(title.to_string()).font(k.ty.ui_medium).color(k.c.text_base))
        .child(text(count.to_string()).font(k.ty.small).color(k.c.text_faint))
}

fn empty_section(message: &str, k: &Kit) -> El {
    text(message.to_string()).font(k.ty.small).color(k.c.text_muted).px(4.0)
}

fn overflow_row(total: usize, limit: usize, k: &Kit) -> Option<El> {
    (total > limit).then(|| {
        text(format!("还有 {} 条未显示", total - limit))
            .font(k.ty.small)
            .color(k.c.text_faint)
            .px(4.0)
    })
}

/// Semantic related candidates from the already-loaded embedding index, mirroring
/// [`AppState::related_notes_current`] with read-only access (the render pass only
/// has `&AppState`). Empty when no index/vector exists; the keyword fallback wins.
///
/// The `search_top_k` result (and the titles map it needs) is cached per
/// `(rel, index identity + length + query vector, vault generation)` so an idle frame
/// does not re-run a 8k-vector search. Any rebuild replaces the index (new pointer), and
/// any vault change bumps the generation, so a hit can never serve stale data.
fn semantic_related_view(s: &AppState, rel: &str) -> Vec<RelatedNote> {
    let Some(index) = s.embed_index.index.as_ref() else {
        return Vec::new();
    };
    let Some(entry) = index.entry(rel) else {
        return Vec::new();
    };
    if entry.vector.is_empty() {
        return Vec::new();
    }
    let key = SemanticKey {
        rel: rel.to_string(),
        index_ptr: index as *const _ as usize,
        index_len: index.len(),
        vector_hash: hash_f32s(&entry.vector),
        vault_generation: s.vault_generation,
    };
    let cached = s
        .right_cache
        .borrow()
        .semantic
        .as_ref()
        .filter(|c| c.key == key)
        .map(|c| c.notes.clone());
    if let Some(notes) = cached {
        s.right_cache.borrow_mut().semantic_hits += 1;
        return notes;
    }
    let hits = index.search_top_k(&entry.vector, crate::state::SEMANTIC_RELATED_K + 1);
    let titles: HashMap<&str, &str> = s
        .vault
        .as_ref()
        .map(|v| v.notes.iter().map(|n| (n.rel.as_str(), n.title.as_str())).collect())
        .unwrap_or_default();
    let notes: Vec<RelatedNote> = hits
        .into_iter()
        .filter(|hit| hit.rel != rel)
        .take(crate::state::SEMANTIC_RELATED_K)
        .map(|hit| {
            let title = titles
                .get(hit.rel.as_str())
                .map(|title| (*title).to_string())
                .unwrap_or_else(|| hit.rel.trim_end_matches(".md").to_string());
            RelatedNote::semantic(hit.rel, title, hit.score)
        })
        .collect();
    s.right_cache.borrow_mut().semantic = Some(SemanticCache { key, notes: notes.clone() });
    notes
}

/// Cached `LinkGraph::links_for_current`: the graph is immutable between rebuilds, so
/// `(rel, graph identity, vault signature)` is a complete key.
fn links_view(s: &AppState, rel: &str) -> crate::links::CurrentLinks {
    let Some(graph) = s.link_graph.as_ref() else {
        return crate::links::CurrentLinks { rel: rel.to_string(), ..Default::default() };
    };
    let key = LinksKey {
        rel: rel.to_string(),
        graph_ptr: graph as *const _ as usize,
        graph_sig: s.link_graph_sig,
    };
    if let Some(cached) = s.right_cache.borrow().links.as_ref().filter(|c| c.key == key) {
        return cached.links.clone();
    }
    let links = graph.links_for_current(rel);
    s.right_cache.borrow_mut().links = Some(LinksCache { key, links: links.clone() });
    links
}

/// Cached `LinkGraph::related_for_current` (the keyword fallback is an O(notes) scan):
/// keyed by the note, the graph identity and a fingerprint of the semantic candidates.
fn related_view(s: &AppState, rel: &str, semantic: &[RelatedNote]) -> Vec<RelatedNote> {
    let Some(graph) = s.link_graph.as_ref() else {
        return Vec::new();
    };
    let key = RelatedKey {
        rel: rel.to_string(),
        graph_ptr: graph as *const _ as usize,
        graph_sig: s.link_graph_sig,
        semantic_sig: semantic_sig(semantic),
    };
    if let Some(cached) = s.right_cache.borrow().related.as_ref().filter(|c| c.key == key) {
        return cached.notes.clone();
    }
    let notes = graph.related_for_current(rel, semantic, MAX_RELATED);
    s.right_cache.borrow_mut().related = Some(RelatedCache { key, notes: notes.clone() });
    notes
}

/// Render one AI reply bubble, reusing the previously built `El` when the content and the
/// kit (theme/fonts/width) are unchanged. Disabled for the streaming tail, whose content
/// changes every frame.
fn ai_markdown(s: &AppState, k: &Kit, content: &str, cacheable: bool, slot: usize) -> El {
    let build = |content: &str| {
        Markdown::new(vault::wikilinks_to_markdown(content))
            .on_link(|s: &mut AppState, url| s.handle_ai_link(url))
            .build(k)
    };
    if !cacheable {
        return build(content);
    }
    let key = MarkdownKey { slot, len: content.len() };
    let sig = markdown_render_sig(s, k);
    if let Some(el) = s.right_cache.borrow_mut().markdown.get(sig, &key, content) {
        return el;
    }
    let el = build(content);
    s.right_cache.borrow_mut().markdown.put(sig, key, content, el.clone());
    el
}

/// Everything `Markdown::build` reads besides the source text: the resolved palette
/// (theme + system appearance), the panel width and the configured editor metrics.
fn markdown_render_sig(s: &AppState, k: &Kit) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    k.c.hash(&mut hasher);
    s.right_width.to_bits().hash(&mut hasher);
    s.config.editor_font_size.to_bits().hash(&mut hasher);
    s.config.editor_line_height.to_bits().hash(&mut hasher);
    hasher.finish()
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv_bytes(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn hash_f32s(values: &[f32]) -> u64 {
    let mut hash = FNV_OFFSET;
    for v in values {
        for b in v.to_bits().to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    hash
}

fn semantic_sig(notes: &[RelatedNote]) -> u64 {
    let mut hash = FNV_OFFSET;
    for n in notes {
        hash ^= fnv_bytes(n.rel.as_bytes());
        hash = hash.wrapping_mul(FNV_PRIME);
        hash ^= u64::from(n.score.to_bits());
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Per-frame render caches for the right panel (P1-6 / B4). Stored in `AppState` behind a
/// `RefCell` because the render pass only gets `&AppState`. Every entry keeps the full key
/// it was computed from, so a hit never serves a stale note, index or link graph.
#[derive(Default)]
pub struct RightPanelCache {
    /// Number of semantic-cache hits (a cheap invariant for tests and profiling).
    semantic_hits: u64,
    semantic: Option<SemanticCache>,
    links: Option<LinksCache>,
    related: Option<RelatedCache>,
    markdown: MarkdownCache,
}

#[derive(Clone, PartialEq, Eq)]
struct SemanticKey {
    rel: String,
    index_ptr: usize,
    index_len: usize,
    vector_hash: u64,
    vault_generation: u64,
}

struct SemanticCache {
    key: SemanticKey,
    notes: Vec<RelatedNote>,
}

#[derive(Clone, PartialEq, Eq)]
struct LinksKey {
    rel: String,
    graph_ptr: usize,
    graph_sig: Option<u64>,
}

struct LinksCache {
    key: LinksKey,
    links: crate::links::CurrentLinks,
}

#[derive(Clone, PartialEq, Eq)]
struct RelatedKey {
    rel: String,
    graph_ptr: usize,
    graph_sig: Option<u64>,
    semantic_sig: u64,
}

struct RelatedCache {
    key: RelatedKey,
    notes: Vec<RelatedNote>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MarkdownKey {
    /// Position of the message in the conversation: a stable slot for completed replies.
    slot: usize,
    len: usize,
}

/// Small bounded cache of rendered Markdown trees. A hit clones the `Rc`-backed `El`
/// instead of re-parsing (and re-converting wikilinks) a long AI reply.
struct MarkdownEntry {
    /// Exact source the tree was built from (guards against a same-length edit).
    content: String,
    el: El,
}

struct MarkdownCache {
    sig: u64,
    entries: HashMap<MarkdownKey, MarkdownEntry>,
    order: VecDeque<MarkdownKey>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl Default for MarkdownCache {
    fn default() -> Self {
        Self {
            sig: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity: 8,
            hits: 0,
            misses: 0,
        }
    }
}

impl MarkdownCache {
    fn get(&mut self, sig: u64, key: &MarkdownKey, content: &str) -> Option<El> {
        if self.sig != sig {
            self.entries.clear();
            self.order.clear();
            self.sig = sig;
            return None;
        }
        match self.entries.get(key).filter(|e| e.content == content) {
            Some(entry) => {
                self.hits += 1;
                Some(entry.el.clone())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    fn put(&mut self, sig: u64, key: MarkdownKey, content: &str, el: El) {
        if self.sig != sig {
            self.entries.clear();
            self.order.clear();
            self.sig = sig;
        }
        let entry = MarkdownEntry { content: content.to_string(), el };
        if self.entries.insert(key, entry).is_none() {
            self.order.push_back(key);
        }
        while self.entries.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }

    #[cfg(test)]
    fn hits(&self) -> u64 {
        self.hits
    }
}

/// The active note text a write-back preview would be computed against: the live
/// editor buffer while editing, else the tab draft (matches `AppState::apply_target`).
fn active_apply_text(s: &AppState) -> Option<String> {
    let tab = s.active_tab()?;
    Some(if s.editor_tab == Some(tab.id) && tab.mode == EditorMode::Edit {
        s.editor.text.clone()
    } else {
        tab.draft.clone()
    })
}

/// Byte range an 「插入链接」 button uses: the editor selection while editing,
/// else the end of the note (empty range).
fn insert_link_range(s: &AppState) -> Option<(usize, usize)> {
    let tab = s.active_tab()?;
    if s.editor_tab == Some(tab.id) && tab.mode == EditorMode::Edit {
        return Some(
            s.editor_selection_range()
                .unwrap_or((s.editor.text.len(), s.editor.text.len())),
        );
    }
    Some((tab.draft.len(), tab.draft.len()))
}

fn insert_related_link(s: &mut AppState, target: &str) {
    let Some((start, end)) = insert_link_range(s) else {
        s.set_toast("没有打开的笔记");
        return;
    };
    s.preview_insert_link(target, start, end);
}

/// Open the source note of a mention and stage `[[target]]` over the matched text
/// through the same diff confirmation. Nothing is written until the user confirms.
fn convert_mention_to_link(
    s: &mut AppState,
    source: &str,
    line: usize,
    needle: &str,
    target: &str,
) {
    s.open_note(source);
    if s.active_tab().map(|t| t.note_path.as_str()) != Some(source) {
        s.set_toast("无法打开来源笔记");
        return;
    }
    let Some(text) = active_apply_text(s) else {
        s.set_toast("无法读取来源笔记");
        return;
    };
    let Some((line_start, line_end)) = line_span(&text, line) else {
        s.set_toast("找不到提及行（笔记可能已变化）");
        return;
    };
    let Some((offset, end_of_match)) = find_mention(&text[line_start..line_end], needle) else {
        s.set_toast("找不到提及文本（笔记可能已变化）");
        return;
    };
    s.preview_insert_link(target, line_start + offset, line_start + end_of_match);
}

/// Byte span of 1-based line `line_1based` (no trailing newline).
fn line_span(text: &str, line_1based: usize) -> Option<(usize, usize)> {
    if line_1based == 0 {
        return None;
    }
    let mut start = 0;
    for (i, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        if i + 1 == line_1based {
            return Some((start, end));
        }
        start = end + 1;
    }
    None
}

/// First case-insensitive occurrence of `needle` inside one line, as byte range.
/// Lowercasing is compared per candidate char window so multi-byte text stays safe.
fn find_mention(line: &str, needle: &str) -> Option<(usize, usize)> {
    let needle = needle.trim();
    if needle.is_empty() {
        return None;
    }
    let target = needle.to_lowercase();
    let chars = needle.chars().count();
    for (start, _) in line.char_indices() {
        let candidate: String = line[start..].chars().take(chars).collect();
        if candidate.to_lowercase() == target {
            return Some((start, start + candidate.len()));
        }
    }
    None
}

// --- Vision entry: find the first local image the active note references -----

const IMAGE_EXTS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// First vault image referenced by the active note (`![alt](path)`, `![[path]]`),
/// resolved against the vault root and then the note's own folder. Only paths that
/// actually exist on disk are returned; nothing is read or sent here.
fn first_local_image(s: &AppState) -> Option<String> {
    let root = s.vault.as_ref()?.root.clone();
    // Live editor buffer while editing, else the tab draft.
    let body = active_apply_text(s)?;
    let note_dir = s
        .active_tab()
        .and_then(|t| t.note_path.rsplit_once('/').map(|(dir, _)| dir.to_string()))
        .unwrap_or_default();
    for raw in image_targets(&body) {
        let Some(rel) = image_rel(&raw) else { continue };
        let mut candidates = vec![rel.clone()];
        if !note_dir.is_empty() {
            candidates.push(format!("{note_dir}/{rel}"));
        }
        for candidate in candidates {
            let Some(normalized) = vault_relative(&candidate) else { continue };
            if root.join(&normalized).is_file() {
                return Some(normalized);
            }
        }
    }
    None
}

/// Image targets referenced by a Markdown body, in document order.
fn image_targets(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Markdown: ![alt](target)
    let mut rest = body;
    while let Some(pos) = rest.find("![") {
        let after = &rest[pos + 2..];
        if let Some(close) = after.find(']') {
            let tail = &after[close + 1..];
            if let Some(tail) = tail.strip_prefix('(') {
                if let Some(end) = tail.find(')') {
                    let raw = tail[..end].trim();
                    let target = raw
                        .split_whitespace()
                        .next()
                        .unwrap_or(raw)
                        .trim_matches(['<', '>', '"', '\'']);
                    out.push(target.to_string());
                }
            }
        }
        rest = &rest[pos + 2..];
    }
    // Obsidian embeds: ![[target]]
    let mut rest = body;
    while let Some(pos) = rest.find("![[") {
        let after = &rest[pos + 3..];
        if let Some(end) = after.find("]]") {
            out.push(after[..end].trim().to_string());
        }
        rest = &rest[pos + 3..];
    }
    out
}

/// Normalize a referenced target to a vault-relative image path candidate:
/// URLs and non-image extensions are rejected, anchors/queries dropped.
fn image_rel(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains("://") || raw.starts_with("data:") {
        return None;
    }
    let path = raw.split(['#', '?']).next().unwrap_or(raw);
    let lower = path.to_ascii_lowercase();
    if !IMAGE_EXTS.iter().any(|ext| lower.ends_with(&format!(".{ext}"))) {
        return None;
    }
    let path = path.replace('\\', "/");
    let path = path.trim_start_matches("./").trim_start_matches('/');
    if path.is_empty() {
        return None;
    }
    Some(path.to_string())
}

/// Collapse `.` / `..` in a vault-relative path; `None` when it escapes the root.
fn vault_relative(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_confirm::{DiffLine, DiffKind};

    #[test]
    fn image_targets_find_markdown_and_wiki_embeds() {
        let body = "开头 ![图](assets/a.png) 中间 ![[_attachments/b.jpg]] 结尾";
        assert_eq!(image_targets(body), vec!["assets/a.png", "_attachments/b.jpg"]);
    }

    #[test]
    fn image_rel_keeps_local_images_and_rejects_urls_and_notes() {
        assert_eq!(image_rel("./assets/a.png").as_deref(), Some("assets/a.png"));
        assert_eq!(image_rel("_attachments/b.JPEG").as_deref(), Some("_attachments/b.JPEG"));
        assert_eq!(image_rel("assets/a.png#anchor"), image_rel("assets/a.png"));
        assert_eq!(image_rel("https://example.com/a.png"), None);
        assert_eq!(image_rel("data:image/png;base64,xx"), None);
        assert_eq!(image_rel("notes/a.md"), None);
        assert_eq!(image_rel(""), None);
    }

    #[test]
    fn vault_relative_collapses_and_never_escapes_the_root() {
        assert_eq!(vault_relative("sub/../assets/a.png").as_deref(), Some("assets/a.png"));
        assert_eq!(vault_relative("./a//b.png").as_deref(), Some("a/b.png"));
        assert_eq!(vault_relative("../outside.png"), None);
        assert_eq!(vault_relative(""), None);
    }

    #[test]
    fn line_span_and_find_mention_locate_the_source_text() {
        let text = "# 标题\n第二行没有\n第三行提到甲笔记但没有链接。\n";
        let (start, end) = line_span(text, 3).expect("line 3");
        assert_eq!(&text[start..end], "第三行提到甲笔记但没有链接。");
        let (offset, end_of_match) = find_mention(&text[start..end], "甲笔记").expect("mention");
        assert_eq!(&text[start + offset..start + end_of_match], "甲笔记");
        assert!(line_span(text, 99).is_none());
        assert!(find_mention("没有", "甲笔记").is_none());
    }

    #[test]
    fn find_mention_is_ascii_case_insensitive() {
        let line = "see RustNotes here";
        let (offset, end) = find_mention(line, "rustnotes").expect("case-insensitive");
        assert_eq!(&line[offset..end], "RustNotes");
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-right-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        dir
    }

    #[test]
    fn long_ai_reply_markdown_is_cached_across_frames() {
        let root = tmp("md-cache");
        let s = AppState::setup(root.join("app"), Some(root.join("vault")));
        let k = crate::theme::kit_for(false);
        let long = "这是一段很长的 AI 回复。".repeat(2000);
        let _first = ai_markdown(&s, &k, &long, true, 0);
        let hits = s.right_cache.borrow().markdown.hits();
        let _second = ai_markdown(&s, &k, &long, true, 0);
        assert_eq!(s.right_cache.borrow().markdown.hits(), hits + 1, "second frame is a hit");
        // The streaming tail is never cached: a new content string misses every time.
        let _ = ai_markdown(&s, &k, &format!("{long}尾"), false, 1);
        assert_eq!(s.right_cache.borrow().markdown.hits(), hits + 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn semantic_related_is_cached_and_invalidated_by_index_or_vault() {
        let root = tmp("sem-cache");
        let mut s = AppState::setup(root.join("app"), Some(root.join("vault")));
        let mut index = crate::embed::EmbedIndex::open(root.join("idx"));
        index.ensure_model("test-model");
        let notes = [
            crate::embed::NoteText::new("a.md", "sha-a", "a"),
            crate::embed::NoteText::new("b.md", "sha-b", "b"),
            crate::embed::NoteText::new("c.md", "sha-c", "c"),
        ];
        let mut call = 0;
        index.update(&notes, &mut |_| {
            call += 1;
            Ok(vec![if call == 1 { 1.0 } else { 0.0 }, 0.5])
        });
        s.embed_index.index = Some(index);

        let first = semantic_related_view(&s, "a.md");
        assert!(!first.is_empty(), "two other vectors should be related");
        let hits = s.right_cache.borrow().semantic_hits;
        let second = semantic_related_view(&s, "a.md");
        assert_eq!(first, second);
        assert_eq!(s.right_cache.borrow().semantic_hits, hits + 1, "second call is a cache hit");

        // A vault change (refresh/switch) bumps the generation: the entry must not match.
        s.vault_generation += 1;
        let third = semantic_related_view(&s, "a.md");
        assert_eq!(first, third);
        assert_eq!(s.right_cache.borrow().semantic_hits, hits + 1, "no hit after invalidation");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn diff_excerpt_keeps_context_around_changes_and_caps() {
        let mut lines = Vec::new();
        for i in 0..50 {
            lines.push(DiffLine { kind: DiffKind::Same, text: format!("line {i}") });
        }
        lines[25] = DiffLine { kind: DiffKind::Add, text: "added".into() };
        let excerpt = diff_excerpt(&lines, DIFF_LINES_LIMIT);
        assert!(excerpt.iter().any(|l| l.kind == DiffKind::Add));
        assert!(excerpt.len() < lines.len(), "unchanged stretches are folded");
        assert!(excerpt.len() <= DIFF_LINES_LIMIT);
        // Without any change the first `limit` lines are shown.
        let same: Vec<DiffLine> =
            (0..10).map(|i| DiffLine { kind: DiffKind::Same, text: i.to_string() }).collect();
        assert_eq!(diff_excerpt(&same, 4).len(), 4);
    }
}


/// v0.5.0 (#6): the empty AI conversation offers a Settings CTA or the quick actions.
#[cfg(test)]
mod ai_empty_tests {
    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Runtime};

    use crate::state::{AppState, Config, RightTab, SettingsSection};

    fn runtime(name: &str) -> (PathBuf, Runtime<AppState>) {
        let root =
            std::env::temp_dir().join(format!("runenote-ai-empty-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        (root, rt)
    }

    #[test]
    fn empty_ai_panel_offers_settings_cta_or_quick_actions() {
        let (root, mut rt) = runtime("cta");
        rt.update(|s, _| {
            s.right_tab = RightTab::Ai;
            s.ai.messages.clear();
            s.config.ai.base_url = String::new();
            s.config.ai.model = String::new();
        });
        rt.frame(0.0);
        assert!(rt.find("ai-empty-settings").is_some(), "unconfigured → Settings CTA");
        assert!(rt.find("ai-quick-takeover").is_none());

        rt.update(|s, _| {
            s.config.ai.base_url = "http://127.0.0.1:3435/v1".into();
            s.config.ai.model = "chat-model".into();
        });
        rt.frame(0.0);
        assert!(rt.find("ai-empty-settings").is_none());
        for key in ["ai-quick-summarize", "ai-quick-check", "ai-quick-rewrite", "ai-quick-takeover"] {
            assert!(rt.find(key).is_some(), "configured → {key}");
        }

        // Once a conversation exists the empty card is gone.
        rt.update(|s, _| s.ai.messages.push(crate::ai::AiMessage::user("hi")));
        rt.frame(0.0);
        assert!(rt.find("ai-quick-takeover").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_cta_opens_the_ai_section() {
        let (root, mut rt) = runtime("cta-click");
        rt.update(|s, _| {
            s.right_tab = RightTab::Ai;
            s.settings_open = false;
            s.config.ai.base_url = String::new();
            s.config.ai.model = String::new();
        });
        rt.frame(0.0);
        rt.click("ai-empty-settings");
        rt.frame(0.0);
        assert!(rt.state.settings_open);
        assert_eq!(rt.state.settings_section, SettingsSection::Ai);
        let _ = fs::remove_dir_all(&root);
    }
}
