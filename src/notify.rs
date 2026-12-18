//! Telegram notifications via Bot API `sendMessage`.

use crate::state::NotifyConfig;

pub const TELEGRAM_MAX_CHARS: usize = 3900;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyEvent {
    SyncComplete,
    SyncFailed,
    AiError,
}

/// Truncate text over 3900 characters (Unicode scalar values), appending a marker.
pub fn truncate_telegram(text: &str) -> String {
    let count = text.chars().count();
    if count <= TELEGRAM_MAX_CHARS {
        return text.to_string();
    }
    let mut out: String = text.chars().take(TELEGRAM_MAX_CHARS).collect();
    out.push_str("…（已截断）");
    out
}

pub fn should_notify(cfg: &NotifyConfig, event: NotifyEvent) -> bool {
    if !cfg.ready() {
        return false;
    }
    match event {
        NotifyEvent::SyncComplete => cfg.on_sync,
        NotifyEvent::SyncFailed => cfg.on_sync_fail,
        NotifyEvent::AiError => cfg.on_ai_error,
    }
}

pub fn send_body(chat_id: &str, text: &str) -> serde_json::Value {
    serde_json::json!({ "chat_id": chat_id, "text": text })
}

pub fn send_message(api_base: &str, token: &str, chat_id: &str, text: &str) -> Result<(), String> {
    if token.trim().is_empty() || chat_id.trim().is_empty() {
        return Err("Telegram 未配置 token 或 chat id".into());
    }
    let url = format!("{}/bot{}/sendMessage", api_base.trim_end_matches('/'), token.trim());
    let body = send_body(chat_id.trim(), text).to_string();
    let resp = ureq::post(&url)
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|e| format!("Telegram 请求失败: {e}"))?;
    let status = resp.status();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!("Telegram HTTP {status}"))
    }
}

/// Send using the configured base (env override `RUNENOTE_TG_API_BASE`).
pub fn send_with_config(cfg: &NotifyConfig, text: &str) -> Result<(), String> {
    send_message(&NotifyConfig::api_base(), &cfg.bot_token, &cfg.chat_id, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_leaves_exactly_3900_chars_untouched() {
        let s = "a".repeat(3900);
        assert_eq!(truncate_telegram(&s), s);
    }

    #[test]
    fn truncate_over_3900_appends_marker() {
        let s = "a".repeat(3901);
        let out = truncate_telegram(&s);
        assert!(out.ends_with("…（已截断）"));
        assert_eq!(out.chars().filter(|c| *c == 'a').count(), 3900);
    }

    #[test]
    fn truncate_respects_multibyte_chars() {
        let s = "中".repeat(4000);
        let out = truncate_telegram(&s);
        assert_eq!(out.chars().filter(|c| *c == '中').count(), 3900);
        assert!(out.ends_with("…（已截断）"));
    }

    #[test]
    fn send_body_has_chat_id_and_plain_text() {
        let v = send_body("-100123", "同步: ↑3 ↓1 ~5 ⚠0");
        assert_eq!(v["chat_id"], "-100123");
        assert_eq!(v["text"], "同步: ↑3 ↓1 ~5 ⚠0");
        assert!(v.get("parse_mode").is_none());
    }

    #[test]
    fn event_switches_default_to_sync_only() {
        let mut cfg = NotifyConfig::default();
        assert!(!should_notify(&cfg, NotifyEvent::SyncComplete));
        cfg.enabled = true;
        cfg.bot_token = "t".into();
        cfg.chat_id = "c".into();
        assert!(should_notify(&cfg, NotifyEvent::SyncComplete));
        assert!(should_notify(&cfg, NotifyEvent::SyncFailed));
        assert!(!should_notify(&cfg, NotifyEvent::AiError));
        cfg.on_ai_error = true;
        assert!(should_notify(&cfg, NotifyEvent::AiError));
    }
}
