//! `runenote capture`: headless quick capture into the vault (no window, no GUI).
//!
//! ```text
//! runenote capture [--vault <dir>] [--file <rel>] [--json] [--clipboard] [text...]
//! ```
//!
//! Text arguments are joined with spaces. Without them `--clipboard` reads the
//! current plain-text clipboard, otherwise stdin is read to EOF. Priority is
//! explicit text > `--clipboard` > stdin. The default target is
//! `Inbox/YYYY-MM-DD.md` (local date). Each capture appends `- HH:MM text` as a
//! Markdown list item, creating the note (with an `# Inbox` heading) when needed.
//! Writes go through [`crate::vault::write_file_atomic`].

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::state;
use crate::vault;

/// How long a clipboard command may run before it is killed.
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(5);
/// Clipboard child-process poll interval.
const CLIPBOARD_POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, Default)]
struct CaptureOptions {
    vault: Option<PathBuf>,
    file: Option<String>,
    json: bool,
    help: bool,
    clipboard: bool,
    /// Overrides how the clipboard is read (mainly for tests); implies `--clipboard`.
    clipboard_command: Option<String>,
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
        "用法：runenote capture [--vault <dir>] [--file <rel>] [--json] [--clipboard] [text...]\n\n\
无窗口快捷记录：把一行文本追加到 vault 里的 Markdown 笔记（不开 GUI，不抢单实例锁）。\n\
  - 内容优先级：text 参数 > --clipboard > stdin\n\
  - text 参数用空格连接；没有 text 时从剪贴板或 stdin 读取（空或纯空白报错）\n\
  - 默认目标：Inbox/YYYY-MM-DD.md（本地日期），时间为本地 HH:MM\n\
  - 新建：`# Inbox YYYY-MM-DD`、空行、再写 `- HH:MM text`\n\
  - 追加：确保前文以换行结尾后追加 `- HH:MM text`；多行文本的后续行缩进两个空格\n\n\
选项：\n\
  --vault <dir>          指定 vault（优先于 config.json 的 vault_path）\n\
  --file <rel>           vault 相对路径（必须是 .md，不能是绝对路径或包含 ..）\n\
  --clipboard            读取当前纯文本剪贴板（macOS pbpaste / Linux wl-paste、xclip、xsel / \
Windows PowerShell）\n\
  --clipboard-command <cmd>  用自定义 shell 命令读取剪贴板（主要测试用；隐含 --clipboard）\n\
  --json                 输出机器可读 JSON（成功时：\
{{\"ok\":true,\"path\":\"...\",\"rel\":\"...\",\"created\":true,\"bytes\":N}}）\n\
  -h, --help             显示本帮助\n\n\
剪贴板环境变量：\n\
  RUNENOTE_CLIPBOARD_CMD         非空时执行该 shell 命令，读 stdout 作为剪贴板文本\n\
  RUNENOTE_CLIPBOARD_TIMEOUT_MS   读取超时毫秒数（默认 5000）\n\n\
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
        } else if arg == "--clipboard" {
            options.clipboard = true;
            i += 1;
        } else if arg == "--clipboard-command" {
            match args.get(i + 1) {
                Some(value) if !value.trim().is_empty() => {
                    options.clipboard_command = Some(value.clone());
                    options.clipboard = true;
                    i += 2;
                }
                _ => return Err("--clipboard-command 需要一个命令".to_string()),
            }
        } else if let Some(value) = arg.strip_prefix("--clipboard-command=") {
            if value.trim().is_empty() {
                return Err("--clipboard-command 需要一个命令".to_string());
            }
            options.clipboard_command = Some(value.to_string());
            options.clipboard = true;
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

/// Join text arguments; otherwise read `--clipboard` or stdin. Empty/blank input is an
/// error: capturing nothing would only write an empty bullet.
fn read_text(options: &CaptureOptions, stdin: &mut dyn Read) -> Result<String, String> {
    let raw = if !options.text.is_empty() {
        options.text.join(" ")
    } else if options.clipboard {
        read_clipboard(options.clipboard_command.as_deref())?
    } else {
        let mut buffer = String::new();
        stdin
            .read_to_string(&mut buffer)
            .map_err(|e| format!("读取 stdin 失败: {e}"))?;
        buffer
    };
    let text = raw.trim();
    if text.is_empty() {
        return Err(
            "没有要记录的内容：传入 text 参数、--clipboard 或从 stdin 提供非空文本".to_string(),
        );
    }
    Ok(text.to_string())
}

/// Read the clipboard as plain text: `explicit` command > `RUNENOTE_CLIPBOARD_CMD` >
/// platform default. The result is trimmed and must not be empty.
fn read_clipboard(explicit: Option<&str>) -> Result<String, String> {
    let command = match explicit.map(str::trim).filter(|c| !c.is_empty()) {
        Some(command) => command.to_string(),
        None => match std::env::var("RUNENOTE_CLIPBOARD_CMD") {
            Ok(command) if !command.trim().is_empty() => command.trim().to_string(),
            _ => default_clipboard_command()?,
        },
    };
    let raw = run_clipboard_command(&command, clipboard_timeout())?;
    let text = raw.trim();
    if text.is_empty() {
        return Err("剪贴板为空：没有可记录的纯文本内容".to_string());
    }
    Ok(text.to_string())
}

/// Clipboard read timeout in milliseconds (`RUNENOTE_CLIPBOARD_TIMEOUT_MS`, default 5s).
fn clipboard_timeout() -> Duration {
    std::env::var("RUNENOTE_CLIPBOARD_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
        .unwrap_or(CLIPBOARD_TIMEOUT)
}

/// The platform's clipboard tool, as a shell command string.
fn default_clipboard_command() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        Ok("pbpaste".to_string())
    }
    #[cfg(windows)]
    {
        Ok("powershell -NoProfile -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw\"".to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
        let has_wl = command_exists("wl-paste");
        if has_wl && (wayland || !command_exists("xclip") && !command_exists("xsel")) {
            return Ok("wl-paste --no-newline".to_string());
        }
        if command_exists("xclip") {
            return Ok("xclip -selection clipboard -o".to_string());
        }
        if command_exists("xsel") {
            return Ok("xsel --clipboard --output".to_string());
        }
        if has_wl {
            return Ok("wl-paste --no-newline".to_string());
        }
        Err("找不到剪贴板工具：Wayland 请安装 wl-clipboard，X11 请安装 xclip 或 xsel；也可以设置 RUNENOTE_CLIPBOARD_CMD".to_string())
    }
}

/// True when `name` is an executable file on `PATH` (Linux clipboard-tool probe).
#[cfg(all(unix, not(target_os = "macos")))]
fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let candidate = dir.join(name);
            candidate.is_file()
        })
    })
}

/// Run `command` through the platform shell (`sh -c`, or `cmd /C` on Windows).
fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", command]);
        crate::winproc::hide_console(&mut cmd);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", command]);
        crate::winproc::hide_console(&mut cmd);
        cmd
    }
}

/// Read a pipe on a helper thread so a chatty clipboard command can never fill the
/// pipe buffer and deadlock while we wait for it to exit.
fn spawn_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        let _ = tx.send(buffer);
    });
    rx
}

fn collect_reader(reader: Option<mpsc::Receiver<Vec<u8>>>) -> Vec<u8> {
    reader
        .and_then(|rx| rx.recv_timeout(Duration::from_millis(500)).ok())
        .unwrap_or_default()
}

/// Run a clipboard command with a hard timeout: poll `try_wait`, kill on timeout, and
/// never block on the output pipes (std only, no unsafe).
fn run_clipboard_command(command: &str, timeout: Duration) -> Result<String, String> {
    let mut child = shell_command(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动剪贴板命令 `{command}`: {e}"))?;
    let stdout = child.stdout.take().map(spawn_reader);
    let stderr = child.stderr.take().map(spawn_reader);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "读取剪贴板超时（{} ms）：`{command}`",
                    timeout.as_millis()
                ));
            }
            Ok(None) => std::thread::sleep(CLIPBOARD_POLL.min(timeout)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("读取剪贴板失败：`{command}`: {error}"));
            }
        }
    };
    let out = collect_reader(stdout);
    let err = collect_reader(stderr);
    if !status.success() {
        let detail = String::from_utf8_lossy(&err);
        let detail = detail.trim();
        return Err(if detail.is_empty() {
            format!("读取剪贴板失败：`{command}` 退出状态 {status}")
        } else {
            format!("读取剪贴板失败：`{command}` 退出状态 {status}: {detail}")
        });
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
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
    let text = read_text(&options, stdin)?;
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
        assert!(out.contains("--clipboard"));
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

    // Clipboard tests pass an explicit command and timeout, so they never mutate
    // process-global environment variables (edition 2024 makes `set_var` unsafe).

    #[cfg(unix)]
    #[test]
    fn clipboard_command_reads_multiline_text() {
        let text =
            run_clipboard_command("printf 'first line\\nsecond line\\n'", Duration::from_secs(5))
                .unwrap();
        assert_eq!(text.trim(), "first line\nsecond line");
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_command_empty_is_rejected() {
        let raw = run_clipboard_command("printf '  \\n\\t'", Duration::from_secs(5)).unwrap();
        assert!(raw.trim().is_empty());

        let root = tmp("clip-empty");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let (code, out, err) = run_cli(
            &args(&[
                "--vault",
                vault.to_str().unwrap(),
                "--clipboard",
                "--clipboard-command",
                "printf '  \\n'",
            ]),
            &root,
            "stdin is not read when --clipboard is given",
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(err.contains("剪贴板为空"), "stderr: {err}");
        assert!(!vault.join("Inbox").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_command_failure_reports_status_and_stderr() {
        let error = run_clipboard_command(
            "printf 'no clipboard here' >&2; exit 3",
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(error.contains("退出状态"), "{error}");
        assert!(error.contains("no clipboard here"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_command_timeout_kills_the_child() {
        let started = Instant::now();
        // `exec` makes the shell become `sleep`, so the kill also ends the sleeper.
        let error = run_clipboard_command("exec sleep 999", Duration::from_millis(200)).unwrap_err();
        assert!(error.contains("超时"), "{error}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout took {:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[test]
    fn capture_clipboard_writes_note_and_text_wins() {
        let root = tmp("clipboard");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let v = vault.to_str().unwrap();

        let (code, out, err) = run_cli(
            &args(&[
                "--vault",
                v,
                "--clipboard",
                "--clipboard-command",
                "printf 'from clipboard\\nsecond line\\n'",
            ]),
            &root,
            "stdin must not win",
        );
        assert_eq!(code, 0, "stderr: {err}");
        assert!(out.contains("Inbox/"), "{out}");
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let content = fs::read_to_string(vault.join(format!("Inbox/{date}.md"))).unwrap();
        assert!(content.contains(" from clipboard\n  second line\n"), "{content}");
        assert!(!content.contains("stdin must not win"));

        // Explicit text wins: the failing clipboard command is never run.
        let (code, _, err) = run_cli(
            &args(&[
                "--vault",
                v,
                "--clipboard",
                "--clipboard-command",
                "exit 7",
                "explicit",
                "text",
            ]),
            &root,
            "",
        );
        assert_eq!(code, 0, "stderr: {err}");
        let content = fs::read_to_string(vault.join(format!("Inbox/{date}.md"))).unwrap();
        assert!(content.ends_with(" explicit text\n"), "{content}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn capture_clipboard_json_output_matches_existing_shape() {
        let root = tmp("clipboard-json");
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let (code, out, err) = run_cli(
            &args(&[
                "--vault",
                vault.to_str().unwrap(),
                "--json",
                "--clipboard",
                "--clipboard-command",
                "printf 'json clip'",
            ]),
            &root,
            "",
        );
        assert_eq!(code, 0, "stderr: {err}");
        let value: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["created"], true);
        let path = value["path"].as_str().unwrap();
        assert!(fs::read_to_string(path).unwrap().ends_with(" json clip\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_clipboard_flags_parse_and_validate() {
        let options = parse_args(&args(&["--clipboard", "x"])).unwrap();
        assert!(options.clipboard);
        assert_eq!(options.clipboard_command, None);
        let options = parse_args(&args(&["--clipboard-command=printf hi"])).unwrap();
        assert!(options.clipboard, "--clipboard-command implies --clipboard");
        assert_eq!(options.clipboard_command.as_deref(), Some("printf hi"));
        let error = parse_args(&args(&["--clipboard-command"])).unwrap_err();
        assert!(error.contains("--clipboard-command"), "{error}");
        let error = parse_args(&args(&["--clipboard-command="])).unwrap_err();
        assert!(error.contains("--clipboard-command"), "{error}");
    }
}
