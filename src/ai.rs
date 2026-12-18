//! OpenAI-compatible chat completions with SSE streaming, plus prompt assembly.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::skills::{skills_system_suffix, Skill};

pub const BASE_SYSTEM_PROMPT: &str =
    "You are a helpful writing assistant inside RuneNote, an Obsidian-style markdown notes app. Answer concisely in the user's language.";
pub const NOTE_CHAR_LIMIT: usize = 24_000;

#[derive(Clone, Debug, PartialEq)]
pub struct AiMessage {
    pub role: String,
    pub content: String,
    pub error: bool,
}

impl AiMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user".into(), content: content.into(), error: false }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: "assistant".into(), content: content.into(), error: false }
    }
    pub fn error(content: impl Into<String>) -> Self {
        Self { role: "assistant".into(), content: content.into(), error: true }
    }
}

pub fn truncate_chars(text: &str, limit: usize) -> &str {
    if text.chars().count() <= limit {
        return text;
    }
    let end = text.char_indices().nth(limit).map(|(i, _)| i).unwrap_or(text.len());
    &text[..end]
}

/// Base prompt + enabled skill bodies + optional current note (truncated to 24k chars).
pub fn build_system_prompt(skills: &[Skill], current_note: Option<&str>) -> String {
    let mut s = BASE_SYSTEM_PROMPT.to_string();
    s.push_str(&skills_system_suffix(skills));
    if let Some(note) = current_note {
        s.push_str("\n\n---\n\n# Current Note\n");
        s.push_str(truncate_chars(note, NOTE_CHAR_LIMIT));
    }
    s
}

/// Body for `POST {base_url}/chat/completions`.
pub fn build_request(model: &str, system_prompt: &str, history: &[AiMessage], prompt: &str, max_tokens: u32) -> serde_json::Value {
    let mut messages = vec![serde_json::json!({ "role": "system", "content": system_prompt })];
    for m in history.iter().filter(|m| !m.error) {
        messages.push(serde_json::json!({ "role": m.role, "content": m.content }));
    }
    messages.push(serde_json::json!({ "role": "user", "content": prompt }));
    serde_json::json!({
        "model": model,
        "stream": true,
        "max_tokens": max_tokens,
        "messages": messages
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseEvent {
    Delta(String),
    Done,
    Ignore,
}

/// Parse one SSE line (`data: {...}`), returning content deltas or `[DONE]`.
pub fn parse_sse_line(line: &str) -> SseEvent {
    let Some(rest) = line.trim().strip_prefix("data:") else {
        return SseEvent::Ignore;
    };
    let payload = rest.trim();
    if payload == "[DONE]" {
        return SseEvent::Done;
    }
    if payload.is_empty() {
        return SseEvent::Ignore;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return SseEvent::Ignore;
    };
    if let Some(msg) = v.get("error") {
        let text = msg
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| msg.to_string());
        return SseEvent::Delta(format!("\u{1}ERROR:{text}"));
    }
    let choices = v.get("choices").and_then(|c| c.as_array());
    let Some(first) = choices.and_then(|c| c.first()) else { return SseEvent::Ignore };
    let content = first
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(|c| c.as_str())
        .or_else(|| first.get("message").and_then(|m| m.get("content")).and_then(|c| c.as_str()))
        .or_else(|| first.get("text").and_then(|t| t.as_str()));
    match content {
        Some(c) if !c.is_empty() => SseEvent::Delta(c.to_string()),
        _ => SseEvent::Ignore,
    }
}

#[derive(Default)]
pub struct AiTask {
    pub delta: String,
    pub done: bool,
    pub error: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

/// Synchronous streaming request used by the background thread and tests.
pub fn run_chat_stream(
    base_url: &str,
    api_key: &str,
    body: &serde_json::Value,
    task: &Arc<Mutex<AiTask>>,
) -> Result<String, String> {
    if api_key.trim().is_empty() {
        let msg = "AI 出错：未配置 API Key，请在设置中填写".to_string();
        if let Ok(mut t) = task.lock() {
            t.error = Some(msg.clone());
            t.done = true;
        }
        return Err(msg);
    }
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let payload = body.to_string();
    let cancel = task.lock().map(|t| t.cancel.clone()).unwrap_or_default();
    let resp = ureq::post(&url)
        .set("Authorization", &format!("Bearer {}", api_key.trim()))
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream")
        .send_string(&payload);
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            let msg = format!("AI 请求失败: HTTP {code} {}", truncate_chars(text.trim(), 200));
            if let Ok(mut t) = task.lock() {
                t.error = Some(msg.clone());
                t.done = true;
            }
            return Err(msg);
        }
        Err(e) => {
            let msg = format!("AI 请求失败: {e}");
            if let Ok(mut t) = task.lock() {
                t.error = Some(msg.clone());
                t.done = true;
            }
            return Err(msg);
        }
    };
    let reader = BufReader::new(resp.into_reader());
    let mut full = String::new();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else { break };
        match parse_sse_line(&line) {
            SseEvent::Delta(d) if d.starts_with('\u{1}') => {
                let msg = format!("AI 请求失败: {}", &d[2..]);
                if let Ok(mut t) = task.lock() {
                    t.error = Some(msg.clone());
                    t.done = true;
                }
                return Err(msg);
            }
            SseEvent::Delta(d) => {
                full.push_str(&d);
                if let Ok(mut t) = task.lock() {
                    t.delta = full.clone();
                }
            }
            SseEvent::Done => break,
            SseEvent::Ignore => {}
        }
    }
    if let Ok(mut t) = task.lock() {
        t.delta = full.clone();
        t.done = true;
    }
    Ok(full)
}

/// Spawn the streaming request on a background thread; state polls the shared task.
pub fn spawn_chat(base_url: String, api_key: String, body: serde_json::Value) -> Arc<Mutex<AiTask>> {
    let task = Arc::new(Mutex::new(AiTask::default()));
    if api_key.trim().is_empty() {
        if let Ok(mut t) = task.lock() {
            t.error = Some("AI 出错：未配置 API Key，请在设置中填写".into());
            t.done = true;
        }
        return task;
    }
    let t2 = Arc::clone(&task);
    std::thread::spawn(move || {
        let _ = run_chat_stream(&base_url, &api_key, &body, &t2);
    });
    task
}


/// Test AI connectivity: `GET {base_url}/models` with Bearer auth. Returns model ids.
pub fn test_models(base_url: &str, api_key: &str) -> Result<Vec<String>, String> {
    if api_key.trim().is_empty() {
        return Err("未配置 API Key".into());
    }
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let resp = ureq::get(&url)
        .set("Authorization", &format!("Bearer {}", api_key.trim()))
        .call();
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            return Err(format!("HTTP {code} {}", truncate_chars(text.trim(), 160)));
        }
        Err(e) => return Err(e.to_string()),
    };
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("响应不是 JSON: {e}"))?;
    let mut models = Vec::new();
    if let Some(arr) = v.get("data").and_then(|d| d.as_array()) {
        for m in arr {
            if let Some(id) = m.get("id").and_then(|x| x.as_str()) {
                models.push(id.to_string());
            }
        }
    }
    if models.is_empty() {
        if let Some(arr) = v.as_array() {
            for m in arr {
                if let Some(id) = m.as_str() {
                    models.push(id.to_string());
                }
            }
        }
    }
    Ok(models)
}

pub fn spawn_test_models(
    base_url: String,
    api_key: String,
) -> Arc<Mutex<Option<Result<Vec<String>, String>>>> {
    let slot: Arc<Mutex<Option<Result<Vec<String>, String>>>> = Arc::new(Mutex::new(None));
    let slot2 = Arc::clone(&slot);
    std::thread::spawn(move || {
        let res = test_models(&base_url, &api_key);
        if let Ok(mut g) = slot2.lock() {
            *g = Some(res);
        }
    });
    slot
}

pub fn stop_task(task: &Arc<Mutex<AiTask>>) {
    if let Ok(t) = task.lock() {
        t.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn rewrite_prompt(text: &str) -> String {
    format!("请改写以下文本，使其更清晰流畅，保留原意：\n\n{text}")
}
pub fn summarize_prompt(text: &str) -> String {
    format!("请用要点总结以下文本：\n\n{text}")
}
pub fn translate_prompt(text: &str) -> String {
    format!("请将以下文本翻译为英文（如已是英文则译为中文）：\n\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, body: &str, enabled: bool) -> Skill {
        Skill { slug: name.to_lowercase(), name: name.into(), description: String::new(), body: body.into(), enabled }
    }

    #[test]
    fn system_prompt_includes_enabled_skill_body() {
        let skills = vec![skill("Alpha", "ALPHA-BODY", true), skill("Beta", "BETA-BODY", false)];
        let p = build_system_prompt(&skills, None);
        assert!(p.contains("# Skill: Alpha"));
        assert!(p.contains("ALPHA-BODY"));
        assert!(!p.contains("BETA-BODY"));
    }

    #[test]
    fn system_prompt_includes_current_note_when_present() {
        let p = build_system_prompt(&[], Some("# Note\nhello note"));
        assert!(p.contains("# Current Note"));
        assert!(p.contains("hello note"));
        let p2 = build_system_prompt(&[], None);
        assert!(!p2.contains("# Current Note"));
    }

    #[test]
    fn system_prompt_truncates_note_at_24k_chars() {
        let long = "x".repeat(30_000);
        let p = build_system_prompt(&[], Some(&long));
        let note_part = p.split("# Current Note\n").nth(1).unwrap();
        assert_eq!(note_part.chars().count(), 24_000);
    }

    #[test]
    fn request_body_contains_skill_and_note_in_system() {
        let skills = vec![skill("Writer", "WRITE-SHORT", true)];
        let note = "NOTE-BODY-42";
        let sys = build_system_prompt(&skills, Some(note));
        let body = build_request("mock-model", &sys, &[], "hello", 4096);
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["stream"], true);
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs[0]["role"], "system");
        let sys_text = msgs[0]["content"].as_str().unwrap();
        assert!(sys_text.contains("WRITE-SHORT"));
        assert!(sys_text.contains("NOTE-BODY-42"));
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"], "hello");
    }

    #[test]
    fn request_body_replays_history_in_order() {
        let hist = vec![AiMessage::user("u1"), AiMessage::assistant("a1"), AiMessage::error("err")];
        let body = build_request("m", "sys", &hist, "u2", 4096);
        let msgs = body["messages"].as_array().unwrap();
        let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, vec!["system", "user", "assistant", "user"]);
        assert_eq!(msgs[1]["content"], "u1");
        assert_eq!(msgs[2]["content"], "a1");
        assert_eq!(msgs[3]["content"], "u2");
    }

    #[test]
    fn sse_parser_reads_three_deltas_and_done() {
        let lines = [
            r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"content":" Rune"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"!"}}]}"#,
            "data: [DONE]",
        ];
        let mut out = String::new();
        let mut done = false;
        for l in lines {
            match parse_sse_line(l) {
                SseEvent::Delta(d) => out.push_str(&d),
                SseEvent::Done => done = true,
                SseEvent::Ignore => {}
            }
        }
        assert_eq!(out, "Hello Rune!");
        assert!(done);
    }

    #[test]
    fn sse_parser_ignores_comments_and_bad_json() {
        assert_eq!(parse_sse_line(": keep-alive"), SseEvent::Ignore);
        assert_eq!(parse_sse_line("data: {bad"), SseEvent::Ignore);
        assert_eq!(parse_sse_line("event: ping"), SseEvent::Ignore);
    }

    #[test]
    fn empty_api_key_sets_error_and_does_not_panic() {
        let task = spawn_chat("http://127.0.0.1:1/v1".into(), String::new(), serde_json::json!({}));
        let t = task.lock().unwrap();
        assert!(t.done);
        assert!(t.error.as_deref().unwrap().contains("API Key"));
    }

    #[test]
    fn quick_action_prompts_wrap_text() {
        assert!(rewrite_prompt("abc").contains("abc"));
        assert!(summarize_prompt("abc").contains("abc"));
        assert!(translate_prompt("abc").contains("abc"));
    }
}
