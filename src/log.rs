//! Rolling application log (`app_dir/runenote.log`), credential redaction and the panic hook
//! that leaves a marker so the next launch can tell the user what happened (#85 #86 #90).
//!
//! Everything here is best-effort: logging must never take the app down, so every IO error is
//! swallowed.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Rotate once the log grows past 1 MiB (`runenote.log` -> `runenote.log.1`).
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Keys whose `key=value` / `key: value` payload is replaced by `***`.
const SECRET_KEYS: &[&str] = &[
    "api_key",
    "apikey",
    "api-key",
    "x-api-key",
    "token",
    "bot_token",
    "access_key",
    "secret_key",
    "secretkey",
    "secret",
    "password",
    "passwd",
    "authorization",
];

pub fn log_path(dir: &Path) -> PathBuf {
    dir.join("runenote.log")
}

pub fn rotated_log_path(dir: &Path) -> PathBuf {
    dir.join("runenote.log.1")
}

pub fn crash_marker_path(dir: &Path) -> PathBuf {
    dir.join("crash.flag")
}

/// Mask credential material in `input` so it can be shown in a toast or written to the log.
///
/// Handles `key=value` / `key: value` pairs for the names in [`SECRET_KEYS`] (including
/// `Authorization: Bearer <token>`), Telegram bot tokens (`123456:AA...`) and OpenAI-style
/// `sk-...` keys. Ordinary text is returned unchanged.
pub fn redact(input: &str) -> String {
    mask_patterns(&mask_key_values(input))
}

fn is_secret_key(key: &str) -> bool {
    let k = key.trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    if k.is_empty() {
        return false;
    }
    // Every RUNENOTE_* variable is treated as credential-bearing: the hub token and the
    // smoke-test keys live there, and an unknown future name should not leak by default.
    SECRET_KEYS.iter().any(|s| k == *s || k.ends_with(s)) || k.starts_with("runenote_")
}

/// The identifier immediately before a separator: `api_key` in `api_key=abc`, `Token` in `Token:`.
fn key_before(chars: &[char], sep: usize) -> String {
    let mut start = sep;
    while start > 0 {
        let c = chars[start - 1];
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            start -= 1;
        } else {
            break;
        }
    }
    chars[start..sep].iter().collect()
}

/// Characters that end a value in `key=value` form (`a=1&b=2`, `token: "x"`, `k=v, ...`).
fn is_value_break(c: char) -> bool {
    c.is_whitespace() || matches!(c, '&' | ',' | ';' | '"' | '\'' | ')' | '}' | ']' | '<' | '>')
}

fn mask_key_values(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let is_pair = (c == '=' || c == ':')
            && i > 0
            && i + 1 < chars.len()
            && is_secret_key(&key_before(&chars, i));
        if !is_pair {
            out.push(c);
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
        // Keep the spacing / opening quote so the masked line still reads naturally.
        while i < chars.len() && (chars[i] == ' ' || chars[i] == '"' || chars[i] == '\'') {
            out.push(chars[i]);
            i += 1;
        }
        let mut end = i;
        while end < chars.len() && !is_value_break(chars[end]) {
            end += 1;
        }
        let first: String = chars[i..end].iter().collect();
        let scheme = matches!(first.to_ascii_lowercase().as_str(), "bearer" | "basic" | "token");
        if scheme {
            // `Authorization: Bearer <token>` — keep the scheme readable, mask the credential.
            out.push_str(&first);
            let mut j = end;
            while j < chars.len() && chars[j] == ' ' {
                out.push(chars[j]);
                j += 1;
            }
            let mut word_end = j;
            while word_end < chars.len() && !is_value_break(chars[word_end]) {
                word_end += 1;
            }
            if word_end > j {
                out.push_str("***");
            }
            i = word_end;
            continue;
        }
        if end > i {
            out.push_str("***");
        }
        i = end;
    }
    out
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
}

/// Identifier characters: a hex run touching one is part of a longer word, not a bare token.
fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Mask `sk-...` keys and Telegram `123456:AA...` bot tokens that appear without a key name.
fn mask_patterns(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        // `sk-` + at least 8 token characters.
        if chars[i] == 's' && i + 3 <= chars.len() && chars[i + 1] == 'k' && chars[i + 2] == '-' {
            let mut end = i + 3;
            while end < chars.len() && is_token_char(chars[end]) {
                end += 1;
            }
            if end - (i + 3) >= 8 {
                out.push_str("sk-***");
                i = end;
                continue;
            }
        }
        // Telegram bot token: 5+ digits, `:`, then 8+ token characters.
        if chars[i].is_ascii_digit() {
            let mut digits = i;
            while digits < chars.len() && chars[digits].is_ascii_digit() {
                digits += 1;
            }
            if digits < chars.len() && chars[digits] == ':' && digits - i >= 5 {
                let mut end = digits + 1;
                while end < chars.len() && is_token_char(chars[end]) {
                    end += 1;
                }
                if end - (digits + 1) >= 8 {
                    out.push_str("***");
                    i = end;
                    continue;
                }
            }
        }
        // Bare hex token (e.g. a 64-char digest): >=32 hex chars at a word boundary.
        if chars[i].is_ascii_hexdigit() && (i == 0 || !is_word_char(chars[i - 1])) {
            let mut end = i;
            while end < chars.len() && chars[end].is_ascii_hexdigit() {
                end += 1;
            }
            if end - i >= 32 && (end == chars.len() || !is_word_char(chars[end])) {
                out.push_str("[redacted]");
                i = end;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Append one redacted line to `app_dir/runenote.log`, rotating at [`MAX_LOG_BYTES`].
pub fn log_line(dir: &Path, msg: &str) {
    log_line_limited(dir, msg, MAX_LOG_BYTES);
}

/// [`log_line`] with an explicit rotation limit (tests use a tiny one).
pub fn log_line_limited(dir: &Path, msg: &str, limit: u64) {
    let line = format!("{} {}\n", timestamp(), redact(msg));
    let path = log_path(dir);
    if fs::metadata(&path).map(|m| m.len() >= limit).unwrap_or(false) {
        rotate(dir);
    }
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn rotate(dir: &Path) {
    let from = log_path(dir);
    let to = rotated_log_path(dir);
    let _ = fs::remove_file(&to);
    let _ = fs::rename(&from, &to);
}

/// Message written to the log for a panic payload plus its source location.
pub fn format_panic(payload: &str, location: Option<&str>) -> String {
    match location {
        Some(loc) => format!("panic at {loc}: {payload}"),
        None => format!("panic: {payload}"),
    }
}

fn panic_payload(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "未知 panic".to_string()
    }
}

/// Install a panic hook that appends the panic (redacted) to the log and leaves a marker file so
/// the next launch can surface a notice. Chains to the previously installed hook.
pub fn install_panic_hook(app_dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = panic_payload(info);
        let location = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        log_line(&app_dir, &format_panic(&payload, location.as_deref()));
        write_crash_marker(&app_dir, &payload);
        previous(info);
    }));
}

/// Leave the marker a panic hook would leave (used by tests and by the panic hook itself).
pub fn write_crash_marker(dir: &Path, payload: &str) {
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(crash_marker_path(dir), redact(payload));
}

/// On startup: if the previous run crashed, drop the marker and return the notice to show once.
pub fn take_crash_notice(dir: &Path) -> Option<String> {
    let marker = crash_marker_path(dir);
    let text = fs::read_to_string(&marker).ok()?;
    let _ = fs::remove_file(&marker);
    let short = crate::ai::truncate_chars(text.trim(), 60);
    let detail = if short.is_empty() { String::new() } else { format!("（{short}）") };
    Some(format!(
        "上次运行异常退出{detail}，日志: {}（命令面板 → 打开应用数据目录）",
        log_path(dir).display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-log-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn redact_masks_api_key_and_token_values() {
        let out = redact("api_key=sk-abcdefghijklmnop1234 token=hello123 secret_key: topsecret");
        assert!(!out.contains("abcdefghijklmnop1234"), "{out}");
        assert!(!out.contains("hello123"), "{out}");
        assert!(!out.contains("topsecret"), "{out}");
        assert!(out.contains("api_key=***"), "{out}");
        assert!(out.contains("token=***"), "{out}");
        assert!(out.contains("secret_key: ***"), "{out}");
    }

    #[test]
    fn redact_masks_bearer_and_telegram_bot_tokens() {
        let out = redact("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.body");
        assert!(!out.contains("eyJhbGciOiJIUzI1NiJ9"), "{out}");
        assert!(out.contains("Bearer ***"), "{out}");

        let url = "https://api.telegram.org/bot123456789:AAE-abcdefghijklmnop/sendMessage";
        let out = redact(url);
        assert!(!out.contains("AAE-abcdefghijklmnop"), "{out}");
        assert!(!out.contains("123456789"), "{out}");
        assert!(out.ends_with("/sendMessage"), "{out}");

        let out = redact("config https://host/v1?api_key=SECRETVALUE&model=gpt");
        assert!(!out.contains("SECRETVALUE"), "{out}");
        assert!(out.contains("model=gpt"), "{out}");
    }

    #[test]
    fn redact_leaves_plain_text_alone() {
        for text in ["已保存 3 个文件", "git commit 1a2b3c4", "同步: ↑2 ↓1 ~1 ⚠0", ""] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn redact_masks_runenote_env_values() {
        let out = redact("RUNENOTE_HUB_TOKEN=hub-value-123");
        assert!(!out.contains("hub-value-123"), "{out}");
        assert!(out.contains("RUNENOTE_HUB_TOKEN=***"), "{out}");

        let out = redact("env RUNENOTE_SMOKE_AI_KEY: smoke-value tail");
        assert!(!out.contains("smoke-value"), "{out}");
        assert!(out.contains("RUNENOTE_SMOKE_AI_KEY: ***"), "{out}");
        assert!(out.contains("tail"), "{out}");

        // Any RUNENOTE_* name is masked, even one that does not look secret.
        assert_eq!(redact("RUNENOTE_APP_DIR=/tmp/app"), "RUNENOTE_APP_DIR=***");
    }

    #[test]
    fn redact_masks_bare_long_hex_tokens_only() {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(digest.len(), 64);
        let out = redact(&format!("checksum {digest} done"));
        assert!(!out.contains(digest), "{out}");
        assert_eq!(out, "checksum [redacted] done");

        // A long ordinary word, and a hex run embedded in one, must survive.
        for text in [
            "supercalifragilisticexpialidocious1234567890",
            "zz0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefzz",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn log_line_rotates_once_the_limit_is_reached() {
        let dir = tmp("rotate");
        for i in 0..20 {
            log_line_limited(&dir, &format!("line {i} {}", "x".repeat(40)), 200);
        }
        let current = fs::metadata(log_path(&dir)).unwrap().len();
        assert!(current < 200, "log should have been rotated: {current}");
        let rotated = fs::metadata(rotated_log_path(&dir)).unwrap().len();
        assert!(rotated >= 200, "rotated log should hold the old lines: {rotated}");
        let all = fs::read_to_string(log_path(&dir)).unwrap();
        assert!(all.contains("line 19"), "{all}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_marker_is_reported_once_on_startup() {
        let dir = tmp("crash");
        assert_eq!(take_crash_notice(&dir), None);
        write_crash_marker(&dir, "index out of bounds: api_key=SECRET");
        let notice = take_crash_notice(&dir).expect("notice");
        assert!(notice.contains("上次运行异常退出"), "{notice}");
        assert!(notice.contains("runenote.log"), "{notice}");
        assert!(!notice.contains("SECRET"), "{notice}");
        assert_eq!(take_crash_notice(&dir), None, "marker must be consumed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_line_redacts_before_writing() {
        let dir = tmp("redact");
        log_line(&dir, "token=SUPERSECRET");
        let text = fs::read_to_string(log_path(&dir)).unwrap();
        assert!(!text.contains("SUPERSECRET"), "{text}");
        assert!(text.contains("token=***"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_and_error_lines_are_kept_in_the_log() {
        let dir = tmp("keep");
        log_line(
            &dir,
            &format!("启动 RuneNote 0.3.0 (pid 4242)，应用目录 {}", dir.display()),
        );
        log_line(&dir, "设置应用图标失败: boom");
        let text = fs::read_to_string(log_path(&dir)).unwrap();
        assert!(text.contains("启动 RuneNote 0.3.0 (pid 4242)"), "{text}");
        assert!(text.contains("设置应用图标失败: boom"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_notice_names_the_full_log_path_and_stays_redacted() {
        let dir = tmp("crash-path");
        write_crash_marker(&dir, "index out of bounds token=SUPERSECRET");
        let notice = take_crash_notice(&dir).expect("notice");
        let expected = log_path(&dir).display().to_string();
        assert!(notice.contains(&expected), "{notice} must name {expected}");
        assert!(notice.contains("打开应用数据目录"), "{notice}");
        assert!(!notice.contains("SUPERSECRET"), "{notice}");
        let _ = fs::remove_dir_all(&dir);
    }
}
