//! Plugin host: a plugin is a directory with a `plugin.json` manifest and an
//! optional subprocess entry point speaking JSON over stdio (protocol v1).
//!
//! Layout (see `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §3):
//!
//! ```text
//! app_dir/plugins/<id>/plugin.json      manifest (required)
//! app_dir/plugins/<id>/README.md        docs for humans and AI
//! app_dir/plugins/<id>/templates/*.md   recipe templates (optional)
//! app_dir/plugins.json                 {enabled: [ids], bindings: {id: value}}
//! app_dir/plugin-data/<id>/config.json  per-plugin user config (overrides defaults)
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Protocol major version understood by this host.
pub const PLUGIN_API: u32 = 1;
/// Timeout used when the manifest does not set `timeout_secs`.
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
/// Upper bound for `timeout_secs` (an hour is plenty for a note action).
pub const MAX_TIMEOUT_SECS: u64 = 3600;
/// Cap on captured stdout/stderr per plugin invocation (8 MiB); excess is drained
/// and rejected instead of growing memory without bound.
const MAX_PLUGIN_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

const ALLOWED_TYPES: [&str; 3] = ["recipe", "publish", "command"];
const ALLOWED_PERMISSIONS: [&str; 4] = ["vault.read", "vault.write", "net", "process"];

/// Cap for `app_dir/plugin-audit.log`; past it the file rotates to `.1` (one
/// generation, like `runenote.log`). Audit lines are tiny, so this holds
/// thousands of runs.
pub const MAX_PLUGIN_AUDIT_BYTES: u64 = 256 * 1024;

/// Whether enabling a plugin should ask the user first. Anything beyond
/// `vault.read` can change the vault or the machine, and an unknown future
/// permission is treated as sensitive rather than silently allowed.
pub fn requires_permission_confirmation(permissions: &[String]) -> bool {
    permissions
        .iter()
        .any(|permission| permission.as_str() != "vault.read")
}

/// One entry of the manifest `config` list. `default` is only a default: the
/// value a plugin actually receives comes from `plugin-data/<id>/config.json`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ConfigField {
    #[serde(default)]
    pub key: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
}

/// `plugins/<id>/plugin.json`. Unknown fields are ignored (forward compatibility).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PluginManifest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub api: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub config: Vec<ConfigField>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Persisted state in `app_dir/plugins.json`. Missing file = everything off.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PluginsState {
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub bindings: BTreeMap<String, serde_json::Value>,
}

/// A scanned plugin directory: a valid manifest, or the errors that stopped it.
#[derive(Clone, Debug)]
pub struct PluginEntry {
    pub dir: PathBuf,
    pub manifest: Option<PluginManifest>,
    pub errors: Vec<String>,
}

impl PluginEntry {
    /// Manifest id, falling back to the directory name so an invalid plugin is
    /// still identifiable in `plugins list`.
    pub fn id(&self) -> String {
        self.manifest
            .as_ref()
            .map(|m| m.id.clone())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| {
                self.dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
    }
}

pub fn plugins_dir(app_dir: &Path) -> PathBuf {
    app_dir.join("plugins")
}

pub fn plugins_state_path(app_dir: &Path) -> PathBuf {
    app_dir.join("plugins.json")
}

pub fn plugin_data_dir(app_dir: &Path, id: &str) -> PathBuf {
    app_dir.join("plugin-data").join(id)
}

/// An id is used as a directory name, so keep it to one safe path segment.
fn valid_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Structural checks shared by [`validate_plugin_dir`]. Returns every problem,
/// so one run shows the whole list instead of failing one at a time.
pub fn validate_manifest(manifest: &PluginManifest) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let id = manifest.id.trim();
    if id.is_empty() {
        errors.push("id 不能为空".to_string());
    } else if !valid_plugin_id(id) {
        errors.push(format!(
            "id 不安全: {id:?}（只允许字母、数字、.、_、-，且不能以 . 开头）"
        ));
    }
    if manifest.api != PLUGIN_API {
        errors.push(format!(
            "不支持的 api 版本: {}（当前只支持 {PLUGIN_API}）",
            manifest.api
        ));
    }
    let types: Vec<&str> = manifest
        .types
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    if types.is_empty() {
        errors.push("types 不能为空（recipe/publish/command）".to_string());
    }
    for kind in &types {
        if !ALLOWED_TYPES.contains(kind) {
            errors.push(format!(
                "未知插件类型: {kind}（允许 recipe/publish/command）"
            ));
        }
    }
    let needs_command = types.iter().any(|kind| *kind != "recipe");
    if needs_command
        && (manifest.command.is_empty() || manifest.command[0].trim().is_empty())
    {
        errors.push("publish/command 插件必须声明非空 command".to_string());
    }
    for permission in &manifest.permissions {
        if !ALLOWED_PERMISSIONS.contains(&permission.as_str()) {
            errors.push(format!(
                "未知权限: {permission}（允许 vault.read/vault.write/net/process）"
            ));
        }
    }
    if let Some(secs) = manifest.timeout_secs {
        if secs == 0 || secs > MAX_TIMEOUT_SECS {
            errors.push(format!(
                "timeout_secs 必须在 1..={MAX_TIMEOUT_SECS} 之间，当前 {secs}"
            ));
        }
    }
    errors
}

/// Read and validate `dir/plugin.json`.
pub fn validate_plugin_dir(dir: &Path) -> Result<PluginManifest, Vec<String>> {
    let path = dir.join("plugin.json");
    if !path.is_file() {
        return Err(vec![format!("缺少 plugin.json: {}", path.display())]);
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => return Err(vec![format!("无法读取 plugin.json: {e}")]),
    };
    let manifest: PluginManifest = match serde_json::from_str(&text) {
        Ok(manifest) => manifest,
        Err(e) => return Err(vec![format!("plugin.json 不是有效 JSON 清单: {e}")]),
    };
    let errors = validate_manifest(&manifest);
    if errors.is_empty() {
        Ok(manifest)
    } else {
        Err(errors)
    }
}

/// Scan `app_dir/plugins/*/plugin.json`, sorted by id (directory order breaks
/// ties). Directories without a manifest are not plugins and are skipped.
pub fn scan_plugins(app_dir: &Path) -> Vec<PluginEntry> {
    let root = plugins_dir(app_dir);
    let Ok(read) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = read
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    let mut entries: Vec<PluginEntry> = Vec::new();
    for dir in dirs {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.starts_with('.') || !dir.join("plugin.json").is_file() {
            continue;
        }
        match validate_plugin_dir(&dir) {
            Ok(manifest) => entries.push(PluginEntry {
                dir,
                manifest: Some(manifest),
                errors: Vec::new(),
            }),
            Err(errors) => entries.push(PluginEntry {
                dir,
                manifest: None,
                errors,
            }),
        }
    }
    entries.sort_by(|a, b| a.id().cmp(&b.id()).then_with(|| a.dir.cmp(&b.dir)));
    entries
}

pub fn load_plugins_state(app_dir: &Path) -> Result<PluginsState, String> {
    let path = plugins_state_path(app_dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PluginsState::default()),
        Err(e) => return Err(format!("无法读取 {}: {e}", path.display())),
    };
    serde_json::from_str(&text).map_err(|e| format!("{} 不是有效 JSON: {e}", path.display()))
}

pub fn save_plugins_state(app_dir: &Path, state: &PluginsState) -> Result<(), String> {
    fs::create_dir_all(app_dir).map_err(|e| e.to_string())?;
    let body = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    // Atomic write (tmp + rename), readable JSON, 0600 like the other app files.
    crate::state::write_private_file(&plugins_state_path(app_dir), body.as_bytes())
        .map_err(|e| e.to_string())
}

pub fn plugin_enabled(state: &PluginsState, id: &str) -> bool {
    state.enabled.iter().any(|enabled| enabled == id)
}

/// Turn a plugin on or off and persist the sorted `enabled` list.
pub fn set_enabled(app_dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let mut state = load_plugins_state(app_dir)?;
    state.enabled.retain(|existing| existing != id);
    if enabled {
        state.enabled.push(id.to_string());
        state.enabled.sort();
        state.enabled.dedup();
    }
    save_plugins_state(app_dir, &state)
}

/// Find a valid plugin by manifest id or directory name.
pub fn resolve_plugin(app_dir: &Path, id: &str) -> Result<(PathBuf, PluginManifest), String> {
    for entry in scan_plugins(app_dir) {
        let dir_name = entry
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if entry.id() != id && dir_name != id {
            continue;
        }
        if !entry.errors.is_empty() {
            return Err(format!("插件 {id} 清单无效: {}", entry.errors.join("; ")));
        }
        if let Some(manifest) = entry.manifest {
            return Ok((entry.dir, manifest));
        }
    }
    Err(format!(
        "找不到插件: {id}（目录 {}）",
        plugins_dir(app_dir).join(id).display()
    ))
}

/// Manifest config defaults overlaid with `plugin-data/<id>/config.json`.
fn plugin_config(data_dir: &Path, manifest: &PluginManifest) -> Result<serde_json::Value, String> {
    let mut values = serde_json::Map::new();
    for field in &manifest.config {
        if field.key.trim().is_empty() {
            continue;
        }
        if let Some(default) = &field.default {
            values.insert(field.key.clone(), default.clone());
        }
    }
    let path = data_dir.join("config.json");
    if path.is_file() {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let overrides: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("{} 不是有效 JSON: {e}", path.display()))?;
        match overrides {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    values.insert(key, value);
                }
            }
            _ => {
                return Err(format!("{} 必须是 JSON 对象", path.display()));
            }
        }
    }
    Ok(serde_json::Value::Object(values))
}

/// Path to `app_dir/plugin-data/<id>/config.json`.
pub fn plugin_config_path(app_dir: &Path, id: &str) -> PathBuf {
    plugin_data_dir(app_dir, id).join("config.json")
}

/// Resolve the effective config for a plugin: manifest defaults overlaid with
/// `plugin-data/<id>/config.json`. JSON 损坏返回 Err，不静默。
pub fn effective_plugin_config(
    app_dir: &Path,
    manifest: &PluginManifest,
) -> Result<serde_json::Value, String> {
    let data_dir = plugin_data_dir(app_dir, &manifest.id);
    plugin_config(&data_dir, manifest)
}

/// Save per-plugin config values to `plugin-data/<id>/config.json`.
/// Only declared keys are updated; existing unknown keys are preserved.
/// Rejects undeclared/empty keys; atomic write (0600) via
/// [`crate::state::write_private_file`]; corrupt existing config is not
/// clobbered.
pub fn save_plugin_config(
    app_dir: &Path,
    manifest: &PluginManifest,
    values: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let declared: std::collections::BTreeSet<&str> = manifest
        .config
        .iter()
        .map(|f| f.key.as_str())
        .collect();
    for key in values.keys() {
        if key.trim().is_empty() {
            return Err("配置 key 不能为空".to_string());
        }
        if !declared.contains(key.as_str()) {
            return Err(format!("未声明的配置 key: {key}"));
        }
    }

    let path = plugin_config_path(app_dir, &manifest.id);
    let data_dir = plugin_data_dir(app_dir, &manifest.id);
    fs::create_dir_all(&data_dir)
        .map_err(|e| format!("无法创建插件数据目录 {}: {e}", data_dir.display()))?;

    let mut existing: serde_json::Map<String, serde_json::Value> = if path.is_file() {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let v: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("{} 不是有效 JSON，拒绝覆盖: {e}", path.display()))?;
        match v {
            serde_json::Value::Object(map) => map,
            _ => {
                return Err(format!(
                    "{} 不是 JSON 对象，拒绝覆盖",
                    path.display()
                ));
            }
        }
    } else {
        serde_json::Map::new()
    };

    for (key, value) in values {
        existing.insert(key.clone(), value.clone());
    }

    let body = serde_json::to_string_pretty(&serde_json::Value::Object(existing))
        .map_err(|e| e.to_string())?;
    crate::state::write_private_file(&path, body.as_bytes()).map_err(|e| e.to_string())
}

/// `plugins config get <id> [key]`: the effective config (manifest defaults
/// overlaid with saved values), or one key of it.
pub fn plugin_config_get(
    app_dir: &Path,
    id: &str,
    key: Option<&str>,
) -> Result<serde_json::Value, String> {
    let (_, manifest) = resolve_plugin(app_dir, id)?;
    let effective = effective_plugin_config(app_dir, &manifest)?;
    match key {
        Some(key) => {
            // Declared keys are known even before a value exists; null means
            // "no default and nothing saved yet".
            if !manifest.config.iter().any(|field| field.key == key) {
                return Err(format!(
                    "未知配置 key: {key}（插件 {} 未声明）",
                    manifest.id
                ));
            }
            let value = effective
                .get(key)
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            Ok(serde_json::json!({
                "ok": true,
                "id": manifest.id,
                "key": key,
                "value": value,
            }))
        }
        None => Ok(serde_json::json!({
            "ok": true,
            "id": manifest.id,
            "config": effective,
        })),
    }
}

/// `plugins config set <id> <key> <value>`: parse `value` with the field's
/// declared type rules and persist it through [`save_plugin_config`].
pub fn plugin_config_set(
    app_dir: &Path,
    id: &str,
    key: &str,
    raw: &str,
) -> Result<serde_json::Value, String> {
    let (_, manifest) = resolve_plugin(app_dir, id)?;
    let field = manifest
        .config
        .iter()
        .find(|field| field.key == key)
        .ok_or_else(|| format!("未知配置 key: {key}（插件 {} 未声明）", manifest.id))?;
    let kind = if field.kind.trim().is_empty() {
        "string"
    } else {
        field.kind.as_str()
    };
    let value = parse_config_input(kind, raw).map_err(|e| format!("配置 {key}: {e}"))?;
    let mut values = serde_json::Map::new();
    values.insert(key.to_string(), value.clone());
    save_plugin_config(app_dir, &manifest, &values)?;
    Ok(serde_json::json!({
        "ok": true,
        "id": manifest.id,
        "key": key,
        "value": value,
    }))
}

/// Parse a user-typed config value for a given field kind.
///
/// - `string`（默认/未知）→ JSON 字符串，原文保留；
/// - `number`/`integer`/`float` → JSON 数字（解析失败报错）；
/// - `boolean`/`bool` → JSON 布尔（true/false/1/0/yes/no/on/off，大小写不敏感）；
/// - `json` → 解析任意 JSON；
/// - 空字符串对 number/boolean 报错。
pub fn parse_config_input(kind: &str, raw: &str) -> Result<serde_json::Value, String> {
    match kind {
        "string" => Ok(serde_json::Value::String(raw.to_string())),
        "number" | "integer" | "float" => {
            if raw.trim().is_empty() {
                return Err("数值不能为空".to_string());
            }
            let trimmed = raw.trim();
            if let Ok(n) = trimmed.parse::<i64>() {
                return Ok(serde_json::Value::Number(
                    serde_json::Number::from(n),
                ));
            }
            let n: f64 = trimmed
                .parse()
                .map_err(|_| format!("不是有效数字: {raw}"))?;
            let num = serde_json::Number::from_f64(n)
                .ok_or_else(|| format!("不是有效数字: {raw}"))?;
            Ok(serde_json::Value::Number(num))
        }
        "boolean" | "bool" => {
            let lower = raw.trim().to_ascii_lowercase();
            if lower.is_empty() {
                return Err("布尔值不能为空".to_string());
            }
            let b = match lower.as_str() {
                "true" | "1" | "yes" | "y" | "on" => true,
                "false" | "0" | "no" | "n" | "off" => false,
                _ => return Err(format!("不是有效布尔值: {raw}")),
            };
            Ok(serde_json::Value::Bool(b))
        }
        "json" => serde_json::from_str(raw)
            .map_err(|e| format!("不是有效 JSON: {e}")),
        _ => Ok(serde_json::Value::String(raw.to_string())),
    }
}

/// Spawn `manifest.command` (never through a shell, cwd = plugin dir), write
/// `input` as JSON on stdin, and return the last non-empty stdout line parsed as
/// JSON. `config` is filled from the manifest defaults + per-plugin config file.
///
/// Every invocation also appends one redacted line to
/// [`plugin_audit_path`] (success, failure or timeout).
pub fn run_plugin(
    app_dir: &Path,
    vault: &Path,
    plugin_dir: &Path,
    manifest: &PluginManifest,
    input: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let result = run_plugin_inner(app_dir, vault, plugin_dir, manifest, input);
    audit_run(app_dir, manifest, input, &result);
    result
}

/// `app_dir/plugin-audit.log`: one line per plugin execution.
pub fn plugin_audit_path(app_dir: &Path) -> PathBuf {
    app_dir.join("plugin-audit.log")
}

/// One audit line: time, plugin id, action, dry_run, ok and a short redacted
/// error summary. Never the payload, environment or full plugin output.
fn format_audit_line(
    id: &str,
    action: &str,
    dry_run: bool,
    result: &Result<serde_json::Value, String>,
) -> String {
    let ok = result.is_ok();
    let mut line = format!(
        "{} plugin={} action={} dry_run={} ok={}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        audit_field(id, 64),
        audit_field(action, 64),
        dry_run,
        ok
    );
    if let Err(error) = result {
        let summary = audit_field(error, 200);
        if !summary.is_empty() {
            line.push_str(&format!(" error=\"{summary}\""));
        }
    }
    line.push('\n');
    line
}

/// Redact and flatten a free-form value so it cannot break the one-line format
/// or carry credentials/content into the audit log.
fn audit_field(value: &str, max_chars: usize) -> String {
    let redacted = crate::log::redact(value);
    let flattened: String = redacted
        .chars()
        .map(|c| if c.is_control() || c == '"' { ' ' } else { c })
        .collect();
    let trimmed = flattened.trim();
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn append_audit_limited(app_dir: &Path, line: &str, limit: u64) {
    let path = plugin_audit_path(app_dir);
    if fs::metadata(&path).map(|m| m.len() >= limit).unwrap_or(false) {
        let rotated = app_dir.join("plugin-audit.log.1");
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&path, &rotated);
    }
    if fs::create_dir_all(app_dir).is_err() {
        return;
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

fn audit_run(
    app_dir: &Path,
    manifest: &PluginManifest,
    input: &serde_json::Value,
    result: &Result<serde_json::Value, String>,
) {
    let action = input
        .get("action")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("-");
    let dry_run = input
        .get("dry_run")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let line = format_audit_line(&manifest.id, action, dry_run, result);
    append_audit_limited(app_dir, &line, MAX_PLUGIN_AUDIT_BYTES);
}

fn run_plugin_inner(
    app_dir: &Path,
    vault: &Path,
    plugin_dir: &Path,
    manifest: &PluginManifest,
    input: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if manifest.command.is_empty() || manifest.command[0].trim().is_empty() {
        return Err(format!("插件 {} 没有可执行的 command", manifest.id));
    }
    let data_dir = plugin_data_dir(app_dir, &manifest.id);
    fs::create_dir_all(&data_dir)
        .map_err(|e| format!("无法创建插件数据目录 {}: {e}", data_dir.display()))?;
    let config = plugin_config(&data_dir, manifest)?;
    let mut payload = input.clone();
    match payload.as_object_mut() {
        Some(object) => {
            object.insert("config".to_string(), config);
        }
        None => return Err("插件输入必须是 JSON 对象".to_string()),
    }

    let mut command = Command::new(&manifest.command[0]);
    crate::winproc::hide_console(&mut command);
    command
        .args(&manifest.command[1..])
        .current_dir(plugin_dir)
        .env("RUNENOTE_APP_DIR", app_dir)
        .env("RUNENOTE_VAULT", vault)
        .env("RUNENOTE_PLUGIN_ID", &manifest.id)
        .env("RUNENOTE_PLUGIN_DATA_DIR", &data_dir)
        .env("RUNENOTE_PLUGIN_API", PLUGIN_API.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("无法启动插件命令 {:?}: {e}", manifest.command[0]))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取插件 stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取插件 stderr".to_string())?;
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    let _stdout_reader = thread::spawn(move || {
        let _ = stdout_tx.send(read_capped(stdout, MAX_PLUGIN_OUTPUT_BYTES));
    });
    let _stderr_reader = thread::spawn(move || {
        let _ = stderr_tx.send(read_capped(stderr, MAX_PLUGIN_OUTPUT_BYTES));
    });

    let payload_text = serde_json::to_string(&payload)
        .map_err(|e| format!("无法序列化插件输入: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // Write stdin on its own thread so a plugin that fills stdout before reading
        // stdin cannot deadlock the host. A plugin may also exit early: that is
        // reported via its exit status / output, not as a broken-pipe panic here.
        let _stdin_writer = thread::spawn(move || {
            let _ = stdin.write_all(payload_text.as_bytes());
            let _ = stdin.flush();
        });
    }

    let timeout = Duration::from_secs(
        manifest
            .timeout_secs
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .max(1),
    );
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待插件进程失败: {e}"));
            }
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        thread::sleep(Duration::from_millis(10));
    };

    if timed_out {
        // Do not join reader threads here: a grandchild can keep a pipe open and block
        // the join forever. Wait briefly for stderr, then return the timeout error.
        let stderr_summary = stderr_rx
            .recv_timeout(Duration::from_millis(200))
            .ok()
            .map(|(bytes, _)| summarize_stderr(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default();
        let suffix = if stderr_summary.is_empty() {
            String::new()
        } else {
            format!("：{stderr_summary}")
        };
        return Err(format!("插件执行超时（{} 秒）{suffix}", timeout.as_secs()));
    }
    let (stdout_bytes, stdout_truncated) = match stdout_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(read) => read,
        Err(_) => return Err("插件 stdout 管道在进程结束后仍未关闭".to_string()),
    };
    let (stderr_bytes, stderr_truncated) = stderr_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes).to_string();
    let stderr = String::from_utf8_lossy(&stderr_bytes).to_string();
    let stderr_suffix = {
        let summary = summarize_stderr(&stderr);
        if summary.is_empty() {
            String::new()
        } else {
            format!("：{summary}")
        }
    };
    if stdout_truncated || stderr_truncated {
        return Err(format!(
            "插件输出超过 {} MiB 上限{stderr_suffix}",
            MAX_PLUGIN_OUTPUT_BYTES / (1024 * 1024)
        ));
    }
    let Some(status) = status else {
        return Err("插件进程状态未知".to_string());
    };

    let last_line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if last_line.is_empty() {
        return Err(format!(
            "插件没有在 stdout 输出 JSON 结果（{}）{stderr_suffix}",
            exit_label(&status)
        ));
    }
    let value: serde_json::Value = serde_json::from_str(last_line).map_err(|e| {
        format!(
            "插件输出的最后一行不是有效 JSON: {e}{stderr_suffix}"
        )
    })?;
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
        let message = value
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("插件返回 ok:false");
        return Err(message.to_string());
    }
    if !status.success() {
        return Err(format!(
            "插件执行失败（{}）{stderr_suffix}",
            exit_label(&status)
        ));
    }
    Ok(value)
}

fn read_capped(mut reader: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if kept.len() < limit {
                    let take = (limit - kept.len()).min(n);
                    kept.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (kept, truncated)
}

fn exit_label(status: &std::process::ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("退出码 {code}"),
        None => "被信号终止".to_string(),
    }
}

/// Keep only the tail of stderr (last lines, bounded length) for error messages.
fn summarize_stderr(stderr: &str) -> String {
    let text = stderr.trim();
    if text.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let tail = &lines[lines.len().saturating_sub(8)..];
    let joined = tail.join("\n");
    let mut summary: String = joined.chars().take(800).collect();
    if joined.chars().count() > 800 {
        summary.push('…');
    }
    redact_secrets(&summary)
}

/// Best-effort redaction so a plugin that logs a token does not leak it through
/// an error message. We never print the environment we pass to plugins.
fn redact_secrets(text: &str) -> String {
    text.lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let sensitive = [
                "token",
                "secret",
                "password",
                "api_key",
                "apikey",
                "authorization",
            ]
            .iter()
            .any(|marker| lower.contains(marker));
            if !sensitive {
                return line.to_string();
            }
            match line.find(|c: char| c == '=' || c == ':') {
                Some(pos) => format!("{}[redacted]", &line[..=pos]),
                None => "[redacted]".to_string(),
            }
        })
        .collect::<Vec<String>>()
        .join("\n")
}

fn note_full_path(vault: &Path, note_path: &str) -> Result<PathBuf, String> {
    let raw = Path::new(note_path.trim());
    if raw.is_absolute() {
        return Err(format!("非法笔记路径（必须是 vault 内相对路径）: {note_path}"));
    }
    let rel = note_path.trim().trim_start_matches("./");
    crate::vault::note_path(vault, rel).ok_or_else(|| format!("非法笔记路径: {note_path}"))
}

fn note_display_path(vault: &Path, path: &Path, original: &str) -> String {
    match path.strip_prefix(vault) {
        Ok(rel) => rel
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<String>>()
            .join("/"),
        Err(_) => original.to_string(),
    }
}

fn frontmatter_object(content: &str) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (key, value) in crate::vault::parse_frontmatter_fields(content) {
        map.insert(key, serde_json::Value::String(value));
    }
    serde_json::Value::Object(map)
}

fn note_title(content: &str, path: &Path) -> String {
    let fields = crate::vault::parse_frontmatter_fields(content);
    if let Some((_, title)) = fields.iter().find(|(key, _)| key == "title") {
        if !title.trim().is_empty() {
            return title.trim().to_string();
        }
    }
    let (_, body) = crate::vault::split_frontmatter(content);
    for line in body.lines() {
        let line = line.trim();
        if let Some(heading) = line.strip_prefix("# ") {
            if !heading.trim().is_empty() {
                return heading.trim().to_string();
            }
        }
    }
    path.file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "note".to_string())
}

/// Publish one vault note through an enabled `publish` plugin. Returns the
/// plugin's output JSON (`ok`, `message`, `url`, `detail`, …).
pub fn publish_note(
    app_dir: &Path,
    vault: &Path,
    id: &str,
    note_path: &str,
    dry_run: bool,
) -> Result<serde_json::Value, String> {
    let (dir, manifest) = resolve_plugin(app_dir, id)?;
    if !manifest.types.iter().any(|kind| kind == "publish") {
        return Err(format!("插件 {id} 不支持 publish 类型"));
    }
    let state = load_plugins_state(app_dir)?;
    if !plugin_enabled(&state, &manifest.id) {
        return Err(format!(
            "插件未启用: {}（先 runenote plugins enable {}）",
            manifest.id, manifest.id
        ));
    }
    let path = note_full_path(vault, note_path)?;
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("无法读取笔记 {}: {e}", path.display()))?;
    let input = serde_json::json!({
        "action": "publish",
        "note": {
            "path": note_display_path(vault, &path, note_path),
            "title": note_title(&content, &path),
            "content": content,
            "frontmatter": frontmatter_object(&content),
        },
        "dry_run": dry_run,
    });
    run_plugin(app_dir, vault, &dir, &manifest, &input)
}

/// Exercise a plugin without requiring it to be enabled:
/// recipe checks the directory, publish/command run the protocol with fixtures.
pub fn test_plugin(
    app_dir: &Path,
    vault: &Path,
    id: &str,
    dry_run: bool,
) -> Result<serde_json::Value, String> {
    let (dir, manifest) = resolve_plugin(app_dir, id)?;
    let has = |kind: &str| manifest.types.iter().any(|t| t == kind);
    if has("publish") {
        let input = serde_json::json!({
            "action": "publish",
            "note": {
                "path": "plugin-test/fixture.md",
                "title": "Plugin test",
                "content": "---\nkind: note\ntags: [test]\n---\n\n# Plugin test\n\nFixture body.\n",
                "frontmatter": {"kind": "note", "tags": "[test]"},
            },
            "dry_run": dry_run,
        });
        return run_plugin(app_dir, vault, &dir, &manifest, &input);
    }
    if has("command") {
        let input = serde_json::json!({"action": "run", "args": [], "note": null});
        return run_plugin(app_dir, vault, &dir, &manifest, &input);
    }
    if has("recipe") {
        return test_recipe(&dir, &manifest);
    }
    Err(format!("插件 {id} 没有可测试的类型"))
}

fn test_recipe(dir: &Path, manifest: &PluginManifest) -> Result<serde_json::Value, String> {
    let readme = dir.join("README.md");
    if !readme.is_file() {
        return Err(format!("recipe 插件缺少 README.md: {}", readme.display()));
    }
    let mut templates: Vec<String> = Vec::new();
    if let Ok(read) = fs::read_dir(dir.join("templates")) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
                if let Some(name) = path.file_name() {
                    templates.push(name.to_string_lossy().to_string());
                }
            }
        }
    }
    templates.sort();
    Ok(serde_json::json!({
        "ok": true,
        "id": manifest.id,
        "types": manifest.types,
        "templates": templates,
        "message": if templates.is_empty() { "recipe 插件目录有效（无 templates）" } else { "recipe 插件目录有效" },
    }))
}

fn plugins_help() -> String {
    format!(
        "RuneNote 插件命令\n\n\
USAGE:\n  runenote plugins list [--json]\n  runenote plugins validate <dir|id> [--json]\n  runenote plugins add <dir> [--dry-run] [--enable] [--force] [--json]\n  runenote plugins remove <id> [--dry-run] [--purge-data] [--json]\n  runenote plugins test <id> [--dry-run] [--json]\n  runenote plugins enable <id>\n  runenote plugins disable <id>\n  runenote plugins run <id> [--json] [-- <插件参数...>]\n  runenote plugins config get <id> [key] [--json]\n  runenote plugins config set <id> <key> <value> [--json]\n  runenote publish <id> <note-path> [--dry-run] [--json]\n\n\
OPTIONS:\n  --vault <path>   指定 vault（也可用 RUNENOTE_VAULT，默认 {}）\n  --json           输出 JSON\n  --dry-run        只预览（add / remove / test / publish），不写入\n  --purge-data     remove 时同时删除 plugin-data/<id>（默认保留用户配置）\n  --enable         add 复制成功后启用插件\n  --force          add 覆盖已存在的同名插件\n",
        crate::state::default_vault_path().display()
    )
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

fn positionals(args: &[String]) -> Vec<&str> {
    args.iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect()
}

fn print_json(value: &serde_json::Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(e) => eprintln!("无法序列化 JSON: {e}"),
    }
}

fn error_payload(message: &str) -> serde_json::Value {
    serde_json::json!({"ok": false, "error": message})
}

fn error_exit(json: bool, message: &str) -> i32 {
    if json {
        print_json(&error_payload(message));
    } else {
        eprintln!("错误: {message}");
    }
    1
}

fn usage_error(json: bool, message: &str) -> i32 {
    if json {
        print_json(&error_payload(message));
    } else {
        eprintln!("错误: {message}");
    }
    2
}

fn split_global(args: &[String]) -> (Vec<String>, Option<PathBuf>) {
    let mut rest: Vec<String> = Vec::new();
    let mut vault: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--vault" {
            if let Some(value) = args.get(i + 1) {
                vault = Some(PathBuf::from(value));
                i += 2;
                continue;
            }
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            vault = Some(PathBuf::from(value));
            i += 1;
            continue;
        }
        rest.push(arg.clone());
        i += 1;
    }
    (rest, vault)
}

fn resolve_vault(vault: Option<PathBuf>) -> PathBuf {
    vault
        .or_else(|| {
            std::env::var("RUNENOTE_VAULT")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(crate::state::default_vault_path)
}

fn plugin_target_dir(app_dir: &Path, target: &str) -> PathBuf {
    let by_id = plugins_dir(app_dir).join(target);
    if by_id.is_dir() {
        by_id
    } else {
        PathBuf::from(target)
    }
}

/// Names never copied by `plugins add`: VCS metadata and runtime caches/state are
/// machine-local (or plain noise) and can be large. `plugin-data` belongs in
/// `app_dir/plugin-data/<id>`, never inside the plugin source.
fn skip_install_entry(name: &str) -> bool {
    const SKIPPED: [&str; 7] = [
        ".git",
        "plugin-data",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".ruff_cache",
        ".DS_Store",
    ];
    SKIPPED.contains(&name) || name.ends_with(".pyc") || name.ends_with(".tmp")
}

/// Walk a plugin source directory and return the relative paths of the regular
/// files `plugins add` would copy (sorted). Symbolic links are rejected instead
/// of followed, so an install can never read or write outside the plugin tree;
/// sockets/FIFOs/devices are skipped.
fn collect_plugin_files(source: &Path) -> Result<Vec<PathBuf>, String> {
    fn walk(dir: &Path, rel: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        let read =
            fs::read_dir(dir).map_err(|e| format!("无法读取源目录 {}: {e}", dir.display()))?;
        let mut entries: Vec<fs::DirEntry> = read.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            if skip_install_entry(&name.to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            let rel_path = rel.join(&name);
            let meta = fs::symlink_metadata(&path)
                .map_err(|e| format!("无法读取源文件 {}: {e}", path.display()))?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                return Err(format!("源目录包含符号链接，拒绝安装: {}", path.display()));
            }
            if kind.is_dir() {
                walk(&path, &rel_path, files)?;
            } else if kind.is_file() {
                files.push(rel_path);
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    walk(source, Path::new(""), &mut files)?;
    files.sort();
    Ok(files)
}

/// Remove a staging/backup path whatever it is (directory, file or dangling link).
fn remove_any(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = fs::remove_file(path);
        }
        Err(_) => {}
    }
}

/// 只删除 `dir` 本身及其子条目，且**从不跟随符号链接**：目录或任何子条目
/// 一旦是符号链接，只 unlink 链接条目本身，绝不进入或删除链接所指的目录，
/// 所以删除永远不会越过 `app_dir`。
fn remove_dir_no_follow(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("无法检查 {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("拒绝跟随符号链接: {}", dir.display()));
    }
    if meta.is_dir() {
        let read = fs::read_dir(dir)
            .map_err(|e| format!("无法读取目录 {}: {e}", dir.display()))?;
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let kind = fs::symlink_metadata(&path)
                .map_err(|e| format!("无法读取 {}: {e}", path.display()))?
                .file_type();
            if kind.is_symlink() {
                // 只删掉链接条目，不碰链接指向的目标。
                fs::remove_file(&path)
                    .map_err(|e| format!("无法删除符号链接 {}: {e}", path.display()))?;
            } else if kind.is_dir() {
                remove_dir_no_follow(&path)?;
            } else {
                fs::remove_file(&path)
                    .map_err(|e| format!("无法删除 {}: {e}", path.display()))?;
            }
        }
        fs::remove_dir(dir)
            .map_err(|e| format!("无法删除目录 {}: {e}", dir.display()))?;
    } else {
        fs::remove_file(dir)
            .map_err(|e| format!("无法删除 {}: {e}", dir.display()))?;
    }
    Ok(())
}

/// `plugins add <dir>`: validate `<dir>/plugin.json` and copy the plugin into
/// `app_dir/plugins/<id>`.
///
/// Safety rules:
/// - the id comes from the validated manifest and must be one safe path segment
///   (letters/digits/`.`/`_`/`-`, not starting with `.`), so the target can never
///   leave `app_dir/plugins`;
/// - an existing target is only replaced with `force`;
/// - source symlinks are rejected and a symlink at the target is removed, never
///   followed, so nothing is written outside the plugins directory;
/// - `dry_run` performs every check but writes nothing;
/// - `enable` turns the plugin on after a successful copy via [`set_enabled`].
pub fn add_plugin(
    app_dir: &Path,
    source: &Path,
    dry_run: bool,
    enable: bool,
    force: bool,
) -> Result<serde_json::Value, String> {
    let meta = fs::symlink_metadata(source)
        .map_err(|e| format!("源目录不存在或无法访问 {}: {e}", source.display()))?;
    if !meta.is_dir() {
        return Err(format!("源路径不是目录: {}", source.display()));
    }
    let source = source
        .canonicalize()
        .map_err(|e| format!("无法解析源目录 {}: {e}", source.display()))?;
    // Reuse the normal manifest validator (missing file, bad JSON, unsafe id,
    // unknown type/permission, timeout range, …).
    let manifest = validate_plugin_dir(&source).map_err(|errors| {
        format!(
            "插件清单无效（{}）: {}",
            source.display(),
            errors.join("; ")
        )
    })?;
    let id = manifest.id.trim().to_string();
    // validate_manifest already checks this; keep the guard next to the path
    // construction so a future validator change cannot weaken install safety.
    if !valid_plugin_id(&id) {
        return Err(format!("id 不安全，拒绝安装: {id:?}"));
    }

    let root = plugins_dir(app_dir);
    let root = if root.exists() {
        root.canonicalize()
            .map_err(|e| format!("无法解析插件目录 {}: {e}", root.display()))?
    } else if dry_run {
        // Dry-run must not create anything: resolve the parent if possible and
        // keep the plain join otherwise.
        match app_dir.canonicalize() {
            Ok(base) => base.join("plugins"),
            Err(_) => root,
        }
    } else {
        fs::create_dir_all(&root)
            .map_err(|e| format!("无法创建插件目录 {}: {e}", root.display()))?;
        root.canonicalize()
            .map_err(|e| format!("无法解析插件目录 {}: {e}", root.display()))?
    };
    let target = root.join(&id);
    if !target.starts_with(&root) {
        return Err(format!("目标目录越界，拒绝安装: {}", target.display()));
    }
    // Installing a plugin over itself would delete the source mid-copy.
    if target == source || target.starts_with(&source) || source.starts_with(&target) {
        return Err(format!(
            "源目录与目标目录重叠，拒绝安装: {} → {}",
            source.display(),
            target.display()
        ));
    }

    let existing = fs::symlink_metadata(&target).ok();
    if existing.is_some() && !force {
        return Err(format!(
            "目标已存在: {}（使用 --force 覆盖）",
            target.display()
        ));
    }
    if let Some(meta) = &existing {
        let kind = meta.file_type();
        if !kind.is_symlink() && !meta.is_dir() && !meta.is_file() {
            return Err(format!("目标不是普通文件或目录: {}", target.display()));
        }
    }

    let files = collect_plugin_files(&source)?;
    if files.is_empty() {
        return Err(format!("源目录没有可安装的文件: {}", source.display()));
    }

    let mut overwritten = existing.is_some();
    if !dry_run {
        let staging = root.join(format!(".{id}.add-{}.tmp", std::process::id()));
        remove_any(&staging);
        fs::create_dir_all(&staging)
            .map_err(|e| format!("无法创建暂存目录 {}: {e}", staging.display()))?;
        for rel in &files {
            let from = source.join(rel);
            let to = staging.join(rel);
            let copy = (|| -> Result<(), String> {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("无法创建目录 {}: {e}", parent.display()))?;
                }
                fs::copy(&from, &to)
                    .map_err(|e| format!("复制 {} → {} 失败: {e}", from.display(), to.display()))?;
                Ok(())
            })();
            if let Err(error) = copy {
                remove_any(&staging);
                return Err(error);
            }
        }

        // Re-check right before swapping: the target may have appeared while
        // copying (another install, the app writing state, …).
        let current = fs::symlink_metadata(&target).ok();
        if current.is_some() && !force {
            remove_any(&staging);
            return Err(format!(
                "目标已存在: {}（使用 --force 覆盖）",
                target.display()
            ));
        }
        overwritten = current.is_some();
        let backup = root.join(format!(".{id}.old-{}.tmp", std::process::id()));
        remove_any(&backup);
        let had_target = current.is_some();
        if had_target {
            // rename() moves a directory, file or symlink itself; it never
            // follows the link, so an outside target is left untouched.
            fs::rename(&target, &backup).map_err(|e| {
                remove_any(&staging);
                format!("无法移走旧插件 {}: {e}", target.display())
            })?;
        }
        if let Err(e) = fs::rename(&staging, &target) {
            if had_target {
                let _ = fs::rename(&backup, &target);
            }
            remove_any(&staging);
            return Err(format!("无法安装到 {}: {e}", target.display()));
        }
        if had_target {
            remove_any(&backup);
        }
    }

    if enable && !dry_run {
        set_enabled(app_dir, &id, true)?;
    }
    let enabled = load_plugins_state(app_dir)
        .map(|state| plugin_enabled(&state, &id))
        .unwrap_or(false);
    Ok(serde_json::json!({
        "ok": true,
        "id": id,
        "source": source.to_string_lossy(),
        "target": target.to_string_lossy(),
        "files": files.len(),
        "dry_run": dry_run,
        "overwritten": overwritten,
        "enable_requested": enable,
        "enabled": enabled,
    }))
}

/// `plugins remove <id>`: 删除 `app_dir/plugins/<id>` 并把该 id 从
/// `plugins.json` 启用列表中移除。
///
/// 安全规则：
/// - id 必须是单段安全名（见 [`valid_plugin_id`]），所以目标一定在
///   `app_dir/plugins/` 内，不可能越出；
/// - 目标本身或子条目是符号链接时不跟随：目标是符号链接直接拒绝；
///   删除时只 unlink 链接条目，不进入或删除链接目标（[`remove_dir_no_follow`]）；
/// - 默认保留 `app_dir/plugin-data/<id>/`（用户配置与状态）；只有
///   `purge_data` 才删除它，且同樣不跟随符号链接；
/// - `dry_run` 做全部校验并打印计划，零写入。
pub fn remove_plugin(
    app_dir: &Path,
    id: &str,
    dry_run: bool,
    purge_data: bool,
) -> Result<serde_json::Value, String> {
    if !valid_plugin_id(id) {
        return Err(format!(
            "非法插件 id: {id:?}（只允许字母、数字、.、_、-，且不能是 . 或 ..、不能含路径分隔符）"
        ));
    }

    let root = plugins_dir(app_dir);
    let root = if root.exists() {
        root.canonicalize()
            .map_err(|e| format!("无法解析插件目录 {}: {e}", root.display()))?
    } else {
        root
    };
    let target = root.join(id);
    if !target.starts_with(&root) {
        return Err(format!("目标越过插件目录，拒绝: {}", target.display()));
    }

    // 先做全部只读校验：存在、非符号链接、是目录、启用状态。
    let target_meta = fs::symlink_metadata(&target);
    let target_exists = target_meta.is_ok();
    let target_is_link = target_meta
        .as_ref()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if !target_exists {
        return Err(format!(
            "找不到插件目录: {}（{id} 未安装，或已被移除）",
            target.display()
        ));
    }
    if target_is_link {
        return Err(format!(
            "拒绝移除符号链接目标（可能越过 app_dir/plugins）: {}",
            target.display()
        ));
    }
    let target_is_dir = fs::metadata(&target)
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if !target_is_dir {
        return Err(format!("目标不是插件目录，拒绝移除: {}", target.display()));
    }

    let state = load_plugins_state(app_dir)?;
    let was_enabled = plugin_enabled(&state, id);

    let data_dir = plugin_data_dir(app_dir, id);
    let data_meta = fs::symlink_metadata(&data_dir);
    let data_exists = data_meta.is_ok();
    let data_is_link = data_meta
        .as_ref()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);

    // purge 时的符号链接保护在任何写入发生前就生效：dry_run 与真实删除
    // 都不会越过 app_dir/plugin-data 删除外部路径。
    if purge_data && data_is_link {
        return Err(format!(
            "拒绝 purge 符号链接的 plugin-data（可能越过 app_dir/plugin-data）: {}",
            data_dir.display()
        ));
    }

    if dry_run {
        // 零写入：只打印计划。
        return Ok(serde_json::json!({
            "ok": true,
            "id": id,
            "dry_run": true,
            "removed_plugin": true,
            "purged_data": false,
            "disabled": was_enabled,
            "target": target.to_string_lossy(),
            "plugin_data": data_dir.to_string_lossy(),
            "plugin_data_kept": true,
            "plan": [
                format!("删除插件目录: {}", target.display()),
                if was_enabled {
                    format!("从启用列表移除: {id}")
                } else {
                    format!("{id} 不在启用列表中，无需变更")
                },
                if purge_data {
                    if data_is_link {
                        format!(
                            "拒绝 purge 符号链接的 plugin-data（可能越过 app_dir/plugin-data）: {}",
                            data_dir.display()
                        )
                    } else if data_exists {
                        format!("删除插件数据: {}", data_dir.display())
                    } else {
                        format!("plugin-data/{id} 不存在，无需删除")
                    }
                } else {
                    format!("保留插件数据: {}", data_dir.display())
                },
            ],
        }));
    }

    // 真实写入：先删插件目录，再停用，最后才按需 purge 数据。
    remove_dir_no_follow(&target)?;
    set_enabled(app_dir, id, false)?;

    let mut purged = false;
    if purge_data && data_exists {
        // 符号链接情形已在上方拒绝；这里只删除真实的目录或文件。
        let meta = data_meta.unwrap();
        if meta.is_dir() {
            remove_dir_no_follow(&data_dir)?;
        } else {
            fs::remove_file(&data_dir)
                .map_err(|e| format!("无法删除 {}: {e}", data_dir.display()))?;
        }
        purged = true;
    }

    Ok(serde_json::json!({
        "ok": true,
        "id": id,
        "dry_run": false,
        "removed_plugin": true,
        "purged_data": purged,
        "disabled": was_enabled,
        "target": target.to_string_lossy(),
        "plugin_data": data_dir.to_string_lossy(),
        "plugin_data_kept": !purged,
    }))
}

/// CLI entry for `runenote plugins …` and `runenote publish …`. `args` starts
/// with the subcommand (`plugins` / `publish`); returns the process exit code.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    let (rest, vault) = split_global(args);
    let vault = resolve_vault(vault);
    let json = has_flag(&rest, "--json");
    let Some(first) = rest.first().map(String::as_str) else {
        if json {
            return usage_error(true, "缺少子命令（plugins / publish）");
        }
        eprint!("{}", plugins_help());
        return 2;
    };
    match first {
        "publish" => cmd_publish(&rest[1..], app_dir, &vault),
        "plugins" => cmd_plugins(&rest[1..], app_dir, &vault),
        "help" | "-h" | "--help" => {
            print!("{}", plugins_help());
            0
        }
        other => {
            if json {
                return usage_error(true, &format!("未知子命令: {other}"));
            }
            eprintln!("未知子命令: {other}\n");
            eprint!("{}", plugins_help());
            2
        }
    }
}

fn cmd_plugins(args: &[String], app_dir: &Path, vault: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let Some(sub) = args.first().map(String::as_str) else {
        if json {
            return usage_error(true, "缺少 plugins 子命令");
        }
        eprint!("{}", plugins_help());
        return 2;
    };
    let rest = &args[1..];
    match sub {
        "list" => cmd_list(rest, app_dir),
        "validate" => cmd_validate(rest, app_dir),
        "add" => cmd_add(rest, app_dir),
        "remove" => cmd_remove(rest, app_dir),
        "test" => cmd_test(rest, app_dir, vault),
        "enable" => cmd_toggle(rest, app_dir, true),
        "disable" => cmd_toggle(rest, app_dir, false),
        "run" => cmd_run(rest, app_dir, vault),
        "config" => cmd_config(rest, app_dir),
        "help" | "-h" | "--help" => {
            print!("{}", plugins_help());
            0
        }
        other => {
            if json {
                return usage_error(true, &format!("未知 plugins 子命令: {other}"));
            }
            eprintln!("未知 plugins 子命令: {other}\n");
            eprint!("{}", plugins_help());
            2
        }
    }
}

fn cmd_list(args: &[String], app_dir: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let entries = scan_plugins(app_dir);
    let state = match load_plugins_state(app_dir) {
        Ok(state) => state,
        Err(error) => return error_exit(json, &error),
    };
    if json {
        let items: Vec<serde_json::Value> = entries
            .iter()
            .map(|entry| {
                let id = entry.id();
                let enabled = plugin_enabled(&state, &id);
                match &entry.manifest {
                    Some(manifest) => serde_json::json!({
                        "id": &manifest.id,
                        "name": &manifest.name,
                        "version": &manifest.version,
                        "api": manifest.api,
                        "description": &manifest.description,
                        "types": &manifest.types,
                        "permissions": &manifest.permissions,
                        "enabled": enabled,
                        "bound": state.bindings.contains_key(&manifest.id),
                        "valid": true,
                        "dry_run": manifest.dry_run,
                        "dir": entry.dir.to_string_lossy(),
                        "config": manifest.config.iter().map(|field| serde_json::json!({
                            "key": &field.key,
                            "type": &field.kind,
                            "label": &field.label,
                        })).collect::<Vec<serde_json::Value>>(),
                    }),
                    None => serde_json::json!({
                        "id": id,
                        "enabled": enabled,
                        "valid": false,
                        "errors": &entry.errors,
                        "dir": entry.dir.to_string_lossy(),
                    }),
                }
            })
            .collect();
        print_json(&serde_json::Value::Array(items));
        return 0;
    }
    if entries.is_empty() {
        println!("没有插件（{}）", plugins_dir(app_dir).display());
        return 0;
    }
    for entry in &entries {
        let enabled = plugin_enabled(&state, &entry.id());
        let mark = if enabled { "●" } else { "○" };
        match &entry.manifest {
            Some(manifest) => println!(
                "{mark} {} v{} [{}] {}",
                manifest.id,
                manifest.version,
                manifest.types.join(","),
                manifest.name
            ),
            None => println!("! {} 无效: {}", entry.id(), entry.errors.join("; ")),
        }
    }
    0
}

fn cmd_validate(args: &[String], app_dir: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let Some(target) = positionals(args).first().copied() else {
        return usage_error(json, "用法: runenote plugins validate <dir|id> [--json]");
    };
    let dir = plugin_target_dir(app_dir, target);
    match validate_plugin_dir(&dir) {
        Ok(manifest) => {
            if json {
                print_json(&serde_json::json!({
                    "ok": true,
                    "id": &manifest.id,
                    "name": &manifest.name,
                    "version": &manifest.version,
                    "api": manifest.api,
                    "types": &manifest.types,
                    "permissions": &manifest.permissions,
                }));
            } else {
                println!(
                    "✓ {} v{} api={} types={}",
                    manifest.id,
                    manifest.version,
                    manifest.api,
                    manifest.types.join(",")
                );
            }
            0
        }
        Err(errors) => {
            if json {
                print_json(&serde_json::json!({
                    "ok": false,
                    "dir": dir.to_string_lossy(),
                    "errors": errors,
                }));
            } else {
                eprintln!("✗ {} 无效:", dir.display());
                for error in errors {
                    eprintln!("  - {error}");
                }
            }
            1
        }
    }
}

fn cmd_add(args: &[String], app_dir: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let dry_run = has_flag(args, "--dry-run");
    let enable = has_flag(args, "--enable");
    let force = has_flag(args, "--force");
    let Some(source) = positionals(args).first().copied() else {
        return usage_error(
            json,
            "用法: runenote plugins add <dir> [--dry-run] [--enable] [--force] [--json]",
        );
    };
    match add_plugin(app_dir, Path::new(source), dry_run, enable, force) {
        Ok(value) => {
            if json {
                print_json(&value);
            } else {
                let id = value["id"].as_str().unwrap_or("plugin");
                let target = value["target"].as_str().unwrap_or("");
                let files = value["files"].as_u64().unwrap_or(0);
                let overwritten = value["overwritten"].as_bool().unwrap_or(false);
                if dry_run {
                    println!("dry-run: 将安装 {id} → {target}");
                    println!("  来源: {}", value["source"].as_str().unwrap_or(""));
                    println!("  文件: {files}");
                    println!("  覆盖: {}", if overwritten { "是" } else { "否" });
                    println!("  启用: {}", if enable { "是" } else { "否" });
                    println!("（dry-run，未写入）");
                } else {
                    let suffix = if overwritten {
                        format!("（覆盖已有安装，{files} 个文件）")
                    } else {
                        format!("（{files} 个文件）")
                    };
                    println!("✓ 已安装 {id} → {target}{suffix}");
                    if enable {
                        println!("已启用 {id}");
                    }
                }
            }
            0
        }
        Err(error) => error_exit(json, &error),
    }
}

fn cmd_remove(args: &[String], app_dir: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let dry_run = has_flag(args, "--dry-run");
    let purge_data = has_flag(args, "--purge-data");
    let Some(id) = positionals(args).first().copied() else {
        return usage_error(
            json,
            "用法: runenote plugins remove <id> [--dry-run] [--purge-data] [--json]",
        );
    };
    match remove_plugin(app_dir, id, dry_run, purge_data) {
        Ok(value) => {
            if json {
                print_json(&value);
            } else {
                let id_v = value["id"].as_str().unwrap_or(id);
                let removed = value["removed_plugin"].as_bool().unwrap_or(false);
                let disabled = value["disabled"].as_bool().unwrap_or(false);
                let purged = value["purged_data"].as_bool().unwrap_or(false);
                if dry_run {
                    println!("dry-run: 将移除插件 {id_v}");
                    if let Some(plan) = value.get("plan").and_then(serde_json::Value::as_array) {
                        for step in plan {
                            if let Some(text) = step.as_str() {
                                println!("  - {text}");
                            }
                        }
                    }
                    println!("（dry-run，未写入）");
                } else if removed {
                    println!("✓ 已移除插件 {id_v}");
                    if disabled {
                        println!("已从启用列表移除 {id_v}");
                    } else {
                        println!("{id_v} 未在启用列表中，无需变更");
                    }
                    if purge_data {
                        if purged {
                            println!("已删除 plugin-data/{id_v}");
                        } else {
                            println!("plugin-data/{id_v} 不存在，无需删除");
                        }
                    } else {
                        println!("已保留 plugin-data/{id_v}");
                    }
                }
            }
            0
        }
        Err(error) => error_exit(json, &error),
    }
}

fn cmd_test(args: &[String], app_dir: &Path, vault: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let dry_run = has_flag(args, "--dry-run");
    let Some(id) = positionals(args).first().copied() else {
        return usage_error(json, "用法: runenote plugins test <id> [--dry-run] [--json]");
    };
    match test_plugin(app_dir, vault, id, dry_run) {
        Ok(value) => {
            if json {
                print_json(&value);
            } else {
                let message = value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("插件测试通过");
                println!("✓ {id}: {message}");
            }
            0
        }
        Err(error) => error_exit(json, &error),
    }
}

fn cmd_toggle(args: &[String], app_dir: &Path, enabled: bool) -> i32 {
    let json = has_flag(args, "--json");
    let Some(id) = positionals(args).first().copied() else {
        return usage_error(json, "用法: runenote plugins enable|disable <id> [--json]");
    };
    match resolve_plugin(app_dir, id) {
        Ok((_, manifest)) => match set_enabled(app_dir, &manifest.id, enabled) {
            Ok(()) => {
                if json {
                    print_json(&serde_json::json!({
                        "ok": true,
                        "id": manifest.id,
                        "enabled": enabled,
                    }));
                } else {
                    println!(
                        "{} {}",
                        if enabled { "已启用" } else { "已禁用" },
                        manifest.id
                    );
                }
                0
            }
            Err(error) => error_exit(json, &error),
        },
        Err(error) => error_exit(json, &error),
    }
}

fn cmd_config(args: &[String], app_dir: &Path) -> i32 {
    let json = has_flag(args, "--json");
    // Only `--json` is a flag here: a value like `-5` must stay a positional.
    let positional: Vec<&str> = args
        .iter()
        .filter(|arg| arg.as_str() != "--json")
        .map(String::as_str)
        .collect();
    let Some(op) = positional.first().copied() else {
        return usage_error(
            json,
            "用法: runenote plugins config get <id> [key] | set <id> <key> <value> [--json]",
        );
    };
    match op {
        "get" => {
            let Some(id) = positional.get(1).copied() else {
                return usage_error(json, "用法: runenote plugins config get <id> [key] [--json]");
            };
            if positional.len() > 3 {
                return usage_error(json, "用法: runenote plugins config get <id> [key] [--json]");
            }
            match plugin_config_get(app_dir, id, positional.get(2).copied()) {
                Ok(value) => {
                    print_config_result(&value, json);
                    0
                }
                Err(error) => error_exit(json, &error),
            }
        }
        "set" => {
            let (Some(id), Some(key), Some(raw)) = (
                positional.get(1).copied(),
                positional.get(2).copied(),
                positional.get(3).copied(),
            ) else {
                return usage_error(
                    json,
                    "用法: runenote plugins config set <id> <key> <value> [--json]",
                );
            };
            if positional.len() > 4 {
                return usage_error(
                    json,
                    "用法: runenote plugins config set <id> <key> <value> [--json]",
                );
            }
            match plugin_config_set(app_dir, id, key, raw) {
                Ok(value) => {
                    print_config_result(&value, json);
                    0
                }
                Err(error) => error_exit(json, &error),
            }
        }
        other => usage_error(
            json,
            &format!("未知 config 子命令: {other}（get / set）"),
        ),
    }
}

fn print_config_result(value: &serde_json::Value, json: bool) {
    if json {
        print_json(value);
        return;
    }
    if let Some(config) = value.get("config").and_then(serde_json::Value::as_object) {
        if config.is_empty() {
            println!("{} 没有配置项", value["id"].as_str().unwrap_or("plugin"));
        }
        for (key, v) in config {
            println!("{key} = {}", config_display_value(v));
        }
        return;
    }
    let key = value
        .get("key")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("value");
    let v = value.get("value").cloned().unwrap_or(serde_json::Value::Null);
    println!("{key} = {}", config_display_value(&v));
}

fn config_display_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn cmd_publish(args: &[String], app_dir: &Path, vault: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let dry_run = has_flag(args, "--dry-run");
    let positional = positionals(args);
    let (Some(id), Some(note)) = (positional.first().copied(), positional.get(1).copied()) else {
        return usage_error(json, "用法: runenote publish <id> <note-path> [--dry-run] [--json]");
    };
    match publish_note(app_dir, vault, id, note, dry_run) {
        Ok(value) => {
            if json {
                print_json(&value);
            } else {
                let message = value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("发布完成");
                println!("✓ {message}");
                if let Some(url) = value.get("url").and_then(serde_json::Value::as_str) {
                    if !url.is_empty() {
                        println!("{url}");
                    }
                }
            }
            0
        }
        Err(error) => error_exit(json, &error),
    }
}

fn cmd_run(args: &[String], app_dir: &Path, vault: &Path) -> i32 {
    let json = has_flag(args, "--json");
    let separator = args.iter().position(|arg| arg == "--");
    let head = separator.map(|i| &args[..i]).unwrap_or(args);
    let plugin_args: Vec<String> = separator
        .map(|i| args[i + 1..].to_vec())
        .unwrap_or_default();
    let Some(id) = positionals(head).first().copied() else {
        return usage_error(json, "用法: runenote plugins run <id> [--json] [-- <插件参数...>]");
    };
    let (dir, manifest) = match resolve_plugin(app_dir, id) {
        Ok(found) => found,
        Err(error) => return error_exit(json, &error),
    };
    if !manifest.types.iter().any(|kind| kind == "command") {
        return error_exit(json, &format!("插件 {id} 不支持 command 类型"));
    }
    let state = match load_plugins_state(app_dir) {
        Ok(state) => state,
        Err(error) => return error_exit(json, &error),
    };
    if !plugin_enabled(&state, &manifest.id) {
        return error_exit(
            json,
            &format!("插件未启用: {}（先 runenote plugins enable {}）", manifest.id, manifest.id),
        );
    }
    let input = serde_json::json!({"action": "run", "args": plugin_args, "note": null});
    match run_plugin(app_dir, vault, &dir, &manifest, &input) {
        Ok(value) => {
            if json {
                print_json(&value);
            } else {
                let message = value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("命令完成");
                println!("✓ {message}");
            }
            0
        }
        Err(error) => error_exit(json, &error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "runenote-plugins-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn plugin_dir(app: &Path, id: &str) -> PathBuf {
        let dir = plugins_dir(app).join(id);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn has_python3() -> bool {
        Command::new("python3")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn mock_plugin(
        app: &Path,
        id: &str,
        script: &str,
        extra_manifest: &str,
    ) -> PathBuf {
        let dir = plugin_dir(app, id);
        write(
            &dir.join("plugin.json"),
            &format!(
                r#"{{"id":"{id}","name":"{id}","version":"0.1.0","api":1,"types":["publish"],"command":["python3","main.py"]{extra_manifest}}}"#
            ),
        );
        write(&dir.join("main.py"), script);
        dir
    }

    const ECHO_SCRIPT: &str = r#"
import json, sys
data = json.load(sys.stdin)
print("noise before the result")
print(json.dumps({"ok": True, "detail": data}))
"#;

    #[test]
    fn manifest_parses_known_fields_and_ignores_unknown() {
        let app = tmp("manifest-ok");
        let dir = plugin_dir(&app, "demo");
        write(
            &dir.join("plugin.json"),
            r#"{
              "id": "demo",
              "name": "Demo",
              "version": "1.2.3",
              "api": 1,
              "description": "demo plugin",
              "types": ["publish", "command"],
              "command": ["python3", "main.py"],
              "permissions": ["vault.read", "net"],
              "config": [{"key": "notebook", "type": "string", "label": "Notebook", "default": "03"}],
              "dry_run": true,
              "timeout_secs": 12,
              "future_field": {"ignored": true}
            }"#,
        );
        let manifest = validate_plugin_dir(&dir).unwrap();
        assert_eq!(manifest.id, "demo");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.api, 1);
        assert_eq!(manifest.types, vec!["publish", "command"]);
        assert_eq!(manifest.permissions, vec!["vault.read", "net"]);
        assert_eq!(manifest.config[0].key, "notebook");
        assert_eq!(manifest.config[0].kind, "string");
        assert_eq!(
            manifest.config[0].default,
            Some(serde_json::Value::String("03".into()))
        );
        assert!(manifest.dry_run);
        assert_eq!(manifest.timeout_secs, Some(12));
    }

    #[test]
    fn validate_rejects_bad_id_api_types_command_permissions_timeout() {
        let app = tmp("manifest-bad");
        let dir = plugin_dir(&app, "bad");
        write(
            &dir.join("plugin.json"),
            r#"{
              "id": "../evil",
              "api": 2,
              "types": ["recipe", "weird"],
              "command": [],
              "permissions": ["vault.delete"],
              "timeout_secs": 0
            }"#,
        );
        let errors = validate_plugin_dir(&dir).unwrap_err().join("\n");
        assert!(errors.contains("id 不安全"), "{errors}");
        assert!(errors.contains("api 版本"), "{errors}");
        assert!(errors.contains("未知插件类型"), "{errors}");
        assert!(errors.contains("command"), "{errors}");
        assert!(errors.contains("未知权限"), "{errors}");
        assert!(errors.contains("timeout_secs"), "{errors}");

        let empty = PluginManifest {
            id: String::new(),
            api: 1,
            types: vec!["recipe".into()],
            ..PluginManifest::default()
        };
        assert!(validate_manifest(&empty).iter().any(|e| e.contains("id 不能为空")));
        let recipe_without_command = PluginManifest {
            id: "recipe-only".into(),
            api: 1,
            types: vec!["recipe".into()],
            ..PluginManifest::default()
        };
        assert!(validate_manifest(&recipe_without_command).is_empty());
    }

    #[test]
    fn validate_reports_missing_manifest_and_bad_json() {
        let app = tmp("manifest-files");
        let missing = plugin_dir(&app, "missing");
        assert!(validate_plugin_dir(&missing)
            .unwrap_err()
            .join(" ")
            .contains("缺少 plugin.json"));

        let broken = plugin_dir(&app, "broken");
        write(&broken.join("plugin.json"), "{ not json");
        assert!(validate_plugin_dir(&broken)
            .unwrap_err()
            .join(" ")
            .contains("不是有效 JSON"));
    }

    #[test]
    fn scan_plugins_sorts_by_id_and_keeps_invalid_entries() {
        let app = tmp("scan-sort");
        for id in ["b-plugin", "a-plugin", "c-plugin"] {
            let dir = plugin_dir(&app, id);
            write(
                &dir.join("plugin.json"),
                &format!(r#"{{"id":"{id}","api":1,"types":["recipe"]}}"#),
            );
        }
        let invalid = plugin_dir(&app, "d-invalid");
        write(
            &invalid.join("plugin.json"),
            r#"{"id":"d-invalid","api":9,"types":["recipe"]}"#,
        );
        // No manifest: not a plugin, never listed.
        plugin_dir(&app, "not-a-plugin");
        // Hidden directories are skipped even with a manifest.
        let hidden = plugin_dir(&app, ".hidden");
        write(
            &hidden.join("plugin.json"),
            r#"{"id":"hidden","api":1,"types":["recipe"]}"#,
        );

        let ids: Vec<String> = scan_plugins(&app).into_iter().map(|entry| entry.id()).collect();
        assert_eq!(ids, vec!["a-plugin", "b-plugin", "c-plugin", "d-invalid"]);
        assert!(scan_plugins(&app).last().unwrap().manifest.is_none());
    }

    #[test]
    fn enable_disable_persists_to_plugins_json() {
        let app = tmp("state");
        assert!(load_plugins_state(&app).unwrap().enabled.is_empty());
        assert!(load_plugins_state(&app).unwrap().bindings.is_empty());

        set_enabled(&app, "beta", true).unwrap();
        set_enabled(&app, "alpha", true).unwrap();
        let state = load_plugins_state(&app).unwrap();
        assert_eq!(state.enabled, vec!["alpha", "beta"]);
        assert!(plugin_enabled(&state, "alpha"));

        let raw = fs::read_to_string(plugins_state_path(&app)).unwrap();
        assert!(raw.contains("\"enabled\""));
        assert!(raw.contains("\"bindings\""));

        set_enabled(&app, "alpha", false).unwrap();
        let state = load_plugins_state(&app).unwrap();
        assert_eq!(state.enabled, vec!["beta"]);
        assert!(!plugin_enabled(&state, "alpha"));
    }

    #[test]
    fn recipe_test_requires_readme_and_lists_templates() {
        let app = tmp("recipe");
        let dir = plugin_dir(&app, "recipe-demo");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"recipe-demo","name":"Recipe","version":"0.1.0","api":1,"types":["recipe"]}"#,
        );
        write(&dir.join("README.md"), "# Recipe\n");
        write(&dir.join("templates/b.md"), "# B\n");
        write(&dir.join("templates/a.md"), "# A\n");
        write(&dir.join("templates/ignored.txt"), "no\n");

        let result = test_plugin(&app, &app, "recipe-demo", false).unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["templates"], serde_json::json!(["a.md", "b.md"]));

        fs::remove_file(dir.join("README.md")).unwrap();
        let error = test_plugin(&app, &app, "recipe-demo", false).unwrap_err();
        assert!(error.contains("README.md"), "{error}");
    }

    #[test]
    fn publish_sends_note_payload_and_dry_run() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("publish-payload");
        mock_plugin(
            &app,
            "echo-publish",
            ECHO_SCRIPT,
            r#","config":[{"key":"notebook","type":"string","label":"Notebook","default":"03"}]"#,
        );
        set_enabled(&app, "echo-publish", true).unwrap();

        let vault = tmp("publish-vault");
        write(
            &vault.join("reports/competitor.md"),
            "---\nkind: report\ntitle: 竞品分析\ntags: [competitor, ai]\n---\n\n# Heading\n\nBody text.\n",
        );

        let output = publish_note(
            &app,
            &vault,
            "echo-publish",
            "reports/competitor.md",
            true,
        )
        .unwrap();
        assert_eq!(output["ok"], true);
        let detail = &output["detail"];
        assert_eq!(detail["action"], "publish");
        assert_eq!(detail["note"]["path"], "reports/competitor.md");
        assert_eq!(detail["note"]["title"], "竞品分析");
        assert!(detail["note"]["content"].as_str().unwrap().contains("Body text."));
        assert_eq!(detail["note"]["frontmatter"]["kind"], "report");
        assert_eq!(detail["note"]["frontmatter"]["tags"], "[competitor, ai]");
        assert_eq!(detail["config"]["notebook"], "03");
        assert_eq!(detail["dry_run"], true);
    }

    #[test]
    fn publish_requires_enabled_plugin_and_publish_type() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("publish-gates");
        mock_plugin(&app, "echo-publish", ECHO_SCRIPT, "");
        let vault = tmp("publish-gates-vault");
        write(&vault.join("note.md"), "# Note\n");

        let error = publish_note(&app, &vault, "echo-publish", "note.md", true).unwrap_err();
        assert!(error.contains("未启用"), "{error}");

        set_enabled(&app, "echo-publish", true).unwrap();
        let dir = plugin_dir(&app, "recipe-only");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"recipe-only","api":1,"types":["recipe"]}"#,
        );
        write(&dir.join("README.md"), "# recipe\n");
        set_enabled(&app, "recipe-only", true).unwrap();
        let error = publish_note(&app, &vault, "recipe-only", "note.md", true).unwrap_err();
        assert!(error.contains("不支持 publish"), "{error}");
    }

    #[test]
    fn plugin_config_file_overrides_manifest_defaults() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("config-override");
        mock_plugin(
            &app,
            "echo-config",
            ECHO_SCRIPT,
            r#","config":[{"key":"notebook","type":"string","default":"03"},{"key":"region","type":"string","default":"cn"}]"#,
        );
        set_enabled(&app, "echo-config", true).unwrap();
        write(
            &plugin_data_dir(&app, "echo-config").join("config.json"),
            r#"{"notebook":"99","extra":true}"#,
        );
        let vault = tmp("config-override-vault");
        write(&vault.join("note.md"), "# Note\n");

        let output = publish_note(&app, &vault, "echo-config", "note.md", false).unwrap();
        let config = &output["detail"]["config"];
        assert_eq!(config["notebook"], "99");
        assert_eq!(config["region"], "cn");
        assert_eq!(config["extra"], true);
        assert_eq!(output["detail"]["dry_run"], false);
    }

    #[test]
    fn plugin_failure_returns_error_with_stderr_summary() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("failure");
        mock_plugin(
            &app,
            "fails-json",
            r#"
import json, sys
json.load(sys.stdin)
print(json.dumps({"ok": False, "error": "mock boom"}))
"#,
            "",
        );
        let dir = plugin_dir(&app, "fails-json");
        let manifest = validate_plugin_dir(&dir).unwrap();
        let error = run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({"action": "run"}),
        )
        .unwrap_err();
        assert!(error.contains("mock boom"), "{error}");

        mock_plugin(
            &app,
            "crashes",
            r#"
import sys
sys.stderr.write("stderr-marker line\n")
sys.exit(3)
"#,
            "",
        );
        let dir = plugin_dir(&app, "crashes");
        let manifest = validate_plugin_dir(&dir).unwrap();
        let error = run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({"action": "run"}),
        )
        .unwrap_err();
        assert!(error.contains("退出码 3"), "{error}");
        assert!(error.contains("stderr-marker"), "{error}");
    }

    #[test]
    fn plugin_timeout_kills_process() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("timeout");
        mock_plugin(
            &app,
            "sleepy",
            r#"
import time
time.sleep(30)
"#,
            r#","timeout_secs":1"#,
        );
        let dir = plugin_dir(&app, "sleepy");
        let manifest = validate_plugin_dir(&dir).unwrap();
        let started = Instant::now();
        let error = run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({"action": "run"}),
        )
        .unwrap_err();
        assert!(error.contains("超时"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn last_non_empty_stdout_line_is_parsed() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("last-line");
        mock_plugin(
            &app,
            "noisy",
            r#"
import json, sys
json.load(sys.stdin)
print("not json")
print("")
print(json.dumps({"ok": True, "message": "from the last line"}))
"#,
            "",
        );
        let dir = plugin_dir(&app, "noisy");
        let manifest = validate_plugin_dir(&dir).unwrap();
        let output = run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({"action": "run"}),
        )
        .unwrap();
        assert_eq!(output["message"], "from the last line");
    }

    #[test]
    fn publish_rejects_absolute_and_escaping_note_paths() {
        let app = tmp("publish-path");
        mock_plugin(&app, "echo-publish", ECHO_SCRIPT, "");
        set_enabled(&app, "echo-publish", true).unwrap();
        let vault = tmp("publish-path-vault");
        let absolute = vault.join("note.md");
        let error = publish_note(&app, &vault, "echo-publish", absolute.to_str().unwrap(), true)
            .unwrap_err();
        assert!(error.contains("非法笔记路径"), "{error}");
        let error = publish_note(&app, &vault, "echo-publish", "../outside.md", true).unwrap_err();
        assert!(error.contains("非法笔记路径"), "{error}");
    }

    #[test]
    fn corrupt_plugins_json_returns_error_and_refuses_toggle() {
        let app = tmp("corrupt-state");
        write(&plugins_state_path(&app), "{not json");
        let error = load_plugins_state(&app).unwrap_err();
        assert!(error.contains("不是有效 JSON"), "{error}");
        let error = set_enabled(&app, "alpha", true).unwrap_err();
        assert!(error.contains("不是有效 JSON"), "{error}");
    }

    #[test]
    fn error_payload_is_a_json_error_object() {
        let value = error_payload("boom");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "boom");
        let parsed: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
        assert_eq!(parsed, value);
    }

    #[test]
    fn read_capped_truncates_and_flags_excess_output() {
        let (bytes, truncated) = read_capped(&b"abcdef"[..], 3);
        assert_eq!(bytes, b"abc");
        assert!(truncated);
        let (bytes, truncated) = read_capped(&b"abc"[..], 3);
        assert_eq!(bytes, b"abc");
        assert!(!truncated);
    }

    // --- plugin config read/write ------------------------------------------------

    fn manifest_with_config() -> PluginManifest {
        PluginManifest {
            id: "cfg-demo".into(),
            config: vec![
                ConfigField {
                    key: "notebook".into(),
                    kind: "string".into(),
                    label: "目标笔记本".into(),
                    default: Some(serde_json::json!("03")),
                },
                ConfigField {
                    key: "retries".into(),
                    kind: "integer".into(),
                    label: "重试次数".into(),
                    default: Some(serde_json::json!(3)),
                },
            ],
            ..PluginManifest::default()
        }
    }

    #[test]
    fn plugin_config_path_is_under_plugin_data() {
        let app = tmp("config-path");
        let path = plugin_config_path(&app, "demo");
        assert_eq!(path, app.join("plugin-data/demo/config.json"));
    }

    #[test]
    fn effective_plugin_config_merges_defaults_and_file() {
        let app = tmp("effective-config");
        let manifest = manifest_with_config();
        // No config file: defaults only.
        let values = effective_plugin_config(&app, &manifest).unwrap();
        assert_eq!(values["notebook"], "03");
        assert_eq!(values["retries"], 3);

        let data_dir = plugin_data_dir(&app, "cfg-demo");
        fs::create_dir_all(&data_dir).unwrap();
        write(
            &data_dir.join("config.json"),
            r#"{"notebook":"99","extra":true}"#,
        );
        let values = effective_plugin_config(&app, &manifest).unwrap();
        assert_eq!(values["notebook"], "99");
        assert_eq!(values["retries"], 3);
        assert_eq!(values["extra"], true);
    }

    #[test]
    fn effective_plugin_config_rejects_corrupt_file() {
        let app = tmp("corrupt-config");
        let manifest = manifest_with_config();
        let data_dir = plugin_data_dir(&app, "cfg-demo");
        fs::create_dir_all(&data_dir).unwrap();
        write(&data_dir.join("config.json"), "{ not json");
        let err = effective_plugin_config(&app, &manifest).unwrap_err();
        assert!(err.contains("不是有效 JSON"), "{err}");
    }

    #[test]
    fn save_plugin_config_overrides_declared_and_keeps_unknown() {
        let app = tmp("save-config");
        let manifest = manifest_with_config();
        let data_dir = plugin_data_dir(&app, "cfg-demo");
        fs::create_dir_all(&data_dir).unwrap();
        write(
            &data_dir.join("config.json"),
            r#"{"notebook":"03","extra":true,"orphan":1}"#,
        );

        let mut values = serde_json::Map::new();
        values.insert("notebook".into(), serde_json::json!("99"));
        values.insert("retries".into(), serde_json::json!(7));
        save_plugin_config(&app, &manifest, &values).unwrap();

        let text = fs::read_to_string(plugin_config_path(&app, "cfg-demo")).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(saved["notebook"], "99");
        assert_eq!(saved["retries"], 7);
        assert_eq!(saved["extra"], true);
        assert_eq!(saved["orphan"], 1);
    }

    #[test]
    fn save_plugin_config_creates_file_and_dir() {
        let app = tmp("save-creates");
        let manifest = manifest_with_config();
        let mut values = serde_json::Map::new();
        values.insert("notebook".into(), serde_json::json!("07"));
        save_plugin_config(&app, &manifest, &values).unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(plugin_config_path(&app, "cfg-demo")).unwrap())
                .unwrap();
        assert_eq!(saved["notebook"], "07");
    }

    #[test]
    fn save_plugin_config_atomic_leaves_no_tmp() {
        let app = tmp("save-atomic");
        let manifest = manifest_with_config();
        let mut values = serde_json::Map::new();
        values.insert("notebook".into(), serde_json::json!("05"));
        save_plugin_config(&app, &manifest, &values).unwrap();
        let leftovers: Vec<String> = fs::read_dir(plugin_data_dir(&app, "cfg-demo"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp: {leftovers:?}");
    }

    #[test]
    fn save_plugin_config_rejects_undeclared_and_empty_key() {
        let app = tmp("save-reject");
        let manifest = manifest_with_config();
        let mut values = serde_json::Map::new();
        values.insert("undeclared".into(), serde_json::json!(1));
        let err = save_plugin_config(&app, &manifest, &values).unwrap_err();
        assert!(err.contains("未声明"), "{err}");

        let mut values = serde_json::Map::new();
        values.insert("".into(), serde_json::json!(1));
        let err = save_plugin_config(&app, &manifest, &values).unwrap_err();
        assert!(err.contains("不能为空"), "{err}");

        // File must not exist after a rejected save.
        assert!(!plugin_config_path(&app, "cfg-demo").is_file());
    }

    #[test]
    fn save_plugin_config_does_not_clobber_corrupt_existing() {
        let app = tmp("save-corrupt");
        let manifest = manifest_with_config();
        let data_dir = plugin_data_dir(&app, "cfg-demo");
        fs::create_dir_all(&data_dir).unwrap();
        write(&data_dir.join("config.json"), "{ not json");
        let mut values = serde_json::Map::new();
        values.insert("notebook".into(), serde_json::json!("01"));
        let err = save_plugin_config(&app, &manifest, &values).unwrap_err();
        assert!(err.contains("不是有效 JSON"), "{err}");
        // Original corrupt content untouched.
        let text = fs::read_to_string(data_dir.join("config.json")).unwrap();
        assert_eq!(text, "{ not json");
    }

    // --- parse_config_input -------------------------------------------------------

    #[test]
    fn parse_config_input_string_keeps_raw_text() {
        let v = parse_config_input("string", " hello ").unwrap();
        assert_eq!(v, serde_json::json!(" hello "));
        let v = parse_config_input("unknown-kind", "whatever").unwrap();
        assert_eq!(v, serde_json::json!("whatever"));
    }

    #[test]
    fn parse_config_input_number_accepts_int_and_float() {
        let v = parse_config_input("integer", "42").unwrap();
        assert_eq!(v, serde_json::json!(42));
        let v = parse_config_input("float", "3.14").unwrap();
        assert_eq!(v, serde_json::json!(3.14));
        let v = parse_config_input("number", "  -7  ").unwrap();
        assert_eq!(v, serde_json::json!(-7));
        let err = parse_config_input("number", "abc").unwrap_err();
        assert!(err.contains("不是有效数字"), "{err}");
        let err = parse_config_input("integer", "").unwrap_err();
        assert!(err.contains("不能为空"), "{err}");
    }

    #[test]
    fn parse_config_input_bool_accepts_many_forms() {
        for truthy in ["true", "TRUE", "1", "yes", "YES", "on", "On"] {
            assert_eq!(
                parse_config_input("boolean", truthy).unwrap(),
                serde_json::json!(true),
                "{truthy}"
            );
        }
        for falsy in ["false", "0", "no", "off", "n"] {
            assert_eq!(
                parse_config_input("bool", falsy).unwrap(),
                serde_json::json!(false),
                "{falsy}"
            );
        }
        let err = parse_config_input("boolean", "maybe").unwrap_err();
        assert!(err.contains("不是有效布尔值"), "{err}");
        let err = parse_config_input("bool", "").unwrap_err();
        assert!(err.contains("不能为空"), "{err}");
    }

    #[test]
    fn parse_config_input_json_parses_arbitrary() {
        let v = parse_config_input("json", r#"{"a": [1, 2], "b": null}"#).unwrap();
        assert_eq!(v["a"], serde_json::json!([1, 2]));
        assert_eq!(v["b"], serde_json::Value::Null);
        let err = parse_config_input("json", "{ not json").unwrap_err();
        assert!(err.contains("不是有效 JSON"), "{err}");
    }

    // --- permission confirmation -------------------------------------------------

    fn perms(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn permission_confirmation_only_for_sensitive_permissions() {
        assert!(!requires_permission_confirmation(&perms(&[])));
        assert!(!requires_permission_confirmation(&perms(&["vault.read"])));
        for sensitive in ["vault.write", "net", "process", "future.permission"] {
            assert!(
                requires_permission_confirmation(&perms(&[sensitive])),
                "{sensitive} must ask before enabling"
            );
            assert!(
                requires_permission_confirmation(&perms(&["vault.read", sensitive])),
                "{sensitive} must ask even next to vault.read"
            );
        }
    }

    // --- audit log ---------------------------------------------------------------

    #[test]
    fn audit_line_records_metadata_and_redacts_error() {
        let result: Result<serde_json::Value, String> = Err(
            "boom token=SUPERSECRET Authorization: Bearer eyJhbGciOiJIUzI1NiJ9\nsecond line"
                .to_string(),
        );
        let line = format_audit_line("demo", "publish", true, &result);
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(line.contains("plugin=demo"), "{line}");
        assert!(line.contains("action=publish"), "{line}");
        assert!(line.contains("dry_run=true"), "{line}");
        assert!(line.contains("ok=false"), "{line}");
        assert!(!line.contains("SUPERSECRET"), "{line}");
        assert!(!line.contains("eyJhbGciOiJIUzI1NiJ9"), "{line}");
        assert!(line.ends_with('\n'));
    }

    #[test]
    fn audit_line_truncates_long_error() {
        let long = "x".repeat(500);
        let result: Result<serde_json::Value, String> = Err(long);
        let line = format_audit_line("demo", "run", false, &result);
        assert!(line.contains("ok=false"), "{line}");
        assert!(line.chars().count() < 400, "{}", line.chars().count());
        assert!(line.contains('…'), "{line}");
    }

    #[test]
    fn audit_log_appends_and_rotates_at_limit() {
        let app = tmp("audit-rotate");
        for i in 0..10 {
            append_audit_limited(&app, &format!("line {i} {}\n", "y".repeat(30)), 100);
        }
        let current = fs::metadata(plugin_audit_path(&app)).unwrap().len();
        assert!(current < 100, "audit should have rotated: {current}");
        let rotated = fs::metadata(app.join("plugin-audit.log.1")).unwrap().len();
        assert!(rotated >= 100, "rotated audit should hold old lines: {rotated}");
        let text = fs::read_to_string(plugin_audit_path(&app)).unwrap();
        assert!(text.contains("line 9"), "{text}");
    }

    #[test]
    fn run_plugin_writes_redacted_audit_lines() {
        if !has_python3() {
            eprintln!("skipping: python3 not available");
            return;
        }
        let app = tmp("audit-run");
        mock_plugin(&app, "audit-echo", ECHO_SCRIPT, "");
        let dir = plugin_dir(&app, "audit-echo");
        let manifest = validate_plugin_dir(&dir).unwrap();
        run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({
                "action": "publish",
                "dry_run": true,
                "note": {"content": "NOTE CONTENT MUST NOT BE AUDITED"},
            }),
        )
        .unwrap();
        let text = fs::read_to_string(plugin_audit_path(&app)).unwrap();
        assert!(text.contains("plugin=audit-echo"), "{text}");
        assert!(text.contains("action=publish"), "{text}");
        assert!(text.contains("dry_run=true"), "{text}");
        assert!(text.contains("ok=true"), "{text}");
        assert!(!text.contains("NOTE CONTENT MUST NOT BE AUDITED"), "{text}");

        mock_plugin(
            &app,
            "audit-fail",
            r#"
import json, sys
json.load(sys.stdin)
print(json.dumps({"ok": False, "error": "token=SUPERSECRET failed"}))
"#,
            "",
        );
        let dir = plugin_dir(&app, "audit-fail");
        let manifest = validate_plugin_dir(&dir).unwrap();
        let error = run_plugin(
            &app,
            &app,
            &dir,
            &manifest,
            &serde_json::json!({"action": "run"}),
        )
        .unwrap_err();
        assert!(error.contains("SUPERSECRET"), "{error}");
        let text = fs::read_to_string(plugin_audit_path(&app)).unwrap();
        assert!(text.contains("plugin=audit-fail"), "{text}");
        assert!(text.contains("ok=false"), "{text}");
        assert!(!text.contains("SUPERSECRET"), "{text}");
    }

    // --- plugins config CLI helpers ----------------------------------------------

    fn write_config_plugin(app: &Path) {
        let dir = plugin_dir(app, "cfg-cli");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"cfg-cli","name":"Cfg","version":"0.1.0","api":1,"types":["recipe"],
                "config":[{"key":"notebook","type":"string","default":"03"},
                          {"key":"retries","type":"integer","default":3},
                          {"key":"empty","type":"string"}]}"#,
        );
    }

    #[test]
    fn config_get_returns_defaults_and_single_key() {
        let app = tmp("config-get");
        write_config_plugin(&app);
        let value = plugin_config_get(&app, "cfg-cli", None).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "cfg-cli");
        assert_eq!(value["config"]["notebook"], "03");
        assert_eq!(value["config"]["retries"], 3);

        let value = plugin_config_get(&app, "cfg-cli", Some("retries")).unwrap();
        assert_eq!(value["key"], "retries");
        assert_eq!(value["value"], 3);

        // Declared without a default and never saved: known key, null value.
        let value = plugin_config_get(&app, "cfg-cli", Some("empty")).unwrap();
        assert_eq!(value["value"], serde_json::Value::Null);
    }

    #[test]
    fn config_get_unknown_key_and_plugin_error() {
        let app = tmp("config-get-err");
        write_config_plugin(&app);
        let err = plugin_config_get(&app, "cfg-cli", Some("nope")).unwrap_err();
        assert!(err.contains("未知配置 key"), "{err}");
        let err = plugin_config_get(&app, "missing", None).unwrap_err();
        assert!(err.contains("找不到插件"), "{err}");
    }

    #[test]
    fn config_set_round_trips_typed_values() {
        let app = tmp("config-set");
        write_config_plugin(&app);
        let value = plugin_config_set(&app, "cfg-cli", "retries", "7").unwrap();
        assert_eq!(value["value"], 7);
        let saved = plugin_config_get(&app, "cfg-cli", Some("retries")).unwrap();
        assert_eq!(saved["value"], 7);

        plugin_config_set(&app, "cfg-cli", "notebook", "07").unwrap();
        let saved = plugin_config_get(&app, "cfg-cli", Some("notebook")).unwrap();
        assert_eq!(saved["value"], "07");
    }

    #[test]
    fn config_set_rejects_unknown_key_and_bad_value() {
        let app = tmp("config-set-err");
        write_config_plugin(&app);
        let err = plugin_config_set(&app, "cfg-cli", "nope", "1").unwrap_err();
        assert!(err.contains("未知配置 key"), "{err}");
        let err = plugin_config_set(&app, "cfg-cli", "retries", "not-a-number").unwrap_err();
        assert!(err.contains("不是有效数字"), "{err}");
        assert!(
            !plugin_config_path(&app, "cfg-cli").is_file(),
            "a rejected set must not write the config file"
        );
    }

    #[test]
    fn cmd_config_returns_nonzero_for_unknown_key_and_bad_value() {
        let app = tmp("config-cli-exit");
        write_config_plugin(&app);
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(cmd_config(&args(&["get", "cfg-cli", "--json"]), &app), 0);
        assert_eq!(cmd_config(&args(&["get", "cfg-cli", "nope", "--json"]), &app), 1);
        assert_eq!(
            cmd_config(&args(&["set", "cfg-cli", "retries", "nope", "--json"]), &app),
            1
        );
        assert_eq!(
            cmd_config(&args(&["set", "cfg-cli", "retries", "5", "--json"]), &app),
            0
        );
        assert_eq!(cmd_config(&args(&["bogus"]), &app), 2);
    }

    // --- plugins add (install) ---------------------------------------------------

    /// A valid recipe plugin source with three installable files.
    fn add_source(name: &str, id: &str) -> PathBuf {
        let source = tmp(name);
        write(
            &source.join("plugin.json"),
            &format!(
                r#"{{"id":"{id}","name":"{id}","version":"0.1.0","api":1,"types":["recipe"]}}"#
            ),
        );
        write(&source.join("README.md"), "# Demo\n");
        write(&source.join("templates/a.md"), "# A\n");
        source
    }

    #[test]
    fn add_plugin_copies_valid_plugin_and_skips_runtime_noise() {
        let app = tmp("add-ok");
        let source = add_source("add-ok-source", "demo-add");
        write(&source.join(".git/config"), "ignored");
        write(&source.join("__pycache__/x.pyc"), "ignored");
        write(&source.join("plugin-data/config.json"), "{}");
        write(&source.join("notes.tmp"), "ignored");

        let value = add_plugin(&app, &source, false, false, false).unwrap();
        let target = plugins_dir(&app).join("demo-add");
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "demo-add");
        assert_eq!(value["files"], 3);
        assert_eq!(value["overwritten"], false);
        assert_eq!(value["enabled"], false);
        assert!(target.join("plugin.json").is_file());
        assert!(target.join("README.md").is_file());
        assert!(target.join("templates/a.md").is_file());
        assert!(!target.join(".git").exists());
        assert!(!target.join("__pycache__").exists());
        assert!(!target.join("plugin-data").exists());
        assert!(!target.join("notes.tmp").exists());
        // The copied manifest is discoverable through the normal scan.
        let ids: Vec<String> = scan_plugins(&app)
            .into_iter()
            .map(|entry| entry.id())
            .collect();
        assert_eq!(ids, vec!["demo-add"]);
    }

    #[test]
    fn add_plugin_dry_run_writes_nothing() {
        let app = tmp("add-dry");
        let source = add_source("add-dry-source", "demo-dry");
        let value = add_plugin(&app, &source, true, true, false).unwrap();
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["enable_requested"], true);
        assert_eq!(value["enabled"], false);
        assert_eq!(value["files"], 3);
        assert!(!plugins_dir(&app).join("demo-dry").exists());
        assert!(
            !plugins_dir(&app).exists(),
            "dry-run must not create plugins/"
        );
        assert!(
            !plugins_state_path(&app).exists(),
            "dry-run must not enable"
        );
        assert!(load_plugins_state(&app).unwrap().enabled.is_empty());
    }

    #[test]
    fn add_plugin_requires_manifest_bad_json_and_directory() {
        let app = tmp("add-invalid");
        let source = tmp("add-invalid-source");
        let error = add_plugin(&app, &source, false, false, false).unwrap_err();
        assert!(error.contains("plugin.json"), "{error}");

        write(&source.join("plugin.json"), "{ not json");
        let error = add_plugin(&app, &source, false, false, false).unwrap_err();
        assert!(error.contains("不是有效 JSON"), "{error}");

        let missing = app.join("does-not-exist");
        let error = add_plugin(&app, &missing, false, false, false).unwrap_err();
        assert!(
            error.contains("不存在") || error.contains("无法访问"),
            "{error}"
        );
        assert!(
            !plugins_dir(&app).exists(),
            "a rejected add must not create the plugins dir"
        );
    }

    #[test]
    fn add_plugin_refuses_existing_target_without_force() {
        let app = tmp("add-duplicate");
        let source = add_source("add-dup-source", "demo-dup");
        add_plugin(&app, &source, false, false, false).unwrap();
        let target = plugins_dir(&app).join("demo-dup");
        write(&target.join("README.md"), "# installed v1\n");

        let error = add_plugin(&app, &source, false, false, false).unwrap_err();
        assert!(error.contains("目标已存在"), "{error}");
        assert!(error.contains("--force"), "{error}");
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "# installed v1\n"
        );

        // Force replaces the plugin directory but keeps per-plugin data.
        write(
            &plugin_data_dir(&app, "demo-dup").join("config.json"),
            r#"{"keep":true}"#,
        );
        write(&source.join("README.md"), "# source v2\n");
        let value = add_plugin(&app, &source, false, false, true).unwrap();
        assert_eq!(value["overwritten"], true);
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "# source v2\n"
        );
        assert!(
            plugin_data_dir(&app, "demo-dup")
                .join("config.json")
                .is_file()
        );
    }

    #[test]
    fn add_plugin_enable_persists_state() {
        let app = tmp("add-enable");
        let source = add_source("add-enable-source", "demo-enable");
        let value = add_plugin(&app, &source, false, true, false).unwrap();
        assert_eq!(value["enable_requested"], true);
        assert_eq!(value["enabled"], true);
        assert!(plugin_enabled(
            &load_plugins_state(&app).unwrap(),
            "demo-enable"
        ));
    }

    #[test]
    fn add_plugin_rejects_unsafe_id_and_source_symlinks() {
        let app = tmp("add-escape");
        let source = tmp("add-escape-source");
        write(
            &source.join("plugin.json"),
            r#"{"id":"../outside","api":1,"types":["recipe"]}"#,
        );
        let error = add_plugin(&app, &source, false, false, true).unwrap_err();
        assert!(
            error.contains("id 不安全") || error.contains("id 不能为空"),
            "{error}"
        );
        assert!(!app.join("outside").exists());

        #[cfg(unix)]
        {
            let source = add_source("add-escape-link", "demo-link");
            std::os::unix::fs::symlink(&app, source.join("escape")).unwrap();
            let error = add_plugin(&app, &source, false, false, false).unwrap_err();
            assert!(error.contains("符号链接"), "{error}");
            assert!(!plugins_dir(&app).join("demo-link").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn add_plugin_force_replaces_target_symlink_instead_of_following_it() {
        let app = tmp("add-target-link");
        let outside = tmp("add-target-outside");
        let source = add_source("add-target-link-source", "demo-target");
        let root = plugins_dir(&app);
        fs::create_dir_all(&root).unwrap();
        let target = root.join("demo-target");
        std::os::unix::fs::symlink(&outside, &target).unwrap();

        // Without --force an existing target (even a link) is refused.
        let error = add_plugin(&app, &source, false, false, false).unwrap_err();
        assert!(error.contains("目标已存在"), "{error}");

        // With --force the link itself is replaced; the outside dir stays empty.
        add_plugin(&app, &source, false, false, true).unwrap();
        assert!(
            !fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(target.join("plugin.json").is_file());
        assert!(!outside.join("plugin.json").exists());
    }

    #[test]
    fn cmd_add_usage_and_error_exit_codes() {
        let app = tmp("add-cli");
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(cmd_add(&args(&[]), &app), 2);
        assert_eq!(cmd_add(&args(&["/does/not/exist", "--json"]), &app), 1);
        let source = add_source("add-cli-source", "demo-cli");
        let source = source.to_str().unwrap().to_string();
        assert_eq!(cmd_add(&args(&[&source, "--dry-run"]), &app), 0);
        assert_eq!(cmd_add(&args(&[&source, "--enable", "--json"]), &app), 0);
        assert!(plugin_enabled(
            &load_plugins_state(&app).unwrap(),
            "demo-cli"
        ));
        // The subcommand is wired into the plugins dispatcher.
        assert_eq!(
            cmd_plugins(&args(&["add", &source, "--force"]), &app, &app),
            0
        );
    }

    // --- plugins remove ----------------------------------------------------------

    /// 安装一个可被 remove 的插件：插件目录 + 插件数据，并在启用列表中。
    fn remove_fixture(app: &Path, id: &str, enabled: bool) -> (PathBuf, PathBuf) {
        let dir = plugin_dir(app, id);
        write(
            &dir.join("plugin.json"),
            &format!(
                r#"{{"id":"{id}","name":"{id}","version":"0.1.0","api":1,"types":["recipe"]}}"#
            ),
        );
        write(&dir.join("README.md"), "# Demo\n");
        let data_dir = plugin_data_dir(app, id);
        write(
            &data_dir.join("config.json"),
            r#"{"notebook":"03","keep":true}"#,
        );
        if enabled {
            set_enabled(app, id, true).unwrap();
        }
        (dir, data_dir)
    }

    fn remove_args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect::<Vec<String>>()
    }

    #[test]
    fn remove_dry_run_deletes_nothing_and_changes_no_state() {
        let app = tmp("remove-dry-run");
        let (dir, data_dir) = remove_fixture(&app, "demo", true);
        assert!(plugin_enabled(&load_plugins_state(&app).unwrap(), "demo"));

        let value = remove_plugin(&app, "demo", true, false).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "demo");
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["purged_data"], false);
        assert_eq!(value["disabled"], true);
        assert_eq!(value["plugin_data_kept"], true);

        // 零写入：目录、数据、启用状态全部保留。
        assert!(dir.join("plugin.json").is_file());
        assert!(data_dir.join("config.json").is_file());
        assert!(plugin_enabled(&load_plugins_state(&app).unwrap(), "demo"));

        let args = remove_args(&["remove", "demo", "--dry-run", "--purge-data", "--json"]);
        assert_eq!(cmd_plugins(&args, &app, &app), 0);
        assert!(dir.join("plugin.json").is_file());
        assert!(data_dir.join("config.json").is_file());
    }

    #[test]
    fn remove_normal_deletes_plugin_disables_and_keeps_plugin_data() {
        let app = tmp("remove-normal");
        let (dir, data_dir) = remove_fixture(&app, "demo", true);

        let value = remove_plugin(&app, "demo", false, false).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "demo");
        assert_eq!(value["dry_run"], false);
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["purged_data"], false);
        assert_eq!(value["disabled"], true);
        assert_eq!(value["plugin_data_kept"], true);

        assert!(!dir.exists(), "插件目录应被删除");
        assert!(
            data_dir.join("config.json").is_file(),
            "plugin-data 应被保留"
        );
        let state = load_plugins_state(&app).unwrap();
        assert!(!plugin_enabled(&state, "demo"), "应从启用列表移除");
        assert!(state.enabled.is_empty(), "{state:?}");

        // 非 json 退出码为 0。
        assert_eq!(
            cmd_plugins(&remove_args(&["remove", "other-enabled"]), &app, &app),
            1
        );
    }

    #[test]
    fn remove_unenabled_plugin_still_disables_field_false() {
        let app = tmp("remove-not-enabled");
        remove_fixture(&app, "demo", false);
        assert!(!plugin_enabled(&load_plugins_state(&app).unwrap(), "demo"));

        let value = remove_plugin(&app, "demo", false, false).unwrap();
        assert_eq!(value["disabled"], false);
        assert_eq!(value["removed_plugin"], true);
        assert!(!dir_exists(&plugins_dir(&app).join("demo")));
    }

    fn dir_exists(path: &Path) -> bool {
        fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
    }

    #[test]
    fn remove_purge_data_deletes_only_matching_plugin_data() {
        let app = tmp("remove-purge");
        let (dir, data_dir) = remove_fixture(&app, "demo", true);
        // 另一个插件的数据必须保留。
        let (_, other_data) = remove_fixture(&app, "other", true);
        set_enabled(&app, "other", true).unwrap();

        let value = remove_plugin(&app, "demo", false, true).unwrap();
        assert_eq!(value["purged_data"], true);
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["disabled"], true);

        assert!(!dir.exists());
        assert!(!data_dir.exists(), "purge-data 应删掉对应的 plugin-data");
        assert!(
            other_data.join("config.json").is_file(),
            "其他插件的 plugin-data 应保留"
        );
        let state = load_plugins_state(&app).unwrap();
        assert_eq!(state.enabled, vec!["other"]);
    }

    #[test]
    fn remove_without_purge_data_keeps_data_dir() {
        let app = tmp("remove-keep-data");
        let (_dir, data_dir) = remove_fixture(&app, "demo", true);
        remove_plugin(&app, "demo", false, false).unwrap();
        assert!(data_dir.join("config.json").is_file());
    }

    #[test]
    fn remove_purge_data_missing_data_dir_is_ok() {
        let app = tmp("remove-purge-no-data");
        let dir = plugin_dir(&app, "demo");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"demo","api":1,"types":["recipe"]}"#,
        );
        set_enabled(&app, "demo", true).unwrap();
        let value = remove_plugin(&app, "demo", false, true).unwrap();
        assert_eq!(value["purged_data"], false);
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["disabled"], true);
        assert!(!dir.exists());
    }

    #[test]
    fn remove_illegal_ids_rejected() {
        let app = tmp("remove-illegal-id");
        for bad in ["..", ".", "../evil", "a/b", "a\\b", ".hidden", "x/y/z"] {
            let err = remove_plugin(&app, bad, false, false).unwrap_err();
            assert!(
                err.contains("非法插件 id") || err.contains("id 不安全"),
                "{bad}: {err}"
            );
        }
        assert!(!plugins_dir(&app).exists());
    }

    #[test]
    fn remove_missing_plugin_returns_clear_error() {
        let app = tmp("remove-missing");
        let err = remove_plugin(&app, "nope", false, false).unwrap_err();
        assert!(err.contains("找不到插件目录"), "{err}");
        assert!(!plugins_dir(&app).exists());
    }

    #[cfg(unix)]
    #[test]
    fn remove_refuses_target_symlink_without_escaping() {
        let app = tmp("remove-target-link");
        let outside = tmp("remove-target-outside");
        write(&outside.join("secret.txt"), "sensitive\n");

        let root = plugins_dir(&app);
        fs::create_dir_all(&root).unwrap();
        let target = root.join("demo");
        std::os::unix::fs::symlink(&outside, &target).unwrap();

        for purge in [false, true] {
            let err = remove_plugin(&app, "demo", false, purge).unwrap_err();
            assert!(err.contains("符号链接"), "{err}");
            assert!(outside.join("secret.txt").is_file(), "外部目录未被碰");
        }
        // dry-run 同样拒绝，零写入。
        let err = remove_plugin(&app, "demo", true, true).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
        assert!(target.symlink_metadata().unwrap().file_type().is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn remove_purge_refuses_plugin_data_symlink_without_escaping() {
        let app = tmp("remove-data-link");
        let outside = tmp("remove-data-outside");
        fs::create_dir_all(&outside.join("deep")).unwrap();
        write(&outside.join("secret.txt"), "sensitive\n");

        let dir = plugin_dir(&app, "demo");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"demo","api":1,"types":["recipe"]}"#,
        );
        // plugin-data/demo -> 外部目录（父目录先存在，模拟真实环境）
        fs::create_dir_all(plugin_data_dir(&app, "demo").parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &plugin_data_dir(&app, "demo")).unwrap();

        // dry-run + purge 也会在任何写入前拒绝：目录、链接、外部目录全不动。
        let err = remove_plugin(&app, "demo", true, true).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
        assert!(dir.join("plugin.json").is_file());
        assert!(
            plugin_data_dir(&app, "demo")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(outside.join("secret.txt").is_file());

        // 不 purge 时：插件目录被删除，符号链接本身和外部目录都保留。
        let value = remove_plugin(&app, "demo", false, false).unwrap();
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["purged_data"], false);
        assert!(!dir.exists());
        assert!(
            plugin_data_dir(&app, "demo")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(outside.join("secret.txt").is_file());
        assert!(outside.join("deep").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn remove_purge_data_refuses_symlinked_plugin_data_without_escaping() {
        let app = tmp("remove-data-purge");
        let outside = tmp("remove-data-purge-outside");
        fs::create_dir_all(&outside.join("deep")).unwrap();
        write(&outside.join("secret.txt"), "sensitive\n");

        let dir = plugin_dir(&app, "demo");
        write(
            &dir.join("plugin.json"),
            r#"{"id":"demo","api":1,"types":["recipe"]}"#,
        );
        fs::create_dir_all(plugin_data_dir(&app, "demo").parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &plugin_data_dir(&app, "demo")).unwrap();

        // purge 时：在删掉插件目录前就拒绝，零写入。
        let err = remove_plugin(&app, "demo", false, true).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
        assert!(dir.join("plugin.json").is_file(), "插件目录未被删除");
        assert!(
            plugin_data_dir(&app, "demo")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(outside.join("secret.txt").is_file());
        assert!(outside.join("deep").is_dir());

        // 启用状态也不应被变更。
        let state = load_plugins_state(&app).unwrap();
        assert!(!plugin_enabled(&state, "demo"));
    }

    #[test]
    fn remove_json_output_fields() {
        let app = tmp("remove-json");
        let (_, data_dir) = remove_fixture(&app, "demo", true);

        let value = remove_plugin(&app, "demo", false, true).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "demo");
        assert_eq!(value["dry_run"], false);
        assert_eq!(value["removed_plugin"], true);
        assert_eq!(value["purged_data"], true);
        assert_eq!(value["disabled"], true);

        // 失败也走非零退出码（CLI 层会把错误渲染为 json 载体）。
        assert_eq!(
            cmd_plugins(&remove_args(&["remove", "demo", "--json"]), &app, &app),
            1
        );
        assert_eq!(
            cmd_plugins(&remove_args(&["remove", "../evil", "--json"]), &app, &app),
            1
        );
        assert!(!dir_exists(&plugins_dir(&app).join("demo")));
        // purge 了，数据目录也不在了。
        assert!(!data_dir.exists());
    }

    #[test]
    fn remove_repeated_returns_clear_error() {
        let app = tmp("remove-repeat");
        remove_fixture(&app, "demo", true);
        assert_eq!(cmd_plugins(&remove_args(&["remove", "demo"]), &app, &app), 0);
        // 重复移除：目标不存在，清晰错误且非零。
        assert_eq!(
            cmd_plugins(&remove_args(&["remove", "demo"]), &app, &app),
            1
        );
        let err = remove_plugin(&app, "demo", false, false).unwrap_err();
        assert!(err.contains("找不到插件目录"), "{err}");
        // 幂等于状态层面：启用列表里不再出现 demo。
        let state = load_plugins_state(&app).unwrap();
        assert!(!plugin_enabled(&state, "demo"));
    }

    #[test]
    fn remove_does_not_touch_unrelated_plugins() {
        let app = tmp("remove-unrelated");
        remove_fixture(&app, "alpha", true);
        remove_fixture(&app, "beta", true);
        let state_before = load_plugins_state(&app).unwrap();
        assert_eq!(state_before.enabled, vec!["alpha", "beta"]);

        remove_plugin(&app, "alpha", false, false).unwrap();

        let state = load_plugins_state(&app).unwrap();
        assert_eq!(state.enabled, vec!["beta"]);
        assert!(plugin_dir(&app, "beta").join("plugin.json").is_file());
        assert!(
            plugin_data_dir(&app, "beta")
                .join("config.json")
                .is_file()
        );
    }

    #[test]
    fn cmd_remove_usage_and_exit_codes() {
        let app = tmp("remove-cli");
        let args = remove_args;
        assert_eq!(cmd_plugins(&args(&["remove"]), &app, &app), 2);
        assert_eq!(
            cmd_plugins(&args(&["remove", "nope", "--json"]), &app, &app),
            1
        );
        remove_fixture(&app, "demo", true);
        assert_eq!(
            cmd_plugins(&args(&["remove", "demo", "--json"]), &app, &app),
            0
        );
        assert!(!plugins_dir(&app).join("demo").exists());
    }
}
