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
    Connected(Vec<String>),
    Error(String),
}

impl McpStatus {
    pub fn label(&self) -> String {
        match self {
            McpStatus::Untested => "未测试".into(),
            McpStatus::Connected(tools) => format!("已连接 · {} 工具", tools.len()),
            McpStatus::Error(_) => "连接错误".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Unknown fields from mcp.json (e.g. `type`, `url`, `headers`) preserved on save.
    pub extra: BTreeMap<String, serde_json::Value>,
    /// Session-only toggle; never written to mcp.json.
    pub enabled: bool,
    pub status: McpStatus,
}

impl McpServer {
    pub fn new(name: impl Into<String>, command: impl Into<String>, args: Vec<String>, env: BTreeMap<String, String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            args,
            env,
            extra: BTreeMap::new(),
            enabled: false,
            status: McpStatus::Untested,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct McpEntry {
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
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
            server
        })
        .collect())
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
                extra: s.extra.clone(),
            },
        );
    }
    serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{\"mcpServers\":{}}".into())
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
    let mut child = Command::new(&server.command)
        .args(&server.args)
        .envs(&server.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动失败: {e}"))?;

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
}
