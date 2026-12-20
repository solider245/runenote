//! `mcp.json` IO and stdio JSON-RPC connection testing.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpStatus {
    Untested,
    /// A connection test is in flight; the row shows a spinner-ish label and ignores re-clicks.
    Testing,
    Connected(Vec<String>),
    Error(String),
}

impl McpStatus {
    pub fn label(&self) -> String {
        match self {
            McpStatus::Untested => "未测试".into(),
            McpStatus::Testing => "测试中…".into(),
            McpStatus::Connected(tools) => format!("已连接 · {} 工具", tools.len()),
            McpStatus::Error(_) => "连接错误".into(),
        }
    }

    pub fn is_testing(&self) -> bool {
        matches!(self, McpStatus::Testing)
    }
}

/// How many tool-name chips a connected server shows before collapsing the rest.
pub const TOOL_CHIP_LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Working directory for the spawned process (`cwd` in mcp.json); `None` inherits ours.
    pub cwd: Option<String>,
    /// Unknown fields from mcp.json (e.g. `type`, `url`, `headers`) preserved on save.
    pub extra: BTreeMap<String, serde_json::Value>,
    /// Session-only toggle; never written to mcp.json.
    pub enabled: bool,
    pub status: McpStatus,
    /// Duration of the last connection test; session-only, never written to mcp.json.
    pub last_ms: Option<u64>,
    /// Session-only: whether the tool chips are expanded past `TOOL_CHIP_LIMIT`.
    pub tools_expanded: bool,
}

impl McpServer {
    pub fn new(name: impl Into<String>, command: impl Into<String>, args: Vec<String>, env: BTreeMap<String, String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            args,
            env,
            cwd: None,
            extra: BTreeMap::new(),
            enabled: false,
            status: McpStatus::Untested,
            last_ms: None,
            tools_expanded: false,
        }
    }

    /// Set the working directory used when spawning this server (blank clears it).
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        let cwd = cwd.into();
        let trimmed = cwd.trim();
        self.cwd = if trimmed.is_empty() { None } else { Some(trimmed.to_string()) };
        self
    }
}

/// Result of a single connection test, including how long it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpTestOutcome {
    pub name: String,
    pub result: Result<Vec<String>, String>,
    pub elapsed_ms: u64,
}

/// Run [`test_connection`] and report its duration with the result.
pub fn run_test(name: &str, server: &McpServer) -> McpTestOutcome {
    let started = Instant::now();
    let result = test_connection(server);
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    McpTestOutcome { name: name.to_string(), result, elapsed_ms }
}

/// Persisted summary of a server's most recent connection test (`mcp-state.json`).
///
/// The server name is the map key. Only non-sensitive fields are kept: success, tool names,
/// latency and a timestamp. Commands, args, env, headers and error/stderr text never reach
/// this file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpTestSummary {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub tested_at: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct McpStateFile {
    #[serde(default)]
    servers: BTreeMap<String, McpTestSummary>,
}

/// Seconds since the Unix epoch (0 when the clock is unavailable or before it).
pub fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Summary for a finished test, derived from the status it produced.
pub fn summary_from_status(status: &McpStatus, elapsed_ms: u64) -> McpTestSummary {
    let (ok, tools) = match status {
        McpStatus::Connected(tools) => (true, tools.clone()),
        _ => (false, Vec::new()),
    };
    McpTestSummary { ok, tools, elapsed_ms, tested_at: now_epoch_secs() }
}

/// Fill cached test status into servers with the same name, keeping every configuration field
/// (command, args, env, cwd, extra) untouched.
pub fn apply_test_summaries(servers: &mut [McpServer], summaries: &BTreeMap<String, McpTestSummary>) {
    for server in servers.iter_mut() {
        let Some(summary) = summaries.get(&server.name) else { continue };
        server.last_ms = Some(summary.elapsed_ms);
        server.status = if summary.ok {
            McpStatus::Connected(summary.tools.clone())
        } else {
            McpStatus::Error("上次测试失败".to_string())
        };
    }
}

/// Read `mcp-state.json`. A missing or corrupt file is treated as empty (never a startup error).
pub fn load_mcp_state(path: &Path) -> BTreeMap<String, McpTestSummary> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<McpStateFile>(&text).ok())
        .map(|file| file.servers)
        .unwrap_or_default()
}

/// Atomically write `mcp-state.json` (0600) with exactly the given summaries.
pub fn save_mcp_state(path: &Path, summaries: &BTreeMap<String, McpTestSummary>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file = McpStateFile { servers: summaries.clone() };
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    crate::state::write_private_file(path, text.as_bytes()).map_err(|e| e.to_string())
}

/// `command arg1 arg2`, truncated to `limit` characters (ellipsis included) for card subtitles.
pub fn command_preview(command: &str, args: &[String], limit: usize) -> String {
    let mut line = command.trim().to_string();
    for arg in args {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(arg);
    }
    truncate_chars(&line, limit)
}

fn truncate_chars(s: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    if s.chars().count() <= limit {
        return s.to_string();
    }
    let mut out: String = s.chars().take(limit - 1).collect();
    out.push('…');
    out
}

#[derive(Serialize, Deserialize)]
struct McpEntry {
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Serialize, Deserialize, Default)]
struct McpFile {
    #[serde(rename = "mcpServers", default)]
    mcp_servers: BTreeMap<String, McpEntry>,
}

pub fn parse_mcp_json(text: &str) -> Result<Vec<McpServer>, String> {
    let file: McpFile = serde_json::from_str(text).map_err(|e| format!("mcp.json 解析失败: {e}"))?;
    Ok(file
        .mcp_servers
        .into_iter()
        .map(|(name, e)| {
            let mut server = McpServer::new(name, e.command, e.args, e.env);
            server.extra = e.extra;
            server.cwd = clean_cwd(e.cwd);
            server
        })
        .collect())
}

fn clean_cwd(cwd: Option<String>) -> Option<String> {
    cwd.map(|c| c.trim().to_string()).filter(|c| !c.is_empty())
}

pub fn render_mcp_json(servers: &[McpServer]) -> String {
    let mut file = McpFile::default();
    for s in servers {
        file.mcp_servers.insert(
            s.name.clone(),
            McpEntry {
                command: s.command.clone(),
                args: s.args.clone(),
                env: s.env.clone(),
                cwd: clean_cwd(s.cwd.clone()),
                extra: s.extra.clone(),
            },
        );
    }
    serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{\"mcpServers\":{}}".into())
}

/// Trim `base` and, when the name is already taken, append `-2`, `-3`, … until it is free.
pub fn unique_server_name(existing: &[McpServer], base: &str) -> String {
    let base = base.trim();
    if base.is_empty() {
        return "server".to_string();
    }
    if !existing.iter().any(|s| s.name == base) {
        return base.to_string();
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.iter().any(|s| s.name == candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn entry_to_server(name: &str, value: &serde_json::Value) -> Option<McpServer> {
    let mut obj = value.as_object()?.clone();
    // A pasted single-server object carries its own `name`; never leak it into `extra`.
    obj.remove("name");
    let entry: McpEntry = serde_json::from_value(serde_json::Value::Object(obj)).ok()?;
    let mut server = McpServer::new(name.trim(), entry.command, entry.args, entry.env);
    server.extra = entry.extra;
    server.cwd = clean_cwd(entry.cwd);
    Some(server)
}

fn servers_from_map(map: &serde_json::Map<String, serde_json::Value>) -> Result<Vec<McpServer>, String> {
    let mut out: Vec<McpServer> = Vec::new();
    for (name, value) in map {
        if name.trim().is_empty() {
            continue;
        }
        if let Some(server) = entry_to_server(name, value) {
            out.push(server);
        }
    }
    if out.is_empty() {
        return Err("没有可导入的 server（每个 server 至少要有 command）".into());
    }
    Ok(out)
}

/// Parse pasted JSON into servers. Accepts the `mcp.json` envelope (`{"mcpServers": {…}}`), a
/// bare `name -> {command, …}` map, or a single server object with a `name` field.
pub fn parse_import_json(text: &str) -> Result<Vec<McpServer>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("粘贴内容为空".into());
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let obj = value.as_object().ok_or("JSON 顶层必须是对象")?;
    if let Some(map) = obj.get("mcpServers").and_then(|m| m.as_object()) {
        if map.is_empty() {
            return Err("mcpServers 为空".into());
        }
        return servers_from_map(map);
    }
    if obj.get("command").is_some() {
        let name = obj.get("name").and_then(|n| n.as_str()).unwrap_or("imported");
        let server = entry_to_server(name, &value).ok_or("server 对象解析失败")?;
        return Ok(vec![server]);
    }
    let bare = !obj.is_empty()
        && obj
            .values()
            .all(|v| v.as_object().is_some_and(|o| o.contains_key("command")));
    if bare {
        return servers_from_map(obj);
    }
    Err("无法识别的 JSON：需要 {\"mcpServers\": {…}}，或带 command 的 server 对象".into())
}

/// Merge imported servers into the current list: same-name servers are updated in place (unknown
/// fields keep their old keys unless the import overrides them), new ones are appended with a
/// de-duplicated name. Returns `(added, updated)`.
pub fn merge_servers(existing: &mut Vec<McpServer>, incoming: Vec<McpServer>) -> (usize, usize) {
    let mut added = 0usize;
    let mut updated = 0usize;
    for mut inc in incoming {
        let name = inc.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        if let Some(cur) = existing.iter_mut().find(|s| s.name == name) {
            cur.name = name;
            cur.command = inc.command;
            cur.args = inc.args;
            cur.env = inc.env;
            cur.cwd = inc.cwd;
            for (k, v) in inc.extra {
                cur.extra.insert(k, v);
            }
            cur.status = McpStatus::Untested;
            cur.last_ms = None;
            updated += 1;
        } else {
            inc.name = unique_server_name(existing, &name);
            existing.push(inc);
            added += 1;
        }
    }
    existing.sort_by(|a, b| a.name.cmp(&b.name));
    (added, updated)
}

pub fn load_mcp(path: &Path) -> Vec<McpServer> {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| parse_mcp_json(&t).ok())
        .unwrap_or_default()
}

pub fn save_mcp(path: &Path, servers: &[McpServer]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = render_mcp_json(servers);
    crate::state::write_private_file(path, text.as_bytes()).map_err(|e| e.to_string())
}

pub fn parse_args_field(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

pub fn parse_env_field(s: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                env.insert(k.to_string(), v.trim().to_string());
            }
        }
    }
    env
}

fn send_json(stdin: &mut impl Write, v: &serde_json::Value) -> Result<(), String> {
    let line = serde_json::to_string(v).map_err(|e| e.to_string())?;
    stdin.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    stdin.write_all(b"\n").map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())
}

/// Spawn the server, perform `initialize` + `notifications/initialized` + `tools/list`, kill it,
/// and return the tool names. Bounded by a 5 second timeout.
pub fn test_connection(server: &McpServer) -> Result<Vec<String>, String> {
    if server.command.trim().is_empty() {
        return Err("命令为空".into());
    }
    let mut cmd = Command::new(&server.command);
    crate::winproc::hide_console(&mut cmd);
    cmd.args(&server.args)
        .envs(&server.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = clean_cwd(server.cwd.clone()) {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| format!("启动失败: {e}"))?;

    let mut stdin = child.stdin.take().ok_or("无法打开 stdin")?;
    let stdout = child.stdout.take().ok_or("无法打开 stdout")?;
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    // Keep the last 5 non-empty stderr lines so connection failures are diagnosable.
    let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(stderr) = child.stderr.take() {
        let tail = Arc::clone(&stderr_tail);
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                if let Ok(mut t) = tail.lock() {
                    if t.len() == 5 {
                        t.remove(0);
                    }
                    t.push(line);
                }
            }
        });
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    let result = (|| -> Result<Vec<String>, String> {
        let init = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "runenote", "version": "0.1.0" }
            }
        });
        send_json(&mut stdin, &init)?;
        wait_response(&rx, 1, deadline)?;
        let note = serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        send_json(&mut stdin, &note)?;
        let list = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
        send_json(&mut stdin, &list)?;
        let resp = wait_response(&rx, 2, deadline)?;
        let tools = resp
            .get("result")
            .and_then(|r| r.get("tools"))
            .and_then(|t| t.as_array())
            .ok_or("响应缺少 result.tools")?;
        let names: Vec<String> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string))
            .collect();
        Ok(names)
    })();

    let _ = child.kill();
    let _ = child.wait();
    // Let the stderr reader drain anything already written.
    std::thread::sleep(Duration::from_millis(20));
    match result {
        Ok(tools) => Ok(tools),
        Err(e) => {
            let tail = stderr_tail
                .lock()
                .map(|t| t.join("\n"))
                .unwrap_or_default();
            if tail.is_empty() {
                Err(e)
            } else {
                Err(format!("{e}\nstderr:\n{tail}"))
            }
        }
    }
}

fn wait_response(rx: &mpsc::Receiver<String>, id: u64, deadline: Instant) -> Result<serde_json::Value, String> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err("超时（5 秒）".into());
        }
        let Ok(line) = rx.recv_timeout(deadline - now) else {
            return Err("超时（5 秒）".into());
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Accept newline-delimited JSON (and tolerate Content-Length headers by skipping them).
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v.get("id").and_then(|i| i.as_u64()) == Some(id) {
            if let Some(err) = v.get("error") {
                return Err(format!("JSON-RPC 错误: {err}"));
            }
            return Ok(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_file_permissions_are_owner_only_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("runenote-mcp-perm-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("mcp.json");
            save_mcp(&path, &[McpServer::new("a", "cmd", vec![], Default::default())]).unwrap();
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn mcp_json_roundtrip_add_update_delete() {
        let mut servers = vec![McpServer::new("mock", "python3", vec!["tests/mock_mcp.py".into()], BTreeMap::from([("K".into(), "V".into())]))];
        let text = render_mcp_json(&servers);
        let back = parse_mcp_json(&text).unwrap();
        assert_eq!(back[0].name, "mock");
        assert_eq!(back[0].args, vec!["tests/mock_mcp.py"]);
        assert_eq!(back[0].env.get("K").map(String::as_str), Some("V"));
        // update
        servers[0].command = "python3.11".into();
        let back = parse_mcp_json(&render_mcp_json(&servers)).unwrap();
        assert_eq!(back[0].command, "python3.11");
        // delete
        servers.clear();
        assert!(parse_mcp_json(&render_mcp_json(&servers)).unwrap().is_empty());
    }

    #[test]
    fn session_enabled_is_not_persisted() {
        let mut s = McpServer::new("a", "cmd", vec![], BTreeMap::new());
        s.enabled = true;
        let back = parse_mcp_json(&render_mcp_json(&[s])).unwrap();
        assert!(!back[0].enabled);
    }

    #[test]
    fn parse_and_render_preserve_format() {
        let src = r#"{"mcpServers":{"x":{"command":"python3","args":["a.py"],"env":{"A":"1"}}}}"#;
        let servers = parse_mcp_json(src).unwrap();
        assert_eq!(servers.len(), 1);
        let text = render_mcp_json(&servers);
        assert!(text.contains("\"mcpServers\""));
        assert!(text.contains("\"x\""));
    }

    #[test]
    fn args_and_env_fields_parse() {
        assert_eq!(parse_args_field("tests/mock_mcp.py  --flag"), vec!["tests/mock_mcp.py", "--flag"]);
        let env = parse_env_field("A=1\nB = two\nbadline\n");
        assert_eq!(env.get("A").map(String::as_str), Some("1"));
        assert_eq!(env.get("B").map(String::as_str), Some("two"));
        assert_eq!(env.len(), 2);
    }

    #[test]
    fn bad_command_reports_error_without_panic() {
        let s = McpServer::new("bad", "/definitely/not/a/command-xyz", vec![], BTreeMap::new());
        let r = test_connection(&s);
        assert!(r.is_err());
    }

    #[test]
    fn empty_command_reports_error() {
        let s = McpServer::new("empty", "", vec![], BTreeMap::new());
        assert!(test_connection(&s).is_err());
    }

    #[test]
    fn load_missing_mcp_file_is_empty() {
        let p = std::env::temp_dir().join(format!("runenote-mcp-missing-{}.json", std::process::id()));
        let _ = fs::remove_file(&p);
        assert!(load_mcp(&p).is_empty());
    }

    #[test]
    fn unknown_fields_survive_roundtrip_after_edit() {
        let src = r#"{"mcpServers":{"x":{"type":"http","command":"python3","args":["a.py"],"env":{"A":"1"},"url":"https://example.test/mcp","headers":{"Authorization":"Bearer t"}}}}"#;
        let mut servers = parse_mcp_json(src).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].extra.get("type").and_then(|v| v.as_str()), Some("http"));
        servers[0].command = "python3.12".into();
        let out: serde_json::Value = serde_json::from_str(&render_mcp_json(&servers)).unwrap();
        let entry = &out["mcpServers"]["x"];
        assert_eq!(entry["command"], "python3.12");
        assert_eq!(entry["type"], "http");
        assert_eq!(entry["url"], "https://example.test/mcp");
        assert_eq!(entry["headers"]["Authorization"], "Bearer t");
    }

    #[cfg(unix)]
    #[test]
    fn failed_connection_includes_stderr_tail() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("runenote-mcp-stderr-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fail.sh");
        fs::write(&script, "#!/bin/sh\necho 'boom one' >&2\necho 'boom two' >&2\nexit 1\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let s = McpServer::new("bad", script.to_string_lossy().to_string(), vec![], BTreeMap::new());
        let err = test_connection(&s).unwrap_err();
        assert!(err.contains("stderr"), "got: {err}");
        assert!(err.contains("boom two"), "got: {err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cwd_roundtrips_and_is_omitted_when_absent() {
        let with_cwd = McpServer::new("a", "python3", vec!["a.py".into()], BTreeMap::new())
            .with_cwd("  /tmp/somewhere  ");
        let bare = McpServer::new("b", "python3", vec![], BTreeMap::new());
        let text = render_mcp_json(&[with_cwd, bare.clone()]);
        let out: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(out["mcpServers"]["a"]["cwd"], "/tmp/somewhere");
        assert!(out["mcpServers"]["b"].get("cwd").is_none());
        let back = parse_mcp_json(&text).unwrap();
        assert_eq!(back[0].cwd.as_deref(), Some("/tmp/somewhere"));
        assert_eq!(back[1].cwd, None);
        // A blank cwd never reaches mcp.json.
        assert!(render_mcp_json(&[McpServer::new("c", "x", vec![], BTreeMap::new()).with_cwd("   ")]).find("cwd").is_none());
    }

    #[test]
    fn cwd_is_honored_when_spawning() {
        let dir = std::env::temp_dir().join(format!("runenote-mcp-cwd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mock_mcp.py");
        fs::copy(&src, dir.join("mock_mcp.py")).unwrap();
        // The relative script path only resolves when `cwd` is applied.
        let with_cwd = McpServer::new("rel", "python3", vec!["mock_mcp.py".into()], BTreeMap::new())
            .with_cwd(dir.to_string_lossy().to_string());
        let tools = test_connection(&with_cwd).expect("cwd applied");
        assert_eq!(tools, vec!["read_file".to_string(), "write_file".to_string()]);
        let no_cwd = McpServer::new("rel2", "python3", vec!["mock_mcp.py".into()], BTreeMap::new());
        assert!(test_connection(&no_cwd).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_test_reports_tools_and_elapsed_ms() {
        let dir = std::env::temp_dir().join(format!("runenote-mcp-timed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mock_mcp.py");
        fs::copy(&src, dir.join("mock_mcp.py")).unwrap();
        let server = McpServer::new("timed", "python3", vec!["mock_mcp.py".into()], BTreeMap::new())
            .with_cwd(dir.to_string_lossy().to_string());
        let outcome = run_test("timed", &server);
        assert_eq!(outcome.name, "timed");
        assert_eq!(outcome.result.unwrap(), vec!["read_file".to_string(), "write_file".to_string()]);
        assert!(outcome.elapsed_ms < 5_000, "unexpected elapsed {}", outcome.elapsed_ms);
        // Failures are timed too.
        let bad = McpServer::new("bad", "", vec![], BTreeMap::new());
        let failed = run_test("bad", &bad);
        assert!(failed.result.is_err());
        assert!(failed.elapsed_ms < 5_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn testing_status_has_its_own_label() {
        assert_eq!(McpStatus::Testing.label(), "测试中…");
        assert!(McpStatus::Testing.is_testing());
        assert!(!McpStatus::Untested.is_testing());
        assert!(!McpStatus::Connected(vec!["a".into()]).is_testing());
        assert!(!McpStatus::Error("x".into()).is_testing());
    }

    #[test]
    fn unique_server_name_trims_and_suffixes() {
        let existing = vec![
            McpServer::new("mock", "python3", vec![], BTreeMap::new()),
            McpServer::new("mock-2", "python3", vec![], BTreeMap::new()),
        ];
        assert_eq!(unique_server_name(&existing, "  fresh  "), "fresh");
        assert_eq!(unique_server_name(&existing, "mock"), "mock-3");
        assert_eq!(unique_server_name(&existing, "   "), "server");
    }

    #[test]
    fn parse_import_json_handles_envelope_bare_map_and_single_server() {
        let envelope = r#"{"mcpServers":{"a":{"command":"python3","args":["a.py"],"cwd":"/tmp/x"},"b":{"command":"node","env":{"K":"V"}}}}"#;
        let servers = parse_import_json(envelope).unwrap();
        assert_eq!(servers.len(), 2);
        let a = servers.iter().find(|s| s.name == "a").unwrap();
        assert_eq!(a.args, vec!["a.py"]);
        assert_eq!(a.cwd.as_deref(), Some("/tmp/x"));
        assert_eq!(servers.iter().find(|s| s.name == "b").unwrap().env.get("K").map(String::as_str), Some("V"));

        let bare = parse_import_json(r#"{"only":{"command":"python3","args":["x.py"]}}"#).unwrap();
        assert_eq!(bare.len(), 1);
        assert_eq!(bare[0].name, "only");

        let single = parse_import_json(r#"{"name":"solo","command":"python3","args":["s.py"]}"#).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].name, "solo");
        assert_eq!(single[0].args, vec!["s.py"]);
        // The pasted `name` must not be preserved as an unknown field.
        assert!(single[0].extra.is_empty(), "extra: {:?}", single[0].extra);

        assert!(parse_import_json("").is_err());
        assert!(parse_import_json("[]").is_err());
        assert!(parse_import_json("{\"nope\":1}").is_err());
        assert!(parse_import_json("not json").is_err());
    }

    #[test]
    fn command_preview_joins_and_truncates() {
        assert_eq!(command_preview("python3", &["a.py".into()], 80), "python3 a.py");
        assert_eq!(command_preview("  node  ", &["server.js".into()], 80), "node server.js");
        assert_eq!(command_preview("", &[], 80), "");
        let long: Vec<String> = (0..20).map(|i| format!("--flag-{i}")).collect();
        let out = command_preview("tool", &long, 80);
        assert_eq!(out.chars().count(), 80);
        assert!(out.ends_with('…'));
        assert_eq!(command_preview("tool", &long, 0), "");
    }

    #[test]
    fn apply_test_summaries_fills_status_and_keeps_config() {
        let mut servers = vec![McpServer::new(
            "a",
            "cmd",
            vec!["x.py".into()],
            BTreeMap::from([("K".to_string(), "V".to_string())]),
        )];
        let ok = BTreeMap::from([(
            "a".to_string(),
            McpTestSummary { ok: true, tools: vec!["read_file".into()], elapsed_ms: 5, tested_at: 1 },
        )]);
        apply_test_summaries(&mut servers, &ok);
        assert_eq!(servers[0].command, "cmd");
        assert_eq!(servers[0].args, vec!["x.py"]);
        assert_eq!(servers[0].env.get("K").map(String::as_str), Some("V"));
        assert_eq!(servers[0].status, McpStatus::Connected(vec!["read_file".into()]));
        assert_eq!(servers[0].last_ms, Some(5));

        let failed = BTreeMap::from([(
            "a".to_string(),
            McpTestSummary { ok: false, tools: vec![], elapsed_ms: 8, tested_at: 2 },
        )]);
        apply_test_summaries(&mut servers, &failed);
        assert!(matches!(servers[0].status, McpStatus::Error(_)));
        assert_eq!(servers[0].last_ms, Some(8));
    }

    #[test]
    fn mcp_state_roundtrip_corrupt_and_permissions() {
        let dir = std::env::temp_dir().join(format!("runenote-mcp-state-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mcp-state.json");
        assert!(load_mcp_state(&path).is_empty(), "missing file is empty");

        let summaries = BTreeMap::from([(
            "mock".to_string(),
            McpTestSummary { ok: true, tools: vec!["read_file".into()], elapsed_ms: 12, tested_at: 7 },
        )]);
        save_mcp_state(&path, &summaries).unwrap();
        assert_eq!(load_mcp_state(&path), summaries);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        fs::write(&path, "{not json").unwrap();
        assert!(load_mcp_state(&path).is_empty(), "corrupt cache is ignored");
        fs::write(&path, r#"["wrong shape"]"#).unwrap();
        assert!(load_mcp_state(&path).is_empty(), "wrong shape is ignored");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_servers_updates_in_place_and_appends_unique_names() {
        let mut existing = vec![McpServer {
            extra: BTreeMap::from([("type".to_string(), serde_json::json!("http"))]),
            status: McpStatus::Connected(vec!["old".into()]),
            last_ms: Some(42),
            ..McpServer::new("a", "old-cmd", vec![], BTreeMap::new())
        }];
        let incoming = parse_import_json(
            r#"{"mcpServers":{"a":{"command":"new-cmd","args":["n.py"]},"c":{"command":"node"}}}"#,
        )
        .unwrap();
        let (added, updated) = merge_servers(&mut existing, incoming);
        assert_eq!((added, updated), (1, 1));
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].name, "a");
        assert_eq!(existing[0].command, "new-cmd");
        assert_eq!(existing[0].args, vec!["n.py"]);
        // Unknown fields survive an import merge, but the test result is reset.
        assert_eq!(existing[0].extra.get("type").and_then(|v| v.as_str()), Some("http"));
        assert_eq!(existing[0].status, McpStatus::Untested);
        assert_eq!(existing[0].last_ms, None);
        assert_eq!(existing[1].name, "c");
    }
}
