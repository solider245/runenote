//! v0.5.0 first-run guide: a three-step overlay (Vault → AI → 开始).
//!
//! Everything here is pure UI: the state transitions live on `AppState`
//! (`open_onboarding` / `onboarding_next` / `onboarding_save_ai` / `finish_onboarding`
//! / `begin_ai_takeover`), and the guide only ever persists into `config.json`.

use rune::{El, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, TextInput};

use crate::state::{AppState, ONBOARDING_LAST_STEP};

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.onboarding_open {
        return;
    }
    let step = s.onboarding_step.min(ONBOARDING_LAST_STEP);
    let body = col()
        .key("onboarding-body")
        .w_full()
        .gap(10.0)
        .child(step_indicator(k, step))
        .child(match step {
            0 => vault_step(s, k),
            1 => ai_step(s, k),
            _ => start_step(s, k),
        });
    let footer = footer(s, k, step);
    Dialog::new("onboarding", "欢迎使用 RuneNote")
        .open(true)
        .width(540.0)
        .height(440.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| s.finish_onboarding())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

/// The three step chips at the top of every page.
fn step_indicator(k: &Kit, step: u8) -> El {
    let c = &k.c;
    let labels = ["1 · Vault", "2 · AI", "3 · 开始"];
    let mut r = row().key("onboarding-steps").w_full().gap(6.0).items_center();
    for (i, label) in labels.iter().enumerate() {
        let i = i as u8;
        let active = i == step;
        let past = i < step;
        r = r.child(
            row()
                .key(format!("onboarding-step-{i}"))
                .px(8.0)
                .py(3.0)
                .radius(10.0)
                .fill(if active { c.layer_03 } else { c.layer_01 })
                .child(
                    text(*label)
                        .font(if active { k.ty.ui_medium } else { k.ty.small })
                        .color(if active {
                            c.text_base
                        } else if past {
                            c.text_accent
                        } else {
                            c.text_faint
                        }),
                ),
        );
        if i < 2 {
            r = r.child(text("›").font(k.ty.small).color(c.text_faint));
        }
    }
    r
}

fn hint(k: &Kit, msg: &str) -> El {
    text(msg).font(k.ty.small).color(k.c.text_muted).wrap().wrap_anywhere()
}

fn field(k: &Kit, label: &str, input: El, help: Option<&str>) -> El {
    let mut c = col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(input);
    if let Some(help) = help {
        c = c.child(text(help).font(k.ty.small).color(k.c.text_faint).wrap().wrap_anywhere());
    }
    c
}

/// Step 1: confirm the vault (path, note count, scan state) or switch to another one.
fn vault_step(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let path = s
        .vault
        .as_ref()
        .map(|v| v.root.to_string_lossy().to_string())
        .or_else(|| s.vault_pending.as_ref().map(|p| p.to_string_lossy().to_string()))
        .unwrap_or_else(|| "(未打开)".into());
    let notes = s.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
    let status = if s.vault.is_none() && s.vault_pending.is_some() {
        "准备扫描…".to_string()
    } else if s.scan_session.is_some() {
        "扫描中…".to_string()
    } else if let Some(summary) = s.last_scan {
        format!("已扫描 {} 条 · {} ms", summary.notes, summary.ms)
    } else {
        "就绪".to_string()
    };
    col()
        .key("onboarding-vault")
        .w_full()
        .gap(10.0)
        .child(text("先确认笔记库").font(k.ty.ui_medium).color(c.text_base))
        .child(hint(
            k,
            "RuneNote 直接读写你的 Markdown 文件夹。不需要导入，也不会改文件格式。",
        ))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .fill(c.layer_02)
                .child(
                    text(path)
                        .font(k.ty.ui)
                        .color(c.text_base)
                        .wrap()
                        .wrap_anywhere()
                        .key("onboarding-vault-path"),
                )
                .child(
                    text(format!("{notes} 篇笔记 · {status}"))
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .key("onboarding-vault-status"),
                ),
        )
        .child(
            Button::new("切换 / 打开其他 Vault…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.open_vault_switcher())
                .build(k)
                .key("onboarding-vault-switch"),
        )
}

/// Step 2: the AI form (seeded from `config.ai`, saved only on 「保存并下一步」).
fn ai_step(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut page = col()
        .key("onboarding-ai")
        .w_full()
        .gap(8.0)
        .child(text("配置 AI（可跳过）").font(k.ty.ui_medium).color(c.text_base))
        .child(hint(
            k,
            "OpenAI 兼容接口：地址、Key、模型。只保存在本机 config.json；Key 界面掩码、日志不输出。",
        ))
        .child(field(
            k,
            "Base URL",
            TextInput::new(&s.onboarding_ai_base)
                .width(None)
                .placeholder("https://api.openai.com/v1")
                .on_edit(|s: &mut AppState| &mut s.onboarding_ai_base)
                .build(k)
                .key("onboarding-ai-base"),
            None,
        ))
        .child(field(
            k,
            "API Key",
            TextInput::new(&s.onboarding_ai_key)
                .width(None)
                .secure()
                .placeholder("sk-…")
                .on_edit(|s: &mut AppState| &mut s.onboarding_ai_key)
                .build(k)
                .key("onboarding-ai-key"),
            None,
        ))
        .child(field(
            k,
            "模型",
            TextInput::new(&s.onboarding_ai_model)
                .width(None)
                .placeholder("gpt-4o-mini")
                .on_edit(|s: &mut AppState| &mut s.onboarding_ai_model)
                .build(k)
                .key("onboarding-ai-model"),
            None,
        ));
    if let Some(result) = &s.ai_test_result {
        page = page.child(
            text(result.clone())
                .font(k.ty.small)
                .color(c.text_muted)
                .wrap()
                .wrap_anywhere()
                .key("onboarding-ai-test-result"),
        );
    }
    page.child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(
                Button::new("测试连接")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.onboarding_test_ai())
                    .build(k)
                    .key("onboarding-ai-test"),
            )
            .child(spacer())
            .child(
                Button::new("稍后配置")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut AppState| s.onboarding_skip_ai())
                    .build(k)
                    .key("onboarding-ai-later"),
            )
    )
}

/// One clickable action card on step 3.
fn action_card(
    k: &Kit,
    key: &str,
    title: &str,
    desc: &str,
    enabled: bool,
    press: fn(&mut AppState),
) -> El {
    let c = &k.c;
    let mut button = Button::new(title)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .disabled(!enabled)
        .on_press(press)
        .build(k)
        .key(key);
    button = button.child(
        text(desc)
            .font(k.ty.small)
            .color(if enabled { c.text_muted } else { c.text_faint }),
    );
    button
}

/// Step 3: pick what to do first. The AI takeover card is disabled until AI is configured.
fn start_step(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let ai_ready = s.ai_chat_ready();
    let has_note = s.active_tab.is_some();
    col()
        .key("onboarding-start")
        .w_full()
        .gap(8.0)
        .child(text("开始").font(k.ty.ui_medium).color(c.text_base))
        .child(hint(k, "随时可以从命令面板（⌘K）搜「首次引导」重新打开。"))
        .child(action_card(
            k,
            "onboarding-start-note",
            "写一篇笔记",
            "新建一篇空白笔记并进入编辑",
            true,
            |s| s.onboarding_start_note(),
        ))
        .child(action_card(
            k,
            "onboarding-start-clipboard",
            "从剪贴板新建",
            "把剪贴板内容变成一篇新笔记",
            true,
            |s| s.onboarding_start_clipboard(),
        ))
        .child(action_card(
            k,
            "onboarding-start-ai",
            "让 AI 接管当前笔记",
            if !ai_ready {
                "先在设置 → AI 配置地址与模型"
            } else if !has_note {
                "先打开一篇笔记"
            } else {
                "打开 AI 面板、附上当前笔记并预填提示词（不会自动发送）"
            },
            ai_ready && has_note,
            |s| s.onboarding_start_takeover(),
        ))
}

fn footer(_s: &AppState, k: &Kit, step: u8) -> El {
    let mut f = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            Button::new("跳过引导")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.finish_onboarding())
                .build(k)
                .key("onboarding-skip"),
        )
        .child(spacer());
    if step > 0 {
        f = f.child(
            Button::new("上一步")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.onboarding_back())
                .build(k)
                .key("onboarding-back"),
        );
    }
    f = match step {
        0 => f.child(
            Button::new("下一步")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.onboarding_next())
                .build(k)
                .key("onboarding-next"),
        ),
        1 => f.child(
            Button::new("保存并下一步")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.onboarding_save_ai())
                .build(k)
                .key("onboarding-ai-save"),
        ),
        _ => f.child(
            Button::new("先逛逛")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.finish_onboarding())
                .build(k)
                .key("onboarding-finish"),
        ),
    };
    f
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Runtime};

    use crate::state::{AppState, Config};

    fn runtime(name: &str) -> (PathBuf, Runtime<AppState>) {
        let root =
            std::env::temp_dir().join(format!("runenote-onboarding-view-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &Config::default()).unwrap();
        let mut state = AppState::setup(app_dir, Some(vault));
        // Only the real GUI startup path auto-opens the guide; render tests ask for it.
        state.open_onboarding();
        let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        (root, rt)
    }

    fn vault_files(root: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn guide_walks_three_steps_and_skip_closes_it() {
        let (root, mut rt) = runtime("walk");
        assert!(rt.find("onboarding-vault").is_some(), "the guide opens first");
        rt.click("onboarding-next");
        rt.frame(0.0);
        for key in [
            "onboarding-ai-base",
            "onboarding-ai-key",
            "onboarding-ai-model",
            "onboarding-ai-save",
            "onboarding-skip",
        ] {
            assert!(rt.find(key).is_some(), "step 2 renders {key}");
        }
        rt.click("onboarding-ai-save");
        rt.frame(0.0);
        assert_eq!(rt.state.onboarding_step, 2);
        for key in [
            "onboarding-start-note",
            "onboarding-start-clipboard",
            "onboarding-start-ai",
            "onboarding-finish",
        ] {
            assert!(rt.find(key).is_some(), "step 3 renders {key}");
        }
        rt.click("onboarding-skip");
        rt.frame(0.0);
        assert!(rt.find("onboarding-vault").is_none(), "skip closes the guide");
        assert!(rt.state.config.onboarding_done);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ai_form_is_saved_from_the_view_and_never_writes_the_vault() {
        let (root, mut rt) = runtime("save-ai");
        let vault = rt.state.vault.as_ref().unwrap().root.clone();
        let before = vault_files(&vault);
        rt.update(|s, _| {
            s.onboarding_step = 1;
            s.onboarding_ai_base = rune::TextEdit::new("http://127.0.0.1:3435/v1");
            s.onboarding_ai_key = rune::TextEdit::new("sk-x");
            s.onboarding_ai_model = rune::TextEdit::new("m1");
        });
        rt.frame(0.0);
        rt.click("onboarding-ai-save");
        rt.frame(0.0);
        assert_eq!(rt.state.config.ai.model, "m1");
        assert_eq!(crate::state::load_config(&rt.state.app_dir).ai.model, "m1");
        assert_eq!(vault_files(&vault), before, "config.json only, never the vault");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn start_note_action_creates_a_note_and_closes_the_guide() {
        let (root, mut rt) = runtime("start-note");
        rt.update(|s, _| s.onboarding_step = 2);
        rt.frame(0.0);
        rt.click("onboarding-start-note");
        rt.frame(0.0);
        assert!(rt.find("onboarding-vault").is_none());
        assert!(rt.state.config.onboarding_done);
        assert!(rt.state.active_tab.is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn takeover_card_prefills_the_ai_box_and_closes_the_guide() {
        let (root, mut rt) = runtime("takeover");
        rt.update(|s, _| {
            s.config.ai.base_url = "http://127.0.0.1:3435/v1".into();
            s.config.ai.model = "chat-model".into();
            s.onboarding_step = 2;
            s.open_note("a.md");
        });
        rt.frame(0.0);
        rt.click("onboarding-start-ai");
        rt.frame(0.0);
        assert!(!rt.state.onboarding_open, "the guide closes after a real takeover");
        assert!(rt.state.config.onboarding_done);
        assert_eq!(rt.state.right_tab, crate::state::RightTab::Ai);
        assert!(rt.state.ai.include_note);
        assert_eq!(rt.state.ai.input.text, crate::state::AI_TAKEOVER_PROMPT);
        assert!(rt.state.ai.messages.is_empty(), "nothing is sent");
        let _ = fs::remove_dir_all(&root);
    }
}
