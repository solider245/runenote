//! Center pane: note header, mode switch, editor text area, Markdown preview and
//! rename/delete confirmation dialogs.

use rune::{El, ScrollSpec, TextStyle, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Markdown, SegmentedControl, TextArea, TextAreaMetrics, TextInput};

use crate::state::{
    AppState, EditorMode, PreviewKey, PreviewTheme, preview_source_hash,
};
use crate::vault::wikilinks_to_markdown;

/// Notes larger than this are truncated in the preview; the full text stays available
/// behind "查看全文".
pub const PREVIEW_MAX_BYTES: usize = 200 * 1024;

/// Size in points passed to [`rune::ImageCache::file`] for preview images. Every
/// allowed preview format is a raster, whose decode ignores this value, so a fixed
/// size keeps the cache key stable across window resizes (no re-decode per width).
pub const PREVIEW_IMAGE_SIZE_PT: f32 = 512.0;

/// Field-menu item ids for the editor selection actions (shared with tests).
pub const FIELD_MENU_ASK_AI: &str = "runenote-ask-ai";
pub const FIELD_MENU_INSERT_MARGINALIA: &str = "runenote-insert-marginalia";

/// Add RuneNote's selection actions to the editor's built-in field menu. Only a non-empty
/// selection gets them; the built-in items stay first and untouched.
pub fn selection_field_menu(selection: (usize, usize), menu: rune::PopupMenu) -> rune::PopupMenu {
    let (start, end) = selection;
    if start == end {
        return menu;
    }
    menu.separator()
        .item(rune::PopupItem::new(FIELD_MENU_ASK_AI, "问 AI"))
        .item(rune::PopupItem::new(FIELD_MENU_INSERT_MARGINALIA, "插入旁注块"))
}

/// Text shown in place of a truncated preview.
pub fn preview_truncated_notice(total_bytes: usize, shown_bytes: usize) -> String {
    format!(
        "笔记约 {}KB，预览只渲染了前 {}KB（超长笔记渲染很慢）。点「查看全文」可渲染全部内容。",
        total_bytes / 1024,
        shown_bytes / 1024
    )
}

/// Source handed to the Markdown preview: `(markdown, truncated)`.
pub fn preview_source(draft: &str, expanded: bool) -> (&str, bool) {
    if expanded || draft.len() <= PREVIEW_MAX_BYTES {
        return (draft, false);
    }
    let mut cut = PREVIEW_MAX_BYTES;
    while cut > 0 && !draft.is_char_boundary(cut) {
        cut -= 1;
    }
    // Prefer breaking on a line boundary so a partial line does not render as broken syntax.
    if let Some(nl) = draft[..cut].rfind('\n') {
        if nl > cut / 2 {
            cut = nl + 1;
        }
    }
    (&draft[..cut], true)
}

/// The TextArea metrics for the editor, honouring `Config::editor_font_size` and
/// `Config::editor_line_height`.
pub fn editor_metrics(k: &Kit, font_size: f32, line_height: f32) -> TextAreaMetrics {
    let base = TextAreaMetrics::kit(k);
    let size = if font_size.is_finite() && font_size >= 8.0 { font_size } else { base.style.size };
    let line = if line_height.is_finite() && line_height >= size {
        line_height
    } else {
        (size * 1.35 * 2.0).round() / 2.0
    };
    TextAreaMetrics { style: TextStyle { size, line_height: line, ..base.style }, padding: base.padding }
}

fn editor_kit(k: &Kit, s: &AppState) -> Kit {
    let mut ek = k.clone();
    ek.metrics.text_area = Some(editor_metrics(k, s.config.editor_font_size, s.config.editor_line_height));
    ek
}

/// Approximate content width of the preview pane in points, derived from the window width and
/// the side panels. Only used as a cache-key dimension: any change that can reflow the
/// preview (window resize, sidebar drag, focus mode) changes it.
pub fn preview_width(s: &AppState, window_width: f32) -> u32 {
    // v0.4.0: the cache key follows what the shell actually shows for the active layout
    // (hidden panes take no width, the preview is capped to the reading column, and in
    // split mode it is the right-hand share), so switching layouts re-renders.
    let layout = s.effective_layout();
    let mut side = 2.0; // pane dividers
    if !s.focus_mode {
        if layout.left.visible {
            side += layout.left.width as f32;
        }
        if layout.right.visible {
            side += layout.right.width as f32;
        }
    }
    let ribbon = if layout.ribbon { 40.0 } else { 0.0 };
    let available = window_width - side - ribbon;
    let content = if layout.center.mode == crate::layout::CenterMode::Split {
        // Right half of the split minus the preview's own 24 px padding on each side.
        (available - 1.0) * (1.0 - layout.center.split_ratio) - 48.0
    } else {
        // 24 px preview padding on each side, capped to the configured reading column.
        (available - 48.0).min(layout.center.reading_width as f32)
    };
    if !content.is_finite() || content <= 0.0 { 0 } else { content.round() as u32 }
}

/// Cache key for the active preview tab (#63): `(rel, mtime, width, theme)` plus the expanded
/// flag and a hash of the draft so unsaved edits also invalidate.
pub fn preview_key(s: &AppState, tab: &crate::state::Tab, window_width: f32, dark: bool) -> PreviewKey {
    PreviewKey {
        rel: tab.note_path.clone(),
        mtime: s.note_mtime(&tab.note_path),
        width: preview_width(s, window_width),
        theme: PreviewTheme::new(
            dark,
            s.config.editor_font_size,
            s.config.editor_line_height,
        ),
        expanded: s.preview_full,
        source_hash: preview_key_hash(&tab.draft, s.preview_full),
    }
}

/// Hash the part of `draft` the preview actually renders, mixed with the draft's total
/// length.
///
/// The unexpanded preview renders at most [`PREVIEW_MAX_BYTES`], so hashing the whole
/// draft every frame just to notice "something changed" costs ~25× more than hashing the
/// visible slice on a multi-megabyte note. Folding in the total length keeps an edit past
/// the truncation point (same visible slice, different note) invalidating the key, and
/// [`crate::state::PreviewCache::get`] still compares the exact source, so a hash
/// collision can never serve a stale render.
pub fn preview_key_hash(draft: &str, expanded: bool) -> u64 {
    let (source, _) = preview_source(draft, expanded);
    let mut hash = preview_source_hash(source);
    // Continue the FNV-1a stream used by `preview_source_hash` with the total length.
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    for byte in (draft.len() as u64).to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

pub fn build(s: &AppState, k: &Kit, window_width: f32, dark: bool) -> El {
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
                    .child(
                        text("没有打开的笔记")
                            .font(k.ty.ui_medium)
                            .color(c.text_muted)
                            .key("empty-no-note"),
                    )
                    .child(
                        text("新建第一篇笔记")
                            .font(k.ty.ui)
                            .color(c.text_muted)
                            .key("empty-cta"),
                    )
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
            // v0.4.0: the active layout decides whether the center shows the editor, the
            // preview or both (split). `center.mode` is the baseline; outside split the
            // per-tab mode toggle still wins so ⌘E keeps working.
            let center = s.effective_layout().center.clone();
            let split = center.mode == crate::layout::CenterMode::Split;
            let reading = s.active_layout_name() == "reading";
            let mode_idx = if tab.mode == EditorMode::Preview { 1 } else { 0 };
            let mut header = row()
                .key("editor-header")
                .w_full()
                .h(40.0)
                .shrink_by(0.0)
                .px(16.0)
                .gap(8.0)
                .items_center()
                .child(text(tab.title.clone()).font(k.ty.ui_medium).color(c.text_base).key("active-title"))
                .child(text(tab.note_path.clone()).font(k.ty.small).color(c.text_faint).key("active-path"))
                .child(spacer());
            // Immersive reading keeps the header to title/path/mode + a way back out.
            if !reading {
                header = header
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
                    );
            }
            if split {
                // Split always shows both sides; the per-tab toggle would be a no-op.
                header = header.child(
                    text("分栏")
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .key("mode-split"),
                );
            } else {
                header = header.child(
                    SegmentedControl::new(&["编辑", "预览"], Some(mode_idx))
                        .segment_key(0, "mode-edit")
                        .segment_key(1, "mode-preview")
                        .on_pick(|s: &mut AppState, i, _| {
                            s.set_mode(if i == 0 { EditorMode::Edit } else { EditorMode::Preview });
                        })
                        .build(k)
                        .key("mode-toggle"),
                );
            }
            if reading {
                header = header.child(
                    Button::new("退出沉浸")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| {
                            // Keep unsaved editor text when the center mode changes.
                            s.flush_editor_to_tab();
                            s.set_layout("workbench");
                        })
                        .build(k)
                        .key("leave-reading"),
                );
            }
            pane = pane.child(header);
            if s.find.open {
                pane = pane.child(find_bar(s, k));
            }
            if split {
                let ratio = center.split_ratio;
                let edit = edit_pane(s, k);
                let preview = preview_pane(s, tab, k, window_width, dark);
                pane = pane.child(
                    row()
                        .key("center-split")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .child(
                            col()
                                .key("split-edit")
                                .min_w(0.0)
                                .min_h(0.0)
                                .h_full()
                                .grow(ratio)
                                .child(edit),
                        )
                        .child(el().w(1.0).h_full().fill(c.border_base))
                        .child(
                            col()
                                .key("split-preview")
                                .min_w(0.0)
                                .min_h(0.0)
                                .h_full()
                                .grow(1.0 - ratio)
                                .child(preview),
                        ),
                );
            } else {
                match tab.mode {
                    EditorMode::Edit => pane = pane.child(edit_pane(s, k)),
                    EditorMode::Preview => {
                        pane = pane.child(preview_pane(s, tab, k, window_width, dark))
                    }
                }
            }
        }
    }
    pane
}

/// Bar shown above the editor for large notes in chunked-edit mode (v23 chunks).
fn editor_chunk_bar(s: &AppState, chunk: &crate::state::EditorChunk, k: &Kit) -> El {
    let c = &k.c;
    let kb = chunk.end.saturating_sub(chunk.start) / 1024;
    let mut bar = row()
        .key("editor-chunk-bar")
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(4.0)
        .fill(c.layer_02);
    let mut prev = Button::new("上一块")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut AppState| {
            s.editor_chunk_prev();
        })
        .build(k)
        .key("editor-chunk-prev");
    if chunk.start == 0 {
        prev = prev.disabled(true);
    }
    let mut next = Button::new("下一块")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut AppState| {
            s.editor_chunk_next();
        })
        .build(k)
        .key("editor-chunk-next");
    // Disable 「下一块」 only when the current chunk reaches the end of the draft.
    let at_end = s
        .active_tab()
        .is_some_and(|t| chunk.tab_id == t.id && chunk.end >= t.draft.len());
    if at_end {
        next = next.disabled(true);
    }
    bar = bar
        .child(prev)
        .child(
            text(format!(
                "大笔记分块编辑 · 第 {}/{} 块 · 行 {}–{} / 共 {} 行 · 约 {}KB",
                chunk.index, chunk.total, chunk.line_start, chunk.line_end, chunk.line_total, kb
            ))
            .font(k.ty.small)
            .color(c.text_muted)
            .key("editor-chunk-info"),
        )
        .child(
            if s.editor_chunk_jump_open {
                row()
                    .items_center()
                    .gap(4.0)
                    .child(
                        TextInput::new(&s.editor_chunk_jump)
                            .placeholder("块号")
                            .width(Some(60.0))
                            .on_edit(|s: &mut AppState| &mut s.editor_chunk_jump)
                            .on_submit(|s: &mut AppState, _: &mut rune::Tx| {
                                s.editor_chunk_jump_from_input();
                            })
                            .build(k)
                            .key("editor-chunk-jump-input"),
                    )
                    .child(
                        Button::new("跳转")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut AppState| {
                                s.editor_chunk_jump_from_input();
                            })
                            .build(k)
                            .key("editor-chunk-jump-btn"),
                    )
                    .key("editor-chunk-jump-open")
            } else {
                Button::new("跳块")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        s.editor_chunk_jump_open = true;
                        s.editor_chunk_jump = rune::TextEdit::new("");
                        s.editor_chunk_jump.focused = true;
                    })
                    .build(k)
                    .key("editor-chunk-jump-toggle")
            },
        )
        .child(next);
    bar
}

/// Editor-only center content: the Markdown TextArea inside its own scroll area.
fn edit_pane(s: &AppState, k: &Kit) -> El {
    let ek = editor_kit(k, s);
    let area = TextArea::new(&s.editor)
        .width(None)
        .rows(36)
        .plain()
        .return_inserts_newline(true)
        .placeholder("开始写 Markdown…")
        .on_edit(|s: &mut AppState| &mut s.editor)
        .field_menu(
            |_s: &mut AppState, ctx: &rune::FieldMenuContext, menu: rune::PopupMenu| {
                selection_field_menu(ctx.selection(), menu)
            },
            |s: &mut AppState, id: &str, ctx: &rune::FieldMenuContext, _tx: &mut rune::Tx| {
                let (start, end) = ctx.selection();
                let selected = s.editor.text.get(start..end).unwrap_or_default().to_string();
                match id {
                    FIELD_MENU_ASK_AI => s.ask_ai_about_selection(&selected),
                    FIELD_MENU_INSERT_MARGINALIA => {
                        s.insert_marginalia_for_selection(start, end);
                    }
                    _ => {}
                }
            },
        )
        // A pasted image becomes `assets/…` + Markdown; text pastes fall through to the
        // editor's normal insertion.
        .on_input_paste(
            |s: &mut AppState, content: &rune::ClipboardContent, _tx: &mut rune::Tx| {
                match content.image() {
                    Some(image) => s.paste_image_bytes(image.png()),
                    None => false,
                }
            },
        )
        .build(&ek)
        .key("editor");
    let scroll = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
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
    if let Some(chunk) = s
        .editor_chunk
        .as_ref()
        .filter(|c| Some(c.tab_id) == s.editor_tab)
    {
        return col()
            .key("editor-chunk-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(editor_chunk_bar(s, chunk, k))
            .child(scroll);
    }
    scroll
}

/// Placeholder painted while a preview is deferred (v23 open-fast). For a huge note it
/// explains why nothing rendered yet and offers an explicit 「渲染预览」 action; for the
/// ordinary one-frame defer it just says the preview is coming.
fn preview_skeleton(s: &AppState, tab: &crate::state::Tab, k: &Kit, large: bool) -> El {
    let c = &k.c;
    let mut card = col()
        .key("preview")
        .w_full()
        .gap(10.0)
        .px(14.0)
        .py(16.0)
        .radius(8.0)
        .fill(c.layer_02);
    if large {
        let kb = tab.draft.len() / 1024;
        let mut actions = row().gap(8.0).items_center();
        if !s.preview_full {
            actions = actions.child(
                Button::new("渲染预览")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| {
                        if let Some(rel) = s.active_tab().map(|t| t.note_path.clone()) {
                            s.request_large_preview(&rel);
                        }
                    })
                    .build(k)
                    .key("preview-render-large"),
            );
        }
        actions = actions.child(
            Button::new("编辑")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.set_mode(EditorMode::Edit))
                .build(k)
                .key("preview-skeleton-edit"),
        );
        card = card
            .child(
                text(format!("笔记约 {kb}KB，预览已暂停渲染。"))
                    .font(k.ty.ui_medium)
                    .color(c.text_base)
                    .wrap()
                    .key("preview-skeleton-title"),
            )
            .child(
                text("直接渲染这么大的 Markdown 会让界面卡住 0.8–3 秒。需要时再点「渲染预览」。")
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .wrap()
                    .key("preview-skeleton-hint"),
            )
            .child(actions);
    } else {
        card = card.child(
            text("正在准备预览…")
                .font(k.ty.ui)
                .color(c.text_muted)
                .key("preview-skeleton-title"),
        );
    }
    card
}

/// Preview-only center content: rendered Markdown in a centered column capped to the
/// layout's reading width.
fn preview_pane(
    s: &AppState,
    tab: &crate::state::Tab,
    k: &Kit,
    window_width: f32,
    dark: bool,
) -> El {
    let c = &k.c;
    let (source, truncated) = preview_source(&tab.draft, s.preview_full);
    // #63: reuse the rendered tree when nothing that affects it changed.
    let key = preview_key(s, tab, window_width, dark);
    // Scope the borrow: the match below inserts on a miss.
    let cached = { s.preview_cache.borrow_mut().get(&key, source) };
    // v23 open-fast: on a miss, decide whether this frame may render at all. The first
    // frame after an open/switch paints a skeleton and asks for a repaint; huge notes
    // stay on the skeleton until the user explicitly asks for their preview.
    let paint = if cached.is_none() {
        s.preview_paint(tab, source.len())
    } else {
        crate::state::PreviewPaint::Render
    };
    let rendered = match cached {
        Some(hit) => Some(hit),
        None if paint != crate::state::PreviewPaint::Render => {
            if paint == crate::state::PreviewPaint::Skeleton {
                s.schedule_preview_repaint();
            }
            None
        }
        None => {
            let md = wikilinks_to_markdown(source);
            // Local images only: the callback resolves inside the vault and decodes
            // through the shared cache. Markdown decides at build time whether a picture
            // is ready, and the preview tree is cached, so waiting here blocks at most
            // once per image and never once per frame.
            let image_cache = s.image_cache.clone();
            let image_root = s.vault.as_ref().map(|v| v.root.clone());
            let image_note = tab.note_path.clone();
            let el = Markdown::new(md)
                .on_link(|s: &mut AppState, url| s.handle_link(url))
                // #50: remember the hovered external link (click unchanged).
                .on_link_hover(|s: &mut AppState, url, _rect, _tx| s.set_link_hover(url))
                .images(move |src| {
                    let root = image_root.as_ref()?;
                    let path = crate::state::assets::resolve_preview_image(root, &image_note, src)?;
                    let image = image_cache.file(&path, PREVIEW_IMAGE_SIZE_PT, 1.0);
                    // Errors stay with the image: Markdown then draws its missing-image
                    // glyph instead of the picture.
                    let _ = image.wait();
                    Some(image)
                })
                .build(k)
                .key("preview");
            s.preview_cache.borrow_mut().insert(key, source.to_string(), el.clone());
            Some(el)
        }
    };
    let mut body = col().key("preview-body").w_full().gap(12.0);
    if rendered.is_none() {
        body = body.child(preview_skeleton(s, tab, k, paint == crate::state::PreviewPaint::SkeletonLarge));
    } else if truncated {
        let notice = preview_truncated_notice(tab.draft.len(), source.len());
        body = body.child(
            row()
                .key("preview-truncated")
                .w_full()
                .gap(10.0)
                .items_center()
                .px(10.0)
                .py(8.0)
                .radius(6.0)
                .fill(c.layer_02)
                .child(
                    text(notice)
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .wrap()
                        .wrap_anywhere(),
                )
                .child(spacer())
                .child(
                    Button::new("查看全文")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| {
                            s.preview_full = true;
                        })
                        .build(k)
                        .key("preview-show-all"),
                ),
        );
    }
    if let Some(rendered) = rendered {
        body = body.child(rendered);
    }
    col()
        .key("preview-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec::default())
        .px(24.0)
        .py(16.0)
        .child(
            col()
                .key("preview-column")
                .w_full()
                .max_w(s.effective_layout().center.reading_width as f32)
                .child(body),
        )
}

/// In-note find bar (`⌘F`): query, `current/total`, previous/next and close on the first
/// row; replacement text plus 替换 / 全部替换 on the second.
/// `AppState::find_apply_current` selects the current match (TextArea keeps its own
/// selection); this view only draws the controls and the counter.
fn find_bar(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("find-bar")
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .px(12.0)
        .py(6.0)
        .fill(c.layer_02)
        // Preview-phase keys: Return steps forward and Shift+Return back even while the
        // find input owns the keyboard (the field would otherwise submit both the same way).
        // In the replacement field, Return replaces the current match instead.
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            if ev.key == rune::Key::Escape {
                s.close_find();
                return true;
            }
            if ev.key == rune::Key::Enter {
                if s.find.replace.focused {
                    s.replace_current_match(tx);
                } else {
                    s.find_step(!ev.mods.shift, tx);
                }
                return true;
            }
            false
        })
        .child(
            row()
                .key("find-row")
                .w_full()
                .h(32.0)
                .items_center()
                .gap(8.0)
                .child(
                    TextInput::new(&s.find.query)
                        .placeholder("在当前笔记中查找")
                        .width(Some(240.0))
                        .on_edit(|s: &mut AppState| &mut s.find.query)
                        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| s.find_step(true, tx))
                        .build(k)
                        .key("find-input"),
                )
                .child(
                    text(s.find.counter_label())
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .key("find-count"),
                )
                .child(
                    Button::new("上一个")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.find_step(false, tx))
                        .build(k)
                        .key("find-prev"),
                )
                .child(
                    Button::new("下一个")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.find_step(true, tx))
                        .build(k)
                        .key("find-next"),
                )
                .child(spacer())
                .child(
                    Button::new("关闭")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.close_find())
                        .build(k)
                        .key("find-close"),
                ),
        )
        .child(
            row()
                .key("find-replace-row")
                .w_full()
                .h(32.0)
                .items_center()
                .gap(8.0)
                .child(
                    TextInput::new(&s.find.replace)
                        .placeholder("替换为（留空即删除）")
                        .width(Some(240.0))
                        .on_edit(|s: &mut AppState| &mut s.find.replace)
                        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| s.replace_current_match(tx))
                        .build(k)
                        .key("find-replace-input"),
                )
                .child(
                    Button::new("替换")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.replace_current_match(tx))
                        .build(k)
                        .key("find-replace"),
                )
                .child(
                    Button::new("全部替换")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.replace_all_matches(tx))
                        .build(k)
                        .key("find-replace-all"),
                )
                .child(spacer()),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_source_keeps_small_notes_whole() {
        let (src, truncated) = preview_source("# hi\n\nbody\n", false);
        assert_eq!(src, "# hi\n\nbody\n");
        assert!(!truncated);
    }

    #[test]
    fn preview_source_truncates_over_200kb_and_says_how_much() {
        let big = format!("{}\n", "x".repeat(PREVIEW_MAX_BYTES + 5_000));
        let (src, truncated) = preview_source(&big, false);
        assert!(truncated);
        assert!(src.len() <= PREVIEW_MAX_BYTES);
        assert_eq!(&big[..src.len()], src);
        let notice = preview_truncated_notice(big.len(), src.len());
        assert!(notice.contains("查看全文"), "{notice}");
        assert!(notice.contains("KB"), "{notice}");
    }

    #[test]
    fn preview_source_honours_expand_and_char_boundaries() {
        let big = format!("{}\n", "中".repeat(PREVIEW_MAX_BYTES / 3 + 100));
        let (src, truncated) = preview_source(&big, false);
        assert!(truncated);
        assert!(big.is_char_boundary(src.len()));
        assert!(src.len() <= PREVIEW_MAX_BYTES);
        let (full, truncated) = preview_source(&big, true);
        assert!(!truncated);
        assert_eq!(full.len(), big.len());
    }

    /// A draft well past the preview cut, with a distinctive tail.
    fn big_draft(tail: &str) -> String {
        let mut draft = String::with_capacity(PREVIEW_MAX_BYTES + 8 * 1024 + tail.len());
        while draft.len() <= PREVIEW_MAX_BYTES + 4 * 1024 {
            draft.push_str("一行普通的中文 Markdown 内容，用来撑过大预览上限。\n");
        }
        draft.push_str(tail);
        draft
    }

    #[test]
    fn preview_key_hash_only_hashes_the_visible_slice() {
        let a = big_draft("tail-one");
        let b = big_draft("tail-two"); // same total length, differs only past the cut
        assert_eq!(a.len(), b.len());
        assert_eq!(
            preview_key_hash(&a, false),
            preview_key_hash(&b, false),
            "an edit past the truncation point must not change the unexpanded key"
        );
        // The visible slice really is identical, so the cache source comparison still passes.
        assert_eq!(preview_source(&a, false).0, preview_source(&b, false).0);
        // Expanded hashes everything: the same edit now invalidates.
        assert_ne!(preview_key_hash(&a, true), preview_key_hash(&b, true));

        // A change inside the visible slice still invalidates (replace one whole char).
        let mut c = a.clone();
        let mut at = PREVIEW_MAX_BYTES / 2;
        while !c.is_char_boundary(at) {
            at -= 1;
        }
        let width = c[at..].chars().next().unwrap().len_utf8();
        let replacement = if &c[at..at + width] == "中" { "文" } else { "中" };
        c.replace_range(at..at + width, replacement);
        assert_ne!(preview_key_hash(&a, false), preview_key_hash(&c, false));
    }

    #[test]
    fn preview_key_hash_folds_in_total_length() {
        let a = big_draft("tail");
        let longer = format!("{a}多了几个字");
        assert_eq!(preview_source(&a, false).0, preview_source(&longer, false).0);
        assert_ne!(
            preview_key_hash(&a, false),
            preview_key_hash(&longer, false),
            "growing the note past the cut must invalidate the key"
        );
        // Small notes: identical text hashes identically, same-length edits do not.
        assert_eq!(preview_key_hash("# hi\n", false), preview_key_hash("# hi\n", false));
        assert_ne!(preview_key_hash("abc", false), preview_key_hash("abd", false));
        assert_ne!(preview_key_hash("abc", false), preview_key_hash("abcd", false));
    }

    #[test]
    fn preview_key_hash_hit_still_serves_the_right_source() {
        use crate::state::PreviewCache;
        let a = big_draft("tail-one");
        let b = big_draft("tail-two");
        let theme = PreviewTheme::new(true, 13.0, 17.5);
        let key_a = PreviewKey {
            rel: "n.md".into(),
            mtime: 7,
            width: 800,
            theme,
            expanded: false,
            source_hash: preview_key_hash(&a, false),
        };
        let mut cache = PreviewCache::new();
        cache.insert(key_a.clone(), preview_source(&a, false).0.to_string(), rune::el());
        let key_b = PreviewKey { source_hash: preview_key_hash(&b, false), ..key_a.clone() };
        assert_eq!(key_a, key_b, "same visible slice and length share the key");
        assert!(
            cache.get(&key_b, preview_source(&b, false).0).is_some(),
            "cache hit is correct because the rendered source is byte-identical"
        );
        // The cache's exact source guard still rejects a colliding key with other text.
        assert!(cache.get(&key_b, "different source").is_none());
    }

    #[test]
    fn preview_key_hash_truncated_is_much_cheaper_than_full_on_5mb() {
        use std::time::{Duration, Instant};
        // Best of N: the minimum is the least noisy estimate when the suite runs in
        // parallel and the scheduler preempts us, so it keeps the ratio meaningful
        // without flaking on a single unlucky run.
        fn best_of(n: usize, mut f: impl FnMut()) -> Duration {
            let mut best = Duration::MAX;
            for _ in 0..n {
                let t0 = Instant::now();
                f();
                best = best.min(t0.elapsed());
            }
            best
        }
        let draft = big_draft(&"x".repeat(5 * 1024 * 1024 - PREVIEW_MAX_BYTES));
        assert!(draft.len() >= 5 * 1024 * 1024);
        let n = 10;
        let _ = std::hint::black_box(preview_key_hash(&draft, false));
        let _ = std::hint::black_box(preview_source_hash(&draft));
        let sliced = best_of(n, || {
            std::hint::black_box(preview_key_hash(&draft, false));
        });
        let full = best_of(n, || {
            std::hint::black_box(preview_source_hash(&draft));
        });
        eprintln!("5MB preview key: visible-slice best {sliced:?}, full-draft best {full:?}");
        assert!(
            sliced * 5 < full,
            "visible-slice hash {sliced:?} should be much cheaper than full {full:?}"
        );
        if !cfg!(debug_assertions) {
            assert!(sliced < Duration::from_millis(1), "release: {sliced:?} should stay under 1ms");
        }
    }

    /// Perf probe for the 455 KB "preview → edit" frame reported as 799 ms in
    /// `docs/perf/B3-editor-search.md`. Ignored by default: run with
    /// `cargo test --release --bin runenote probe_455kb -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf probe, not a correctness test"]
    fn probe_455kb_preview_to_edit_frame() {
        use rune::{Env, Runtime};
        use std::fs;
        use std::time::Instant;
        let root = std::env::temp_dir().join(format!("runenote-editor-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut body = String::new();
        while body.len() < 455 * 1024 {
            body.push_str(
                "## 小节标题\n\n这是一段普通的中文正文，包含 **强调** 与 `代码`，还有 [链接](https://example.com)。\n\n- 列表项一\n- 列表项二\n\n",
            );
        }
        fs::write(vault.join("big.md"), &body).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &crate::state::Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt.update(|s, _| s.open_note("big.md"));
        rt.update(|s, _| s.set_mode(EditorMode::Preview));
        // v23 open-fast: the first preview frame must paint the skeleton, not parse Markdown.
        let preview_len = rt.state.preview_cache.borrow().len();
        let t0 = Instant::now();
        rt.frame(0.0);
        let t_preview_first = t0.elapsed();
        let deferred_render = rt.state.preview_cache.borrow().len() == preview_len;
        assert!(deferred_render, "the 455KB preview must be deferred on the first frame");

        let draft = rt.state.active_tab().unwrap().draft.clone();
        let t0 = Instant::now();
        let edit = rune::TextEdit::new(&draft);
        let t_new = t0.elapsed();
        drop(edit);

        let t0 = Instant::now();
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        let t_set_mode = t0.elapsed();
        let chunk_desc = rt
            .state
            .editor_chunk
            .as_ref()
            .map(|c| format!("chunk={}/{} {}-{}", c.index, c.total, c.start, c.end))
            .unwrap_or_else(|| "chunk=none".to_string());
        assert!(
            rt.state.editor_chunk.is_some(),
            "a 455KB note must open in chunked edit mode, not load the whole TextArea"
        );
        let k = rune_kit::Kit::neutral(true);
        let t0 = Instant::now();
        let el = build(&rt.state, &k, 1280.0, true);
        let t_build = t0.elapsed();
        drop(el);
        let t0 = Instant::now();
        rt.frame(0.0);
        let t_first_frame = t0.elapsed();
        rt.update(|_, _| {});
        let t0 = Instant::now();
        rt.frame(0.0);
        let t_next_frame = t0.elapsed();
        eprintln!(
            "455KB probe ({} bytes, {chunk_desc}): preview first frame (deferred={deferred_render}) {t_preview_first:?}, TextEdit::new {t_new:?}, set_mode {t_set_mode:?}, view build {t_build:?}, first edit frame {t_first_frame:?}, next frame {t_next_frame:?}",
            draft.len()
        );
        let _ = fs::remove_dir_all(&root);
    }

    // v0.5.0 Lane A: a long title and a long path shrink/ellipsize, but the header actions
    // stay in the rendered tree instead of being pushed out.
    #[test]
    fn long_title_and_path_keep_header_actions() {
        use std::fs;
        use rune::{Env, Runtime};
        let root = std::env::temp_dir()
            .join(format!("runenote-editor-header-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let dir = "一个非常非常深的目录层级用来把路径撑得特别长";
        fs::create_dir_all(vault.join(dir)).unwrap();
        let rel = format!("{dir}/这是一篇标题特别特别长的笔记用来测试头部会不会把按钮挤掉.md");
        fs::write(vault.join(&rel), "# hi\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &crate::state::Config::default()).unwrap();
        let mut state = AppState::setup(app_dir, Some(vault));
        state.open_note(&rel);
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("editor-header").is_some());
        assert!(rt.find("active-title").is_some());
        assert!(rt.find("active-path").is_some());
        assert!(rt.find("editor-rename").is_some(), "rename stays visible next to a long title");
        assert!(rt.find("editor-delete").is_some());
        assert!(rt.find("mode-toggle").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    // L1: the editor field menu only grows selection actions when text is selected.
    #[test]
    fn selection_field_menu_only_adds_actions_with_a_selection() {
        let empty = selection_field_menu((0, 0), rune::PopupMenu::new());
        assert!(empty.entries().is_empty(), "caret-only menu stays untouched");

        let menu = selection_field_menu(
            (2, 5),
            rune::PopupMenu::new().item(rune::PopupItem::new("copy", "复制")),
        );
        let ids: Vec<&str> = menu
            .entries()
            .iter()
            .filter_map(|e| match e {
                rune::PopupEntry::Item(item) => Some(item.id()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["copy", FIELD_MENU_ASK_AI, FIELD_MENU_INSERT_MARGINALIA]);
    }

    #[test]
    fn editor_metrics_default_to_the_kit_type() {
        let k = Kit::neutral(true);
        let m = editor_metrics(&k, 13.0, 17.5);
        assert_eq!(m.style.size, 13.0);
        assert_eq!(m.style.line_height, 17.5);
        let custom = editor_metrics(&k, 18.0, 24.0);
        assert_eq!(custom.style.size, 18.0);
        assert_eq!(custom.style.line_height, 24.0);
        // Nonsense values fall back rather than producing a zero-height line.
        let fallback = editor_metrics(&k, 0.0, -1.0);
        assert_eq!(fallback.style.size, 13.0);
        assert!(fallback.style.line_height >= fallback.style.size);
    }

    // v23 chunks: a >128KB note in edit mode paints the chunk bar with nav buttons;
    // a normal note keeps the plain editor without the bar.
    #[test]
    fn large_note_edit_view_renders_chunk_bar() {
        use rune::{Env, Runtime};
        use std::fs;
        let root = std::env::temp_dir().join(format!("runenote-editor-chunk-ui-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut big = String::from("# Big\n\n");
        while big.len() < crate::state::LARGE_EDITOR_MIN_BYTES + 8 * 1024 {
            big.push_str("一行中文内容 abcdefghijklmnopqrstuvwxyz 0123456789\n");
        }
        fs::write(vault.join("big.md"), &big).unwrap();
        fs::write(vault.join("small.md"), "# Small\n\nhi\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &crate::state::Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, _| s.open_note("big.md"));
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        rt.frame(0.0);
        assert!(rt.state.editor_chunk.is_some(), "large note must be chunked");
        assert!(rt.find("editor-chunk-bar").is_some(), "chunk bar should paint");
        assert!(rt.find("editor-chunk-prev").is_some());
        assert!(rt.find("editor-chunk-next").is_some());
        assert!(rt.find("editor-chunk-info").is_some());
        assert!(rt.find("editor-chunk-jump-toggle").is_some());
        assert!(rt.find("editor-chunk-jump-input").is_none(), "jump input stays collapsed");
        rt.update(|s, _| s.editor_chunk_jump_open = true);
        rt.frame(0.0);
        assert!(rt.find("editor-chunk-jump-input").is_some());
        assert!(rt.find("editor-chunk-jump-btn").is_some());
        rt.update(|s, _| s.open_note("small.md"));
        rt.update(|s, _| s.set_mode(EditorMode::Edit));
        rt.frame(0.0);
        assert!(rt.state.editor_chunk.is_none());
        assert!(rt.find("editor-chunk-bar").is_none(), "small note keeps the plain editor");
        let _ = fs::remove_dir_all(&root);
    }
}
