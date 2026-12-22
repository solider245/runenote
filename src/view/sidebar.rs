//! Left sidebar: vault header, title/body search, file tree and body-search results.

use rune::{El, ScrollSpec, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, TextInput};

use crate::search::filter_notes;
use crate::state::tree_rows_page;
use crate::state::{AppState, SearchMode, TreeRow};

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
    // v0.4.0: the active layout owns the sidebar width (state keeps `left_width` in sync,
    // but the preset is the contract).
    let mut panel = col()
        .key("sidebar")
        .w(s.effective_layout().left.width as f32)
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
    let vault_help = format!("当前 Vault：{vault_name}（点击切换）");
    let vault_label = vault_name.clone();
    panel = panel
        .child(
            // v0.5.0 Lane A: one compact row only. The vault button truncates its name,
            // `+` creates a note and `⋯` holds folder/collapse/sort/refresh.
            row()
                .key("sidebar-head")
                .w_full()
                .h(28.0)
                .items_center()
                .gap(4.0)
                // v0.3.8: 当前 vault 标题是个按钮，点开 Vault 切换弹窗（像 Obsidian 的仓库列表）。
                .child(
                    Button::new(format!("文件 · {vault_name}"))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .label_with(move |font, ink| {
                            text(format!("文件 · {vault_label} ▾"))
                                .font(font)
                                .color(ink)
                                .truncate()
                        })
                        .on_press(|s: &mut AppState| s.open_vault_switcher())
                        .build(k)
                        .key("vault-switcher-button")
                        .max_w(170.0)
                        .help(vault_help),
                )
                .child(spacer())
                .child(
                    Button::new("+")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| {
                            s.view = crate::state::View::Notes;
                            s.new_note();
                        })
                        .build(k)
                        .key("sidebar-new-note")
                        .help("新建笔记"),
                )
                .child(
                    Button::new("⋯")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.open_sidebar_menu())
                        .build(k)
                        .key("sidebar-more")
                        .help("更多：文件夹 / 折叠 / 排序 / 刷新"),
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
                        // The text moved on: an answer still in flight for the previous
                        // query would only swap in a page the user already left. Drop it
                        // (the request id check in `poll_search_results` enforces this)
                        // and let the debounced submit ask for the new query.
                        s.search.pending_id = None;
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
    // #45 / v0.5.0: 最近搜索 chips 只在搜索框聚焦且查询为空时出现，避免常驻挤占侧栏。
    if s.search.query.focused
        && s.search.query.text.trim().is_empty()
        && !s.search.recent_searches.is_empty()
    {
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
    // #61 / v0.5.0: the finished scan summary no longer sits in the sidebar forever (it is
    // still written to `runenote.log`). Only an in-flight scan keeps a progress line here.
    let scan_progress = s
        .scan_session
        .as_ref()
        .map(|session| session.progress_label())
        .or_else(|| {
            // Same condition as the tree placeholder: a pending vault only matters while
            // there is no loaded vault yet.
            (s.vault.is_none() && s.vault_pending.is_some())
                .then(|| "正在扫描 vault…".to_string())
        });
    if let Some(label) = scan_progress {
        panel = panel.child(
            text(label)
                .font(k.ty.small)
                .color(c.text_faint)
                .key("sidebar-scan-summary")
                .px(6.0),
        );
    }

    let q = s.search.query.text.trim().to_string();
    let inner: El = if s.search.mode == SearchMode::Body {
        body_results(s, k, &q)
    } else {
        tree(s, k, &q)
    };
    // v0.4.0 virtual views: a small 「视图」 section above the tree (read-only
    // `.runenote/views.json`, no saving UI yet). Hidden while searching.
    let mut content = col().w_full().gap(2.0);
    if q.is_empty() && s.search.mode == SearchMode::Title {
        if let Some(views) = views_section(s, k) {
            content = content.child(views);
        }
        content = content.child(section_head("文件", "sidebar-files-head", k));
    } else if s.search.mode == SearchMode::Body {
        // The in-flight label sits in the fixed-height head instead of above the cards:
        // inserting/removing it never reflows the result page.
        let mut head = section_head("正文搜索", "sidebar-body-head", k);
        if s.search.searching && !s.search.body_hits.is_empty() {
            head = head.child(
                text("搜索中…")
                    .font(k.ty.small)
                    .color(c.text_faint)
                    .pl(6.0)
                    .key("search-pending"),
            );
        }
        content = content.child(head);
    } else {
        content = content.child(section_head("搜索结果", "sidebar-results-head", k));
    }
    content = content.child(inner);
    panel.child(
        col()
            .key("sidebar-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .gap(2.0)
            .child(content),
    )
}

/// v0.5.0 Lane A: a small section label so the views block, the file tree and search
/// results read as distinct regions instead of one long list.
fn section_head(label: &str, key: &str, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .h(22.0)
        .items_center()
        .px(6.0)
        .child(text(label.to_string()).font(k.ty.small).color(k.c.text_faint))
}

/// Saved virtual views + the active view's results. Returns `None` when the layout
/// disables saved views or no vault is open (there is nothing to list or edit).
fn views_section(s: &AppState, k: &Kit) -> Option<El> {
    if !s.effective_layout().left.saved_views {
        return None;
    }
    // Views live inside the vault's `.runenote/views.json`; without a vault there is
    // nothing to show and nowhere to save a new one.
    s.views_store.as_ref()?;
    let views = s.saved_views();
    let active = s.active_view_id.clone();
    let c = &k.c;
    let mut section = col().key("sidebar-views").w_full().gap(1.0).pb(4.0);
    let mut head = row()
        .key("views-head")
        .w_full()
        .h(24.0)
        .items_center()
        .gap(4.0)
        .px(6.0)
        .child(text("视图").font(k.ty.small).color(c.text_faint))
        .child(spacer())
        .child(
            row()
                .key("view-new")
                .role("button")
                .h(20.0)
                .px(4.0)
                .radius(4.0)
                .hover(c.hover)
                .help("新建视图")
                .on_press(|s: &mut AppState| s.views_form_open_new())
                .child(text("＋").font(k.ty.small).color(c.text_muted)),
        );
    if active.is_some() {
        head = head.child(
            row()
                .key("view-clear")
                .role("button")
                .h(20.0)
                .px(4.0)
                .radius(4.0)
                .hover(c.hover)
                .on_press(|s: &mut AppState| s.clear_active_view())
                .child(text("清除").font(k.ty.small).color(c.text_muted)),
        );
    }
    section = section.child(head);
    if s.views_form.open {
        section = section.child(views_form(s, k));
    }

    let all_active = active.is_none();
    section = section.child(
        row()
            .key("view-all")
            .role("button")
            .w_full()
            .h(24.0)
            .px(6.0)
            .gap(4.0)
            .center_y()
            .radius(5.0)
            .fill(if all_active { c.layer_03 } else { c.bg_deep })
            .hover(c.hover)
            .on_press(|s: &mut AppState| s.clear_active_view())
            .child(text("·").font(k.ty.small).color(c.text_faint))
            .child(
                text("全部笔记")
                    .font(if all_active { k.ty.ui_medium } else { k.ty.ui })
                    .color(if all_active { c.text_base } else { c.text_muted }),
            ),
    );
    for view in views {
        let is_active = active.as_deref() == Some(view.id.as_str());
        let id = view.id.clone();
        let edit_id = view.id.clone();
        section = section.child(
            row()
                .key(format!("view-row-{}", view.id))
                .w_full()
                .h(24.0)
                .gap(2.0)
                .items_center()
                .child(
                    row()
                        .key(format!("view-{}", view.id))
                        .role("button")
                        .grow(1.0)
                        .min_w(0.0)
                        .h(24.0)
                        .px(6.0)
                        .gap(4.0)
                        .center_y()
                        .radius(5.0)
                        .fill(if is_active { c.layer_03 } else { c.bg_deep })
                        .hover(c.hover)
                        .on_press(move |s: &mut AppState| {
                            s.open_saved_view(&id);
                        })
                        .child(text("·").font(k.ty.small).color(c.text_faint))
                        .child(
                            text(view.name.clone())
                                .font(if is_active { k.ty.ui_medium } else { k.ty.ui })
                                .color(if is_active { c.text_base } else { c.text_muted })
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .key(format!("view-edit-{}", view.id))
                        .role("button")
                        .h(24.0)
                        .px(5.0)
                        .radius(5.0)
                        .hover(c.hover)
                        .help("编辑视图")
                        .on_press(move |s: &mut AppState| s.views_form_open_edit(&edit_id))
                        .child(text("✎").font(k.ty.small).color(c.text_faint)),
                ),
        );
    }

    // Results of the active view (cached by the state when it was opened).
    if let Some(id) = active {
        if s.view_results_for.as_deref() == Some(id.as_str()) {
            section = section.child(
                text(format!("结果 · {} 篇", s.view_results.len()))
                    .font(k.ty.small)
                    .color(c.text_faint)
                    .px(6.0)
                    .py(2.0)
                    .key("view-results-count"),
            );
            if s.view_results.is_empty() {
                section = section.child(
                    text("没有匹配笔记")
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .px(6.0)
                        .py(4.0)
                        .key("view-empty"),
                );
            }
            for (i, rel) in s.view_results.iter().enumerate() {
                let target = rel.clone();
                section = section.child(
                    row()
                        .key(format!("view-result-{i}"))
                        .role("button")
                        .w_full()
                        .h(24.0)
                        .pl(12.0)
                        .pr(6.0)
                        .center_y()
                        .radius(5.0)
                        .hover(c.hover)
                        .on_press(move |s: &mut AppState| s.open_note(&target))
                        .child(text(rel.clone()).font(k.ty.ui).color(c.text_muted).truncate()),
                );
            }
        }
    }
    Some(section)
}

/// Inline create/edit form for saved views: name, query, folder and tags plus
/// save / cancel / (when editing) delete. Every field submits on Enter and closes on
/// Escape, so the whole form is usable from the keyboard; element keys are stable.
fn views_form(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let form = &s.views_form;
    let editing = form.editing.is_some();
    let mut body = col()
        .key("views-form")
        .w_full()
        .gap(4.0)
        .px(6.0)
        .py(6.0)
        .radius(6.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            text(if editing { "编辑视图" } else { "新建视图" })
                .font(k.ty.small)
                .color(c.text_muted),
        );
    body = body
        .child(views_field(
            k,
            &form.name,
            "名称（必填）",
            "views-form-name",
            |s| &mut s.views_form.name,
        ))
        .child(views_field(
            k,
            &form.query,
            "关键词/标题",
            "views-form-query",
            |s| &mut s.views_form.query,
        ))
        .child(views_field(
            k,
            &form.folder,
            "文件夹（可选）",
            "views-form-folder",
            |s| &mut s.views_form.folder,
        ))
        .child(views_field(
            k,
            &form.tags,
            "tags（逗号分隔）",
            "views-form-tags",
            |s| &mut s.views_form.tags,
        ));
    let mut actions = row()
        .w_full()
        .gap(4.0)
        .items_center()
        .child(
            Button::new("保存")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.views_form_submit())
                .build(k)
                .key("views-form-save"),
        )
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.views_form_close())
                .build(k)
                .key("views-form-cancel"),
        );
    if editing {
        actions = actions.child(spacer()).child(
            Button::new(if form.delete_armed { "确认删除" } else { "删除" })
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.views_form_delete();
                })
                .build(k)
                .key("views-form-delete"),
        );
    }
    body = body.child(actions);
    if let Some(err) = &form.error {
        body = body.child(
            text(err.clone())
                .font(k.ty.small)
                .color(c.danger.fg)
                .wrap()
                .key("views-form-error"),
        );
    }
    body
}

/// One form field: fills the sidebar, submits the whole form on Enter and closes it on
/// Escape. `lens` points at the field's `TextEdit` in the app state.
fn views_field(
    k: &Kit,
    edit: &rune::TextEdit,
    placeholder: &str,
    key: &str,
    lens: fn(&mut AppState) -> &mut rune::TextEdit,
) -> El {
    TextInput::new(edit)
        .width(None)
        .placeholder(placeholder)
        .on_edit(lens)
        .on_submit(|s: &mut AppState, _| s.views_form_submit())
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, _| {
            if ev.key == rune::Key::Escape {
                s.views_form_close();
                true
            } else {
                false
            }
        })
        .build(k)
        .key(key)
}

fn tree(s: &AppState, k: &Kit, query: &str) -> El {
    let c = &k.c;
    // #71/#69: the first frame paints the shell, then the scan runs in budgeted steps and
    // reports how many files it has found so far.
    if s.vault.is_none() {
        let label = match &s.scan_session {
            Some(session) => Some(session.progress_label()),
            None if s.vault_pending.is_some() => Some("正在扫描 vault…".to_string()),
            None => None,
        };
        if let Some(label) = label {
            return col().w_full().child(
                text(label)
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .key("vault-scanning")
                    .px(6.0)
                    .py(4.0),
            );
        }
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
                    .child(
                        text(n.title.clone())
                            .font(if active { k.ty.ui_medium } else { k.ty.ui })
                            .color(if active { c.text_accent } else { c.text_muted }),
                    ),
            );
        }
        return list;
    }
    // #65: paint at most one page of rows; 「显示更多」 grows the page so a huge vault
    // never builds tens of thousands of elements per frame.
    let (rows, truncated) = tree_rows_page(v, s.tree_sort, s.tree_limit.max(1));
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
                                .color(if active { c.text_accent } else { c.text_muted }),
                        ),
                );
            }
        }
    }
    if truncated {
        list = list.child(
            Button::new("显示更多")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.show_more_tree_rows())
                .build(k)
                .key("tree-show-more"),
        );
    }
    list
}

/// Memo key for the rendered result page: page size, total hit count (the
/// 「显示更多」 label) and a hash of exactly the hits on screen. Equal keys mean the
/// page would render identically, so the card subtree can be reused across queries.
fn result_page_version(s: &AppState) -> (usize, usize, u64) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for hit in s.search.visible_hits() {
        hit.rel.hash(&mut hasher);
        hit.title.hash(&mut hasher);
        hit.line.hash(&mut hasher);
        hit.snippet.hash(&mut hasher);
    }
    (s.search.visible_limit, s.search.body_hits.len(), hasher.finish())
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
        if s.search.searching {
            return list.child(
                text("搜索中…")
                    .font(k.ty.small)
                    .color(c.text_faint)
                    .px(6.0)
                    .py(6.0)
                    .key("search-pending"),
            );
        }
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
    // Only one page of cards is built per frame; 「显示更多」 grows the page.
    //
    // The page is memoized on what it actually renders (page size, total, and a hash of
    // the shown hits): re-running the view because the query text changed, a request is
    // in flight, or a new answer happens to render the same page reuses the whole card
    // subtree instead of rebuilding every card. The pending label lives in the section
    // head, outside this list, so it never shifts the cards.
    let version = result_page_version(s);
    list = list.child(rune::memo("body-result-cards", version, || {
        let shown = s.search.visible_hits();
        let mut cards = col().key("body-result-cards").w_full().gap(4.0);
        for (i, hit) in shown.iter().enumerate() {
            let rel = hit.rel.clone();
            cards = cards.child(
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
                            .child(
                                text(format!("L{}", hit.line))
                                    .font(k.ty.small)
                                    .color(c.text_faint),
                            ),
                    )
                    .child(text(hit.snippet.clone()).font(k.ty.small).color(c.text_muted)),
            );
        }
        if shown.len() < s.search.body_hits.len() {
            cards = cards.child(
                Button::new(format!("显示更多（{}/{}）", shown.len(), s.search.body_hits.len()))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.show_more_search_hits())
                    .build(k)
                    .key("search-show-more"),
            );
        }
        cards
    }));
    list
}

/// Right-click note menu dialog (rename / move / delete / copy / send to Telegram).
pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    note_menu_dialog(s, k, layer);
    move_note_dialog(s, k, layer);
    tab_menu_dialog(s, k, layer);
    sidebar_menu_dialog(s, k, layer);
}

/// v0.5.0 Lane A: the sidebar `⋯` menu. It only routes to the existing state methods, so
/// the old header buttons' behaviour is unchanged, just one click deeper.
fn sidebar_menu_dialog(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    use rune_kit::{Button, ButtonVariant, ControlSize, Dialog};
    if !s.sidebar_menu_open {
        return;
    }
    let mut body = col().key("sidebar-menu").w_full().gap(6.0);
    if let Some(summary) = s.last_scan {
        // The idle sidebar no longer shows the scan summary; it stays one click away here.
        body = body.child(
            text(summary.label())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .px(6.0)
                .key("sidebar-menu-scan"),
        );
    }
    let body = body
        .child(
            Button::new("新建文件夹…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.close_sidebar_menu();
                    s.new_folder();
                })
                .build(k)
                .key("sidebar-menu-new-folder"),
        )
        .child(
            Button::new("折叠全部")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.close_sidebar_menu();
                    s.collapse_all_tree();
                })
                .build(k)
                .key("sidebar-menu-collapse"),
        )
        .child(
            Button::new(format!("排序：{}", s.tree_sort.label()))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.close_sidebar_menu();
                    s.toggle_tree_sort();
                })
                .build(k)
                .key("sidebar-menu-sort"),
        )
        .child(
            Button::new("刷新 Vault")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| {
                    s.close_sidebar_menu();
                    s.refresh_vault();
                })
                .build(k)
                .key("sidebar-menu-refresh"),
        )
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.close_sidebar_menu())
                .build(k)
                .key("sidebar-menu-cancel"),
        );
    Dialog::new("sidebar-menu", "侧栏操作")
        .open(true)
        .width(260.0)
        .height(280.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| s.close_sidebar_menu())
        .child(body)
        .build(k, layer);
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
    let rel_move = rel.clone();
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
            Button::new("移动到文件夹…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| s.open_move_note(&rel_move))
                .build(k)
                .key("note-menu-move"),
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
        .height(430.0)
        .body_padded(true)
        .on_close(|s: &mut AppState| s.close_note_menu())
        .child(body)
        .build(k, layer);
}

/// #47 target-folder picker for moving a note. The list is the current vault's directories
/// plus the root; the folder the note already lives in is shown disabled.
fn move_note_dialog(s: &AppState, k: &Kit, layer: &mut Vec<rune::El>) {
    use rune_kit::{Button, ButtonVariant, ControlSize, Dialog};
    if !s.move_note_open {
        return;
    }
    let Some(rel) = s.move_note_target.clone() else { return };
    let c = &k.c;
    let title = rel.rsplit('/').next().unwrap_or(&rel).to_string();
    let current = rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("").to_string();
    let dirs: Vec<String> = s.vault.as_ref().map(|v| v.dirs.clone()).unwrap_or_default();
    let mut list = col().key("move-note-list").w_full().gap(4.0);
    for dir in std::iter::once(String::new()).chain(dirs) {
        let label = if dir.is_empty() { "根目录".to_string() } else { dir.clone() };
        let is_current = dir == current;
        let key = if dir.is_empty() { "move-dir-root".to_string() } else { format!("move-dir-{dir}") };
        let target = dir.clone();
        let rel_for_click = rel.clone();
        list = list.child(
            Button::new(if is_current { format!("{label}（当前）") } else { label })
                .variant(if is_current { ButtonVariant::Ghost } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    if !is_current {
                        s.move_note_to(&rel_for_click, &target);
                    }
                })
                .build(k)
                .key(key),
        );
    }
    let body = col()
        .w_full()
        .gap(8.0)
        .child(
            text(format!("笔记: {rel}"))
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere(),
        )
        .child(list)
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.close_move_note())
                .build(k)
                .key("move-note-cancel"),
        );
    Dialog::new("move-note", format!("移动到文件夹 · {title}"))
        .open(s.move_note_open)
        .width(420.0)
        .height(440.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| s.close_move_note())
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

#[cfg(test)]
mod tests {
    //! Rendered-tree checks for the tree-scan-perf lane (#61 #65 #69).

    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::state::{AppState, Config};

    use super::result_page_version;

    /// Render the full shell over a three-note vault. `shell` builds the deferred-scan state
    /// from `setup_shell` (vault not scanned yet) instead of the fully loaded one; `limit`
    /// overrides the file-tree page size before the first frame.
    fn runtime(name: &str, shell: bool, limit: Option<usize>) -> (PathBuf, Runtime<AppState>) {
        let root = std::env::temp_dir().join(format!("runenote-sidebar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        for f in ["a.md", "b.md", "c.md"] {
            fs::write(vault.join(f), "# note\n").unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let mut state = if shell {
            AppState::setup_shell(app_dir, Some(vault))
        } else {
            AppState::setup(app_dir, Some(vault))
        };
        if let Some(limit) = limit {
            state.tree_limit = limit;
        }
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        (root, rt)
    }

    fn element_text(rt: &Runtime<AppState>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    fn note_rows(rt: &Runtime<AppState>) -> usize {
        rt.elements()
            .into_iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("tree-note-")))
            .count()
    }

    // #69: while the budgeted scan runs, the sidebar shows how many files were found.
    #[test]
    fn scan_progress_shows_the_file_count() {
        let (root, mut rt) = runtime("scan-progress", true, None);
        rt.update(|s, _| {
            let path = s.vault_pending.clone().unwrap();
            s.start_vault_scan(&path).unwrap();
            assert!(!s.step_vault_scan(1), "one entry is not the whole vault");
        });
        rt.frame(0.0);
        let label = element_text(&rt, "vault-scanning");
        assert_eq!(label, "扫描中… 已 1 个文件");
        assert!(rt.find("tree").is_none(), "the tree waits for the finished scan");
        let _ = fs::remove_dir_all(&root);
    }

    // #69/#61 + v0.5.0: finishing clears the progress line; the summary no longer stays
    // in the sidebar when idle (it still goes to `runenote.log`), and the tree appears.
    #[test]
    fn finished_scan_clears_progress_and_hides_the_summary() {
        let (root, mut rt) = runtime("scan-done", true, None);
        rt.update(|s, _| {
            let path = s.vault_pending.clone().unwrap();
            s.start_vault_scan(&path).unwrap();
            while !s.step_vault_scan(usize::MAX) {}
        });
        rt.frame(0.0);
        assert!(rt.find("vault-scanning").is_none(), "progress disappears once the vault is loaded");
        assert!(
            rt.find("sidebar-scan-summary").is_none(),
            "an idle sidebar no longer shows the last scan summary"
        );
        assert!(rt.state.last_scan.is_some(), "the summary is still recorded for the log");
        assert!(rt.find("tree-note-a.md").is_some());
        assert!(rt.find("sidebar-files-head").is_some(), "the file tree has a section header");
        let _ = fs::remove_dir_all(&root);
    }

    // #65: the tree paints only the first page and the button grows the limit.
    #[test]
    fn tree_renders_one_page_and_show_more_expands() {
        let (root, mut rt) = runtime("tree-page", false, Some(2));
        assert_eq!(note_rows(&rt), 2, "only one page of rows is built");
        assert!(rt.find("tree-show-more").is_some());

        rt.click("tree-show-more");
        rt.frame(0.0);
        assert_eq!(rt.state.tree_limit, 2 + crate::state::TREE_PAGE_SIZE);
        let _ = fs::remove_dir_all(&root);
    }

    // The result-page memo key must change exactly when the rendered page changes.
    #[test]
    fn result_page_memo_key_tracks_only_what_the_page_renders() {
        let (root, mut rt) = runtime("search-page-version", false, None);
        rt.update(|s, _| {
            s.search.mode = crate::state::SearchMode::Body;
            s.search.query = rune::TextEdit::new("note");
            s.refresh_search();
        });
        assert!(!rt.state.search.body_hits.is_empty(), "query matched the vault");
        let base = result_page_version(&rt.state);
        // The same answer renders the same page: reuse is allowed.
        rt.update(|s, _| s.refresh_search());
        assert_eq!(result_page_version(&rt.state), base);
        // A changed snippet, page size or hit total renders differently.
        rt.update(|s, _| s.search.body_hits[0].snippet.push('x'));
        assert_ne!(result_page_version(&rt.state), base);
        let after_snippet = result_page_version(&rt.state);
        rt.update(|s, _| s.search.visible_limit = 1);
        assert_ne!(result_page_version(&rt.state), after_snippet);
        let after_page = result_page_version(&rt.state);
        rt.update(|s, _| {
            s.search.body_hits.push(crate::search::SearchHit {
                rel: "extra.md".into(),
                title: "extra".into(),
                line: 1,
                snippet: "extra".into(),
            })
        });
        assert_ne!(result_page_version(&rt.state), after_page);
        let _ = fs::remove_dir_all(&root);
    }

    // #65: a vault smaller than one page renders exactly as before (no button).
    #[test]
    fn small_tree_renders_everything_without_show_more() {
        let (root, rt) = runtime("tree-small", false, None);
        assert_eq!(note_rows(&rt), 3);
        assert!(rt.find("tree-show-more").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// Vault with a nested folder, an empty target folder and one root note.
    fn nested_runtime(name: &str) -> (PathBuf, Runtime<AppState>) {
        let root = std::env::temp_dir().join(format!("runenote-sidebar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(vault.join("文件夹")).unwrap();
        fs::create_dir_all(vault.join("归档")).unwrap();
        fs::write(vault.join("文件夹/嵌套.md"), "# 嵌套\n").unwrap();
        fs::write(vault.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        (root, rt)
    }

    // #46 / v0.5.0: 折叠全部 lives in the `⋯` menu; root rows stay and clicking re-expands.
    #[test]
    fn collapse_all_button_folds_and_reopens_the_tree() {
        let (root, mut rt) = nested_runtime("collapse-button");
        assert!(rt.find("tree-dir-文件夹").is_some());
        assert!(rt.find("tree-note-文件夹/嵌套.md").is_some(), "top-level folder starts expanded");

        rt.click("sidebar-more");
        rt.frame(0.0);
        rt.click("sidebar-menu-collapse");
        rt.frame(0.0);
        assert!(rt.find("tree-dir-文件夹").is_some(), "root folder remains visible");
        assert!(rt.find("tree-note-a.md").is_some(), "root note remains visible");
        assert!(rt.find("tree-note-文件夹/嵌套.md").is_none(), "nested note is folded");

        rt.click("tree-dir-文件夹");
        rt.frame(0.0);
        assert!(rt.find("tree-note-文件夹/嵌套.md").is_some(), "expanding restores the rows");
        let _ = fs::remove_dir_all(&root);
    }

    // #47: the note menu opens the folder picker and choosing a folder moves the note.
    #[test]
    fn note_menu_move_opens_folder_picker_and_moves_the_note() {
        let (root, mut rt) = nested_runtime("move-picker");
        rt.update(|s, _| s.open_note_menu("a.md"));
        rt.frame(0.0);
        assert!(rt.find("note-menu-move").is_some());

        rt.click("note-menu-move");
        rt.frame(0.0);
        assert!(rt.find("move-note-list").is_some());
        assert!(rt.find("move-dir-root").is_some(), "root is a target");
        assert!(rt.find("move-dir-归档").is_some(), "vault folders are listed");
        assert!(rt.find("move-dir-文件夹").is_some());

        rt.click("move-dir-归档");
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "归档/a.md");
        assert!(!rt.state.move_note_open, "picker closes after the move");
        assert!(rt.state.vault.as_ref().unwrap().notes.iter().any(|n| n.rel == "归档/a.md"));
        let _ = fs::remove_dir_all(&root);
    }

    // v0.3.8: 侧栏顶部的 vault 标题变成可点按钮，点开 Vault 切换弹窗。
    #[test]
    fn vault_header_button_opens_the_vault_switcher() {
        let (root, mut rt) = runtime("vault-header", false, None);
        assert!(rt.find("vault-switcher-button").is_some());
        assert!(rt.find("sidebar-more").is_some(), "the overflow menu sits on the first row");
        assert!(!rt.state.vault_switcher_open);
        rt.click("vault-switcher-button");
        rt.frame(0.0);
        assert!(rt.state.vault_switcher_open);
        assert!(rt.find("vault-switcher-dialog").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    // v0.5.0 Lane A: the `⋯` menu holds folder/collapse/sort/refresh and runs the same
    // state methods the old header buttons called.
    #[test]
    fn sidebar_more_menu_runs_actions_and_closes() {
        let (root, mut rt) = nested_runtime("more-menu");
        let before = rt.state.tree_sort;
        rt.click("sidebar-more");
        rt.frame(0.0);
        assert!(rt.state.sidebar_menu_open);
        assert!(rt.find("sidebar-menu-new-folder").is_some());
        assert!(rt.find("sidebar-menu-collapse").is_some());
        assert!(rt.find("sidebar-menu-sort").is_some());
        assert!(rt.find("sidebar-menu-refresh").is_some());

        rt.click("sidebar-menu-sort");
        rt.frame(0.0);
        assert_ne!(rt.state.tree_sort, before, "the menu item really reorders the tree");
        assert!(!rt.state.sidebar_menu_open, "the menu closes after an action");
        assert!(rt.find("sidebar-menu-sort").is_none());

        // Collapse from the menu folds the nested folder like the old button did.
        rt.click("sidebar-more");
        rt.frame(0.0);
        rt.click("sidebar-menu-collapse");
        rt.frame(0.0);
        assert!(rt.find("tree-note-文件夹/嵌套.md").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // v0.4.0: saved views from `.runenote/views.json` are listed read-only, clicking one
    // shows its matching notes, and 全部笔记 clears the filter again.
    #[test]
    fn saved_views_render_filter_and_clear() {
        let root =
            std::env::temp_dir().join(format!("runenote-sidebar-views-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(vault.join(".runenote")).unwrap();
        fs::write(vault.join("a.md"), "# A\n\n紫水晶\n").unwrap();
        fs::write(vault.join("b.md"), "# B\n").unwrap();
        fs::write(
            vault.join(".runenote/views.json"),
            r#"{"version":1,"views":[
                {"id":"amethyst","name":"紫水晶","query":"紫水晶"},
                {"id":"missing","name":"空视图","query":"绝对没有这个词"}
            ]}"#,
        )
        .unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("sidebar-views").is_some());
        assert!(rt.find("view-amethyst").is_some());
        assert!(rt.find("view-missing").is_some());
        assert!(rt.find("view-all").is_some());

        // A view with hits: results are listed and each row opens the note.
        rt.click("view-amethyst");
        rt.frame(0.0);
        assert_eq!(rt.state.active_view_id.as_deref(), Some("amethyst"));
        assert!(rt.find("view-result-0").is_some());
        assert!(rt.find("view-empty").is_none());
        rt.click("view-result-0");
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "a.md");

        // A view with no hits says so instead of showing an empty list.
        rt.click("view-missing");
        rt.frame(0.0);
        assert!(rt.find("view-empty").is_some());
        assert!(rt.find("view-result-0").is_none());

        // 全部笔记 drops the filter.
        rt.click("view-all");
        rt.frame(0.0);
        assert!(rt.state.active_view_id.is_none());
        assert!(rt.find("view-empty").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    fn key_text(t: &str) -> KeyEvent {
        KeyEvent { key: Key::Text(t.to_string()), mods: Mods::NONE }
    }

    fn key_enter() -> KeyEvent {
        KeyEvent { key: Key::Enter, mods: Mods::NONE }
    }

    // v0.5.2 views-ui lane: the sidebar form creates, validates, edits and deletes
    // saved views, works from the keyboard, and keeps views.json in sync.
    #[test]
    fn views_form_creates_edits_and_deletes_from_the_sidebar() {
        let (root, mut rt) = runtime("views-form", false, None);
        let vault_dir = rt.state.vault.as_ref().unwrap().root.clone();
        assert!(rt.find("sidebar-views").is_some(), "the section shows on an empty view set");
        assert!(rt.find("view-new").is_some());

        rt.click("view-new");
        rt.frame(0.0);
        assert!(rt.find("views-form").is_some());
        assert!(rt.find("views-form-name").is_some());
        assert!(rt.find("views-form-query").is_some());
        assert!(rt.find("views-form-folder").is_some());
        assert!(rt.find("views-form-tags").is_some());

        // Keyboard path: focus the name field, type, Enter submits the whole form.
        rt.click("views-form-name");
        rt.frame(0.0);
        rt.key(key_text("键盘视图"));
        rt.key(key_enter());
        rt.frame(0.0);
        assert!(!rt.state.views_form.open, "Enter submits the focused field's form");
        assert_eq!(rt.state.saved_views().len(), 1);
        let id = rt.state.saved_views()[0].id.clone();
        let id_key = format!("view-{id}");
        assert!(rt.find(&id_key).is_some());
        assert!(crate::views::ViewsStore::load(&vault_dir).unwrap().views().len() == 1);

        // Duplicate name: the form stays open and shows the error inline.
        rt.click("view-new");
        rt.frame(0.0);
        rt.click("views-form-name");
        rt.key(key_text("键盘视图"));
        rt.key(key_enter());
        rt.frame(0.0);
        assert!(rt.state.views_form.open);
        assert_eq!(element_text(&rt, "views-form-error"), "已有同名视图");
        assert_eq!(rt.state.saved_views().len(), 1);

        // Edit the existing view and save.
        rt.click(&format!("view-edit-{id}"));
        rt.frame(0.0);
        assert_eq!(rt.state.views_form.editing.as_deref(), Some(id.as_str()));
        rt.click("views-form-query");
        rt.key(key_text("a"));
        rt.click("views-form-save");
        rt.frame(0.0);
        assert!(!rt.state.views_form.open);
        let stored = crate::views::ViewsStore::load(&vault_dir).unwrap();
        assert_eq!(stored.views()[0].id, id, "editing keeps the id");
        assert_eq!(stored.views()[0].query, "a");

        // Delete is two-step and removes it from disk.
        rt.click(&format!("view-edit-{id}"));
        rt.frame(0.0);
        rt.click("views-form-delete");
        rt.frame(0.0);
        assert_eq!(rt.state.saved_views().len(), 1, "first press only arms");
        rt.click("views-form-delete");
        rt.frame(0.0);
        assert!(rt.state.saved_views().is_empty());
        assert!(rt.find("views-form").is_none());
        assert!(crate::views::ViewsStore::load(&vault_dir).unwrap().views().is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
