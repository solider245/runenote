//! `runenote embed-index`：可断点续跑、可限量的本地 embedding 索引构建 CLI。
//!
//! 设计与契约见 `docs/PLAN-v22-embed-cli-2026-12-22.md`：
//!
//! - 只读 vault；唯一写入是 `app_dir/ai-index/<vault-key>/`。
//! - **默认不联网**：不带 `--apply` 时只输出计划（`--status` / `--dry-run`），
//!   不发送任何请求。
//! - 断点续跑：索引按 `(rel, sha256)` 增量更新，`--batch N` 每 N 条成功落盘一次。
//! - key 永不打印：只输出 [`KeyStatus`]（是否配置 + 长度）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;

use crate::ai_config::{AiRole, KeyStatus};
use crate::embed::{EmbedIndex, EmbeddingClient, IndexStatus, NoteText};
use crate::state;
use crate::vault;
use crate::{ai, sync};

/// `--batch` 默认值：每 100 条成功保存一次。
pub const DEFAULT_BATCH: usize = 100;

/// 一次运行最多在输出里列出的失败条目；总数仍在 `failed`。
const FAILURE_SAMPLES: usize = 20;

fn help_text() -> String {
    "用法：runenote embed-index [--status | --dry-run | --apply] [--limit N] [--batch N]\n\
                            [--json] [--vault <path>] [--help]\n\n\
规划 / 断点续跑地构建本地 embedding 索引（无窗口；不写 vault，只写应用目录的 ai-index）：\n\
  - 默认（不加 --apply）是只读计划：显示已建 / 待建 / 请求估算，不发送任何请求\n\
  - --apply 才会真正请求 embedding 接口；中断后重跑只补未建 / 变更的笔记\n\
  - 每 --batch 条成功落盘一次；连续失败 3 次自动停止\n\
  - key 只显示是否配置与长度，永不打印内容\n\n\
选项：\n\
  --status           只读状态（索引文件状态、模型、维度、已建/待建、陈旧条目）\n\
  --dry-run          只读计划（默认）；与 --status 同一路径，仅输出标签不同\n\
  --apply            真正发送 embedding 请求（唯一会联网的开关）\n\
  --limit N          本次最多尝试 N 次请求（失败也计入；不传 = 不限）\n\
  --batch N          每 N 条成功保存一次索引（默认 100；接口本身是单条请求）\n\
  --json             输出机器可读 JSON\n\
  --vault <path>     vault 目录（优先于 RUNENOTE_VAULT / config.json 的 vault_path）\n\
  -h, --help         显示本帮助\n\n\
退出码：0 = 正常；1 = 运行期错误（vault 不存在 / 索引保存失败）；2 = 参数或配置错误\n"
        .to_string()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    vault: Option<PathBuf>,
    status: bool,
    dry_run: bool,
    apply: bool,
    limit: Option<usize>,
    batch: usize,
    json: bool,
    help: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options { batch: DEFAULT_BATCH, ..Options::default() };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--status" {
            options.status = true;
        } else if arg == "--dry-run" {
            options.dry_run = true;
        } else if arg == "--apply" {
            options.apply = true;
        } else if arg == "--json" {
            options.json = true;
        } else if arg == "-h" || arg == "--help" {
            options.help = true;
        } else if arg == "--limit" {
            options.limit = Some(parse_count(&take_value(args, &mut i, "--limit")?)?);
        } else if let Some(value) = arg.strip_prefix("--limit=") {
            options.limit = Some(parse_count(value)?);
        } else if arg == "--batch" {
            options.batch = parse_count(&take_value(args, &mut i, "--batch")?)?;
        } else if let Some(value) = arg.strip_prefix("--batch=") {
            options.batch = parse_count(value)?;
        } else if arg == "--vault" {
            options.vault = Some(PathBuf::from(take_value(args, &mut i, "--vault")?));
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            if value.trim().is_empty() {
                return Err("--vault= 需要一个值".to_string());
            }
            options.vault = Some(PathBuf::from(value));
        } else {
            return Err(format!("未知参数: {arg}（--help 查看用法）"));
        }
        i += 1;
    }
    if options.apply && options.dry_run {
        return Err("--apply 与 --dry-run 不能同时使用".to_string());
    }
    if options.apply && options.status {
        return Err("--apply 与 --status 不能同时使用".to_string());
    }
    Ok(options)
}

fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{flag} 需要一个值"))
}

fn parse_count(value: &str) -> Result<usize, String> {
    let value = value.trim();
    let count: usize =
        value.parse().map_err(|_| format!("需要一个正整数，收到: {value}"))?;
    if count == 0 {
        return Err("需要一个正整数（> 0）".to_string());
    }
    Ok(count)
}

/// CLI 错误：决定退出码（2 参数/配置，1 运行期）。
#[derive(Debug, PartialEq, Eq)]
struct CliError {
    code: i32,
    message: String,
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self { code: 2, message: message.into() }
    }

    fn runtime(message: impl Into<String>) -> Self {
        Self { code: 1, message: message.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct FailureSample {
    rel: String,
    error: String,
}

/// 一次 `embed-index` 运行的可读/可序列化结果。永远不含 key 内容。
#[derive(Clone, Debug, Serialize)]
struct EmbedIndexReport {
    ok: bool,
    mode: &'static str,
    vault: String,
    index_dir: String,
    index_status: String,
    index_model: String,
    index_dim: usize,
    indexed: usize,
    notes: usize,
    prepared: usize,
    unreadable: usize,
    unchanged: usize,
    pending: usize,
    stale: usize,
    limit: Option<usize>,
    planned: usize,
    estimated_requests: usize,
    batch: usize,
    model: String,
    base_url: String,
    key: KeyStatus,
    model_mismatch: bool,
    embedded: usize,
    failed: usize,
    saved: bool,
    stopped: Vec<&'static str>,
    failures: Vec<FailureSample>,
    elapsed_ms: u128,
    summary: String,
    error: Option<String>,
}

/// `runenote embed-index …` entry point.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };
    if options.help {
        print!("{}", help_text());
        return 0;
    }
    let json = options.json;
    match execute(&options, app_dir) {
        Ok(report) => {
            if json {
                println!("{}", to_json(&report));
            } else {
                print!("{}", render_text(&report));
            }
            if report.ok { 0 } else { 1 }
        }
        Err(error) => {
            if json {
                println!("{}", serde_json::json!({ "ok": false, "error": error.message }));
            } else {
                eprintln!("错误: {}", error.message);
            }
            error.code
        }
    }
}

fn to_json(report: &EmbedIndexReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{\"ok\":false}".to_string())
}

fn mode(options: &Options) -> &'static str {
    if options.apply {
        "apply"
    } else if options.status {
        "status"
    } else {
        "dry_run"
    }
}

/// `--vault` > `RUNENOTE_VAULT` > `config.json` 的 `vault_path`；都没有返回空路径。
fn resolve_vault(cli: Option<PathBuf>, env: Option<String>, config: Option<String>) -> PathBuf {
    cli.filter(|path| !path.as_os_str().is_empty())
        .or_else(|| env.filter(|value| !value.trim().is_empty()).map(PathBuf::from))
        .or_else(|| config.filter(|value| !value.trim().is_empty()).map(PathBuf::from))
        .unwrap_or_default()
}

fn index_status_label(status: &IndexStatus) -> String {
    match status {
        IndexStatus::Missing => "missing（尚未建立）".to_string(),
        IndexStatus::Loaded => "loaded（已加载）".to_string(),
        IndexStatus::Damaged(why) => format!("damaged（{why}）"),
    }
}

/// 读取可读笔记并准备请求文本：`标题: 正文`（去 frontmatter、截断、sha256）。
/// 与 GUI 后台构建使用同一套规则；不可读的笔记只记路径，不中断。
fn prepare_notes(root: &Path, notes: &[vault::NoteMeta]) -> (Vec<NoteText>, Vec<String>) {
    let mut texts = Vec::with_capacity(notes.len());
    let mut unreadable = Vec::new();
    for note in notes {
        match vault::read_note(root, &note.rel) {
            Ok(content) => {
                let body = vault::split_frontmatter(&content).1;
                let text = format!("{}: {}", note.title, body);
                let text = ai::truncate_chars(&text, state::EMBED_TEXT_CHAR_LIMIT).to_string();
                let sha = sync::sha256_hex(text.as_bytes());
                texts.push(NoteText::new(note.rel.clone(), sha, text));
            }
            Err(_) => unreadable.push(note.rel.clone()),
        }
    }
    (texts, unreadable)
}

fn execute(options: &Options, app_dir: &Path) -> Result<EmbedIndexReport, CliError> {
    let config = state::load_config(app_dir);
    let vault = resolve_vault(
        options.vault.clone(),
        std::env::var("RUNENOTE_VAULT").ok(),
        config.vault_path.clone(),
    );
    if vault.as_os_str().is_empty() {
        return Err(CliError::usage(
            "没有 vault：请传 --vault <dir>，或设置 RUNENOTE_VAULT / config.json 的 vault_path",
        ));
    }
    if !vault.is_dir() {
        return Err(CliError::runtime(format!("vault 不存在或不是目录: {}", vault.display())));
    }
    let role = config.ai.role(AiRole::Embedding);
    let index_dir = state::embed_index_dir(app_dir, &vault);
    let mut index = EmbedIndex::open(&index_dir);
    let index_model = index.model().to_string();
    let model_mismatch = !index_model.is_empty() && index_model != role.model().trim();

    let (notes, _warnings) = vault::scan(&vault);
    let rels: HashSet<String> = notes.iter().map(|note| note.rel.clone()).collect();
    let (texts, unreadable) = prepare_notes(&vault, &notes);
    let stale = index.entries().iter().filter(|entry| !rels.contains(&entry.rel)).count();
    let indexed = index.len();
    let index_dim = index.dim();
    let index_status = index_status_label(index.status());
    let unchanged = texts
        .iter()
        .filter(|text| {
            index
                .entry(&text.rel)
                .is_some_and(|entry| entry.sha256 == text.sha256 && !entry.vector.is_empty())
        })
        .count();
    let pending = texts.len().saturating_sub(unchanged);
    let planned = options.limit.map_or(pending, |limit| pending.min(limit));

    let mut report = EmbedIndexReport {
        ok: true,
        mode: mode(options),
        vault: vault.display().to_string(),
        index_dir: index_dir.display().to_string(),
        index_status,
        index_model,
        index_dim,
        indexed,
        notes: notes.len(),
        prepared: texts.len(),
        unreadable: unreadable.len(),
        unchanged,
        pending,
        stale,
        limit: options.limit,
        planned,
        estimated_requests: planned,
        batch: options.batch,
        model: role.model().to_string(),
        base_url: role.base_url().to_string(),
        key: role.key_status(),
        model_mismatch,
        embedded: 0,
        failed: 0,
        saved: false,
        stopped: Vec::new(),
        failures: Vec::new(),
        elapsed_ms: 0,
        summary: String::new(),
        error: None,
    };

    if !options.apply {
        report.summary = format!(
            "只读计划：待建 {pending} 篇，本次预计 {planned} 次请求；显式 --apply 才会真正请求。"
        );
        return Ok(report);
    }

    if !role.is_enabled() {
        let why = role
            .disabled_reason()
            .map(|reason| reason.message())
            .unwrap_or("embedding 未配置");
        return Err(CliError::usage(format!("embedding 不可用：{why}（不会发送请求）")));
    }

    // 模型变化时旧向量不可比：与 GUI 一致，重建索引。
    index.ensure_model(role.model());
    let client = EmbeddingClient::new(role.base_url(), role.api_key(), role.model());
    let started = Instant::now();
    let mut issued = 0usize;
    let outcome = index.update_capped(
        &texts,
        options.limit,
        options.batch,
        state::EMBED_MAX_CONSECUTIVE_FAILURES,
        &mut |text| {
            issued += 1;
            if !options.json && issued % 25 == 0 {
                eprintln!("embed-index：已发 {issued}/{planned} 请求…");
            }
            client.embed(text)
        },
    );
    report.elapsed_ms = started.elapsed().as_millis();
    report.embedded = outcome.report.embedded;
    report.failed = outcome.report.failures.len();
    report.saved = outcome.save_error.is_none();
    if outcome.limit_reached {
        report.stopped.push("limit");
    }
    if outcome.stopped_after_failures {
        report.stopped.push("consecutive_failures");
    }
    if outcome.save_error.is_some() {
        report.stopped.push("save_error");
    }
    report.failures = outcome
        .report
        .failures
        .iter()
        .take(FAILURE_SAMPLES)
        .map(|failure| FailureSample { rel: failure.rel.clone(), error: failure.error.clone() })
        .collect();
    report.error = outcome.save_error;
    report.ok = report.error.is_none();
    report.indexed = index.len();
    report.index_dim = index.dim();
    report.index_status = index_status_label(index.status());
    let attempted = outcome.report.requested();
    let remaining = pending.saturating_sub(attempted);
    report.summary = format!(
        "embedding 索引：成功 {}，失败 {}，剩余待建 {}；{} ms。",
        report.embedded, report.failed, remaining, report.elapsed_ms
    );
    Ok(report)
}

fn render_text(report: &EmbedIndexReport) -> String {
    let dash = |value: &str| {
        if value.trim().is_empty() { "（未配置）".to_string() } else { value.to_string() }
    };
    let mut out = String::new();
    out.push_str(&format!("embedding 索引（{}）：{}\n", report.mode, report.index_dir));
    out.push_str(&format!(
        "  vault：{}（{} 篇笔记，可读 {}，跳过 {}）\n",
        report.vault, report.notes, report.prepared, report.unreadable
    ));
    out.push_str(&format!(
        "  索引：{} · 模型 {} · 维度 {} · 向量 {} 条\n",
        report.index_status,
        dash(&report.index_model),
        report.index_dim,
        report.indexed
    ));
    out.push_str(&format!(
        "  已建且未变 {} · 待建 {} · 陈旧条目 {} · 本次计划 {}\n",
        report.unchanged, report.pending, report.stale, report.planned
    ));
    out.push_str(&format!(
        "  请求估算：{} 次（每篇 1 次{}；每 {} 条成功落盘一次）\n",
        report.estimated_requests,
        report.limit.map(|limit| format!("，--limit {limit}")).unwrap_or_default(),
        report.batch
    ));
    out.push_str(&format!(
        "  embedding：模型 {} · 地址 {} · key {}\n",
        dash(&report.model),
        dash(&report.base_url),
        report.key
    ));
    if report.model_mismatch {
        out.push_str("  ! 索引模型与当前配置不同：--apply 会重建索引（旧向量不可比）\n");
    }
    if report.mode == "apply" {
        let saved = if report.embedded == 0 {
            String::new()
        } else if report.saved {
            "，已保存".to_string()
        } else {
            "，保存失败".to_string()
        };
        out.push_str(&format!(
            "  结果：成功 {}，失败 {}，{} ms{saved}\n",
            report.embedded, report.failed, report.elapsed_ms
        ));
        if !report.stopped.is_empty() {
            out.push_str(&format!("  提前停止：{}\n", report.stopped.join(" / ")));
        }
        for failure in &report.failures {
            out.push_str(&format!("    - {}：{}\n", failure.rel, failure.error));
        }
        if report.failed > report.failures.len() {
            out.push_str(&format!(
                "    … 其余 {} 条失败未列出\n",
                report.failed - report.failures.len()
            ));
        }
    } else {
        out.push_str("  （只读：未发送任何请求；显式 --apply 才会请求）\n");
    }
    if let Some(error) = &report.error {
        out.push_str(&format!("  错误：{error}\n"));
    }
    out.push_str(&format!("  {}\n", report.summary));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn setup(tag: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "runenote-embed-cli-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let app = root.join("app");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        for (rel, content) in files {
            let path = vault.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        (app, vault)
    }

    fn write_config(app: &Path, vault: &Path, base_url: &str, model: &str, key: &str) {
        let config = serde_json::json!({
            "vault_path": vault.display().to_string(),
            "ai": {
                "base_url": "http://127.0.0.1:1/v1",
                "api_key": "sk-chat-secret",
                "model": "chat-model",
                "embedding": { "base_url": base_url, "api_key": key, "model": model }
            }
        });
        std::fs::write(state::config_path(app), config.to_string()).unwrap();
    }

    fn cleanup(app: &Path) {
        if let Some(root) = app.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    // ──────── 参数解析 ────────

    #[test]
    fn parses_flags_and_rejects_bad_values() {
        let parsed =
            parse_args(&args(&["--status", "--json", "--limit", "5", "--batch=7", "--vault", "/tmp/v"]))
                .unwrap();
        assert!(parsed.status && parsed.json);
        assert_eq!(parsed.limit, Some(5));
        assert_eq!(parsed.batch, 7);
        assert_eq!(parsed.vault, Some(PathBuf::from("/tmp/v")));
        assert_eq!(parse_args(&args(&[])).unwrap().batch, DEFAULT_BATCH);
        assert!(parse_args(&args(&["--limit", "0"])).is_err());
        assert!(parse_args(&args(&["--limit"])).is_err());
        assert!(parse_args(&args(&["--batch=abc"])).is_err());
        assert!(parse_args(&args(&["--apply", "--dry-run"])).is_err());
        assert!(parse_args(&args(&["--apply", "--status"])).is_err());
        assert!(parse_args(&args(&["--bogus"])).is_err());
    }

    // ──────── 只读：不发请求、不建目录、不泄漏 key ────────

    #[test]
    fn status_and_dry_run_never_send_requests_or_print_the_key() {
        let (app, vault) = setup("dry", &[("a.md", "# A\nalpha"), ("sub/b.md", "beta")]);
        // 地址故意指向必然拒绝连接的端口：只读模式若发请求就会失败。
        write_config(&app, &vault, "http://127.0.0.1:1/v1", "mock-embed", "sk-embed-secret");
        for flags in [vec!["--status"], vec!["--dry-run", "--limit", "1"], vec![]] {
            let report = execute(&parse_args(&args(&flags)).unwrap(), &app).unwrap();
            assert_eq!(report.pending, 2);
            assert_eq!(report.planned, if flags.contains(&"--limit") { 1 } else { 2 });
            assert_eq!(report.embedded, 0);
            assert_eq!(report.unchanged, 0);
            assert_eq!(report.index_status, "missing（尚未建立）");
            let text = render_text(&report);
            let json = to_json(&report);
            for output in [text, json] {
                assert!(!output.contains("sk-embed-secret"), "key leaked: {output}");
                assert!(!output.contains("sk-chat-secret"), "key leaked: {output}");
            }
        }
        // 只读模式不创建索引目录。
        assert!(!state::embed_index_dir(&app, &vault).exists());
        cleanup(&app);
    }

    // ──────── apply：mock HTTP、--limit、--batch、断点续跑 ────────

    fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|window| window == needle)
    }

    fn content_length(head: &str) -> Option<usize> {
        head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
    }

    /// 依次服务 `requests` 个请求，每个都回一个固定向量；返回收到的原始请求。
    fn start_mock_embeddings(requests: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..requests {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(_) => break,
                };
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut expected: Option<usize> = None;
                loop {
                    let n = match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(_) => break,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    if expected.is_none() {
                        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                            expected = Some(pos + 4 + content_length(&head).unwrap_or(0));
                        }
                    }
                    if expected.is_some_and(|total| buf.len() >= total) {
                        break;
                    }
                }
                seen.push(String::from_utf8_lossy(&buf).to_string());
                let body = r#"{"data":[{"embedding":[0.1,0.2,0.3]}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
            seen
        });
        (format!("http://{addr}/v1"), handle)
    }

    #[test]
    fn apply_embeds_limited_notes_and_resumes() {
        let (app, vault) =
            setup("apply", &[("a.md", "alpha"), ("b.md", "beta"), ("c.md", "gamma")]);
        let (base, handle) = start_mock_embeddings(2);
        write_config(&app, &vault, &base, "mock-embed", "sk-embed-secret");

        let report =
            execute(&parse_args(&args(&["--apply", "--limit", "2", "--batch", "1"])).unwrap(), &app)
                .unwrap();
        assert_eq!(report.embedded, 2);
        assert_eq!(report.failed, 0);
        assert!(report.saved);
        assert!(report.stopped.contains(&"limit"));
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2);
        for request in &requests {
            assert!(request.contains("mock-embed"), "{request}");
            assert!(request.to_ascii_lowercase().contains("authorization: bearer sk-embed-secret"));
        }

        // 断点：索引已落盘 2 条，重跑只补第 3 篇。
        let index_dir = state::embed_index_dir(&app, &vault);
        assert!(index_dir.join(crate::embed::MANIFEST_FILE).exists());
        let status = execute(&parse_args(&args(&["--status", "--json"])).unwrap(), &app).unwrap();
        assert_eq!((status.indexed, status.unchanged, status.pending), (2, 2, 1));

        let (base, handle) = start_mock_embeddings(1);
        write_config(&app, &vault, &base, "mock-embed", "sk-embed-secret");
        let report = execute(&parse_args(&args(&["--apply"])).unwrap(), &app).unwrap();
        assert_eq!((report.embedded, report.failed), (1, 0));
        handle.join().unwrap();
        let status = execute(&parse_args(&args(&["--status"])).unwrap(), &app).unwrap();
        assert_eq!((status.indexed, status.pending), (3, 0));
        cleanup(&app);
    }

    #[test]
    fn apply_stops_after_consecutive_failures_without_writing() {
        let (app, vault) = setup(
            "fail",
            &[("a.md", "a"), ("b.md", "b"), ("c.md", "c"), ("d.md", "d")],
        );
        write_config(&app, &vault, "http://127.0.0.1:1/v1", "mock-embed", "sk-embed-secret");
        let report = execute(&parse_args(&args(&["--apply"])).unwrap(), &app).unwrap();
        assert_eq!(report.embedded, 0);
        assert_eq!(report.failed, state::EMBED_MAX_CONSECUTIVE_FAILURES);
        assert!(report.stopped.contains(&"consecutive_failures"));
        assert!(report.saved);
        // 没有任何成功：不写索引文件，旧状态保持。
        assert!(!state::embed_index_dir(&app, &vault).join(crate::embed::MANIFEST_FILE).exists());
        cleanup(&app);
    }

    #[test]
    fn apply_without_a_configured_embedding_model_is_a_usage_error() {
        let (app, vault) = setup("no-model", &[("a.md", "a")]);
        write_config(&app, &vault, "http://127.0.0.1:1/v1", "", "sk-embed-secret");
        let error = execute(&parse_args(&args(&["--apply"])).unwrap(), &app).unwrap_err();
        assert_eq!(error.code, 2);
        assert!(error.message.contains("不可用"), "{}", error.message);
        assert!(!error.message.contains("sk-embed-secret"));
        cleanup(&app);
    }
}
