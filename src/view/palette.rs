//! Command palette (⌘K / ⌘P) and quick switcher (⌘O) overlays.

use std::borrow::Cow;

use rune::{El, TextEdit, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, TextInput};

use crate::state::{AppState, filtered_commands};

/// One palette command: `(id, label, shortcut)`.
type CommandEntry = (&'static str, &'static str, &'static str);

// Test-only call counters: prove the overlays do no work while closed.
#[cfg(test)]
thread_local! {
    static PALETTE_ENTRIES_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static QUICK_MATCHES_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Palette rows for `query`. An empty query borrows the static command table
/// instead of allocating a copy (and never lowercases); a typed query filters.
fn palette_entries(query: &str) -> Cow<'static, [CommandEntry]> {
    #[cfg(test)]
    PALETTE_ENTRIES_CALLS.with(|c| c.set(c.get() + 1));
    let q = query.trim();
    if q.is_empty() {
        Cow::Borrowed(crate::state::COMMANDS)
    } else {
        Cow::Owned(filtered_commands(q))
    }
}

/// ⌘O candidates, kept behind one function so tests can count calls.
fn quick_matches(s: &AppState) -> Vec<crate::vault::NoteMeta> {
    #[cfg(test)]
    QUICK_MATCHES_CALLS.with(|c| c.set(c.get() + 1));
    s.quick_open_matches()
}

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    palette_dialog(s, k, layer);
    quick_dialog(s, k, layer);
    keys_help_dialog(s, k, layer);
    vault_switcher_dialog(s, k, layer);
}

/// v0.3.8: Vault 切换弹窗（Obsidian 式多仓库列表）。列出当前 vault + `recent_vaults`
/// （去重、当前在最前并标「当前」），每项两行（目录名 + 完整路径）；点当前项只关弹窗，
/// 点其他项调用 [`AppState::switch_vault`] 并 toast 结果；底部「打开其他 Vault…」把
/// `vault_picker_pending` 交给 `app::poll` 弹系统文件夹选择器。
fn vault_switcher_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    use rune_kit::{Button, ButtonVariant, ControlSize, Dialog};
    if !s.vault_switcher_open {
        return;
    }
    let c = &k.c;
    let current = s.vault.as_ref().map(|v| crate::state::vault_path_key(&v.root));
    let mut entries: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    // 当前 vault 永远排在第一位（即使 recent_vaults 里还没有它）。
    if let Some(cur) = &current {
        if seen.insert(cur.clone()) {
            entries.push(cur.clone());
        }
    }
    for stored in &s.config.recent_vaults {
        let key = crate::state::vault_path_key(std::path::Path::new(stored));
        if !key.is_empty() && seen.insert(key.clone()) {
            entries.push(key);
        }
    }
    let mut list = col().key("vault-switcher-list").w_full().gap(4.0);
    if entries.is_empty() {
        list = list.child(
            text("还没有打开过其他 Vault").font(k.ty.small).color(c.text_muted).px(8.0).py(6.0),
        );
    }
    for (i, entry) in entries.iter().enumerate() {
        let name = std::path::Path::new(entry)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| entry.clone());
        let is_current = current.as_deref() == Some(entry.as_str());
        let target = entry.clone();
        let target_name = name.clone();
        let mut title = row().w_full().gap(6.0).items_center().child(
            text(name).font(k.ty.ui).color(c.text_base).key(format!("vault-item-name-{i}")),
        );
        if is_current {
            title = title.child(
                text("当前").font(k.ty.small).color(c.text_accent).key(format!("vault-item-current-{i}")),
            );
        }
        list = list.child(
            col()
                .key(format!("vault-item-{i}"))
                .role("button")
                .w_full()
                .gap(2.0)
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .hover(c.hover)
                .on_press(move |s: &mut AppState| {
                    if is_current {
                        s.close_vault_switcher();
                        return;
                    }
                    match s.switch_vault(std::path::Path::new(&target)) {
                        Ok(()) => s.set_toast(format!("已切换到 Vault: {target_name}")),
                        Err(e) => s.set_toast(format!("切换 Vault 失败: {e}")),
                    }
                })
                .child(title)
                .child(
                    text(entry)
                        .font(k.ty.small)
                        .color(c.text_faint)
                        .wrap()
                        .wrap_anywhere()
                        .key(format!("vault-item-path-{i}")),
                ),
        );
    }
    let body = col()
        .w_full()
        .gap(8.0)
        .child(list)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new("打开其他 Vault…")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.start_vault_picker())
                        .build(k)
                        .key("vault-add-folder"),
                )
                .child(
                    Button::new("取消")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut AppState| s.close_vault_switcher())
                        .build(k)
                        .key("vault-switcher-cancel"),
                ),
        );
    Dialog::new("vault-switcher", "切换 Vault")
        .open(s.vault_switcher_open)
        .width(460.0)
        .height(420.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| s.close_vault_switcher())
        .child(body)
        .build(k, layer);
}

/// Shortcut cheat sheet (#83), opened with ⌘/ or the `keys-help` palette entry.
fn keys_help_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.keys_help_open {
        return;
    }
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
    if !s.palette_open {
        return;
    }
    let c = &k.c;
    let filtered = palette_entries(&s.palette_query.text);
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
        // v0.4.0 layout commands: always visible so the three presets are discoverable
        // without adding shortcuts that would fight ⌘1/2/3.
        .child(layout_commands(s, k))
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

/// The three built-in layout switches as palette buttons. The active one is outlined
/// with a check; pressing switches immediately (`AppState::set_layout` persists it).
fn layout_commands(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut line = row()
        .key("palette-layouts")
        .w_full()
        .gap(4.0)
        .items_center()
        .child(text("布局").font(k.ty.small).color(c.text_faint));
    for (name, label) in [
        ("workbench", "默认 · 阅读工作台"),
        ("reading", "沉浸阅读"),
        ("studio", "创作 · AI 工作台"),
    ] {
        let active = s.active_layout_name() == name;
        line = line.child(
            Button::new(if active { format!("✓ {label}") } else { label.to_string() })
                .variant(if active { ButtonVariant::Outline } else { ButtonVariant::Ghost })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut AppState| {
                    // Keep unsaved editor text when the center mode changes.
                    s.flush_editor_to_tab();
                    s.set_layout(name);
                    s.palette_open = false;
                })
                .build(k)
                .key(format!("palette-layout-{name}")),
        );
    }
    line
}

pub fn run_selected_command(s: &mut AppState) {
    let filtered = palette_entries(&s.palette_query.text);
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
    if !s.quick_open {
        return;
    }
    let c = &k.c;
    let notes = quick_matches(s);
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
    let notes = s.quick_open_matches();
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

#[cfg(test)]
mod tests {
    //! v0.3.8 vault switcher: the list, the current marker, switching and the folder picker.

    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::state::{AppState, Config, vault_path_key};

    /// Two vaults: `vault` is open, `other` was used before (`recent_vaults`).
    fn runtime(name: &str) -> (PathBuf, PathBuf, Runtime<AppState>) {
        let root =
            std::env::temp_dir().join(format!("runenote-vault-switcher-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# A\n").unwrap();
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("欢迎.md"), "# 欢迎\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut cfg = Config::default();
        cfg.recent_vaults = vec![vault_path_key(&other)];
        crate::state::save_config(&app_dir, &cfg).unwrap();
        // `setup` opens `vault` and puts it in front of `other` in the recent list.
        let state = AppState::setup(app_dir, Some(vault));
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        (root, other, rt)
    }

    fn element_text(rt: &Runtime<AppState>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    fn palette_calls() -> usize {
        super::PALETTE_ENTRIES_CALLS.with(|c| c.get())
    }

    fn quick_calls() -> usize {
        super::QUICK_MATCHES_CALLS.with(|c| c.get())
    }

    /// The three overlays do no content work while closed, and only the open one
    /// does it (P1-4).
    #[test]
    fn closed_overlays_do_not_build_their_content() {
        let (root, _other, mut rt) = runtime("overlays-closed");
        super::PALETTE_ENTRIES_CALLS.with(|c| c.set(0));
        super::QUICK_MATCHES_CALLS.with(|c| c.set(0));

        rt.frame(0.0);
        assert_eq!(palette_calls(), 0, "closed palette builds no command list");
        assert_eq!(quick_calls(), 0, "closed quick switcher does not match notes");
        assert!(rt.find("palette-input").is_none());
        assert!(rt.find("quick-input").is_none());
        assert!(rt.find("keys-help-list").is_none());

        rt.update(|s, _| s.palette_open = true);
        rt.frame(0.0);
        assert!(palette_calls() > 0, "the open palette builds its list");
        assert_eq!(quick_calls(), 0, "quick stays closed");
        assert!(rt.find("palette-input").is_some());
        let palette_after_open = palette_calls();

        rt.update(|s, _| {
            s.palette_open = false;
            s.quick_open = true;
        });
        rt.frame(0.0);
        assert!(quick_calls() > 0, "the open quick switcher matches notes");
        assert_eq!(palette_calls(), palette_after_open, "the closed palette is not rebuilt");
        assert!(rt.find("quick-input").is_some());

        rt.update(|s, _| {
            s.quick_open = false;
            s.keys_help_open = true;
        });
        rt.frame(0.0);
        assert!(rt.find("keys-help-list").is_some());
        assert!(rt.find("quick-input").is_none());

        rt.update(|s, _| s.keys_help_open = false);
        rt.frame(0.0);
        assert!(rt.find("keys-help-list").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// Empty queries borrow the static command table instead of allocating a copy (P1-4).
    #[test]
    fn empty_palette_query_borrows_the_command_table() {
        let empty = super::palette_entries("   ");
        assert!(matches!(empty, std::borrow::Cow::Borrowed(_)));
        assert_eq!(empty.len(), crate::state::COMMANDS.len());

        let typed = super::palette_entries("vault");
        assert!(matches!(typed, std::borrow::Cow::Owned(_)));
    }

    #[test]
    fn switcher_lists_recent_vaults_marks_the_current_one_and_switches() {
        let (root, other, mut rt) = runtime("list");
        rt.update(|s, _| s.open_vault_switcher());
        rt.frame(0.0);
        assert!(rt.find("vault-switcher-dialog").is_some());
        assert!(rt.find("vault-item-0").is_some());
        assert!(rt.find("vault-item-1").is_some());
        // 当前 vault 在最前并带「当前」标记，只有它带。
        assert_eq!(element_text(&rt, "vault-item-current-0"), "当前");
        assert!(rt.find("vault-item-current-1").is_none());
        // 两行：目录名 + 完整路径。
        assert_eq!(element_text(&rt, "vault-item-name-0"), "vault");
        assert_eq!(element_text(&rt, "vault-item-name-1"), "other");
        assert_eq!(element_text(&rt, "vault-item-path-1"), other.to_string_lossy());

        // 点另一个 vault：切过去、弹窗关闭、toast 成功、打开新 vault 的欢迎笔记。
        rt.click("vault-item-1");
        rt.frame(0.0);
        assert_eq!(rt.state.vault.as_ref().unwrap().root, other);
        assert!(!rt.state.vault_switcher_open, "the dialog closes after a switch");
        assert!(rt.find("vault-switcher-dialog").is_none());
        assert!(rt.state.toast.as_deref().unwrap_or("").contains("已切换"), "{:?}", rt.state.toast);
        assert_eq!(rt.state.active_tab().unwrap().note_path, "欢迎.md");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clicking_the_current_vault_only_closes_the_dialog() {
        let (root, _other, mut rt) = runtime("current");
        let before = rt.state.vault.as_ref().unwrap().root.clone();
        rt.update(|s, _| s.open_vault_switcher());
        rt.frame(0.0);
        rt.click("vault-item-0");
        rt.frame(0.0);
        assert!(!rt.state.vault_switcher_open);
        assert_eq!(rt.state.vault.as_ref().unwrap().root, before, "no switch happened");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cancel_button_closes_the_switcher() {
        let (root, _other, mut rt) = runtime("cancel");
        rt.update(|s, _| s.open_vault_switcher());
        rt.frame(0.0);
        assert!(rt.find("vault-switcher-cancel").is_some());
        rt.click("vault-switcher-cancel");
        rt.frame(0.0);
        assert!(!rt.state.vault_switcher_open);
        assert!(rt.find("vault-switcher-dialog").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn add_folder_arms_the_picker_and_poll_switches_to_the_chosen_folder() {
        let (root, other, mut rt) = runtime("picker");
        rt.update(|s, _| s.open_vault_switcher());
        rt.frame(0.0);

        // 按钮只做两件事：关弹窗 + 置 pending（`tx.open_folder` 由 `app::poll` 异步发起）。
        rt.update(|s, _| {
            assert!(s.vault_switcher_open);
            s.start_vault_picker();
            assert!(s.vault_picker_pending, "the folder picker is armed");
            assert!(!s.vault_switcher_open, "the dialog closes first");
        });

        // 真实点击路径：press → 下一帧 poll 调 `tx.open_folder` → 选中的目录切过去。
        rt.update(|s, _| s.open_vault_switcher());
        rt.frame(0.0);
        rt.click("vault-add-folder");
        assert!(rt.find("vault-switcher-dialog").is_none(), "the dialog is gone");
        assert!(!rt.state.vault_picker_pending, "poll consumed the pending flag");
        let (kind, opts) = rt.file_dialog().expect("a folder dialog is requested");
        assert_eq!(kind, rune::FileDialogKind::Folder);
        assert_eq!(opts.title, crate::state::VAULT_PICKER_TITLE);
        rt.resolve_file_dialog(Some(other.clone())).unwrap();
        rt.frame(0.0);
        assert_eq!(rt.state.vault.as_ref().unwrap().root, other, "the chosen folder opens");
        assert_eq!(rt.state.config.vault_path.as_deref(), Some(other.to_string_lossy().as_ref()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelling_the_picker_keeps_the_current_vault() {
        let (root, _other, mut rt) = runtime("picker-cancel");
        let before = rt.state.vault.as_ref().unwrap().root.clone();
        rt.update(|s, _| s.start_vault_picker());
        rt.frame(0.0);
        assert!(rt.file_dialog().is_some(), "the picker was requested");
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.0);
        assert_eq!(rt.state.vault.as_ref().unwrap().root, before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cmd_shift_o_opens_the_switcher_and_plain_cmd_o_keeps_quick_open() {
        let (root, _other, mut rt) = runtime("shortcut");
        rt.key(KeyEvent { key: Key::Command('o'), mods: Mods { shift: true, ..Mods::CMD } });
        rt.frame(0.0);
        assert!(rt.state.vault_switcher_open, "⌘⇧O opens the vault switcher");
        assert!(!rt.state.quick_open, "⌘⇧O must not fall through to plain ⌘O");
        assert!(rt.find("vault-switcher-dialog").is_some());

        // Esc closes it, and plain ⌘O still opens the quick switcher.
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::NONE });
        rt.frame(0.0);
        assert!(!rt.state.vault_switcher_open);
        rt.key(KeyEvent { key: Key::Command('o'), mods: Mods::CMD });
        rt.frame(0.0);
        assert!(rt.state.quick_open, "plain ⌘O stays the quick switcher");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_recent_list_still_offers_opening_another_vault() {
        let (root, _other, mut rt) = runtime("empty");
        rt.update(|s, _| {
            s.vault = None;
            s.tabs.clear();
            s.active_tab = None;
            s.editor_tab = None;
            s.config.recent_vaults.clear();
            s.open_vault_switcher();
        });
        rt.frame(0.0);
        assert!(rt.find("vault-switcher-dialog").is_some());
        assert!(rt.find("vault-item-0").is_none(), "no entries yet");
        assert!(rt.find("vault-add-folder").is_some(), "adding a vault is always offered");
        assert!(rt.find("vault-switcher-cancel").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    // v0.5.0: every settings section has a palette command and they filter normally.
    #[test]
    fn settings_commands_are_listed_and_filterable() {
        let ids = [
            "settings-general",
            "settings-ai",
            "settings-sync",
            "settings-notify",
            "settings-git",
            "settings-plugins",
            "settings-about",
        ];
        let all = super::palette_entries("");
        for id in ids {
            assert!(all.iter().any(|(cmd, _, _)| *cmd == id), "missing {id} in the palette table");
        }
        let filtered = super::palette_entries("设置");
        for id in ids {
            assert!(
                filtered.iter().any(|(cmd, _, _)| *cmd == id),
                "{id} should match 设置"
            );
        }
    }
}
