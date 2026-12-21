//! `runenote conflicts`: read-only list of local sync conflict copies (headless, no window).
//!
//! ```text
//! runenote conflicts [--vault <dir>] [--json]
//! ```
//!
//! Sync writes a losing side as a sibling `dir/stem.conflict-YYYYMMDD-HHMMSS.ext` (see
//! [`crate::sync::conflict_rel`]). This command walks the vault with the same ignore rules
//! as [`crate::vault::scan`] (hidden/build directories and Syncthing conflict names are
//! skipped), never follows symlinks and only *reports* files: nothing is deleted or
//! changed. Markdown notes and attachment conflicts are both listed.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::state;
use crate::vault;

/// One conflict copy. `base` is the original file name (`a.conflict-...md` -> `a.md`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConflictEntry {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub base: String,
}

/// `--json` success payload (field order is part of the documented shape).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct ConflictsOutput {
    ok: bool,
    count: usize,
    conflicts: Vec<ConflictEntry>,
}

fn conflicts_help() -> String {
    format!(
        "用法：runenote conflicts [--vault <dir>] [--json]\n\n\
只读列出 vault 内的同步冲突副本（文件名含 .conflict-；不删除、不修改任何文件，\
不开 GUI，不抢单实例锁）：\n\
  - 递归扫描，跳过隐藏目录/构建目录（与 vault::scan 相同的忽略规则）\n\
  - 不跟随符号链接\n\
  - 包括 .md 笔记冲突与附件冲突副本\n\
  - 没有冲突时正常退出（退出码 0）\n\n\
选项：\n\
  --vault <dir>   指定 vault（优先于 RUNENOTE_VAULT、config.json 的 vault_path 和默认 {}）\n\
  --json          输出机器可读 JSON（成功：{{\"ok\":true,\"count\":N,\"conflicts\":\
[{{\"path\":\"...\",\"size\":N,\"modified\":N,\"base\":\"...\"}}]}}；失败：\
{{\"ok\":false,\"error\":\"...\"}}）\n\
  -h, --help      显示本帮助\n\n\
退出码：0 正常；1 vault 不可用/读取失败；2 参数错误\n",
        state::default_vault_path().display()
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ConflictsOptions {
    vault: Option<PathBuf>,
    json: bool,
    help: bool,
}

fn parse_args(args: &[String]) -> Result<ConflictsOptions, String> {
    let mut options = ConflictsOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--json" {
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
        } else {
            return Err(format!("未知参数: {arg}"));
        }
    }
    Ok(options)
}

/// `--vault` > `RUNENOTE_VAULT` > `config.json` 的 `vault_path` > 默认 vault。
fn resolve_vault(explicit: Option<&Path>, app_dir: &Path) -> Result<PathBuf, String> {
    let vault = explicit
        .map(Path::to_path_buf)
        .or_else(|| {
            std::env::var("RUNENOTE_VAULT")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            state::load_config(app_dir)
                .vault_path
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(state::default_vault_path);
    if !vault.is_dir() {
        return Err(format!(
            "vault 不可用（不存在或不是目录）: {}",
            vault.display()
        ));
    }
    Ok(vault)
}

/// Original name of a conflict copy: `a.conflict-20261218-101500.md` -> `a.md`,
/// `pic.conflict-x.png` -> `pic.png`, and a stamp without an extension -> `<stem>.md`.
/// The *last* marker is stripped, so a conflict of an older conflict copy keeps the
/// older name (`a.conflict-old.conflict-new.md` -> `a.conflict-old.md`).
fn base_name(name: &str) -> String {
    const MARK: &str = ".conflict-";
    let Some(index) = name.rfind(MARK) else {
        return name.to_string();
    };
    let stem = &name[..index];
    let rest = &name[index + MARK.len()..];
    match rest.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => format!("{stem}.{ext}"),
        _ => format!("{stem}.md"),
    }
}

pub fn collect_conflicts(root: &Path) -> Vec<ConflictEntry> {
    let mut entries = Vec::new();
    walk(root, root, &mut entries);
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<ConflictEntry>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if vault::is_ignored_component(name) {
            continue;
        }
        // `symlink_metadata` + an explicit skip: a listing command must not walk out of
        // the vault or loop through links.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk(root, &path, out);
        } else if meta.is_file() && name.contains(".conflict-") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            out.push(ConflictEntry {
                path: rel,
                size: meta.len(),
                modified,
                base: base_name(name),
            });
        }
    }
}

fn human_time(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| seconds.to_string())
}

fn print_human(out: &mut dyn Write, entries: &[ConflictEntry]) {
    if entries.is_empty() {
        let _ = writeln!(out, "没有冲突文件");
        return;
    }
    let _ = writeln!(out, "{} 个冲突文件（只读；未修改任何文件）：", entries.len());
    for entry in entries {
        let _ = writeln!(
            out,
            "  {}  {} B  {}  原文件: {}",
            entry.path,
            entry.size,
            human_time(entry.modified),
            entry.base
        );
    }
}

/// Error exit: JSON payload on stdout with `--json`, otherwise a message on stderr.
fn fail(json: bool, out: &mut dyn Write, err: &mut dyn Write, code: i32, message: &str) -> i32 {
    if json {
        let _ = writeln!(out, "{}", serde_json::json!({"ok": false, "error": message}));
    } else {
        let _ = writeln!(err, "错误: {message}");
    }
    code
}

/// `runenote conflicts` entry point: returns the process exit code.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_io(
        args,
        app_dir,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

fn cli_with_io(
    args: &[String],
    app_dir: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // `parse_args` may fail before the options exist; still honour `--json` for errors.
    let json = args.iter().any(|arg| arg == "--json");
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => return fail(json, out, err, 2, &error),
    };
    if options.help {
        let _ = write!(out, "{}", conflicts_help());
        return 0;
    }
    let vault = match resolve_vault(options.vault.as_deref(), app_dir) {
        Ok(vault) => vault,
        Err(error) => return fail(options.json, out, err, 1, &error),
    };
    let entries = collect_conflicts(&vault);
    if options.json {
        let payload = ConflictsOutput {
            ok: true,
            count: entries.len(),
            conflicts: entries,
        };
        match serde_json::to_string_pretty(&payload) {
            Ok(text) => {
                let _ = writeln!(out, "{text}");
                0
            }
            Err(error) => fail(true, out, err, 1, &format!("序列化失败: {error}")),
        }
    } else {
        print_human(out, &entries);
        0
    }
}

// ----------------------------------------------------------------------
// 单元测试（临时目录，不碰真实 vault）
// ----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "runenote-conflicts-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, content: &str) -> PathBuf {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, content).unwrap();
        path
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    /// Run the CLI and return (exit code, stdout, stderr).
    fn run(args: &[String], app_dir: &Path) -> (i32, String, String) {
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = cli_with_io(args, app_dir, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn base_name_restores_the_original_file_name() {
        assert_eq!(base_name("a.conflict-20261218-101500.md"), "a.md");
        assert_eq!(base_name("欢迎.conflict-20261218-101500.md"), "欢迎.md");
        assert_eq!(base_name("pic.conflict-x.png"), "pic.png");
        assert_eq!(base_name("noext.conflict-x"), "noext.md");
        assert_eq!(
            base_name("a.conflict-old.conflict-new.md"),
            "a.conflict-old.md"
        );
        assert_eq!(base_name("plain.md"), "plain.md");
    }

    #[test]
    fn empty_vault_lists_nothing_and_succeeds() {
        let vault = tmp("empty-vault");
        let app = tmp("empty-app");
        let (code, out, err) = run(&args(&["--vault", vault.to_str().unwrap()]), &app);
        assert_eq!(code, 0, "err={err}");
        assert!(out.contains("没有冲突文件"), "{out}");

        let (code, out, err) = run(
            &args(&["--vault", vault.to_str().unwrap(), "--json"]),
            &app,
        );
        assert_eq!(code, 0, "err={err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["count"], 0);
        assert_eq!(value["conflicts"], serde_json::json!([]));
    }

    #[test]
    fn lists_nested_chinese_attachment_and_multiple_conflicts_only() {
        let vault = tmp("mixed-vault");
        let app = tmp("mixed-app");
        write(&vault, "a.conflict-20261218-101500.md", "one\n");
        write(&vault, "sub/欢迎.conflict-20261218-101500.md", "two\n");
        write(&vault, "sub/deep/b.conflict-20261219-090000.md", "three\n");
        write(&vault, "assets/pic.conflict-20261218-101500.png", "png\n");
        // None of these are conflict copies (or they live in ignored places).
        write(&vault, "normal.md", "keep\n");
        write(&vault, "notes.txt", "keep\n");
        write(&vault, "sync-conflict-notes.md", "keep\n");
        write(&vault, ".git/x.conflict-1.md", "hidden\n");
        write(&vault, ".hidden.conflict-1.md", "hidden\n");
        write(&vault, ".runenote/state.conflict-1.json", "hidden\n");
        write(&vault, "target/x.conflict-1.md", "ignored build dir\n");

        let (code, out, err) = run(
            &args(&["--vault", vault.to_str().unwrap(), "--json"]),
            &app,
        );
        assert_eq!(code, 0, "err={err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["count"], 4);
        let conflicts = value["conflicts"].as_array().unwrap();
        let paths: Vec<&str> = conflicts
            .iter()
            .map(|entry| entry["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            vec![
                "a.conflict-20261218-101500.md",
                "assets/pic.conflict-20261218-101500.png",
                "sub/deep/b.conflict-20261219-090000.md",
                "sub/欢迎.conflict-20261218-101500.md",
            ]
        );
        assert_eq!(conflicts[0]["base"], "a.md");
        assert_eq!(conflicts[1]["base"], "pic.png");
        assert_eq!(conflicts[3]["base"], "欢迎.md");
        assert_eq!(conflicts[0]["size"], "one\n".len() as u64);
        assert!(conflicts[0]["modified"].as_u64().unwrap() > 0);
    }

    #[test]
    fn human_output_shows_paths_and_base_and_changes_nothing() {
        let vault = tmp("human-vault");
        let app = tmp("human-app");
        let path = write(&vault, "dir/笔记.conflict-20261218-101500.md", "body\n");
        let before = fs::read(&path).unwrap();
        let before_meta = fs::metadata(&path).unwrap();

        let (code, out, err) = run(&args(&["--vault", vault.to_str().unwrap()]), &app);
        assert_eq!(code, 0, "err={err}");
        assert!(out.contains("1 个冲突文件"), "{out}");
        assert!(out.contains("dir/笔记.conflict-20261218-101500.md"), "{out}");
        assert!(out.contains("原文件: 笔记.md"), "{out}");

        // Read-only: content, size and mtime are untouched.
        assert_eq!(fs::read(&path).unwrap(), before);
        let after_meta = fs::metadata(&path).unwrap();
        assert_eq!(after_meta.len(), before_meta.len());
        assert_eq!(after_meta.modified().unwrap(), before_meta.modified().unwrap());
    }

    #[test]
    fn missing_vault_is_a_json_error() {
        let app = tmp("missing-app");
        let missing = app.join("does-not-exist");
        let (code, out, err) = run(
            &args(&["--vault", missing.to_str().unwrap(), "--json"]),
            &app,
        );
        assert_eq!(code, 1);
        assert!(err.is_empty(), "{err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("vault"));

        // Without --json the error goes to stderr.
        let (code, out, err) = run(&args(&["--vault", missing.to_str().unwrap()]), &app);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(err.contains("vault"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        use std::os::unix::fs::symlink;
        let vault = tmp("symlink-vault");
        let app = tmp("symlink-app");
        let real = write(&vault, "real.conflict-1.md", "real\n");
        symlink(&real, vault.join("link.conflict-1.md")).unwrap();
        let outside = tmp("symlink-outside");
        write(&outside, "outside.conflict-1.md", "outside\n");
        symlink(&outside, vault.join("outside-dir")).unwrap();

        let (code, out, err) = run(
            &args(&["--vault", vault.to_str().unwrap(), "--json"]),
            &app,
        );
        assert_eq!(code, 0, "err={err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["conflicts"][0]["path"], "real.conflict-1.md");
    }

    #[test]
    fn help_and_argument_errors() {
        let app = tmp("help-app");
        let (code, out, err) = run(&args(&["--help"]), &app);
        assert_eq!(code, 0);
        assert!(err.is_empty());
        assert!(out.contains("runenote conflicts"));
        assert!(out.contains("--vault"));
        assert!(out.contains("--json"));

        for bad in [vec!["--bogus"], vec!["--vault"], vec!["--vault="]] {
            let (code, _, err) = run(&args(&bad), &app);
            assert_eq!(code, 2, "{bad:?}");
            assert!(!err.is_empty(), "{bad:?}");
        }

        // Argument errors still honour --json.
        let (code, out, _) = run(&args(&["--bogus", "--json"]), &app);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);
    }

    #[test]
    fn global_vault_dispatch_still_routes_to_this_cli() {
        let vault = tmp("dispatch-vault");
        let app = tmp("dispatch-app");
        write(&vault, "x.conflict-1.md", "x\n");
        let normalized = crate::normalize_global_vault(&args(&[
            "--vault",
            vault.to_str().unwrap(),
            "conflicts",
            "--json",
        ]));
        assert_eq!(normalized.first().map(String::as_str), Some("conflicts"));
        let (code, out, err) = run(&normalized[1..], &app);
        assert_eq!(code, 0, "err={err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["count"], 1);
    }
}
