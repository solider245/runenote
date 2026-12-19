//! Left sidebar: vault header, title/body search, file tree and body-search results.

use rune::{El, ScrollSpec, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, TextInput};

use crate::search::filter_notes;
use crate::state::{AppState, SearchMode, TreeRow, TreeSort};
use crate::state::{tree_rows, tree_rows_sorted};

/// #81: clear the search box and its results after a miss.
fn clear_search_button(k: &Kit) -> El {
    Button::new("清空搜索")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut AppState| s.clear_search())
        .build(k)
        .key("search-clear")
}

/// #45: 最近搜索 chips 行，仅在查询为空时展示（最新在前，最多 [`crate::state::SEARCH_RECENT_LEN`] 条）。
/// 点击一条 chip 会把查询词填入搜索框并立即执行搜索。
fn search_history_chips(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut chips = row()
        .key("search-recent-chips")
        .w_full()
        .gap(6.0)
        .child(text("最近搜索").font(k.ty.small).color(c.text_muted));
    for q in &s.search.recent_searches {
        let q = q.clone();
        let label = q.clone();
        chips = chips.child(
            row()
                .key(format!("search-chip-{}", q))
                .role("button")
                .h(24.0)
                .px(6.0)
                .radius(4.0)
                .fill(c.layer_01)
                .hover(c.hover)
                .center_y()
                .on_press(move |s: &mut AppState| {
                    s.search.query = rune::TextEdit::new(&q);
                    s.search.record_recent_search(&q);
                    s.refresh_search();
                })
                .child(text(label).font(k.ty.ui).color(c.text_base)),
        );
    }
    chips
}

pub fn build(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut panel = col()
        .key("sidebar")
        .w(s.left_width)
        .h_full()
        .shrink_by(0.0)
        .fill(c.bg_deep)
        .px(8.0)
        .pt(8.0)
        .pb(6.0)
        .gap(6.0);
    let vault_name = s
        .vault
        .as_ref()
        .and_then(|v| v.root.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Vault".into());
    panel = panel
        .child(
            row()
                .key("sidebar-head")
                .w_full()
                .h(28.0)
                .items_center()
                .gap(4.0)
                .child(text("文件").font(k.ty.ui_medium).color(c.text_base))
                .child(text(format!("· {vault_name}")).font(k.ty.small).color(c.text_muted))
                .child(spacer())
                .child(
                    Button::new("+ 笔记")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| {
                            s.view = crate::state::View::Notes;
                            s.new_note();
                        })
                        .build(k)
                        .key("sidebar-new-note"),
                )
                .child(
                    Button::new("文件夹")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.new_folder())
                        .build(k)
                        .key("sidebar-new-folder"),
                )
                .child(
                    Button::new(s.tree_sort.label())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.toggle_tree_sort())
                        .build(k)
                        .key("sidebar-sort"),
                )
                .child(
                    Button::new("⟳")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.refresh_vault())
                        .build(k)
                        .key("sidebar-refresh"),
                ),
        )
        .child(
            TextInput::new(&s.search.query)
                .placeholder("搜索标题或正文…")
                .leading_icon(&crate::view::icons::SEARCH)
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.search.query)
                .on_change(|s: &mut AppState, _| {
                    if s.search.mode == SearchMode::Body {
                        s.schedule_refresh_search();
                    }
                })
                .on_submit(|s: &mut AppState, _| {
                    let query = s.search.query.text.trim().to_string();
                    s.search.record_recent_search(&query);
                    s.refresh_search();
                })
                .build(k)
                .key("sidebar-search"),
        );
    // #45: 查询为空且有搜索历史时，在搜索框下方展示最近搜索 chips，点击填入并搜索。
    if s.search.query.text.trim().is_empty() && !s.search.recent_searches.is_empty() {
        panel = panel.child(search_history_chips(s, k));
    }
    let mode_idx = if s.search.mode == SearchMode::Body { 1 } else { 0 };
    panel = panel.child(
        SegmentedControl::new(&["标题", "正文"], Some(mode_idx))
            .on_pick(|s: &mut AppState, i, _| {
                s.search.mode = if i == 0 { SearchMode::Title } else { SearchMode::Body };
                s.refresh_search();
            })
            .build(k)
            .key("search-mode"),
    );

    let q = s.search.query.text.trim().to_string();
    let inner: El = if s.search.mode == SearchMode::Body {
        body_results(s, k, &q)
    } else {
        tree(s, k, &q)
    };
    panel.child(
        col()
            .key("sidebar-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .gap(2.0)
            .child(inner),
    )
}

fn tree(s: &AppState, k: &Kit, query: &str) -> El {
    let c = &k.c;
    // #71: the first frame paints the shell before the vault scan runs.
    if s.vault.is_none() && s.vault_pending.is_some() {
        return col().w_full().child(
            text("正在扫描 vault…")
                .font(k.ty.small)
                .color(c.text_muted)
                .key("vault-scanning")
                .px(6.0)
                .py(4.0),
        );
    }
    let Some(v) = &s.vault else {
        return col().w_full().child(text("未打开 vault").font(k.ty.small).color(c.text_muted));
    };
    // In title mode with a query, show a flat filtered list for quick switching.
    if !query.is_empty() {
        let notes = filter_notes(&v.notes, query);
        let mut list = col().key("title-results").w_full().gap(2.0);
        if notes.is_empty() {
            list = list
                .child(
                    text("没有匹配的标题")
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .px(6.0)
                        .py(4.0)
                        .key("search-empty"),
                )
                .child(clear_search_button(k));
        }
        for n in notes {
            let rel = n.rel.clone();
            let active = s.active_tab().map(|t| t.note_path == rel).unwrap_or(false);
            list = list.child(
                row()
                    .key(format!("tree-note-{}", rel))
                    .role("button")
                    .w_full()
                    .h(26.0)
                    .px(6.0)
                    .center_y()
                    .radius(5.0)
                    .fill(if active { c.layer_03 } else { c.bg_deep })
                    .hover(c.hover)
                    .on_press({
                        let rel = rel.clone();
                        move |s: &mut AppState| s.open_note(&rel)
                    })
                    .on_secondary_press({
                        let rel = rel.clone();
                        move |s: &mut AppState, _p, _tx| s.open_note_menu(&rel)
                    })
                    .child(text(n.title.clone()).font(k.ty.ui).color(if active { c.text_base } else { c.text_muted })),
            );
        }
        return list;
    }
    let rows = match s.tree_sort {
        TreeSort::Name => tree_rows(v),
        sort => tree_rows_sorted(v, sort),
    };
    let mut list = col().key("tree").w_full().gap(1.0);
    for row_item in rows {
        match row_item {
            TreeRow::Dir { rel, depth, expanded } => {
                let label = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                let r2 = rel.clone();
                let mut r = row()
                    .key(format!("tree-dir-{rel}"))
                    .role("button")
                    .w_full()
                    .h(26.0)
                    .pl(6.0 + depth as f32 * 12.0)
                    .pr(6.0)
                    .gap(4.0)
                    .center_y()
                    .radius(5.0)
                    .hover(c.hover)
                    .on_press(move |s: &mut AppState| {
                        if let Some(v) = &mut s.vault {
                            if !v.expanded_dirs.remove(&r2) {
                                v.expanded_dirs.insert(r2.clone());
                            }
                        }
                    })
                    .child(text(if expanded { "▾" } else { "▸" }).font(k.ty.small).color(c.text_muted))
                    .child(text(label).font(k.ty.ui).color(c.text_muted));
                r = r.key(format!("tree-dir-{rel}"));
                list = list.child(r);
            }
            TreeRow::Note { rel, title, depth } => {
                let active = s.active_tab().map(|t| t.note_path == rel).unwrap_or(false);
                let rel2 = rel.clone();
                list = list.child(
                    row()
                        .key(format!("tree-note-{rel}"))
                        .role("button")
                        .w_full()
                        .h(26.0)
                        .pl(6.0 + depth as f32 * 12.0)
                        .pr(6.0)
                        .gap(4.0)
                        .center_y()
                        .radius(5.0)
                        .fill(if active { c.layer_03 } else { c.bg_deep })
                        .hover(c.hover)
                        .on_press({
                            let rel2 = rel2.clone();
                            move |s: &mut AppState| s.open_note(&rel2)
                        })
                        .on_secondary_press(move |s: &mut AppState, _p, _tx| s.open_note_menu(&rel2))
                        .child(text("·").font(k.ty.small).color(c.text_faint))
                        .child(
                            text(title)
                                .font(if active { k.ty.ui_medium } else { k.ty.ui })
                                .color(if active { c.text_base } else { c.text_muted }),
                        ),
                );
            }
        }
    }
    list
}

fn body_results(s: &AppState, k: &Kit, query: &str) -> El {
    let c = &k.c;
    let mut list = col().key("body-results").w_full().gap(4.0);
    if query.is_empty() {
        return list.child(
            text("输入关键词搜索笔记正文")
                .font(k.ty.small)
                .color(c.text_muted)
                .px(6.0)
                .py(6.0),
        );
    }
    if s.search.body_hits.is_empty() {
        return list
            .child(
                text(format!("“{query}” 没有正文命中"))
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .px(6.0)
                    .py(6.0)
                    .key("search-empty"),
            )
            .child(clear_search_button(k));
    }
    for (i, hit) in s.search.body_hits.iter().enumerate() {
        let rel = hit.rel.clone();
        list = list.child(
            col()
                .key(format!("search-hit-{i}"))
                .role("button")
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(2.0)
                .radius(6.0)
                .fill(c.layer_01)
                .hover(c.hover)
                .on_press({
                    let rel = rel.clone();
                    move |s: &mut AppState| s.open_note(&rel)
                })
                .on_secondary_press(move |s: &mut AppState, _p, _tx| s.open_note_menu(&rel))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_center()
                        .child(text(hit.title.clone()).font(k.ty.ui_medium).color(c.text_base))
                        .child(text(format!("L{}", hit.line)).font(k.ty.small).color(c.text_faint)),
                )
                .child(text(hit.snippet.clone()).font(k.ty.small).color(c.text_muted)),
        );
    }
    list
}

/// Right-click note menu dialog (rename / delete / copy / send to Telegram).
pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    note_menu_dialog(s, k, layer);
    tab_menu_dialog(s, k, layer);
}

fn note_menu_dialog(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    use rune_kit::{Button, ButtonVariant, ControlSize, Dialog};
    if !s.note_menu_open {
        return;
    }
    let Some(rel) = s.note_menu_target.clone() else { return };
    let c = &k.c;
    let title = rel.rsplit('/').next().unwrap_or(&rel).to_string();
    let rel_rename = rel.clone();
    let rel_delete = rel.clone();
    let rel_tg = rel.clone();
    let rel_link = rel.clone();
    let rel_path = rel.clone();
    let body = col()
        .key("note-menu")
        .w_full()
        .gap(8.0)
        .child(text(format!("笔记: {rel}")).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(
            Button::new("重命名…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    s.close_note_menu();
                    s.open_note(&rel_rename);
                    s.begin_rename_active();
                })
                .build(k)
                .key("note-menu-rename"),
        )
        .child(
            Button::new("复制 wikilink")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    let link = s.copy_wikilink_for(&rel_link);
                    tx.copy(link.clone());
                    s.close_note_menu();
                    s.set_toast(format!("已复制 {link}"));
                })
                .build(k)
                .key("note-menu-wikilink"),
        )
        .child(
            Button::new("复制路径")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    let path = s.copy_path_for(&rel_path);
                    tx.copy(path.clone());
                    s.close_note_menu();
                    s.set_toast("已复制路径");
                })
                .build(k)
                .key("note-menu-copy-path"),
        )
        .child(
            Button::new("删除（移入 .trash）")
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    s.close_note_menu();
                    s.open_note(&rel_delete);
                    s.begin_delete_active();
                })
                .build(k)
                .key("note-menu-delete"),
        )
        .child(
            Button::new("发送到 Telegram")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    s.close_note_menu();
                    s.send_note_rel_to_telegram(&rel_tg);
                })
                .build(k)
                .key("note-menu-tg"),
        )
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.close_note_menu())
                .build(k)
                .key("note-menu-cancel"),
        );
    Dialog::new("note-menu", format!("笔记操作 · {title}"))
        .open(s.note_menu_open)
        .width(340.0)
        .height(380.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| s.close_note_menu())
        .child(body)
        .build(k, layer);
}

/// Right-click tab menu (#80): close the other tabs, or every tab to the right.
fn tab_menu_dialog(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    use rune_kit::{Button, ButtonVariant, ControlSize, Dialog};
    if !s.tab_menu_open {
        return;
    }
    let Some(id) = s.tab_menu_target else { return };
    let Some(idx) = s.tabs.iter().position(|t| t.id == id) else { return };
    let c = &k.c;
    let title = s.tabs[idx].title.clone();
    let others = s.tabs.len().saturating_sub(1);
    let right = s.tabs.len().saturating_sub(idx + 1);
    let body = col()
        .key("tab-menu")
        .w_full()
        .gap(8.0)
        .child(text(format!("标签: {title}")).font(k.ty.small).color(c.text_muted).wrap().wrap_anywhere())
        .child(
            Button::new(format!("关闭其他 ({others})"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| s.close_other_tabs(id))
                .build(k)
                .key("tab-menu-close-others"),
        )
        .child(
            Button::new(format!("关闭右侧 ({right})"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| s.close_tabs_right(id))
                .build(k)
                .key("tab-menu-close-right"),
        )
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.close_tab_menu())
                .build(k)
                .key("tab-menu-cancel"),
        );
    Dialog::new("tab-menu", format!("标签操作 · {title}"))
        .open(s.tab_menu_open)
        .width(320.0)
        .height(240.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| s.close_tab_menu())
        .child(body)
        .build(k, layer);
}
