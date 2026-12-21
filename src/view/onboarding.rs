//! v0.5.1 first-run guide: a single-page overlay.
//!
//! AI already configured → one primary action 「让 AI 接管当前笔记」. Not configured yet →
//! the same page shows Base URL / API Key / Model with 「保存并让 AI 接管」. Always a
//! 「跳过」. Every state transition lives on `AppState` (`open_onboarding` /
//! `onboarding_save_ai` / `onboarding_start_takeover` / `finish_onboarding`), and the guide
//! only ever persists into `config.json`.

use rune::{El, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, TextInput};

use crate::state::AppState;

pub fn build_overlays(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.onboarding_open {
        return;
    }
    let body = if s.ai_chat_ready() {
        takeover_page(s, k)
    } else {
        ai_form_page(s, k)
    };
    Dialog::new("onboarding", "欢迎使用 RuneNote")
        .open(true)
        .width(540.0)
        .height(420.0)
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut AppState| s.finish_onboarding())
        .child(body)
        .footer(footer(s, k))
        .build(k, layer);
}

fn hint(k: &Kit, msg: &str) -> El {
    text(msg).font(k.ty.small).color(k.c.text_muted).wrap().wrap_anywhere()
}

fn field(k: &Kit, label: &str, input: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(input)
}

/// AI is ready: explain what one click does and let the button do it.
fn takeover_page(_s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("onboarding-body")
        .w_full()
        .gap(10.0)
        .child(hint(
            k,
            "笔记就是磁盘上的 Markdown 文件；AI 在右侧面板工作，改动前都会先给你看 diff。",
        ))
        .child(text("AI 已配置").font(k.ty.ui_medium).color(c.text_base))
        .child(hint(
            k,
            "点「让 AI 接管当前笔记」会打开右侧 AI 面板、附上当前笔记并预填提示词；\
             不会自动发送，也不会写任何文件。没有打开的笔记时会先打开欢迎/最近一篇。",
        ))
}

/// AI is not configured yet: the same page carries the three fields and an inline error.
fn ai_form_page(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let mut page = col()
        .key("onboarding-body")
        .w_full()
        .gap(8.0)
        .child(hint(
            k,
            "笔记就是磁盘上的 Markdown 文件；AI 在右侧面板工作，改动前都会先给你看 diff。",
        ))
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
        ))
        .child(field(
            k,
            "API Key",
            TextInput::new(&s.onboarding_ai_key)
                .width(None)
                .secure()
                .placeholder("sk-…（本地网关可空）")
                .on_edit(|s: &mut AppState| &mut s.onboarding_ai_key)
                .build(k)
                .key("onboarding-ai-key"),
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
        ));
    if let Some(error) = &s.onboarding_ai_error {
        page = page.child(
            text(error.clone())
                .font(k.ty.small)
                .color(c.text_accent)
                .wrap()
                .wrap_anywhere()
                .key("onboarding-ai-error"),
        );
    }
    page
}

fn footer(s: &AppState, k: &Kit) -> El {
    let f = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            Button::new("跳过")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.finish_onboarding())
                .build(k)
                .key("onboarding-skip"),
        )
        .child(spacer());
    if s.ai_chat_ready() {
        f.child(
            Button::new("让 AI 接管当前笔记")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.onboarding_start_takeover())
                .build(k)
                .key("onboarding-start-ai"),
        )
    } else {
        f.child(
            Button::new("保存并让 AI 接管")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut AppState| s.onboarding_save_ai())
                .build(k)
                .key("onboarding-ai-save"),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use rune::{Env, Runtime};

    use crate::state::{AppState, Config};

    fn runtime(name: &str) -> (PathBuf, Runtime<AppState>) {
        runtime_with(name, Config::default(), true)
    }

    fn runtime_with(name: &str, config: Config, seed_note: bool) -> (PathBuf, Runtime<AppState>) {
        let root =
            std::env::temp_dir().join(format!("runenote-onboarding-view-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        if seed_note {
            fs::write(vault.join("a.md"), "# A\n").unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        crate::state::save_config(&app_dir, &config).unwrap();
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

    /// Unconfigured AI = no base URL and no model (a key alone is not enough).
    fn unconfigured() -> Config {
        let mut config = Config::default();
        config.ai.base_url = String::new();
        config.ai.model = String::new();
        config
    }

    #[test]
    fn single_page_with_ai_configured_only_offers_takeover_and_skip() {
        let (root, mut rt) = runtime("ready");
        let vault = rt.state.vault.as_ref().unwrap().root.clone();
        let before = vault_files(&vault);
        for gone in ["onboarding-vault", "onboarding-steps", "onboarding-ai-base"] {
            assert!(rt.find(gone).is_none(), "no three-step UI: {gone}");
        }
        assert!(rt.find("onboarding-start-ai").is_some());
        assert!(rt.find("onboarding-skip").is_some());

        rt.click("onboarding-start-ai");
        rt.frame(0.0);
        assert!(!rt.state.onboarding_open, "the guide closes after a real takeover");
        assert!(rt.state.config.onboarding_done);
        assert!(crate::state::load_config(&rt.state.app_dir).onboarding_done);
        assert_eq!(rt.state.right_tab, crate::state::RightTab::Ai);
        assert!(rt.state.ai.include_note);
        assert_eq!(rt.state.ai.input.text, crate::state::AI_TAKEOVER_PROMPT);
        assert!(rt.state.ai.input.focused, "the input is focused");
        assert!(rt.state.ai.messages.is_empty(), "nothing is sent");
        assert!(rt.state.ai_pending.is_none());
        assert_eq!(vault_files(&vault), before, "the vault is untouched");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skip_marks_done_and_never_writes_the_vault() {
        let (root, mut rt) = runtime("skip");
        let vault = rt.state.vault.as_ref().unwrap().root.clone();
        let before = vault_files(&vault);
        rt.click("onboarding-skip");
        rt.frame(0.0);
        assert!(!rt.state.onboarding_open);
        assert!(rt.state.config.onboarding_done);
        assert_eq!(vault_files(&vault), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unconfigured_page_shows_the_form_and_empty_save_keeps_it_open_with_an_error() {
        let (root, mut rt) = runtime_with("form-error", unconfigured(), true);
        for key in [
            "onboarding-ai-base",
            "onboarding-ai-key",
            "onboarding-ai-model",
            "onboarding-ai-save",
            "onboarding-skip",
        ] {
            assert!(rt.find(key).is_some(), "single page renders {key}");
        }
        assert!(rt.find("onboarding-start-ai").is_none(), "no takeover CTA before AI is ready");
        rt.click("onboarding-ai-save");
        rt.frame(0.0);
        assert!(rt.find("onboarding-ai-error").is_some(), "inline error is shown");
        assert!(rt.state.onboarding_open, "the guide stays open");
        assert!(!rt.state.config.onboarding_done);
        assert_eq!(rt.state.config.ai.base_url, "", "config is not written");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unconfigured_form_saves_base_and_model_then_takes_over() {
        let (root, mut rt) = runtime_with("form-save", unconfigured(), true);
        rt.update(|s, _| {
            s.onboarding_ai_base = rune::TextEdit::new("http://127.0.0.1:3435/v1");
            s.onboarding_ai_key = rune::TextEdit::new("");
            s.onboarding_ai_model = rune::TextEdit::new("chat-model");
        });
        rt.frame(0.0);
        rt.click("onboarding-ai-save");
        rt.frame(0.0);
        assert_eq!(rt.state.config.ai.model, "chat-model");
        assert_eq!(crate::state::load_config(&rt.state.app_dir).ai.model, "chat-model");
        assert!(!rt.state.onboarding_open);
        assert!(rt.state.config.onboarding_done);
        assert_eq!(rt.state.right_tab, crate::state::RightTab::Ai);
        assert!(rt.state.ai.include_note);
        assert_eq!(rt.state.ai.input.text, crate::state::AI_TAKEOVER_PROMPT);
        assert!(rt.state.ai.messages.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn takeover_opens_the_welcome_note_when_no_tab_is_open() {
        let (root, mut rt) = runtime("reopen");
        let vault = rt.state.vault.as_ref().unwrap().root.clone();
        fs::write(vault.join("欢迎.md"), "# 欢迎\n").unwrap();
        rt.update(|s, _| {
            s.refresh_vault();
            s.tabs.clear();
            s.active_tab = None;
            s.config.last_note = None;
        });
        rt.frame(0.0);
        rt.click("onboarding-start-ai");
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab().map(|t| t.note_path.as_str()), Some("欢迎.md"));
        assert!(!rt.state.onboarding_open);
        assert_eq!(rt.state.ai.input.text, crate::state::AI_TAKEOVER_PROMPT);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn takeover_creates_a_welcome_note_in_an_empty_vault() {
        let (root, mut rt) = runtime_with("create-welcome", Config::default(), false);
        let vault = rt.state.vault.as_ref().unwrap().root.clone();
        assert!(rt.state.active_tab.is_none(), "an empty vault has nothing open");
        rt.click("onboarding-start-ai");
        rt.frame(0.0);
        assert!(vault.join("欢迎.md").is_file(), "an empty vault gets a welcome note");
        assert_eq!(rt.state.active_tab().map(|t| t.note_path.as_str()), Some("欢迎.md"));
        assert!(!rt.state.onboarding_open);
        let _ = fs::remove_dir_all(&root);
    }
}
