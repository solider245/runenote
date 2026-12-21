//! Pure data model for the two AI confirmations: before sending ([`PendingAction`])
//! and before applying an answer ([`ApplyPreview`]).
//!
//! Nothing here touches the disk, the network or [`crate::state::AppState`]: the
//! Wave 2 UI renders these structures, the user confirms, and only then does the
//! state layer save the text returned by [`ApplyPreview::apply_to`]. Dropping a
//! preview without applying it is therefore guaranteed to have zero side effects.
//!
//! # Byte offsets
//!
//! Selection ranges ([`PendingScope::Selection`], [`ApplyKind::ReplaceSelection`],
//! [`ApplyKind::InsertLink`]) are **byte offsets** into the UTF-8 note text,
//! half-open (`start..end`) and ordered (`start <= end`) — exactly the semantics of
//! the editor's `TextEdit::range()`, which returns `(min(anchor, focus),
//! max(anchor, focus))` clamped to character boundaries. They are *not* char
//! indices. Display lengths (`char_count`, `selection_len`, `original_len`,
//! `new_len`) are **character counts**, matching the plan's 「字符数」 wording.

// Wave 1: the state/UI integration lands in Wave 2, so outside tests this module's
// API has no caller yet. Tests exercise all of it; drop this once it is wired up.
#![cfg_attr(not(test), allow(dead_code))]

use crate::ai::{AiMessage, ai_answer_block};

/// Role names used by the three-slot AI configuration (`ai_config`).
pub const ROLE_CHAT: &str = "chat";
pub const ROLE_VISION: &str = "vision";
pub const ROLE_EMBEDDING: &str = "embedding";

// ---------------------------------------------------------------------------
// PendingAction: the pre-send confirmation
// ---------------------------------------------------------------------------

/// What the pending action will ask the model to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingKind {
    Rewrite,
    Summarize,
    Translate,
    CheckNote,
    ViewImage,
    Ask,
    /// P1: rewrite a whole note chosen from the retrieved 来源 list.
    CrossRewrite,
    /// A future action the model does not know yet; the string is shown as-is.
    Other(String),
}

impl PendingKind {
    /// Short Chinese label for the confirmation bar.
    pub fn label(&self) -> &str {
        match self {
            Self::Rewrite => "改写",
            Self::Summarize => "总结",
            Self::Translate => "翻译",
            Self::CheckNote => "检查笔记",
            Self::ViewImage => "看图",
            Self::Ask => "提问",
            Self::CrossRewrite => "跨笔记改写",
            Self::Other(label) => label,
        }
    }
}

/// Where the action reads its text from. Offsets are byte offsets (see the module
/// docs), matching the editor selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingScope {
    /// The whole active note.
    CurrentNote,
    /// A selection inside the active note, half-open `start..end`.
    Selection { start: usize, end: usize },
    /// No note text (plain chat, links, …).
    None,
}

/// The draft shown before an AI request is sent. It deliberately carries no API
/// key: `base_url_host` is the sanitized host (credentials stripped) and the
/// summary redacts anything that looks like a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAction {
    pub kind: PendingKind,
    /// Vault-relative path of the target note (display only here).
    pub target_rel: String,
    /// Human title of the target note.
    pub target_title: String,
    pub scope: PendingScope,
    /// Size of the text that will be sent (characters).
    pub char_count: usize,
    /// `chat` / `vision` / `embedding` (see [`ROLE_CHAT`] and friends).
    pub role: String,
    pub model: String,
    /// Host (and optional port) of the effective base URL. Never a key.
    pub base_url_host: String,
    /// Whether the current note is attached as context.
    pub include_note: bool,
    pub prompt: String,
    /// Character count of the selected text, when there is a selection.
    pub selection_len: Option<usize>,
    /// Short selection excerpt for the confirmation UI.
    pub selection_preview: Option<String>,
    /// Optional 「查笔记」 query that will be used for related-note retrieval.
    pub related_query: Option<String>,
}

impl PendingAction {
    /// Nothing to send: a blank prompt would produce an empty request, so the UI
    /// should keep the 发送 button disabled instead of opening the confirmation.
    pub fn is_empty(&self) -> bool {
        self.prompt.trim().is_empty()
    }

    /// Consistency checks the confirmation UI can run before enabling 发送.
    /// Byte ranges are only checked for ordering here; the full text is needed to
    /// check bounds and character boundaries (that happens in [`ApplyPreview`]).
    pub fn validate(&self) -> Result<(), String> {
        if self.is_empty() {
            return Err("提示词为空，没有可发送的内容".to_string());
        }
        if self.target_rel.trim().is_empty()
            && matches!(
                self.scope,
                PendingScope::CurrentNote | PendingScope::Selection { .. }
            )
        {
            return Err("缺少目标笔记".to_string());
        }
        if let PendingScope::Selection { start, end } = self.scope
            && start > end
        {
            return Err(format!("选区无效：起点 {start} 在终点 {end} 之后"));
        }
        Ok(())
    }

    /// Chinese lines for the pre-send confirmation bar. No key ever appears:
    /// `base_url_host` is reduced to host[:port] and every line is passed through
    /// [`redact_secrets`].
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = vec![format!("动作：{}", self.kind.label())];

        let title = self.target_title.trim();
        let rel = self.target_rel.trim();
        let target = match (title.is_empty(), rel.is_empty()) {
            (false, false) => format!("{title}（{rel}）"),
            (false, true) => title.to_string(),
            (true, false) => rel.to_string(),
            (true, true) => "未指定".to_string(),
        };
        lines.push(format!("目标笔记：{target}"));
        lines.push(format!("范围：{}", self.scope_label()));
        lines.push(format!("字符数：{}", self.char_count));

        let role = non_empty_or(&self.role, "未指定角色");
        let model = non_empty_or(&self.model, "未配置模型");
        let host = sanitize_base_url(&self.base_url_host);
        let mut model_line = format!("模型：{role} · {model}");
        if !host.is_empty() {
            model_line.push_str(" @ ");
            model_line.push_str(&host);
        }
        lines.push(model_line);

        lines.push(format!(
            "附带当前笔记：{}",
            if self.include_note { "是" } else { "否" }
        ));

        if let Some(query) = self
            .related_query
            .as_deref()
            .filter(|q| !q.trim().is_empty())
        {
            lines.push(format!("相关笔记检索：{}", preview_text(query, 60)));
        }
        if let Some(len) = self.selection_len {
            lines.push(format!("选中文本：{len} 字符"));
        }
        if let Some(text) = self
            .selection_preview
            .as_deref()
            .filter(|t| !t.trim().is_empty())
        {
            lines.push(format!("选中预览：{}", preview_text(text, 60)));
        }
        if !self.prompt.trim().is_empty() {
            lines.push(format!("提示词：{}", preview_text(&self.prompt, 80)));
        }

        lines
            .into_iter()
            .map(|line| redact_secrets(&line))
            .collect()
    }

    /// [`summary_lines`](Self::summary_lines) joined with newlines.
    pub fn summary_text(&self) -> String {
        self.summary_lines().join("\n")
    }

    fn scope_label(&self) -> String {
        match self.scope {
            PendingScope::CurrentNote => "当前笔记".to_string(),
            PendingScope::None if self.kind == PendingKind::CrossRewrite => {
                "目标笔记全文".to_string()
            }
            PendingScope::None => "无（仅对话）".to_string(),
            PendingScope::Selection { start, end } => match self.selection_len {
                Some(len) => format!("选中文本 {start}..{end}（{len} 字符）"),
                None => format!("选中文本 {start}..{end}"),
            },
        }
    }
}

fn non_empty_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    let value = value.trim();
    if value.is_empty() { fallback } else { value }
}

/// One-line excerpt with newlines made visible and an ellipsis when cut.
///
/// Only the first `limit` characters are scanned (and at most one more to
/// decide the ellipsis), so a multi-megabyte prompt costs O(limit) instead of
/// flattening the whole string into a new allocation first.
fn preview_text(text: &str, limit: usize) -> String {
    // '⏎' is 3 bytes, every other char at most 4; cap the reservation by the
    // input so short strings do not over-allocate.
    let mut out = String::with_capacity(text.len().min(limit.saturating_mul(4)) + '…'.len_utf8());
    let mut chars = text.chars();
    for _ in 0..limit {
        match chars.next() {
            Some(c) => out.push(if c == '\n' || c == '\r' { '⏎' } else { c }),
            None => return out,
        }
    }
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// Host[:port] of a base URL with scheme, userinfo, path, query and fragment
/// stripped. Credentials in the userinfo (`https://user:key@host/v1`) never
/// survive; anything that still looks like a token is redacted as well.
pub fn sanitize_base_url(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let rest = raw.split_once("://").map(|(_, rest)| rest).unwrap_or(raw);
    let rest = rest.rsplit_once('@').map(|(_, rest)| rest).unwrap_or(rest);
    let end = rest
        .find(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace())
        .unwrap_or(rest.len());
    redact_secrets(&rest[..end])
}

/// Mask `sk-…` tokens and `Bearer …` credentials. Used by the confirmation
/// summaries so a key pasted into a prompt, query or URL can never be shown.
pub fn redact_secrets(text: &str) -> String {
    // Fast path: nothing to mask. Keeps the common (short summary) case to a
    // single allocation instead of two full-capacity copies.
    if !text.contains("sk-") && !text.contains("Bearer ") {
        return text.to_string();
    }
    let masked = mask_sk_tokens(text);
    mask_bearer_tokens(&masked)
}

fn mask_sk_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(rel) = text[search..].find("sk-") {
        let pos = search + rel;
        let boundary = text[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if !boundary {
            search = pos + 3;
            continue;
        }
        let tail = &text[pos + 3..];
        let keep = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(tail.len());
        out.push_str(&text[copied..pos]);
        out.push_str("sk-***");
        copied = pos + 3 + keep;
        search = copied;
    }
    out.push_str(&text[copied..]);
    out
}

fn mask_bearer_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("Bearer ") {
        out.push_str(&rest[..pos]);
        out.push_str("Bearer ***");
        let tail = &rest[pos + "Bearer ".len()..];
        let keep = tail.find(char::is_whitespace).unwrap_or(tail.len());
        rest = &tail[keep..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// ApplyPreview: the pre-write diff confirmation
// ---------------------------------------------------------------------------

/// How the answer is written back into the target note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyKind {
    /// Append an `## AI 回答` section at the end (same block as
    /// [`crate::ai::ai_answer_block`]).
    AppendToNote,
    /// Replace the half-open byte range `start..end` with the answer.
    ReplaceSelection { start: usize, end: usize },
    /// Replace the half-open byte range `start..end` with `[[target]]`.
    InsertLink {
        start: usize,
        end: usize,
        target: String,
    },
}

/// One line of the structured diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    /// The line without its `\n` terminator. `lines.join("\n")` reconstructs the
    /// original/new text exactly.
    pub text: String,
}

impl DiffLine {
    /// Unified-diff prefix: `' '`, `'+'` or `'-'`.
    pub fn prefix(&self) -> char {
        match self.kind {
            DiffKind::Same => ' ',
            DiffKind::Add => '+',
            DiffKind::Del => '-',
        }
    }
}

/// A fully computed, side-effect-free write-back preview. It owns a snapshot of
/// the original text so [`apply_to`](Self::apply_to) can refuse a stale preview
/// instead of clobbering a note that changed after the diff was shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyPreview {
    pub target_rel: String,
    pub kind: ApplyKind,
    /// Characters (not bytes) in the original text.
    pub original_len: usize,
    /// Characters (not bytes) after applying.
    pub new_len: usize,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub diff: Vec<DiffLine>,
    /// Snapshot of the original, used to detect edits made while the dialog is open.
    original: String,
    new_text: String,
}

/// The text produced by [`ApplyPreview::apply_to`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub text: String,
    pub added_lines: usize,
    pub removed_lines: usize,
}

impl ApplyPreview {
    /// Build the preview (pure: no IO, no mutation). `answer` is the AI reply for
    /// [`ApplyKind::AppendToNote`] / [`ApplyKind::ReplaceSelection`]; it is ignored
    /// by [`ApplyKind::InsertLink`], whose replacement text comes from `target`.
    pub fn new(
        original: &str,
        target_rel: impl Into<String>,
        kind: ApplyKind,
        answer: &str,
    ) -> Result<Self, String> {
        let new_text = match &kind {
            ApplyKind::AppendToNote => append_answer(original, answer)
                .ok_or_else(|| "AI 回答为空，无法追加".to_string())?,
            ApplyKind::ReplaceSelection { start, end } => {
                if answer.trim().is_empty() {
                    return Err("AI 回答为空，无法替换选区".to_string());
                }
                replace_range(original, *start, *end, answer)?
            }
            ApplyKind::InsertLink { start, end, target } => {
                insert_link(original, *start, *end, target)?
            }
        };
        let diff = line_diff(original, &new_text);
        let (mut added_lines, mut removed_lines) = (0, 0);
        for line in &diff {
            match line.kind {
                DiffKind::Add => added_lines += 1,
                DiffKind::Del => removed_lines += 1,
                DiffKind::Same => {}
            }
        }
        Ok(Self {
            target_rel: target_rel.into(),
            kind,
            original_len: original.chars().count(),
            new_len: new_text.chars().count(),
            added_lines,
            removed_lines,
            diff,
            original: original.to_string(),
            new_text,
        })
    }

    /// Build a preview from a chat bubble, rejecting error bubbles and non-assistant
    /// messages so an HTTP error text is never written into a note.
    pub fn from_message(
        original: &str,
        target_rel: impl Into<String>,
        kind: ApplyKind,
        message: &AiMessage,
    ) -> Result<Self, String> {
        if message.role != "assistant" {
            return Err("只能应用 AI 回答".to_string());
        }
        if message.error {
            return Err("AI 回答是错误消息，不能应用".to_string());
        }
        Self::new(original, target_rel, kind, &message.content)
    }

    /// The text the note would become. For display / 「仅复制」 only: writing back
    /// must go through [`apply_to`](Self::apply_to) so a stale preview is rejected.
    pub fn proposed(&self) -> &str {
        &self.new_text
    }

    /// Return the new text for `original`. `Err` when the note changed since the
    /// preview was built (the diff would no longer match) — the caller re-previews.
    /// The original is only borrowed: nothing is written and the input string is
    /// never modified.
    pub fn apply_to(&self, original: &str) -> Result<Applied, String> {
        if original != self.original {
            return Err("笔记内容在预览后已变化，请重新生成预览".to_string());
        }
        Ok(Applied {
            text: self.new_text.clone(),
            added_lines: self.added_lines,
            removed_lines: self.removed_lines,
        })
    }

    /// Unified-style rendering of the structured diff (`' '`/`'+'`/`'-'` per line).
    pub fn diff_text(&self) -> String {
        let mut out = String::new();
        for line in &self.diff {
            out.push(line.prefix());
            out.push_str(&line.text);
            out.push('\n');
        }
        out
    }

    /// One Chinese header line for the diff dialog.
    pub fn summary_line(&self) -> String {
        let target = non_empty_or(&self.target_rel, "未指定笔记");
        let kind = match &self.kind {
            ApplyKind::AppendToNote => "追加到末尾".to_string(),
            ApplyKind::ReplaceSelection { start, end } => format!("替换选区 {start}..{end}"),
            ApplyKind::InsertLink { start, end, target } => {
                format!("插入链接 [[{target}]] 于 {start}..{end}")
            }
        };
        format!(
            "{target} · {kind} · +{} / -{} 行 · {} → {} 字符",
            self.added_lines, self.removed_lines, self.original_len, self.new_len
        )
    }
}

// ---------------------------------------------------------------------------
// Pure append / replace helpers
// ---------------------------------------------------------------------------

/// Append `answer` to `note` exactly like the note write-back path: the block from
/// [`crate::ai::ai_answer_block`] (blank-line separated `## AI 回答` section,
/// always ending in one newline) concatenated after the untouched note. `None`
/// for an empty answer, so callers can toast instead of writing a stray heading.
pub fn append_answer(note: &str, answer: &str) -> Option<String> {
    ai_answer_block(note, answer).map(|block| format!("{note}{block}"))
}

/// Replace the half-open byte range `start..end` of `text` with `replacement`.
/// Rejects inverted or out-of-bounds ranges and ranges that are not on UTF-8
/// character boundaries instead of panicking; an empty range is an insertion.
pub fn replace_range(
    text: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> Result<String, String> {
    let (start, end) = checked_range(text, start, end)?;
    let mut out = String::with_capacity(text.len() - (end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(replacement);
    out.push_str(&text[end..]);
    Ok(out)
}

/// Replace `start..end` with `[[target]]`, validating the target so a note can
/// never gain a broken wikilink.
pub fn insert_link(text: &str, start: usize, end: usize, target: &str) -> Result<String, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("链接目标为空".to_string());
    }
    if target.contains("[[")
        || target.contains("]]")
        || target.contains('\n')
        || target.contains('\r')
    {
        return Err("链接目标包含非法字符（[[、]] 或换行）".to_string());
    }
    replace_range(text, start, end, &format!("[[{target}]]"))
}

fn checked_range(text: &str, start: usize, end: usize) -> Result<(usize, usize), String> {
    if start > end {
        return Err(format!("选区无效：起点 {start} 在终点 {end} 之后"));
    }
    if end > text.len() {
        return Err(format!(
            "选区越界：{start}..{end} 超出文本长度 {}",
            text.len()
        ));
    }
    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return Err(format!("选区 {start}..{end} 不在 UTF-8 字符边界上"));
    }
    Ok((start, end))
}

// ---------------------------------------------------------------------------
// Line diff
// ---------------------------------------------------------------------------

/// Above this many DP cells the quadratic LCS table is skipped and the middle is
/// emitted as「全删 + 全加」. Still a correct diff, just not a minimal one; keeps
/// memory bounded (~4 MiB at the limit) for very large notes.
const LCS_CELL_LIMIT: usize = 1_000_000;

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').collect()
    }
}

fn line_diff(before: &str, after: &str) -> Vec<DiffLine> {
    let a = split_lines(before);
    let b = split_lines(after);

    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];

    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for line in &a[..prefix] {
        out.push(DiffLine {
            kind: DiffKind::Same,
            text: (*line).to_string(),
        });
    }
    out.extend(lcs_diff(mid_a, mid_b));
    for line in &a[a.len() - suffix..] {
        out.push(DiffLine {
            kind: DiffKind::Same,
            text: (*line).to_string(),
        });
    }
    out
}

fn lcs_diff(a: &[&str], b: &[&str]) -> Vec<DiffLine> {
    if a.is_empty() {
        return b
            .iter()
            .map(|line| DiffLine {
                kind: DiffKind::Add,
                text: (*line).to_string(),
            })
            .collect();
    }
    if b.is_empty() {
        return a
            .iter()
            .map(|line| DiffLine {
                kind: DiffKind::Del,
                text: (*line).to_string(),
            })
            .collect();
    }
    let cols = b.len() + 1;
    if (a.len() + 1).saturating_mul(cols) > LCS_CELL_LIMIT {
        let mut out: Vec<DiffLine> = a
            .iter()
            .map(|line| DiffLine {
                kind: DiffKind::Del,
                text: (*line).to_string(),
            })
            .collect();
        out.extend(b.iter().map(|line| DiffLine {
            kind: DiffKind::Add,
            text: (*line).to_string(),
        }));
        return out;
    }

    // dp[i * cols + j] = LCS length of a[i..] and b[j..].
    let mut dp = vec![0u32; (a.len() + 1) * cols];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            dp[i * cols + j] = if a[i] == b[j] {
                dp[(i + 1) * cols + j + 1] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + j + 1])
            };
        }
    }

    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push(DiffLine {
                kind: DiffKind::Same,
                text: a[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + j + 1] {
            out.push(DiffLine {
                kind: DiffKind::Del,
                text: a[i].to_string(),
            });
            i += 1;
        } else {
            out.push(DiffLine {
                kind: DiffKind::Add,
                text: b[j].to_string(),
            });
            j += 1;
        }
    }
    while i < a.len() {
        out.push(DiffLine {
            kind: DiffKind::Del,
            text: a[i].to_string(),
        });
        i += 1;
    }
    while j < b.len() {
        out.push(DiffLine {
            kind: DiffKind::Add,
            text: b[j].to_string(),
        });
        j += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> PendingAction {
        PendingAction {
            kind: PendingKind::Rewrite,
            target_rel: "notes/a.md".to_string(),
            target_title: "A".to_string(),
            scope: PendingScope::Selection { start: 0, end: 6 },
            char_count: 6,
            role: ROLE_CHAT.to_string(),
            model: "test-model".to_string(),
            base_url_host: "https://user:sk-live-SECRET123@api.example.com/v1".to_string(),
            include_note: true,
            prompt: "请改写 sk-abcdef123456 这段".to_string(),
            selection_len: Some(6),
            selection_preview: Some("sk-zzz999 摘录".to_string()),
            related_query: Some("token sk-querykey".to_string()),
        }
    }

    fn preview(original: &str, kind: ApplyKind, answer: &str) -> ApplyPreview {
        ApplyPreview::new(original, "notes/test.md", kind, answer).expect("preview")
    }

    /// Same + Add lines joined with `\n` must reproduce the new text exactly.
    fn reconstruct_new(diff: &[DiffLine]) -> String {
        diff.iter()
            .filter(|line| line.kind != DiffKind::Del)
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Same + Del lines joined with `\n` must reproduce the original text exactly.
    fn reconstruct_old(diff: &[DiffLine]) -> String {
        diff.iter()
            .filter(|line| line.kind != DiffKind::Add)
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    // --- append -----------------------------------------------------------

    #[test]
    fn append_answer_matches_ai_answer_block() {
        assert_eq!(append_answer("", "答").unwrap(), "## AI 回答\n\n答\n");
        assert_eq!(
            append_answer("# Note", "答").unwrap(),
            "# Note\n\n## AI 回答\n\n答\n"
        );
        assert_eq!(
            append_answer("# Note\n", "答").unwrap(),
            "# Note\n\n## AI 回答\n\n答\n"
        );
        assert_eq!(
            append_answer("# Note\n\n", "答").unwrap(),
            "# Note\n\n## AI 回答\n\n答\n"
        );
        assert_eq!(append_answer("", "   "), None);
        assert_eq!(append_answer("x", "\n"), None);
    }

    #[test]
    fn append_answer_keeps_blank_line_separation_for_every_trailing_newline_count() {
        for note in ["", "# Note", "# Note\n", "# Note\n\n", "# Note\n\n\n"] {
            let out = append_answer(note, "答").unwrap();
            assert!(out.ends_with("答\n"), "{note:?} -> {out:?}");
            let before = out.split("## AI 回答").next().unwrap();
            if note.is_empty() {
                assert!(out.starts_with("## AI 回答"));
            } else {
                assert!(before.ends_with("\n\n"), "{note:?} -> {out:?}");
            }
            // Never more than two extra newlines are inserted.
            if note.ends_with("\n\n\n") {
                assert_eq!(before.matches('\n').count(), 3);
            }
        }
    }

    // --- PendingAction ----------------------------------------------------

    #[test]
    fn pending_summary_is_chinese_and_redacts_keys() {
        let action = pending();
        let text = action.summary_text();
        for needle in [
            "sk-live-SECRET123",
            "sk-abcdef123456",
            "sk-zzz999",
            "sk-querykey",
        ] {
            assert!(
                !text.contains(needle),
                "{needle} leaked into summary:\n{text}"
            );
        }
        assert!(text.contains("动作：改写"), "{text}");
        assert!(text.contains("目标笔记：A（notes/a.md）"), "{text}");
        assert!(text.contains("范围：选中文本 0..6（6 字符）"), "{text}");
        assert!(
            text.contains("模型：chat · test-model @ api.example.com"),
            "{text}"
        );
        assert!(text.contains("附带当前笔记：是"), "{text}");
        assert!(text.contains("选中文本：6 字符"), "{text}");
        assert!(text.contains("sk-***"), "{text}");
    }

    #[test]
    fn sanitize_base_url_keeps_only_host_and_port() {
        assert_eq!(
            sanitize_base_url("http://127.0.0.1:3435/v1"),
            "127.0.0.1:3435"
        );
        assert_eq!(
            sanitize_base_url("https://user:pass@api.example.com/v1"),
            "api.example.com"
        );
        assert_eq!(sanitize_base_url("api.example.com"), "api.example.com");
        assert_eq!(
            sanitize_base_url("https://[::1]:8080/v1?key=x"),
            "[::1]:8080"
        );
        assert_eq!(sanitize_base_url("  "), "");
    }

    #[test]
    fn pending_is_empty_and_validate() {
        let mut action = pending();
        assert!(!action.is_empty());
        assert!(action.validate().is_ok());

        action.prompt = "  \n".to_string();
        assert!(action.is_empty());
        assert!(action.validate().is_err());

        action.prompt = "hi".to_string();
        action.scope = PendingScope::Selection { start: 5, end: 2 };
        assert!(action.validate().unwrap_err().contains("选区无效"));

        action.scope = PendingScope::CurrentNote;
        action.target_rel.clear();
        assert!(action.validate().unwrap_err().contains("目标笔记"));
    }

    #[test]
    fn kind_labels_and_role_constants_cover_every_action() {
        assert_eq!(PendingKind::Rewrite.label(), "改写");
        assert_eq!(PendingKind::Summarize.label(), "总结");
        assert_eq!(PendingKind::Translate.label(), "翻译");
        assert_eq!(PendingKind::CheckNote.label(), "检查笔记");
        assert_eq!(PendingKind::ViewImage.label(), "看图");
        assert_eq!(PendingKind::Ask.label(), "提问");
        assert_eq!(PendingKind::Other("自定义".to_string()).label(), "自定义");
        assert_eq!(
            [ROLE_CHAT, ROLE_VISION, ROLE_EMBEDDING],
            ["chat", "vision", "embedding"]
        );
    }

    /// The pre-optimization implementation, kept as the behavior reference:
    /// flatten the whole text, then cut to `limit` chars.
    fn preview_text_reference(text: &str, limit: usize) -> String {
        let flat: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { '⏎' } else { c })
            .collect();
        let cut = crate::ai::truncate_chars(&flat, limit);
        if cut.len() < flat.len() {
            format!("{cut}…")
        } else {
            cut.to_string()
        }
    }

    #[test]
    fn preview_text_is_a_bounded_prefix_of_the_flattened_text() {
        let cases = [
            String::new(),
            "短".to_string(),
            "行一\n行二\r\n行三".to_string(),
            "🙂中é".repeat(50),
        ];
        for text in &cases {
            for limit in [0, 1, 2, 3, 5, 80, 1000] {
                assert_eq!(
                    preview_text(text, limit),
                    preview_text_reference(text, limit),
                    "{text:?} limit={limit}"
                );
            }
        }
        // 1 MiB input: same result as the full-flatten reference.
        let big = format!("{}{}", "a".repeat(1 << 20), "尾");
        assert_eq!(preview_text(&big, 80), preview_text_reference(&big, 80));
        assert_eq!(preview_text(&big, 80).chars().count(), 81, "80 chars + …");
    }

    #[test]
    fn redacted_preview_never_leaks_a_key_crossing_the_cut() {
        let key = "sk-SECRETVALUE123";
        // Slide the key across the 80-char cut (preceded by a space so it is a
        // token boundary, as redact_secrets has always required): the preview
        // may show at most a prefix of the marker itself, never key material.
        for start in 0..=90 {
            let text = format!("{} {}{}", "x".repeat(start), key, "y".repeat(200));
            let line = redact_secrets(&preview_text(&text, 80));
            assert!(!line.contains("SECRET"), "start={start}: {line}");
            assert!(!line.contains("VALUE"), "start={start}: {line}");
        }
        // A key fully inside the prefix is still masked, exactly like before.
        let inside = format!("{} sk-SECRETVALUE123{}", "x".repeat(69), "y".repeat(1000));
        let line = redact_secrets(&preview_text(&inside, 80));
        assert!(line.contains("sk-***"), "{line}");
        assert!(!line.contains("SECRET"), "{line}");
    }

    #[test]
    fn pending_summary_caps_a_1mib_prompt_and_redacts_it() {
        let mut action = pending();
        action.prompt = format!("{} sk-SECRET{}", "a".repeat(69), "b".repeat(1 << 20));
        let raw = preview_text(&action.prompt, 80);
        assert_eq!(raw.chars().count(), 81, "80 chars + …");
        let text = action.summary_text();
        let line = text
            .lines()
            .find(|l| l.starts_with("提示词："))
            .expect("prompt line");
        let preview = line.strip_prefix("提示词：").unwrap();
        assert!(preview.ends_with('…'), "{preview}");
        assert!(preview.contains("sk-***"), "{preview}");
        assert!(!text.contains("SECRET"), "key leaked into summary");
    }

    #[test]
    fn redact_secrets_fast_path_matches_masking() {
        for text in [
            "",
            "plain text",
            "sk-abc",
            "Bearer tok",
            "x sk-a y Bearer b z",
            "sk-",
            "ask-me",
            "no secrets here",
        ] {
            let slow = mask_bearer_tokens(&mask_sk_tokens(text));
            assert_eq!(redact_secrets(text), slow, "{text:?}");
        }
    }

    #[test]
    fn pending_summary_labels_every_scope() {
        let mut action = pending();
        action.scope = PendingScope::CurrentNote;
        action.selection_len = None;
        action.selection_preview = None;
        assert!(action.summary_text().contains("范围：当前笔记"));

        action.scope = PendingScope::None;
        assert!(action.summary_text().contains("范围：无（仅对话）"));

        action.kind = PendingKind::Other("自定义动作".to_string());
        assert!(action.summary_text().contains("动作：自定义动作"));
    }

    // --- ApplyPreview: append --------------------------------------------

    #[test]
    fn append_preview_diff_reconstructs_the_applied_text() {
        let original = "# 笔记\n\n第一段\n";
        let answer = "## 回答\n\n内容";
        let p = preview(original, ApplyKind::AppendToNote, answer);
        let applied = p.apply_to(original).unwrap();

        assert_eq!(applied.text, append_answer(original, answer).unwrap());
        assert_eq!(reconstruct_new(&p.diff), applied.text);
        assert_eq!(reconstruct_old(&p.diff), original);
        assert_eq!(p.original_len, original.chars().count());
        assert_eq!(p.new_len, applied.text.chars().count());
        assert_eq!(p.removed_lines, 0);
        assert!(p.added_lines >= 4, "{}", p.added_lines);
        assert!(
            applied.text.starts_with(original),
            "append keeps every existing byte"
        );
    }

    #[test]
    fn append_preview_rejects_an_empty_answer() {
        let err = ApplyPreview::new("x", "n.md", ApplyKind::AppendToNote, " \n\t").unwrap_err();
        assert!(err.contains("回答为空"), "{err}");
    }

    // --- ApplyPreview: replace -------------------------------------------

    #[test]
    fn replace_selection_uses_byte_offsets_like_the_editor() {
        // 前(3) 缀(3) 🙂(4) 尾(3) 巴(3)
        let original = "前缀🙂尾巴";
        assert_eq!(&original[6..10], "🙂");
        let p = preview(
            original,
            ApplyKind::ReplaceSelection { start: 6, end: 10 },
            "表情",
        );
        assert_eq!(p.apply_to(original).unwrap().text, "前缀表情尾巴");
    }

    #[test]
    fn replace_selection_rejects_non_boundary_and_out_of_bounds_ranges() {
        let original = "前缀🙂尾巴";
        let err = ApplyPreview::new(
            original,
            "n.md",
            ApplyKind::ReplaceSelection { start: 7, end: 10 },
            "x",
        )
        .unwrap_err();
        assert!(err.contains("UTF-8"), "{err}");

        for (start, end) in [(0, 99), (3, 1)] {
            let err = ApplyPreview::new(
                original,
                "n.md",
                ApplyKind::ReplaceSelection { start, end },
                "x",
            )
            .unwrap_err();
            assert!(!err.is_empty());
        }

        // end == len is valid.
        assert_eq!(
            preview(
                original,
                ApplyKind::ReplaceSelection {
                    start: 0,
                    end: original.len()
                },
                "替换"
            )
            .apply_to(original)
            .unwrap()
            .text,
            "替换"
        );
    }

    #[test]
    fn replace_selection_with_empty_range_inserts() {
        let p = preview(
            "abcd",
            ApplyKind::ReplaceSelection { start: 2, end: 2 },
            "XY",
        );
        assert_eq!(p.apply_to("abcd").unwrap().text, "abXYcd");
    }

    #[test]
    fn replace_selection_rejects_an_empty_answer() {
        let err = ApplyPreview::new(
            "abcd",
            "n.md",
            ApplyKind::ReplaceSelection { start: 1, end: 3 },
            "  ",
        )
        .unwrap_err();
        assert!(err.contains("回答为空"), "{err}");
    }

    #[test]
    fn every_boundary_is_handled_without_panicking() {
        let text = "aé🙂中";
        for i in 0..=text.len() {
            let result = ApplyPreview::new(
                text,
                "n.md",
                ApplyKind::ReplaceSelection { start: i, end: i },
                "x",
            );
            if text.is_char_boundary(i) {
                assert!(result.is_ok(), "boundary {i}: {:?}", result.err());
            } else {
                assert!(result.is_err(), "non-boundary {i} must be rejected");
            }
            // Mixed ranges never panic either.
            let _ = ApplyPreview::new(
                text,
                "n.md",
                ApplyKind::ReplaceSelection {
                    start: i,
                    end: text.len(),
                },
                "x",
            );
        }
    }

    // --- ApplyPreview: diff and counts ------------------------------------

    #[test]
    fn added_and_removed_line_counts_match_the_diff() {
        let original = "a\nb\nc\n";
        // "b\n" is bytes 2..4.
        let p = preview(
            original,
            ApplyKind::ReplaceSelection { start: 2, end: 4 },
            "B1\nB2\n",
        );
        assert_eq!(p.added_lines, 2);
        assert_eq!(p.removed_lines, 1);
        let adds = p
            .diff
            .iter()
            .filter(|line| line.kind == DiffKind::Add)
            .count();
        let dels = p
            .diff
            .iter()
            .filter(|line| line.kind == DiffKind::Del)
            .count();
        assert_eq!((adds, dels), (p.added_lines, p.removed_lines));
        assert_eq!(reconstruct_new(&p.diff), p.apply_to(original).unwrap().text);
        assert_eq!(reconstruct_old(&p.diff), original);
    }

    #[test]
    fn diff_text_uses_unified_prefixes() {
        let p = preview("a\n", ApplyKind::AppendToNote, "b");
        let text = p.diff_text();
        assert!(text.contains(" a\n"), "{text}");
        assert!(text.contains("+## AI 回答\n"), "{text}");
        assert!(text.contains("+b\n"), "{text}");
    }

    #[test]
    fn summary_line_mentions_target_and_counts() {
        let p = preview("a\n", ApplyKind::AppendToNote, "b");
        let line = p.summary_line();
        assert!(line.contains("notes/test.md"), "{line}");
        assert!(line.contains("追加到末尾"), "{line}");
        assert!(line.contains("+"), "{line}");
        assert!(line.contains("字符"), "{line}");
    }

    // --- ApplyPreview: cancel / stale -------------------------------------

    #[test]
    fn dropping_a_preview_leaves_the_original_untouched() {
        let original = String::from("# Note\n\nbody\n");
        let snapshot = original.clone();
        {
            let p = preview(&original, ApplyKind::AppendToNote, "答");
            assert!(!p.diff.is_empty());
            // Cancel = drop: no apply, no IO.
        }
        assert_eq!(original, snapshot);

        // Applying also borrows the original immutably and returns new text.
        let p = preview(
            &original,
            ApplyKind::ReplaceSelection { start: 8, end: 12 },
            "BODY",
        );
        let applied = p.apply_to(&original).unwrap();
        assert_eq!(original, snapshot, "apply_to must not modify its input");
        assert_ne!(applied.text, original);
    }

    #[test]
    fn stale_preview_is_rejected() {
        let p = preview("one\n", ApplyKind::AppendToNote, "答");
        let err = p.apply_to("one changed\n").unwrap_err();
        assert!(err.contains("已变化"), "{err}");
        // The unchanged original still applies.
        assert!(p.apply_to("one\n").is_ok());
    }

    // --- ApplyPreview: error messages and links ---------------------------

    #[test]
    fn error_messages_are_rejected() {
        let original = "note";
        let err = ApplyPreview::from_message(
            original,
            "n.md",
            ApplyKind::AppendToNote,
            &AiMessage::error("boom"),
        )
        .unwrap_err();
        assert!(err.contains("错误"), "{err}");

        let err = ApplyPreview::from_message(
            original,
            "n.md",
            ApplyKind::AppendToNote,
            &AiMessage::user("hi"),
        )
        .unwrap_err();
        assert!(err.contains("AI 回答"), "{err}");

        let ok = ApplyPreview::from_message(
            original,
            "n.md",
            ApplyKind::AppendToNote,
            &AiMessage::assistant("答"),
        )
        .unwrap();
        assert!(ok.proposed().ends_with("答\n"));
    }

    #[test]
    fn insert_link_replaces_the_mention_with_a_wikilink() {
        let original = "见 目标 处";
        // 见(3) + space(1) = 4; 目标 = 6 bytes -> 4..10.
        assert_eq!(&original[4..10], "目标");
        let p = preview(
            original,
            ApplyKind::InsertLink {
                start: 4,
                end: 10,
                target: "Notes/目标".to_string(),
            },
            "",
        );
        assert_eq!(p.apply_to(original).unwrap().text, "见 [[Notes/目标]] 处");

        for bad in ["", "bad]]", "a[[b", "line\nbreak"] {
            let err = ApplyPreview::new(
                original,
                "n.md",
                ApplyKind::InsertLink {
                    start: 4,
                    end: 10,
                    target: bad.to_string(),
                },
                "",
            )
            .unwrap_err();
            assert!(!err.is_empty(), "{bad:?}");
        }
    }
}
