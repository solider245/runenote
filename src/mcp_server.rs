//! Minimal stdio MCP server for RuneNote agent tools (v1).
//!
//! Newline-delimited JSON-RPC over stdin/stdout. Supported methods:
//! `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`.
//! Protocol versions accepted: `2025-06-18`, `2025-03-26`, `2024-11-05`.
//! Unknown methods return `-32601`; unknown tools / invalid params return `-32602`.
//! Nothing except JSON-RPC responses is ever written to stdout.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::agent_tools::{AccessPolicy, AgentTools, ToolError};

/// Protocol versions this server understands (newest first).
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";

/// Run the MCP stdio loop until stdin reaches EOF.
pub fn run_stdio(vault: PathBuf, app_dir: PathBuf, policy: AccessPolicy) -> Result<(), String> {
    let tools = AgentTools::new(vault, app_dir);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| format!("读取 stdin 失败: {e}"))?;
        if let Some(response) = handle_line(&tools, &policy, &line) {
            writeln!(stdout, "{response}").map_err(|e| format!("写入 stdout 失败: {e}"))?;
            stdout.flush().map_err(|e| format!("刷新 stdout 失败: {e}"))?;
        }
    }
    Ok(())
}

/// Handle one input line. Returns `None` for blank lines and notifications.
pub fn handle_line(tools: &AgentTools, policy: &AccessPolicy, line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let request: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => {
            return Some(rpc_error(Value::Null, -32700, "Parse error"));
        }
    };
    let Some(obj) = request.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
    };
    let id = obj.get("id").cloned();
    let is_notification = id.is_none();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        let out_id = id.unwrap_or(Value::Null);
        if is_notification {
            return None;
        }
        return Some(rpc_error(out_id, -32600, "Invalid Request: missing method"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    // Notifications (no id) never get a response, including unknown ones.
    if is_notification {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            let version = requested
                .filter(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(LATEST_PROTOCOL_VERSION);
            Some(rpc_result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "runenote",
                        "version": crate::state::APP_VERSION,
                    }
                }),
            ))
        }
        "notifications/initialized" => Some(rpc_result(id, json!({}))),
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" => Some(rpc_result(id, json!({ "tools": tools.list_tools() }))),
        "tools/call" => Some(handle_tools_call(tools, policy, id, params)),
        _ => Some(rpc_error(id, -32601, &format!("Method not found: {method}"))),
    }
}

fn handle_tools_call(tools: &AgentTools, policy: &AccessPolicy, id: Value, params: Value) -> String {
    let Some(params_obj) = params.as_object() else {
        return rpc_error(id, -32602, "Invalid params: expected an object");
    };
    let Some(name) = params_obj.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "Invalid params: missing tool name");
    };
    let args = match params_obj.get("arguments") {
        None | Some(Value::Null) => Value::Object(Default::default()),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => return rpc_error(id, -32602, "Invalid params: arguments must be an object"),
    };
    match tools.call_tool(name, &args, policy) {
        Ok(value) => {
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
            rpc_result(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false,
                }),
            )
        }
        Err(err) => tool_error_to_response(id, err),
    }
}

fn tool_error_to_response(id: Value, err: ToolError) -> String {
    // Unknown tools and malformed arguments are protocol-level invalid params;
    // execution/policy/conflict errors are surfaced as tool results with isError.
    if err.code == "unknown_tool" || err.code == "invalid_params" {
        return rpc_error(id, -32602, &err.message);
    }
    let text = serde_json::to_string(&err.to_json()).unwrap_or_else(|_| "{}".to_string());
    rpc_result(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true,
        }),
    )
}

fn rpc_result(id: Value, result: Value) -> String {
    serde_json::to_string(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
        .unwrap_or_else(|_| "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"Internal error\"}}".to_string())
}

fn rpc_error(id: Value, code: i64, message: &str) -> String {
    serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }))
    .unwrap_or_else(|_| "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"Internal error\"}}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-mcp-server-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup(name: &str) -> (PathBuf, AgentTools) {
        let root = tmp(name);
        let vault = root.join("vault");
        let app = root.join("app");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(vault.join("a.md"), "# A\n\nhello world\n").unwrap();
        (root, AgentTools::new(vault, app))
    }

    fn send(tools: &AgentTools, policy: &AccessPolicy, value: Value) -> Option<Value> {
        let line = serde_json::to_string(&value).unwrap();
        handle_line(tools, policy, &line).map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn initialize_supports_three_protocol_versions() {
        let (_root, tools) = setup("init");
        let p = AccessPolicy::observe();
        for version in SUPPORTED_PROTOCOL_VERSIONS {
            let resp = send(
                &tools,
                &p,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": version } }),
            )
            .unwrap();
            assert_eq!(resp["result"]["protocolVersion"], *version);
            assert_eq!(resp["result"]["serverInfo"]["name"], "runenote");
            assert!(resp["result"]["capabilities"]["tools"].is_object());
        }
        let unknown = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": "x", "method": "initialize", "params": { "protocolVersion": "1999-01-01" } }),
        )
        .unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION);
        assert_eq!(unknown["id"], "x");
    }

    #[test]
    fn notifications_and_ping_and_unknown_method() {
        let (_root, tools) = setup("methods");
        let p = AccessPolicy::observe();
        assert!(handle_line(&tools, &p, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        assert!(handle_line(&tools, &p, "   ").is_none());

        let ping = send(&tools, &p, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).unwrap();
        assert_eq!(ping["result"], json!({}));

        let unknown = send(&tools, &p, json!({ "jsonrpc": "2.0", "id": 3, "method": "bogus/method" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);

        let parse = handle_line(&tools, &p, "not json").map(|s| serde_json::from_str::<Value>(&s).unwrap()).unwrap();
        assert_eq!(parse["error"]["code"], -32700);
        let not_object = handle_line(&tools, &p, "[]").map(|s| serde_json::from_str::<Value>(&s).unwrap()).unwrap();
        assert_eq!(not_object["error"]["code"], -32600);
    }

    #[test]
    fn tools_list_returns_eight_tools() {
        let (_root, tools) = setup("toolslist");
        let p = AccessPolicy::observe();
        let resp = send(&tools, &p, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
        let tools_arr = resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools_arr.len(), 8);
        let names: Vec<&str> = tools_arr.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for name in [
            "search_notes",
            "read_note",
            "list_notes",
            "check_notes",
            "list_conflicts",
            "list_templates",
            "preview_note_change",
            "write_note",
        ] {
            assert!(names.contains(&name), "missing {name}");
        }
    }

    #[test]
    fn tools_call_success_and_error_mapping() {
        let (_root, tools) = setup("call");
        let p = AccessPolicy::observe();

        let read = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read_note", "arguments": { "rel": "a.md" } } }),
        )
        .unwrap();
        assert_eq!(read["result"]["isError"], false);
        let inner: Value = serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(inner["rel"], "a.md");
        assert_eq!(inner["ok"], true);

        let unknown = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "nope", "arguments": {} } }),
        )
        .unwrap();
        assert_eq!(unknown["error"]["code"], -32602);

        let bad_args = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "read_note", "arguments": { "rel": "../x.md" } } }),
        )
        .unwrap();
        assert_eq!(bad_args["error"]["code"], -32602);

        let denied = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "write_note", "arguments": { "rel": "a.md", "content": "x", "base_sha": "x" } } }),
        )
        .unwrap();
        assert_eq!(denied["result"]["isError"], true);
        let body: Value = serde_json::from_str(denied["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "permission_denied");

        let missing_name = send(
            &tools,
            &p,
            json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {} }),
        )
        .unwrap();
        assert_eq!(missing_name["error"]["code"], -32602);

        let conflict = send(
            &tools,
            &AccessPolicy::allow_all(),
            json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "write_note", "arguments": { "rel": "a.md", "content": "x", "base_sha": "nope" } } }),
        )
        .unwrap();
        assert_eq!(conflict["result"]["isError"], true);
        let body: Value = serde_json::from_str(conflict["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "version_conflict");
    }

    #[test]
    fn allow_all_write_through_mcp_changes_file_and_persists() {
        let (root, tools) = setup("write");
        let policy = AccessPolicy::allow_all();
        let before = fs::read_to_string(root.join("vault/a.md")).unwrap();
        let before_sha = crate::sync::sha256_hex(before.as_bytes());
        let resp = send(
            &tools,
            &policy,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "write_note", "arguments": { "rel": "a.md", "content": "updated\n", "base_sha": before_sha } } }),
        )
        .unwrap();
        assert_eq!(resp["result"]["isError"], false);
        assert_eq!(fs::read_to_string(root.join("vault/a.md")).unwrap(), "updated\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_stdio_once_round_trip_smoke() {
        let (root, tools) = setup("stdio");
        let _ = tools;
        let vault = root.join("vault");
        let app = root.join("app");
        let _ = app;
        // run_stdio reads process stdin, so exercise the same loop shape via handle_line
        // plus a real binary smoke in acceptance/CLI tests.
        let policy = AccessPolicy::observe();
        let tools = AgentTools::new(vault.clone(), app.clone());
        let init = handle_line(
            &tools,
            &policy,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        )
        .unwrap();
        assert!(init.contains("\"protocolVersion\":\"2024-11-05\""));
        assert!(Path::new(&vault).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
