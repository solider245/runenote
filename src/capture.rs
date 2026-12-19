//! `runenote capture`: headless quick capture into the vault (no window, no GUI).
//!
//! ```text
//! runenote capture [--vault <dir>] [--file <rel>] [--json] [--help] [text...]
//! ```
//!
//! Text arguments are joined with spaces; without them stdin is read to EOF.
//! The default target is `Inbox/YYYY-MM-DD.md` (local date). Each capture appends
//! `- HH:MM text` as a Markdown list item, creating the note (with an `# Inbox`
//! heading) when needed. Writes go through [`crate::vault::write_file_atomic`].

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::state;
use crate::vault;

#[derive(Clone, Debug, Default)]
struct CaptureOptions {
    vault: Option<PathBuf>,
    file: Option<String>,
    json: bool,
    help: bool,
    text: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CaptureOutcome {
    path: PathBuf,
    rel: String,
    created: bool,
    /// Bytes written by this capture (the bullet, plus a separator newline when one was
    /// inserted before it).
    bytes: usize,
}

fn capture_cli_help() -> String {
    format!(
        "用法：runenote capture [--vault <dir>] [--file <rel>] [--json] [--help] [text...]\n\n\
无窗口快捷记录：把一行文本追加到 vault 里的 Markdown 笔记（不开 GUI，不抢单实例锁）。\n\
  - text 参数用空格连接；没有 text 时从 stdin 读到 EOF（空或纯空白报错）\n\
  - 默认目标：Inbox/YYYY-MM-DD.md（本地日期），时间为本地 HH:MM\n\
  - 新建：`# Inbox YYYY-MM-DD`、空行、再写 `- HH:MM text`\n\
  - 追加：确保前文以换行结尾后追加 `- HH:MM text`；多行文本的后续行缩进两个空格\n\n\
选项：\n\
  --vault <dir>    指定 vault（优先于 config.json 的 vault_path）\n\
  --file <rel>     vault 相对路径（必须是 .md，不能是绝对路径或包含 ..）\n\
  --json           输出机器可读 JSON（成功时：\
{{\"ok\":true,\"path\":\"...\",\"rel\":\"...\",\"created\":true,\"bytes\":N}}）\n\
  -h, --help       显示本帮助\n\n\
配置目录：RUNENOTE_APP_DIR（默认 {}）\n",
        crate::state::app_dir().display()
    )
}

fn parse_args(args: &[String]) -> Result<CaptureOptions, String> {
    let mut options = CaptureOptions::default();
    let mut text_only = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if text_only {
            options.text.push(arg.to_string());
            i += 1;
        } else if arg == "--" {
            text_only = true;
            i += 1;
        } else if arg == "--json" {
            options.json = true;
            i += 1;
        } else if arg == "--help" || arg == "-h" {
            options.help = true;
            i += 1;
        } else if arg == "--vault" {
            match args.get(i + 1) {
                Some(value) if !value.trim().is_empty() => {
                    options.vault = Some(PathBuf::from(value));
                    i += 2;
                }
                _ => return Err("--vault 需要一个路径".to_string()),
            }
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            if value.trim().is_empty() {
                return Err("--vault 需要一个路径".to_string());
            }
            options.vault = Some(PathBuf::from(value));
            i += 1;
        } else if arg == "--file" {
            match args.get(i + 1) {
                Some(value) if !value.trim().is_empty() => {
                    options.file = Some(value.clone());
                    i += 2;
                }
                _ => return Err("--file 需要一个 vault 相对路径".to_string()),
            }
        } else if let Some(value) = arg.strip_prefix("--file=") {
            if value.trim().is_empty() {
                return Err("--file 需要一个 vault 相对路径".to_string());
            }
            options.file = Some(value.to_string());
            i += 1;
        } else if arg.starts_with('-') && arg != "-" {
            return Err(format!("未知参数: {arg}"));
        } else {
            options.text.push(arg.to_string());
            i += 1;
        }
    }
    Ok(options)
}

/// Join text arguments, or read stdin to EOF when there are none. Empty/blank input is
/// an error: capturing nothing would only write an empty bullet.
fn read_text(args: &[String], stdin: &mut dyn Read) -> Result<String, String> {
    let raw = if args.is_empty() {
        let mut buffer = String::new();
        stdin.read_to_string(&mut buffer).map_err(|e| format!("读取 stdin 失败: {e}"))?;
        buffer
    } else {
        args.join(" ")
    };
    let text = raw.trim();
    if text.is_empty() {
        return Err("没有要记录的内容：传入 text 参数或从 stdin 提供非空文本".to_string());
    }
    Ok(text.to_string())
}

fn resolve_vault(explicit: Option<&Path>, config: &state::Config) -> Result<PathBuf, String> {
    let vault = explicit
        .map(Path::to_path_buf)
        .or_else(|| config.vault_path.as_ref().map(PathBuf::from))
        .ok_or_else(|| {
            "没有可用的 vault：请传 --vault <dir> 或在 config.json 设置 vault_path".to_string()
        })?;
    if !vault.is_dir() {
        return Err(format!("vault 不可用（不存在或不是目录）: {}", vault.display()));
    }
    Ok(vault)
}

/// Validate `--file`: a vault-relative `.md` path with no absolute prefix, `.`/`..`
/// components or other non-normal components (see [`vault::safe_rel`]).
fn validate_target(file: &str) -> Result<PathBuf, String> {
    let rel = vault::safe_rel(file).ok_or_else(|| {
        format!("--file 必须是 vault 内的相对路径（不能是绝对路径或包含 ..）: {file}")
    })?;
    if rel.as_os_str().is_empty() {
        return Err("--file 不能为空".to_string());
    }
    let is_md = rel
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    if !is_md {
        return Err(format!("--file 必须指向 .md 文件: {file}"));
    }
    Ok(rel)
}

/// One Markdown list item for `text` at `time`. Continuation lines are indented two
/// spaces so they stay inside the item; blank lines stay blank.
fn bullet_block(text: &str, time: &str) -> String {
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        if index == 0 {
            out.push_str("- ");
            out.push_str(time);
            out.push(' ');
            out.push_str(line);
            out.push('\n');
        } else if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Render the note body: a fresh inbox note, or `existing` plus the new bullet (with a
/// separator newline when the existing content does not end in one). Returns the full
/// content and the number of bytes this capture adds.
fn render_note(existing: Option<&str>, text: &str, date: &str, time: &str) -> (String, usize) {
    let bullet = bullet_block(text, time);
    match existing {
        None => {
            let content = format!("# Inbox {date}\n\n{bullet}");
            let bytes = content.len();
            (content, bytes)
        }
        Some(old) => {
            let mut content = String::with_capacity(old.len() + bullet.len() + 1);
            content.push_str(old);
            if !old.is_empty() && !old.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(&bullet);
            let bytes = content.len() - old.len();
            (content, bytes)
        }
    }
}

/// Append to (or create) `vault/rel` atomically. `date`/`time` are injected so tests do
/// not depend on the clock.
fn capture_at(
    vault: &Path,
    rel: &Path,
    text: &str,
    date: &str,
    time: &str,
) -> Result<CaptureOutcome, String> {
    let path = vault.join(rel);
    let existing = match fs::read_to_string(&path) {
        Ok(content) => Some(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("读取笔记失败 {}: {error}", path.display())),
    };
    let (content, bytes) = render_note(existing.as_deref(), text, date, time);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录失败 {}: {e}", parent.display()))?;
    }
    vault::write_file_atomic(&path, content.as_bytes())
        .map_err(|e| format!("写入笔记失败 {}: {e}", path.display()))?;
    Ok(CaptureOutcome {
        path,
        rel: rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"),
        created: existing.is_none(),
        bytes,
    })
}

fn now_parts() -> (String, String) {
    let now = chrono::Local::now();
    (
        now.format("%Y-%m-%d").to_string(),
        now.format("%H:%M").to_string(),
    )
}

fn run_capture(
    options: CaptureOptions,
    app_dir: &Path,
    stdin: &mut dyn Read,
) -> Result<CaptureOutcome, String> {
    let text = read_text(&options.text, stdin)?;
    let config = state::load_config(app_dir);
    let vault = resolve_vault(options.vault.as_deref(), &config)?;
    let (date, time) = now_parts();
    let rel = match options.file.as_deref() {
        Some(file) => validate_target(file)?,
        None => PathBuf::from(format!("Inbox/{date}.md")),
    };
    capture_at(&vault, &rel, &text, &date, &time)
}

fn cli_with_io(
    args: &[String],
    app_dir: &Path,
    stdin: &mut dyn Read,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            let _ = writeln!(err, "错误: {error}");
            return 1;
        }
    };
    if options.help {
        let _ = write!(out, "{}", capture_cli_help());
        return 0;
    }
    let json = options.json;
    match run_capture(options, app_dir, stdin) {
        Ok(outcome) => {
            if json {
                let payload = serde_json::json!({
                    "ok": true,
                    "path": outcome.path.display().to_string(),
                    "rel": outcome.rel,
                    "created": outcome.created,
                    "bytes": outcome.bytes,
                });
                let _ = writeln!(out, "{payload}");
            } else {
                let verb = if outcome.created { "已创建" } else { "已追加" };
                let _ = writeln!(out, "{verb} {}", outcome.rel);
            }
            0
        }
        Err(error) => {
            let _ = writeln!(err, "错误: {error}");
            1
        }
    }
}

/// `runenote capture` entry point: returns the process exit code.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_io(
        args,
        app_dir,
        &mut std::io::stdin(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-capture-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    /// Run the CLI with `stdin` and return (exit code, stdout, stderr).
    fn run_cli(args: &[String], app_dir: &Path, stdin: &str) -> (i32, String, String) {
        let mut input = Cursor::new(stdin.as_bytes().to_vec());
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = cli_with_io(args, app_dir, &mut input, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn capture_creates_default_inbox_note() {
        let root = tmp("create");
        let outcome = capture_at(&root, Path::new("Inbox/2026-12-20.md"), "hello", "2026-12-20", "09:05")
            .unwrap();
        assert!(outcome.created);
        assert_eq!(outcome.rel, "Inbox/2026-12-20.md");
        assert_eq!(outcome.path, root.join("Inbox/2026-12-20.md"));
        let content = fs::read_to_string(&outcome.path).unwrap();
        assert_eq!(content, "# Inbox 2026-12-20\n\n- 09:05 hello\n");
        assert_eq!(outcome.bytes, content.len());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_appends_and_keeps_existing_content() {
        let root = tmp("append");
        let rel = Path::new("notes/today.md");
        fs::create_dir_all(root.join("notes")).unwrap();
        // Existing note without a trailing newline: one separator newline is inserted.
        fs::write(root.join(rel), "# Notes\nbody without newline").unwrap();
        let outcome = capture_at(&root, rel, "second", "2026-12-20", "10:00").unwrap();
        assert!(!outcome.created);
        let content = fs::read_to_string(root.join(rel)).unwrap();
        assert_eq!(content, "# Notes\nbody without newline\n- 10:00 second\n");
        assert_eq!(outcome.bytes, "- 10:00 second\n".len() + 1);
        // Existing note already ending in a newline: no extra blank line.
        let outcome = capture_at(&root, rel, "third", "2026-12-20", "10:01").unwrap();
        assert!(!outcome.created);
        let content = fs::read_to_string(root.join(rel)).unwrap();
        assert!(content.ends_with("- 10:00 second\n- 10:01 third\n"));
        assert_eq!(outcome.bytes, "- 10:01 third\n".len());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_multiline_text_indents_continuation() {
        let root = tmp("multiline");
        capture_at(&root, Path::new("m.md"), "first\nsecond\n\nthird", "2026-12-20", "11:22")
            .unwrap();
        let content = fs::read_to_string(root.join("m.md")).unwrap();
        assert_eq!(content, "# Inbox 2026-12-20\n\n- 11:22 first\n  second\n\n  third\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_reads_stdin_when_no_text() {
        let root = tmp("stdin");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        let (code, out, err) = run_cli(
            &args(&["--vault", vault.to_str().unwrap()]),
            &app,
            "  from stdin\n",
        );
        assert_eq!(code, 0, "stderr: {err}");
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let content = fs::read_to_string(vault.join(format!("Inbox/{date}.md"))).unwrap();
        assert!(content.starts_with(&format!("# Inbox {date}\n\n- ")));
        assert!(content.ends_with(" from stdin\n"));
        assert!(out.contains("Inbox/"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_rejects_empty_stdin() {
        let root = tmp("empty-stdin");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        for stdin in ["", "  \n\t\n"] {
            let (code, out, err) =
                run_cli(&args(&["--vault", vault.to_str().unwrap()]), &root, stdin);
            assert_eq!(code, 1);
            assert!(out.is_empty());
            assert!(err.contains("没有要记录的内容"), "stderr: {err}");
        }
        assert!(!vault.join("Inbox").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_joins_text_arguments() {
        let root = tmp("join");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let (code, _, err) =
            run_cli(&args(&["--vault", vault.to_str().unwrap(), "hello", "world"]), &root, "");
        assert_eq!(code, 0, "stderr: {err}");
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let content = fs::read_to_string(vault.join(format!("Inbox/{date}.md"))).unwrap();
        assert!(content.ends_with(" hello world\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_rejects_escaping_file() {
        let root = tmp("escape");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        for file in ["../outside.md", "/tmp/absolute.md", "a/../../b.md", "./note.md"] {
            let (code, _, err) = run_cli(
                &args(&["--vault", vault.to_str().unwrap(), "--file", file, "x"]),
                &root,
                "",
            );
            assert_eq!(code, 1, "--file {file} should be rejected");
            assert!(err.contains("--file"), "stderr: {err}");
        }
        assert!(!root.join("outside.md").exists());
        assert!(!vault.join("a").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_rejects_non_md_file() {
        let root = tmp("non-md");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let (code, _, err) = run_cli(
            &args(&["--vault", vault.to_str().unwrap(), "--file", "notes.txt", "x"]),
            &root,
            "",
        );
        assert_eq!(code, 1);
        assert!(err.contains(".md"), "stderr: {err}");
        assert!(!vault.join("notes.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_honors_explicit_file() {
        let root = tmp("file");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let (code, _, err) = run_cli(
            &args(&[
                "--vault",
                vault.to_str().unwrap(),
                "--file",
                "projects/ideas.md",
                "an idea",
            ]),
            &root,
            "",
        );
        assert_eq!(code, 0, "stderr: {err}");
        let content = fs::read_to_string(vault.join("projects/ideas.md")).unwrap();
        assert!(content.starts_with("# Inbox "));
        assert!(content.ends_with(" an idea\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_json_output_reports_path_rel_created_and_bytes() {
        let root = tmp("json");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut argv = args(&["--vault", vault.to_str().unwrap(), "--json", "hello"]);

        let (code, out, err) = run_cli(&argv, &root, "");
        assert_eq!(code, 0, "stderr: {err}");
        let value: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["created"], true);
        let rel = value["rel"].as_str().unwrap();
        assert!(rel.starts_with("Inbox/") && rel.ends_with(".md"));
        assert_eq!(value["path"], vault.join(rel).display().to_string());
        let content = fs::read_to_string(vault.join(rel)).unwrap();
        assert_eq!(value["bytes"], content.len());

        argv.pop();
        argv.push("again".to_string());
        let (code, out, err) = run_cli(&argv, &root, "");
        assert_eq!(code, 0, "stderr: {err}");
        let value: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(value["created"], false);
        assert_eq!(value["rel"], rel);
        assert_eq!(value["bytes"], "- ".len() + 5 + 1 + "again".len() + 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_uses_config_vault_when_flag_missing() {
        let root = tmp("config");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(
            app.join("config.json"),
            format!("{{\"vault_path\":{}}}", serde_json::json!(vault.display().to_string())),
        )
        .unwrap();
        let (code, _, err) = run_cli(&args(&["from config"]), &app, "");
        assert_eq!(code, 0, "stderr: {err}");
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert!(vault.join(format!("Inbox/{date}.md")).is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_errors_without_vault() {
        let root = tmp("no-vault");
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        let (code, _, err) = run_cli(&args(&["hello"]), &app, "");
        assert_eq!(code, 1);
        assert!(err.contains("没有可用的 vault"), "stderr: {err}");
        assert!(err.contains("--vault"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_help_prints_usage_and_writes_nothing() {
        let root = tmp("help");
        let (code, out, err) = run_cli(&args(&["--help"]), &root, "");
        assert_eq!(code, 0);
        assert!(err.is_empty());
        assert!(out.contains("用法：runenote capture"));
        assert!(out.contains("--file <rel>"));
        assert!(out.contains("--json"));
        assert!(!root.join("Inbox").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_rejects_unknown_flag_and_missing_values() {
        let root = tmp("bad-args");
        let (code, _, err) = run_cli(&args(&["--bogus"]), &root, "");
        assert_eq!(code, 1);
        assert!(err.contains("未知参数"));
        let (code, _, err) = run_cli(&args(&["--file"]), &root, "");
        assert_eq!(code, 1);
        assert!(err.contains("--file"));
        let (code, _, err) = run_cli(&args(&["--vault"]), &root, "");
        assert_eq!(code, 1);
        assert!(err.contains("--vault"));
        let _ = fs::remove_dir_all(&root);
    }
}
