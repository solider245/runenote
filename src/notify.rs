//! Telegram notifications via Bot API `sendMessage`.

use std::time::Duration;

use crate::state::NotifyConfig;

pub const TELEGRAM_MAX_CHARS: usize = 3900;
/// Per-request timeout for every Bot API call.
pub const TELEGRAM_TIMEOUT_SECS: u64 = 10;
/// Events arriving this close to the previous send are merged into one message.
pub const NOTIFY_MERGE_WINDOW_SECS: i64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyEvent {
    SyncComplete,
    SyncFailed,
    AiError,
}

/// Split text into Telegram-sized chunks (<= 3900 chars each), preferring a line break in the
/// second half of the window so paragraphs are not cut mid-sentence.
pub fn split_telegram(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= TELEGRAM_MAX_CHARS {
        return vec![text.to_string()];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + TELEGRAM_MAX_CHARS).min(chars.len());
        let mut cut = end;
        if end < chars.len() {
            if let Some(pos) = chars[start..end].iter().rposition(|c| *c == '\n') {
                if pos > TELEGRAM_MAX_CHARS / 2 {
                    cut = start + pos + 1;
                }
            }
        }
        parts.push(chars[start..cut].iter().collect::<String>());
        start = cut;
    }
    parts
}

/// Merge the messages of a burst into one body (blank line between them).
pub fn merge_messages(parts: &[String]) -> String {
    parts.join("\n")
}

/// #58: header for "send current note": title, vault path, word/char counts. An empty
/// title falls back to the file stem; nothing from the notify config (token, chat id)
/// is ever included.
pub fn note_header(title: &str, rel: &str, body: &str) -> String {
    let fallback = std::path::Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel);
    let title = {
        let t = title.trim();
        if t.is_empty() { fallback } else { t }
    };
    format!(
        "📄 {title}\n📁 {rel}\n🔤 {} 词 · {} 字符",
        crate::vault::count_words(body),
        crate::vault::char_count(body)
    )
}

/// #58: header plus the note body. The result goes through [`split_telegram`] like any
/// other message, so a long note is still chunked, never truncated.
pub fn note_message(title: &str, rel: &str, body: &str) -> String {
    format!("{}\n\n{body}", note_header(title, rel, body))
}

/// Coalesces notifications: the first event of a window is sent immediately, further events
/// arriving within [`NOTIFY_MERGE_WINDOW_SECS`] of it are queued and sent as one message when
/// the window closes (or when the queued text would exceed one Telegram message).
#[derive(Debug, Default)]
pub struct NotifyBatcher {
    last_sent: Option<i64>,
    pending: Vec<String>,
}

impl NotifyBatcher {
    /// Push an event at unix second `now`; returns the text to send right now, if any.
    pub fn push(&mut self, now: i64, text: String) -> Option<String> {
        let within_window = self.last_sent.map(|p| now - p < NOTIFY_MERGE_WINDOW_SECS).unwrap_or(false);
        if within_window {
            self.pending.push(text);
            if self.pending_chars() > TELEGRAM_MAX_CHARS {
                return self.flush(now);
            }
            return None;
        }
        if !self.pending.is_empty() {
            self.pending.push(text);
            return self.flush(now);
        }
        self.last_sent = Some(now);
        Some(text)
    }

    /// Flush the merged message once the window closed (driven by `app::poll`).
    pub fn flush_due(&mut self, now: i64) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let due = self.last_sent.map(|p| now - p >= NOTIFY_MERGE_WINDOW_SECS).unwrap_or(true);
        if due { self.flush(now) } else { None }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn pending_chars(&self) -> usize {
        self.pending.iter().map(|s| s.chars().count()).sum()
    }

    fn flush(&mut self, now: i64) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let joined = merge_messages(&std::mem::take(&mut self.pending));
        self.last_sent = Some(now);
        Some(joined)
    }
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

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(TELEGRAM_TIMEOUT_SECS))
        .timeout_read(Duration::from_secs(TELEGRAM_TIMEOUT_SECS))
        .timeout_write(Duration::from_secs(TELEGRAM_TIMEOUT_SECS))
        .build()
}

fn trim_base(base: &str) -> &str {
    base.trim_end_matches('/')
}

/// Send one chunk with a single retry on 5xx/timeout.
fn send_chunk(agent: &ureq::Agent, url: &str, chat_id: &str, text: &str) -> Result<(), String> {
    let body = send_body(chat_id.trim(), text).to_string();
    crate::sync::retry_once(|| {
        let resp = agent
            .post(url)
            .set("Content-Type", "application/json")
            .send_string(&body)
            .map_err(|e| format!("Telegram 请求失败: {e}"))?;
        let status = resp.status();
        let payload = resp.into_string().unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(format!("Telegram HTTP {status}"));
        }
        // Bot API reports failures (bad chat id, kicked bot) as 200 + {"ok": false}.
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
            if v.get("ok").and_then(|o| o.as_bool()) == Some(false) {
                let desc = v.get("description").and_then(|d| d.as_str()).unwrap_or("unknown error");
                return Err(format!("Telegram 拒绝: {desc}"));
            }
        }
        Ok(())
    })
}

/// Send a message, splitting anything over 3900 characters into several messages.
pub fn send_message(api_base: &str, token: &str, chat_id: &str, text: &str) -> Result<(), String> {
    if token.trim().is_empty() || chat_id.trim().is_empty() {
        return Err("Telegram 未配置 token 或 chat id".into());
    }
    let url = format!("{}/bot{}/sendMessage", api_base.trim_end_matches('/'), token.trim());
    let agent = agent();
    for part in split_telegram(text) {
        send_chunk(&agent, &url, chat_id, &part)?;
    }
    Ok(())
}

/// Send using the configured base (env override `RUNENOTE_TG_API_BASE`).
pub fn send_with_config(cfg: &NotifyConfig, text: &str) -> Result<(), String> {
    send_message(&NotifyConfig::api_base(), &cfg.bot_token, &cfg.chat_id, text)
}

/// `getMe` → the bot's username (or first name), used by the settings test button.
pub fn get_me(api_base: &str, token: &str) -> Result<String, String> {
    if token.trim().is_empty() {
        return Err("Telegram 未配置 token".into());
    }
    let url = format!("{}/bot{}/getMe", trim_base(api_base), token.trim());
    let agent = agent();
    let body = crate::sync::retry_once(|| {
        let resp = agent.get(&url).call().map_err(|e| format!("Telegram getMe 失败: {e}"))?;
        resp.into_string().map_err(|e| format!("Telegram getMe 读取失败: {e}"))
    })?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("getMe 响应解析失败: {e}"))?;
    if v.get("ok").and_then(|o| o.as_bool()) == Some(false) {
        let desc = v.get("description").and_then(|d| d.as_str()).unwrap_or("unknown error");
        return Err(format!("Telegram 拒绝: {desc}"));
    }
    let name = v["result"]["username"]
        .as_str()
        .or_else(|| v["result"]["first_name"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        Err("getMe 未返回 bot 名称".into())
    } else {
        Ok(name)
    }
}

/// Settings test button: confirm the token with `getMe`, then send a message naming the bot.
pub fn send_test(cfg: &NotifyConfig) -> Result<String, String> {
    let base = NotifyConfig::api_base();
    let bot = get_me(&base, &cfg.bot_token)?;
    send_message(
        &base,
        &cfg.bot_token,
        &cfg.chat_id,
        &format!("RuneNote 测试消息：通知配置正常（bot: @{bot}）"),
    )?;
    Ok(bot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_leaves_exactly_3900_chars_untouched() {
        let s = "a".repeat(3900);
        assert_eq!(split_telegram(&s), vec![s]);
    }

    #[test]
    fn split_over_3900_into_multiple_messages() {
        let s = "a".repeat(4000);
        let parts = split_telegram(&s);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.chars().count() <= TELEGRAM_MAX_CHARS));
        assert_eq!(parts.iter().map(|p| p.chars().count()).sum::<usize>(), 4000);
        assert_eq!(parts.concat(), s, "nothing is lost");
    }

    #[test]
    fn split_prefers_a_newline_break() {
        let s = format!("{}\n{}", "a".repeat(2000), "b".repeat(2500));
        let parts = split_telegram(&s);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].ends_with('\n'), "break on the paragraph boundary: {:?}", &parts[0][parts[0].len() - 5..]);
        assert_eq!(parts.concat(), s);
    }

    #[test]
    fn split_respects_multibyte_chars() {
        let s = "中".repeat(4000);
        let parts = split_telegram(&s);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].chars().count(), 3900);
        assert_eq!(parts[1].chars().count(), 100);
        assert_eq!(parts.concat(), s);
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

    #[test]
    fn batcher_sends_the_first_event_at_once_and_merges_the_followers() {
        let mut b = NotifyBatcher::default();
        assert_eq!(b.push(1000, "one".into()), Some("one".to_string()));
        assert!(!b.has_pending());
        // Inside the 60 s window: queued, not sent.
        assert_eq!(b.push(1010, "two".into()), None);
        assert_eq!(b.push(1020, "three".into()), None);
        assert!(b.has_pending());
        // Window not closed yet.
        assert_eq!(b.flush_due(1059), None);
        assert_eq!(b.flush_due(1060), Some("two\nthree".to_string()));
        assert!(!b.has_pending());
        assert_eq!(b.flush_due(1060), None, "nothing left to flush");
    }

    #[test]
    fn batcher_sends_the_next_event_at_once_after_the_window() {
        let mut b = NotifyBatcher::default();
        assert_eq!(b.push(1000, "one".into()), Some("one".to_string()));
        assert_eq!(b.push(2000, "late".into()), Some("late".to_string()));
        assert!(!b.has_pending());
    }

    #[test]
    fn batcher_flushes_early_when_the_merged_text_is_too_long() {
        let mut b = NotifyBatcher::default();
        assert!(b.push(1000, "first".into()).is_some());
        assert_eq!(b.push(1001, "x".repeat(2000)), None);
        let merged = b.push(1002, "y".repeat(2500)).expect("over the limit flushes now");
        assert!(merged.len() > TELEGRAM_MAX_CHARS);
        assert!(merged.starts_with("xxxx"));
        assert!(merged.ends_with("yyyy"));
        assert!(!b.has_pending());
    }

    // #58: the current-note message carries title / path / counts, nothing else.
    #[test]
    fn note_message_has_title_path_and_counts() {
        let msg = note_message("会议纪要", "notes/会议纪要.md", "hello world");
        assert!(
            msg.starts_with("📄 会议纪要\n📁 notes/会议纪要.md\n🔤 2 词 · 11 字符\n\n"),
            "{msg:?}"
        );
        assert!(msg.ends_with("hello world"));
    }

    #[test]
    fn note_message_falls_back_to_file_name_for_empty_title() {
        let msg = note_message("   ", "notes/想法.md", "x");
        assert!(msg.starts_with("📄 想法\n📁 notes/想法.md\n"), "{msg:?}");
    }

    #[test]
    fn note_message_long_body_is_split_not_truncated() {
        let body = "x".repeat(4000);
        let msg = note_message("长笔记", "long.md", &body);
        let parts = split_telegram(&msg);
        assert_eq!(parts.len(), 2, "header + 4000 chars still fits in two messages");
        assert!(parts[0].starts_with("📄 长笔记"), "{:?}", &parts[0][..20]);
        assert_eq!(parts.concat().chars().filter(|c| *c == 'x').count(), 4000);
    }

    #[test]
    fn timeout_and_merge_window_constants() {
        assert_eq!(TELEGRAM_TIMEOUT_SECS, 10);
        assert_eq!(NOTIFY_MERGE_WINDOW_SECS, 60);
    }
}
