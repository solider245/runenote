//! Agent tool definitions + single approval gate (v1).
//!
//! One definition per tool (`Spec` + strict decode + handler) is shared by the
//! external MCP server ([`crate::mcp_server`]) today and by the in-app AI panel
//! (v2) later. Every call goes through [`AgentTools::call_tool`], which checks
//! the tool exists, enforces [`AccessPolicy`], strictly decodes arguments, and
//! writes a content-free audit line to `app_dir/agent-audit.log`.
//!
//! v1 tools (8): `search_notes`, `read_note`, `list_notes`, `check_notes`,
//! `list_conflicts`, `list_templates`, `preview_note_change`, `write_note`.
//! `Read` tools always run; `Write` tools require `--access allow-all` or an
//! explicit `--allow-tool <name>` whitelist entry. The gate never touches the
//! filesystem for denied or invalid calls.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::check;
use crate::conflicts;
use crate::log;
use crate::search;
use crate::templates;
use crate::vault;

/// Maximum compact-JSON size of one successful tool result.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Maximum note body accepted by `write_note` / `preview_note_change`.
pub const MAX_WRITE_BYTES: usize = 8 * 1024 * 1024;
/// Default `read_note` slice (leaves room for the JSON envelope under the cap).
const READ_DEFAULT_BYTES: usize = 200 * 1024;
/// Hard `read_note` slice cap.
const READ_MAX_BYTES: usize = MAX_OUTPUT_BYTES - 4096;
/// `search_notes` default / max result count.
const SEARCH_DEFAULT_LIMIT: usize = 20;
const SEARCH_MAX_LIMIT: usize = 100;
/// `list_notes` default / max page size.
const LIST_DEFAULT_LIMIT: usize = 200;
const LIST_MAX_LIMIT: usize = 1000;
/// Preview diff output cap (characters safe; bytes also bounded).
const PREVIEW_DIFF_BYTES: usize = 64 * 1024;
const PREVIEW_DIFF_LINES: usize = 400;
/// Above this many DP cells the preview uses delete-all + add-all for the middle.
const PREVIEW_LCS_CELL_LIMIT: usize = 250_000;

/// Tool category from the plan (Motty-style Kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Write,
}

impl ToolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ToolKind::Read => "read",
            ToolKind::Write => "write",
        }
    }
}

/// Access policy for the single gate. Defaults to observe (Read only).
#[derive(Clone, Debug, Default)]
pub struct AccessPolicy {
    pub allow_all: bool,
    pub allow_tools: Vec<String>,
}

impl AccessPolicy {
    pub fn observe() -> Self {
        Self::default()
    }

    pub fn allow_all() -> Self {
        Self { allow_all: true, allow_tools: Vec::new() }
    }

    pub fn with_allow_tool(mut self, name: impl Into<String>) -> Self {
        self.allow_tools.push(name.into());
        self
    }

    /// Read tools always pass; Write tools need allow-all or an explicit name.
    pub fn allows(&self, tool: &str, kind: ToolKind) -> bool {
        match kind {
            ToolKind::Read => true,
            ToolKind::Write => self.allow_all || self.allow_tools.iter().any(|t| t == tool),
        }
    }
}

/// Structured tool error with a stable machine code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolError {
    pub code: &'static str,
    pub message: String,
}

impl ToolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new("invalid_params", message)
    }
    pub fn unknown_tool(name: &str) -> Self {
        Self::new("unknown_tool", format!("Unknown tool: {name}"))
    }
    pub fn to_json(&self) -> Value {
        json!({ "error": { "code": self.code, "message": self.message } })
    }
}

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    kind: ToolKind,
    description: &'static str,
    schema: fn() -> Value,
}

const SPECS: &[Spec] = &[
    Spec {
        name: "search_notes",
        kind: ToolKind::Read,
        description: "Full-text + title search across the vault. Returns rel/title/line/snippet hits.",
        schema: schema_search_notes,
    },
    Spec {
        name: "read_note",
        kind: ToolKind::Read,
        description: "Read one markdown note (sha256/size/kind/content). offset/limit are UTF-8 byte offsets.",
        schema: schema_read_note,
    },
    Spec {
        name: "list_notes",
        kind: ToolKind::Read,
        description: "List markdown notes in the vault (optionally under a directory), paginated.",
        schema: schema_list_notes,
    },
    Spec {
        name: "check_notes",
        kind: ToolKind::Read,
        description: "Run the AI-first note protocol hints on the given paths (default: the whole vault).",
        schema: schema_check_notes,
    },
    Spec {
        name: "list_conflicts",
        kind: ToolKind::Read,
        description: "List local sync conflict copies (read-only).",
        schema: schema_empty,
    },
    Spec {
        name: "list_templates",
        kind: ToolKind::Read,
        description: "List built-in, plugin and vault templates (name/kind/description/source).",
        schema: schema_empty,
    },
    Spec {
        name: "preview_note_change",
        kind: ToolKind::Read,
        description: "Compute a diff preview for a note change without writing anything.",
        schema: schema_preview_note_change,
    },
    Spec {
        name: "write_note",
        kind: ToolKind::Write,
        description: "Write one markdown note with base_sha optimistic locking (0600 atomic write).",
        schema: schema_write_note,
    },
];

fn schema_empty() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn schema_search_notes() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "minLength": 1 },
            "limit": { "type": "integer", "minimum": 1, "maximum": SEARCH_MAX_LIMIT }
        },
        "required": ["query"],
        "additionalProperties": false
    })
}

fn schema_read_note() -> Value {
    json!({
        "type": "object",
        "properties": {
            "rel": { "type": "string" },
            "offset": { "type": "integer", "minimum": 0 },
            "limit": { "type": "integer", "minimum": 1 }
        },
        "required": ["rel"],
        "additionalProperties": false
    })
}

fn schema_list_notes() -> Value {
    json!({
        "type": "object",
        "properties": {
            "dir": { "type": "string" },
            "limit": { "type": "integer", "minimum": 1, "maximum": LIST_MAX_LIMIT },
            "offset": { "type": "integer", "minimum": 0 }
        },
        "additionalProperties": false
    })
}

fn schema_check_notes() -> Value {
    json!({
        "type": "object",
        "properties": {
            "paths": { "type": "array", "items": { "type": "string" } }
        },
        "additionalProperties": false
    })
}

fn schema_preview_note_change() -> Value {
    json!({
        "type": "object",
        "properties": {
            "rel": { "type": "string" },
            "content": { "type": "string" }
        },
        "required": ["rel", "content"],
        "additionalProperties": false
    })
}

fn schema_write_note() -> Value {
    json!({
        "type": "object",
        "properties": {
            "rel": { "type": "string" },
            "content": { "type": "string" },
            "base_sha": { "type": "string" },
            "create": { "type": "boolean" }
        },
        "required": ["rel", "content"],
        "additionalProperties": false
    })
}

fn spec_for(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.name == name)
}

/// Shared vault/app-dir context for every tool handler.
pub struct AgentTools {
    vault: PathBuf,
    app_dir: PathBuf,
}

impl AgentTools {
    pub fn new(vault: PathBuf, app_dir: PathBuf) -> Self {
        Self { vault, app_dir }
    }

    /// MCP `tools/list` definitions (name/description/inputSchema).
    pub fn list_tools(&self) -> Vec<Value> {
        SPECS
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "description": s.description,
                    "inputSchema": (s.schema)(),
                })
            })
            .collect()
    }

    /// Single gate + dispatch entry. Every known call is audited.
    pub fn call_tool(
        &self,
        name: &str,
        args: &Value,
        policy: &AccessPolicy,
    ) -> Result<Value, ToolError> {
        let started = Instant::now();
        let audit_rel = args.get("rel").and_then(Value::as_str).and_then(|r| validate_rel(r).ok());
        let Some(spec) = spec_for(name) else {
            let err = ToolError::unknown_tool(name);
            self.audit(name, "unknown", audit_rel.as_deref(), false, Some(err.code), started);
            return Err(err);
        };
        if !policy.allows(name, spec.kind) {
            let err = ToolError::new(
                "permission_denied",
                format!("Tool `{name}` is a write tool; current access policy is observe (use --access allow-all or --allow-tool {name})"),
            );
            self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), false, Some(err.code), started);
            return Err(err);
        }
        if !args.is_object() {
            let err = ToolError::invalid_params("arguments must be a JSON object");
            self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), false, Some(err.code), started);
            return Err(err);
        }
        let result = self.dispatch(name, args);
        match &result {
            Ok(value) => {
                let compact = serde_json::to_string(value).map_err(|e| {
                    ToolError::new("io_error", format!("Failed to serialize tool result: {e}"))
                });
                match compact {
                    Ok(text) if text.len() <= MAX_OUTPUT_BYTES => {
                        self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), true, None, started);
                        Ok(value.clone())
                    }
                    Ok(_) => {
                        let err = ToolError::new(
                            "too_large",
                            format!("Tool output exceeds the {MAX_OUTPUT_BYTES}-byte limit"),
                        );
                        self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), false, Some(err.code), started);
                        Err(err)
                    }
                    Err(err) => {
                        self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), false, Some(err.code), started);
                        Err(err)
                    }
                }
            }
            Err(err) => {
                self.audit(name, spec.kind.as_str(), audit_rel.as_deref(), false, Some(err.code), started);
                Err(err.clone())
            }
        }
    }

    fn dispatch(&self, name: &str, args: &Value) -> Result<Value, ToolError> {
        match name {
            "search_notes" => self.search_notes(args),
            "read_note" => self.read_note(args),
            "list_notes" => self.list_notes(args),
            "check_notes" => self.check_notes(args),
            "list_conflicts" => self.list_conflicts(args),
            "list_templates" => self.list_templates(args),
            "preview_note_change" => self.preview_note_change(args),
            "write_note" => self.write_note(args),
            _ => Err(ToolError::unknown_tool(name)),
        }
    }

    fn search_notes(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["query", "limit"])?;
        let query = required_string(obj, "query")?;
        if query.trim().is_empty() {
            return Err(ToolError::invalid_params("query must not be empty"));
        }
        let limit = optional_uint(obj, "limit")?.unwrap_or(SEARCH_DEFAULT_LIMIT as u64) as usize;
        let limit = limit.clamp(1, SEARCH_MAX_LIMIT);
        let (notes, _) = vault::scan(&self.vault);
        let mut bodies: Vec<(String, String)> = Vec::with_capacity(notes.len());
        for note in &notes {
            if let Ok(body) = vault::read_note(&self.vault, &note.rel) {
                bodies.push((note.rel.clone(), body));
            }
        }
        let mut results: Vec<Value> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let body_hits = search::search_body(&notes, &bodies, &query, limit);
        for hit in body_hits.into_iter().take(limit) {
            if seen.insert(hit.rel.clone()) {
                results.push(json!({
                    "rel": hit.rel,
                    "title": hit.title,
                    "line": hit.line,
                    "snippet": hit.snippet,
                }));
            }
        }
        if results.len() < limit {
            for note in search::filter_notes(&notes, &query) {
                if results.len() >= limit {
                    break;
                }
                if seen.insert(note.rel.clone()) {
                    results.push(json!({
                        "rel": note.rel,
                        "title": note.title,
                        "line": 0,
                        "snippet": note.title,
                    }));
                }
            }
        }
        Ok(json!({ "ok": true, "query": query, "results": results }))
    }

    fn read_note(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["rel", "offset", "limit"])?;
        let rel = validate_rel(&required_string(obj, "rel")?)?;
        let offset = optional_uint(obj, "offset")?.unwrap_or(0);
        let limit = optional_uint(obj, "limit")?.unwrap_or(READ_DEFAULT_BYTES as u64);
        let path = vault::note_path(&self.vault, &rel)
            .ok_or_else(|| ToolError::invalid_params("invalid rel path"))?;
        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ToolError::new("not_found", format!("Note not found: {rel}")));
            }
            Err(e) => return Err(ToolError::new("io_error", format!("Failed to read {rel}: {e}"))),
        };
        let size = content.len();
        let offset = usize::try_from(offset)
            .map_err(|_| ToolError::invalid_params("offset is too large"))?;
        let limit = usize::try_from(limit)
            .map_err(|_| ToolError::invalid_params("limit is too large"))?
            .clamp(1, READ_MAX_BYTES);
        if offset > size {
            return Err(ToolError::invalid_params(format!(
                "offset {offset} exceeds content size {size}"
            )));
        }
        let mut start = offset;
        while start > 0 && !content.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = start.saturating_add(limit).min(size);
        while end > start && !content.is_char_boundary(end) {
            end -= 1;
        }
        let kind = templates::parse_kind(&content);
        let sha256 = crate::sync::sha256_hex(content.as_bytes());
        Ok(json!({
            "ok": true,
            "rel": rel,
            "kind": kind,
            "sha256": sha256,
            "size": size,
            "content": &content[start..end],
            "offset": start,
            "limit": limit,
            "truncated": end < size,
        }))
    }

    fn list_notes(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["dir", "limit", "offset"])?;
        let dir = match obj.get("dir") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let normalized = validate_dir(s)?;
                if normalized.is_empty() { None } else { Some(normalized) }
            }
            Some(_) => return Err(ToolError::invalid_params("dir must be a string")),
        };
        let limit = optional_uint(obj, "limit")?.unwrap_or(LIST_DEFAULT_LIMIT as u64);
        let limit = usize::try_from(limit)
            .map_err(|_| ToolError::invalid_params("limit is too large"))?
            .clamp(1, LIST_MAX_LIMIT);
        let offset = usize::try_from(optional_uint(obj, "offset")?.unwrap_or(0))
            .map_err(|_| ToolError::invalid_params("offset is too large"))?;
        let prefix = dir.as_ref().map(|d| format!("{d}/"));
        let (notes, _) = vault::scan(&self.vault);
        let matching: Vec<_> = notes
            .into_iter()
            .filter(|n| prefix.as_deref().is_none_or(|p| n.rel.starts_with(p)))
            .collect();
        let total = matching.len();
        let page = matching.into_iter().skip(offset).take(limit);
        let mut out = Vec::new();
        for note in page {
            let (size, mtime) = match fs::metadata(self.vault.join(&note.rel)) {
                Ok(meta) => {
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or_else(|| (note.mtime / 1_000_000_000) as u64);
                    (meta.len(), mtime)
                }
                Err(_) => (0, (note.mtime / 1_000_000_000) as u64),
            };
            out.push(json!({ "rel": note.rel, "size": size, "mtime": mtime }));
        }
        Ok(json!({
            "ok": true,
            "total": total,
            "offset": offset,
            "limit": limit,
            "notes": out,
        }))
    }

    fn check_notes(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["paths"])?;
        let rels: Vec<String> = match obj.get("paths") {
            None | Some(Value::Null) => {
                vault::scan(&self.vault).0.into_iter().map(|n| n.rel).collect()
            }
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let raw = item
                        .as_str()
                        .ok_or_else(|| ToolError::invalid_params("paths items must be strings"))?;
                    out.push(validate_rel(raw)?);
                }
                out
            }
            Some(_) => return Err(ToolError::invalid_params("paths must be an array of strings")),
        };
        let mut files = Vec::with_capacity(rels.len());
        for rel in rels {
            let path = vault::note_path(&self.vault, &rel)
                .ok_or_else(|| ToolError::invalid_params("invalid rel path"))?;
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ToolError::new("not_found", format!("Note not found: {rel}")));
                }
                Err(e) => {
                    return Err(ToolError::new("io_error", format!("Failed to read {rel}: {e}")));
                }
            };
            files.push(check::check_text(&rel, &content));
        }
        Ok(json!({ "ok": true, "files": files }))
    }

    fn list_conflicts(&self, args: &Value) -> Result<Value, ToolError> {
        strict_object(args, &[])?;
        let entries = conflicts::collect_conflicts(&self.vault);
        let count = entries.len();
        Ok(json!({ "ok": true, "count": count, "conflicts": entries }))
    }

    fn list_templates(&self, args: &Value) -> Result<Value, ToolError> {
        strict_object(args, &[])?;
        let templates = templates::list_templates(&self.vault, &self.app_dir);
        let items: Vec<Value> = templates
            .into_iter()
            .map(|t| {
                let mut item = json!({
                    "name": t.name,
                    "kind": t.kind,
                    "description": t.description,
                    "source": t.source.as_str(),
                });
                if let Some(path) = t.path {
                    item["path"] = json!(path.display().to_string());
                }
                item
            })
            .collect();
        Ok(json!({ "ok": true, "templates": items }))
    }

    fn preview_note_change(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["rel", "content"])?;
        let rel = validate_rel(&required_string(obj, "rel")?)?;
        let new_content = required_string(obj, "content")?;
        if new_content.len() > MAX_WRITE_BYTES {
            return Err(ToolError::new(
                "too_large",
                format!("content exceeds the {MAX_WRITE_BYTES}-byte write limit"),
            ));
        }
        let path = vault::note_path(&self.vault, &rel)
            .ok_or_else(|| ToolError::invalid_params("invalid rel path"))?;
        let before = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(ToolError::new("io_error", format!("Failed to read {rel}: {e}"))),
        };
        let (added_lines, removed_lines, diff, diff_truncated) = diff_summary(&before, &new_content);
        Ok(json!({
            "ok": true,
            "rel": rel,
            "before_sha256": crate::sync::sha256_hex(before.as_bytes()),
            "after_sha256": crate::sync::sha256_hex(new_content.as_bytes()),
            "added_lines": added_lines,
            "removed_lines": removed_lines,
            "diff": diff,
            "diff_truncated": diff_truncated,
        }))
    }

    fn write_note(&self, args: &Value) -> Result<Value, ToolError> {
        let obj = strict_object(args, &["rel", "content", "base_sha", "create"])?;
        let rel = validate_rel(&required_string(obj, "rel")?)?;
        let content = required_string(obj, "content")?;
        if content.len() > MAX_WRITE_BYTES {
            return Err(ToolError::new(
                "too_large",
                format!("content exceeds the {MAX_WRITE_BYTES}-byte write limit"),
            ));
        }
        let base_sha = match obj.get("base_sha") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(ToolError::invalid_params("base_sha must be a string")),
        };
        let create = match obj.get("create") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(ToolError::invalid_params("create must be a boolean")),
        };
        let path = vault::note_path(&self.vault, &rel)
            .ok_or_else(|| ToolError::invalid_params("invalid rel path"))?;
        let exists = path.exists();
        let new_sha = crate::sync::sha256_hex(content.as_bytes());

        // Read current content + compute expected current sha; refuse before any write.
        let current_sha = if exists {
            let current = fs::read_to_string(&path)
                .map_err(|e| ToolError::new("io_error", format!("Failed to read {rel}: {e}")))?;
            Some(crate::sync::sha256_hex(current.as_bytes()))
        } else {
            None
        };
        if exists {
            if create {
                return Err(ToolError::new("already_exists", format!("Note already exists: {rel}")));
            }
            match (&current_sha, &base_sha) {
                (Some(cur), Some(base)) if cur == base => {}
                _ => {
                    return Err(ToolError::new(
                        "version_conflict",
                        format!("base_sha does not match the current note {rel}; read it again before writing"),
                    ));
                }
            }
        } else {
            if create {
                // creation allowed; base_sha (if supplied) is ignored for a new file
            } else if base_sha.is_some() {
                return Err(ToolError::new("not_found", format!("Note not found: {rel}")));
            } else {
                return Err(ToolError::new("not_found", format!("Note not found: {rel} (use create:true to create it)")));
            }
        }

        // Optimistic re-check immediately before writing, minimizing the race window.
        if let Some(expected) = &current_sha {
            let latest = fs::read_to_string(&path)
                .map_err(|e| ToolError::new("io_error", format!("Failed to re-read {rel}: {e}")))?;
            let latest_sha = crate::sync::sha256_hex(latest.as_bytes());
            if &latest_sha != expected {
                return Err(ToolError::new(
                    "version_conflict",
                    format!("Note {rel} changed during write; retry with the new sha"),
                ));
            }
        } else if path.exists() {
            return Err(ToolError::new(
                "version_conflict",
                format!("Note {rel} was created concurrently; read it and retry"),
            ));
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| ToolError::new("io_error", format!("Failed to create parent dir: {e}")))?;
        }
        crate::state::write_private_file(&path, content.as_bytes())
            .map_err(|e| ToolError::new("io_error", format!("Failed to write {rel}: {e}")))?;
        Ok(json!({
            "ok": true,
            "rel": rel,
            "sha256": new_sha,
            "size": content.len(),
            "created": !exists,
        }))
    }

    fn audit(
        &self,
        tool: &str,
        kind: &str,
        rel: Option<&str>,
        ok: bool,
        error: Option<&str>,
        started: Instant,
    ) {
        let _ = append_audit(&self.app_dir, tool, kind, rel, ok, error, started.elapsed().as_millis() as u64);
    }
}

/// Append one content-free audit line to `app_dir/agent-audit.log` (0600, best effort).
fn append_audit(
    app_dir: &Path,
    tool: &str,
    kind: &str,
    rel: Option<&str>,
    ok: bool,
    error: Option<&str>,
    elapsed_ms: u64,
) -> std::io::Result<()> {
    fs::create_dir_all(app_dir)?;
    let path = app_dir.join("agent-audit.log");
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = json!({
        "ts": ts,
        "tool": tool,
        "kind": kind,
        "rel": rel,
        "ok": ok,
        "error": error,
        "ms": elapsed_ms,
    });
    let mut text = serde_json::to_string(&line).unwrap_or_else(|_| "{\"ok\":false}".to_string());
    text = log::redact(&text);
    text.push('\n');
    let mut opts = fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    file.write_all(text.as_bytes())?;
    file.flush()
}

fn strict_object<'a>(args: &'a Value, allowed: &[&str]) -> Result<&'a serde_json::Map<String, Value>, ToolError> {
    let obj = args
        .as_object()
        .ok_or_else(|| ToolError::invalid_params("arguments must be a JSON object"))?;
    for key in obj.keys() {
        if !allowed.iter().any(|a| a == key) {
            return Err(ToolError::invalid_params(format!("Unknown argument: {key}")));
        }
    }
    Ok(obj)
}

fn required_string(obj: &serde_json::Map<String, Value>, key: &str) -> Result<String, ToolError> {
    match obj.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(ToolError::invalid_params(format!("{key} must be a string"))),
        None => Err(ToolError::invalid_params(format!("Missing required argument: {key}"))),
    }
}

fn optional_uint(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<u64>, ToolError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| ToolError::invalid_params(format!("{key} must be a non-negative integer"))),
        Some(_) => Err(ToolError::invalid_params(format!("{key} must be a non-negative integer"))),
    }
}

/// Validate a vault-relative `.md` note path (no absolute, `.`/`..`, backslashes,
/// hidden components, NUL, or non-`.md` suffix). Returns the normalized rel.
fn validate_rel(rel: &str) -> Result<String, ToolError> {
    if rel.is_empty() {
        return Err(ToolError::invalid_params("rel must not be empty"));
    }
    if rel.starts_with('/') || rel.contains('\\') || rel.contains('\0') {
        return Err(ToolError::invalid_params("rel must be a vault-relative path using forward slashes"));
    }
    if !rel.ends_with(".md") || rel == ".md" {
        return Err(ToolError::invalid_params("rel must point to a .md file"));
    }
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." || comp.starts_with('.') {
            return Err(ToolError::invalid_params("rel contains an invalid path component"));
        }
    }
    if vault::safe_rel(rel).is_none() {
        return Err(ToolError::invalid_params("rel escapes the vault"));
    }
    Ok(rel.to_string())
}

/// Validate an optional directory filter for `list_notes`; returns a normalized
/// relative dir (empty = vault root).
fn validate_dir(dir: &str) -> Result<String, ToolError> {
    if dir.contains('\\') || dir.contains('\0') || dir.starts_with('/') {
        return Err(ToolError::invalid_params("dir must be a vault-relative directory"));
    }
    let normalized = dir.trim_matches('/');
    if normalized.is_empty() {
        return Ok(String::new());
    }
    for comp in normalized.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." || comp.starts_with('.') {
            return Err(ToolError::invalid_params("dir contains an invalid path component"));
        }
    }
    Ok(normalized.to_string())
}

/// Simple bounded line diff for `preview_note_change` (read-only).
/// Returns `(added_lines, removed_lines, unified_diff_text, truncated)`.
fn diff_summary(before: &str, after: &str) -> (usize, usize, String, bool) {
    let a: Vec<&str> = if before.is_empty() { Vec::new() } else { before.split('\n').collect() };
    let b: Vec<&str> = if after.is_empty() { Vec::new() } else { after.split('\n').collect() };
    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < a.len() - prefix && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let mut lines: Vec<(char, String)> = Vec::new();
    for line in &a[..prefix] {
        lines.push((' ', (*line).to_string()));
    }
    if mid_a.len() * mid_b.len() <= PREVIEW_LCS_CELL_LIMIT && !mid_a.is_empty() && !mid_b.is_empty() {
        let n = mid_a.len();
        let m = mid_b.len();
        let mut dp = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * (m + 1) + j] = if mid_a[i] == mid_b[j] {
                    dp[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    dp[(i + 1) * (m + 1) + j].max(dp[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0usize, 0usize);
        while i < n && j < m {
            if mid_a[i] == mid_b[j] {
                lines.push((' ', mid_a[i].to_string()));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * (m + 1) + j] >= dp[i * (m + 1) + j + 1] {
                lines.push(('-', mid_a[i].to_string()));
                i += 1;
            } else {
                lines.push(('+', mid_b[j].to_string()));
                j += 1;
            }
        }
        while i < n {
            lines.push(('-', mid_a[i].to_string()));
            i += 1;
        }
        while j < m {
            lines.push(('+', mid_b[j].to_string()));
            j += 1;
        }
    } else {
        for line in mid_a {
            lines.push(('-', (*line).to_string()));
        }
        for line in mid_b {
            lines.push(('+', (*line).to_string()));
        }
    }
    for line in &a[a.len() - suffix..] {
        lines.push((' ', (*line).to_string()));
    }
    let added = lines.iter().filter(|(p, _)| *p == '+').count();
    let removed = lines.iter().filter(|(p, _)| *p == '-').count();
    let mut diff = String::new();
    let mut truncated = false;
    for (idx, (prefix_ch, text)) in lines.into_iter().enumerate() {
        if idx >= PREVIEW_DIFF_LINES || diff.len() >= PREVIEW_DIFF_BYTES {
            truncated = true;
            break;
        }
        let line = format!("{prefix_ch}{text}\n");
        if diff.len() + line.len() > PREVIEW_DIFF_BYTES {
            truncated = true;
            break;
        }
        diff.push_str(&line);
    }
    (added, removed, diff, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-agent-tools-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup(name: &str) -> (PathBuf, AgentTools) {
        let root = tmp(name);
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(vault.join("dir")).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(vault.join("a.md"), "# A\n\nhello world\n").unwrap();
        fs::write(vault.join("dir/b.md"), "# B\n\nanother needle\n").unwrap();
        fs::write(vault.join("dir/ignore.txt"), "x").unwrap();
        (root, AgentTools::new(vault, app))
    }

    fn call(tools: &AgentTools, name: &str, args: Value, policy: &AccessPolicy) -> Result<Value, ToolError> {
        tools.call_tool(name, &args, policy)
    }

    #[test]
    fn list_tools_has_exactly_the_eight_v1_tools_and_schemas() {
        let (_root, tools) = setup("list");
        let list = tools.list_tools();
        let names: Vec<&str> = list
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "search_notes",
                "read_note",
                "list_notes",
                "check_notes",
                "list_conflicts",
                "list_templates",
                "preview_note_change",
                "write_note",
            ]
        );
        for t in &list {
            assert_eq!(t["inputSchema"]["type"], "object");
            assert!(t["inputSchema"]["properties"].is_object());
            assert_eq!(t["inputSchema"]["additionalProperties"], false);
        }
    }

    #[test]
    fn unknown_tool_and_bad_arguments_are_structured_errors() {
        let (_root, tools) = setup("badargs");
        let p = AccessPolicy::observe();
        assert_eq!(call(&tools, "nope", json!({}), &p).unwrap_err().code, "unknown_tool");
        let allow = AccessPolicy::allow_all();
        for (name, args) in [
            ("read_note", json!({})),
            ("read_note", json!({ "rel": "../a.md" })),
            ("read_note", json!({ "rel": "/a.md" })),
            ("read_note", json!({ "rel": "dir\\a.md" })),
            ("read_note", json!({ "rel": "dir/.hidden.md" })),
            ("read_note", json!({ "rel": "a.txt" })),
            ("read_note", json!({ "rel": "a.md", "bogus": 1 })),
            ("search_notes", json!({ "query": "   " })),
            ("search_notes", json!({ "query": "x", "limit": -1 })),
            ("list_notes", json!({ "dir": "../secret" })),
            ("check_notes", json!({ "paths": ["../a.md"] })),
            ("write_note", json!({ "rel": "a.md", "content": "x", "create": "yes" })),
        ] {
            let err = call(&tools, name, args, &allow).unwrap_err();
            assert_eq!(err.code, "invalid_params", "{name}: {err:?}");
        }
    }

    #[test]
    fn read_note_returns_kind_sha_size_and_utf8_slice() {
        let root = tmp("read");
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(vault.join("n.md"), "---\nkind: handoff\n---\n中文正文\n").unwrap();
        let tools = AgentTools::new(vault, app);
        let value = call(&tools, "read_note", json!({ "rel": "n.md" }), &AccessPolicy::observe()).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["rel"], "n.md");
        assert_eq!(value["kind"], "handoff");
        assert_eq!(value["size"], "---\nkind: handoff\n---\n中文正文\n".len());
        assert_eq!(value["sha256"], crate::sync::sha256_hex("---\nkind: handoff\n---\n中文正文\n".as_bytes()));
        assert_eq!(value["content"], "---\nkind: handoff\n---\n中文正文\n");
        assert_eq!(value["truncated"], false);

        // Byte offset inside a multi-byte char snaps down to a char boundary.
        let sliced = call(
            &tools,
            "read_note",
            json!({ "rel": "n.md", "offset": 22, "limit": 6 }),
            &AccessPolicy::observe(),
        )
        .unwrap();
        assert_eq!(sliced["content"], "中文");
        assert_eq!(sliced["truncated"], true);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_notes_combines_body_and_title_hits_and_respects_limit() {
        let (_root, tools) = setup("search");
        let value = call(&tools, "search_notes", json!({ "query": "needle" }), &AccessPolicy::observe()).unwrap();
        let results = value["results"].as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["rel"], "dir/b.md");
        assert_eq!(results[0]["line"], 3);

        let title = call(&tools, "search_notes", json!({ "query": "a" }), &AccessPolicy::observe()).unwrap();
        assert!(title["results"].as_array().unwrap().iter().any(|r| r["rel"] == "a.md"));
        let one = call(&tools, "search_notes", json!({ "query": "a", "limit": 1 }), &AccessPolicy::observe()).unwrap();
        assert_eq!(one["results"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn list_notes_supports_dir_filter_pagination_and_skips_non_md() {
        let (_root, tools) = setup("listnotes");
        let all = call(&tools, "list_notes", json!({}), &AccessPolicy::observe()).unwrap();
        assert_eq!(all["total"], 2);
        assert_eq!(all["notes"].as_array().unwrap().len(), 2);
        let dir = call(&tools, "list_notes", json!({ "dir": "dir" }), &AccessPolicy::observe()).unwrap();
        assert_eq!(dir["total"], 1);
        assert_eq!(dir["notes"][0]["rel"], "dir/b.md");
        assert!(dir["notes"][0]["size"].as_u64().unwrap() > 0);
        let page = call(&tools, "list_notes", json!({ "limit": 1, "offset": 1 }), &AccessPolicy::observe()).unwrap();
        assert_eq!(page["notes"].as_array().unwrap().len(), 1);
        assert_eq!(page["offset"], 1);
    }

    #[test]
    fn check_notes_matches_check_text_and_list_conflicts_templates_work() {
        let root = tmp("check");
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(vault.join("rep.md"), "---\nkind: report\n---\nno evidence here\n").unwrap();
        fs::write(vault.join("x.md"), "[[a]]\n").unwrap();
        let tools = AgentTools::new(vault, app);
        let p = AccessPolicy::observe();
        let value = call(&tools, "check_notes", json!({ "paths": ["rep.md"] }), &p).unwrap();
        let expected = check::check_text("rep.md", "---\nkind: report\n---\nno evidence here\n");
        assert_eq!(value["files"][0], serde_json::to_value(&expected).unwrap());
        let all = call(&tools, "check_notes", json!({}), &p).unwrap();
        assert_eq!(all["files"].as_array().unwrap().len(), 2);

        let conflicts = call(&tools, "list_conflicts", json!({}), &p).unwrap();
        assert_eq!(conflicts["ok"], true);
        assert_eq!(conflicts["count"], 0);
        let templates = call(&tools, "list_templates", json!({}), &p).unwrap();
        assert!(templates["templates"].as_array().unwrap().iter().any(|t| t["source"] == "builtin"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn observe_denies_write_and_allow_list_or_all_can_write() {
        let (_root, tools) = setup("writegate");
        let args = json!({ "rel": "a.md", "content": "new body\n", "base_sha": crate::sync::sha256_hex(b"# A\n\nhello world\n") });
        let denied = call(&tools, "write_note", args.clone(), &AccessPolicy::observe()).unwrap_err();
        assert_eq!(denied.code, "permission_denied");
        assert_eq!(fs::read_to_string(tools.vault.join("a.md")).unwrap(), "# A\n\nhello world\n");

        let only_other = AccessPolicy::observe().with_allow_tool("preview_note_change");
        assert_eq!(call(&tools, "write_note", args.clone(), &only_other).unwrap_err().code, "permission_denied");

        let per_tool = AccessPolicy::observe().with_allow_tool("write_note");
        let ok = call(&tools, "write_note", args.clone(), &per_tool).unwrap();
        assert_eq!(ok["ok"], true);
        assert_ne!(ok["sha256"], args["base_sha"]);
        assert_eq!(ok["created"], false);
        assert_eq!(fs::read_to_string(tools.vault.join("a.md")).unwrap(), "new body\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(tools.vault.join("a.md")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "write_note must land 0600");
        }

        let all = AccessPolicy::allow_all();
        let created = call(&tools, "write_note", json!({ "rel": "new/n.md", "content": "hi\n", "create": true }), &all).unwrap();
        assert_eq!(created["created"], true);
        let exists = call(&tools, "write_note", json!({ "rel": "new/n.md", "content": "again\n", "create": true }), &all).unwrap_err();
        assert_eq!(exists.code, "already_exists");
        assert_eq!(fs::read_to_string(tools.vault.join("new/n.md")).unwrap(), "hi\n");
    }

    #[test]
    fn write_note_version_conflict_leaves_file_untouched() {
        let (_root, tools) = setup("conflict");
        let old = fs::read_to_string(tools.vault.join("a.md")).unwrap();
        let err = call(
            &tools,
            "write_note",
            json!({ "rel": "a.md", "content": "overwrite", "base_sha": "deadbeef" }),
            &AccessPolicy::allow_all(),
        )
        .unwrap_err();
        assert_eq!(err.code, "version_conflict");
        assert_eq!(fs::read_to_string(tools.vault.join("a.md")).unwrap(), old);

        let missing = call(
            &tools,
            "write_note",
            json!({ "rel": "missing.md", "content": "x" }),
            &AccessPolicy::allow_all(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "not_found");
    }

    #[test]
    fn preview_note_change_is_pure_and_reports_shas_and_diff() {
        let (_root, tools) = setup("preview");
        let old = fs::read_to_string(tools.vault.join("a.md")).unwrap();
        let p = AccessPolicy::observe();
        let value = call(
            &tools,
            "preview_note_change",
            json!({ "rel": "a.md", "content": "# A\n\nchanged line\n" }),
            &p,
        )
        .unwrap();
        assert_eq!(value["before_sha256"], crate::sync::sha256_hex(old.as_bytes()));
        assert_eq!(value["after_sha256"], crate::sync::sha256_hex(b"# A\n\nchanged line\n"));
        assert!(value["added_lines"].as_u64().unwrap() >= 1);
        assert!(value["removed_lines"].as_u64().unwrap() >= 1);
        assert!(value["diff"].as_str().unwrap().contains("-hello world"));
        assert_eq!(fs::read_to_string(tools.vault.join("a.md")).unwrap(), old);

        let new_file = call(&tools, "preview_note_change", json!({ "rel": "fresh.md", "content": "x\n" }), &p).unwrap();
        assert!(!tools.vault.join("fresh.md").exists());
        assert_eq!(new_file["before_sha256"], crate::sync::sha256_hex(b""));
    }

    #[test]
    fn audit_log_contains_metadata_but_no_body_or_key() {
        let root = tmp("audit");
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(vault.join("a.md"), "old\n").unwrap();
        let tools = AgentTools::new(vault, app.clone());
        let secret_body = "body-UNIQUE-SECRET-12345";
        let _ = call(
            &tools,
            "preview_note_change",
            json!({ "rel": "a.md", "content": secret_body }),
            &AccessPolicy::observe(),
        )
        .unwrap();
        let err = call(&tools, "write_note", json!({ "rel": "a.md", "content": "sk-supersecretkey1234567890", "base_sha": "x" }), &AccessPolicy::observe()).unwrap_err();
        assert_eq!(err.code, "permission_denied");
        let audit = fs::read_to_string(app.join("agent-audit.log")).unwrap();
        assert!(audit.contains("preview_note_change"));
        assert!(audit.contains("\"kind\":\"write\""));
        assert!(audit.contains("permission_denied"));
        assert!(!audit.contains(secret_body));
        assert!(!audit.contains("sk-supersecretkey1234567890"));
        assert!(!audit.contains("sk-supersecret"));
        let lines: Vec<&str> = audit.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let v: Value = serde_json::from_str(line).unwrap();
            assert!(v.get("ts").is_some());
            assert!(v.get("tool").is_some());
            assert!(v.get("ok").is_some());
            assert!(v.get("ms").is_some());
            assert!(v.get("content").is_none());
        }
    }

    #[test]
    fn oversized_output_and_write_are_rejected() {
        let (_root, tools) = setup("limits");
        let p = AccessPolicy::observe();
        let huge = "x".repeat(MAX_WRITE_BYTES + 1);
        let err = call(&tools, "preview_note_change", json!({ "rel": "a.md", "content": huge }), &p).unwrap_err();
        assert_eq!(err.code, "too_large");

        let root = tmp("outlimit");
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&app).unwrap();
        // Many long paths in list_notes produce > 256 KiB in one page.
        for i in 0..1000 {
            let dir = vault.join(format!("{}-{}", "d".repeat(240), i));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("note.md"), "x").unwrap();
        }
        let tools = AgentTools::new(vault, app);
        let value = call(&tools, "list_notes", json!({ "limit": 1000 }), &AccessPolicy::observe());
        match &value {
            Err(e) => assert_eq!(e.code, "too_large", "{value:?}"),
            Ok(_) => panic!("expected too_large, got {value:?}"),
        }
        let _ = fs::remove_dir_all(&root);
    }
}
