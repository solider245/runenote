//! Command palette (⌘K / ⌘P) and quick switcher (⌘O) overlays.

use rune::{El, TextEdit, col, row, spacer, text};
use rune_kit::{Dialog, Kit, TextInput};

use crate::search::filter_notes;
use crate::state::{AppState, filtered_commands};

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    palette_dialog(s, k, layer);
    quick_dialog(s, k, layer);
    keys_help_dialog(s, k, layer);
}

/// Shortcut cheat sheet (#83), opened with ⌘/ or the `keys-help` palette entry.
fn keys_help_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let c = &k.c;
    let mut list = col().key("keys-help-list").w_full().gap(4.0);
    for (keys, what) in crate::state::KEYS_HELP {
        list = list.child(
            row()
                .w_full()
                .h(26.0)
                .px(6.0)
                .center_y()
                .gap(10.0)
                .child(text(*keys).font(k.ty.mono).color(c.text_base))
                .child(text(*what).font(k.ty.ui).color(c.text_muted)),
        );
    }
    let body = col()
        .w_full()
        .gap(6.0)
        .child(text("键盘快捷键").font(k.ty.small).color(c.text_muted))
        .child(list);
    Dialog::new("keys-help", "快捷键一览")
        .open(s.keys_help_open)
        .width(460.0)
        .height(440.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| s.close_keys_help())
        .child(body)
        .build(k, layer);
}

fn palette_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let c = &k.c;
    let filtered = filtered_commands(&s.palette_query.text);
    let count = filtered.len();
    let active = s.palette_index.min(count.saturating_sub(1));
    let mut list = col().key("palette-list").w_full().gap(2.0);
    if filtered.is_empty() {
        list = list.child(text("没有匹配的命令").font(k.ty.small).color(c.text_muted).px(8.0).py(6.0));
    }
    for (i, (id, label, shortcut)) in filtered.iter().enumerate() {
        let id_owned = id.to_string();
        let selected = i == active;
        list = list.child(
            row()
                .key(format!("palette-cmd-{id}"))
                .role("button")
                .w_full()
                .h(32.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(if selected { c.layer_03 } else { rune::Color::TRANSPARENT })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| {
                    let id = id_owned.clone();
                    s.palette_open = false;
                    s.palette_query = TextEdit::new("");
                    s.run_command(&id);
                })
                .child(text(*label).font(k.ty.ui).color(c.text_base))
                .child(spacer())
                .child(text(*shortcut).font(k.ty.small).color(c.text_faint)),
        );
    }
    let body = col()
        .w_full()
        .gap(6.0)
        .child(
            TextInput::new(&s.palette_query)
                .placeholder("输入命令名称…")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.palette_query)
                .on_change(|s: &mut AppState, _| s.palette_index = 0)
                .on_submit(|s: &mut AppState, _| run_selected_command(s))
                .build(k)
                .key("palette-input"),
        )
        .child(list);
    Dialog::new("palette", "命令面板")
        .open(s.palette_open)
        .width(580.0)
        .height(460.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| {
            s.palette_open = false;
        })
        .child(body)
        .build(k, layer);
}

pub fn run_selected_command(s: &mut AppState) {
    let filtered = filtered_commands(&s.palette_query.text);
    if filtered.is_empty() {
        return;
    }
    let idx = s.palette_index.min(filtered.len() - 1);
    let id = filtered[idx].0.to_string();
    s.palette_open = false;
    s.palette_query = TextEdit::new("");
    s.palette_index = 0;
    s.run_command(&id);
}

fn quick_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let c = &k.c;
    let notes: Vec<crate::vault::NoteMeta> = match &s.vault {
        Some(v) => {
            let q = s.quick_query.text.trim();
            if q.is_empty() {
                v.notes.iter().take(20).cloned().collect()
            } else {
                filter_notes(&v.notes, q).into_iter().cloned().collect()
            }
        }
        None => Vec::new(),
    };
    let active = s.quick_index.min(notes.len().saturating_sub(1));
    let mut list = col().key("quick-list").w_full().gap(2.0);
    if notes.is_empty() {
        list = list.child(text("没有匹配的笔记").font(k.ty.small).color(c.text_muted).px(8.0).py(6.0));
    }
    for (i, n) in notes.iter().enumerate() {
        let rel = n.rel.clone();
        let selected = i == active;
        list = list.child(
            row()
                .key(format!("quick-note-{}", n.rel))
                .role("button")
                .w_full()
                .h(32.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(if selected { c.layer_03 } else { rune::Color::TRANSPARENT })
                .hover(c.hover)
                .on_press(move |s: &mut AppState| {
                    s.quick_open = false;
                    s.quick_query = TextEdit::new("");
                    s.view = crate::state::View::Notes;
                    s.open_note(&rel);
                })
                .child(text(n.title.clone()).font(k.ty.ui).color(c.text_base))
                .child(spacer())
                .child(text(n.rel.clone()).font(k.ty.small).color(c.text_faint)),
        );
    }
    let body = col()
        .w_full()
        .gap(6.0)
        .child(
            TextInput::new(&s.quick_query)
                .placeholder("输入笔记标题…")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.quick_query)
                .on_change(|s: &mut AppState, _| s.quick_index = 0)
                .on_submit(|s: &mut AppState, _| open_selected_quick(s))
                .build(k)
                .key("quick-input"),
        )
        .child(list);
    Dialog::new("quick", "快速切换")
        .open(s.quick_open)
        .width(560.0)
        .height(480.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| {
            s.quick_open = false;
        })
        .child(body)
        .build(k, layer);
}

pub fn open_selected_quick(s: &mut AppState) {
    let notes: Vec<crate::vault::NoteMeta> = match &s.vault {
        Some(v) => {
            let q = s.quick_query.text.trim();
            if q.is_empty() {
                v.notes.iter().take(20).cloned().collect()
            } else {
                filter_notes(&v.notes, q).into_iter().cloned().collect()
            }
        }
        None => Vec::new(),
    };
    if notes.is_empty() {
        return;
    }
    let idx = s.quick_index.min(notes.len() - 1);
    let rel = notes[idx].rel.clone();
    s.quick_open = false;
    s.quick_query = TextEdit::new("");
    s.quick_index = 0;
    s.view = crate::state::View::Notes;
    s.open_note(&rel);
}
