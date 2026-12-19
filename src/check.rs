//! `runenote check-note`: AI-first note protocol hints (headless, no window).
//!
//! ```text
//! runenote check-note [--vault <dir>] [--json] [--all | <rel>...]
//! ```
//!
//! Rules only *hint*: a note with hints still exits 0. Missing files or bad
//! arguments exit non-zero. `kind` comes from frontmatter (see
//! [`crate::templates::parse_kind`]); unknown or missing kinds are treated as
//! `note`, which has no rules.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::state;
use crate::templates;
use crate::vault;

/// One advisory finding. `rule` is a stable machine id such as `report.evidence`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub rule: String,
    pub message: String,
}

/// Check result for one note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileCheck {
    pub path: String,
    pub kind: String,
    pub hints: Vec<Hint>,
}

/// `--json` success payload: `{"ok":true,"files":[...]}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckOutput {
    pub ok: bool,
    pub files: Vec<FileCheck>,
}

fn check_help() -> String {
    format!(
        "用法：runenote check-note [--vault <dir>] [--json] [--all | <rel>...]\n\n\
按 frontmatter kind 检查笔记的 AI-first 协议提示（无窗口，不抢单实例锁；只提示不阻止）：\n\
  - --all：扫描 vault 内全部 .md（按 vault::scan 跳过隐藏目录/冲突副本）\n\
  - 或给出一个/多个 vault 相对 .md 路径\n\
  - 未知或缺失 kind 当 note 处理，不输出提示\n\n\
选项：\n\
  --vault <dir>   指定 vault（优先于 RUNENOTE_VAULT、config.json 的 vault_path 和默认 {}）\n\
  --json          输出机器可读 JSON（成功：{{\"ok\":true,\"files\":[...]}}；失败：{{\"ok\":false,\"error\":\"...\"}}）\n\
  --all           检查 vault 内所有 .md（不能与具体路径同时使用）\n\
  -h, --help      显示本帮助\n\n\
退出码：0 正常（即使有提示）；1 文件缺失/读取失败；2 参数错误\n",
        state::default_vault_path().display()
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CheckOptions {
    vault: Option<PathBuf>,
    json: bool,
    all: bool,
    help: bool,
    paths: Vec<String>,
}

fn parse_args(args: &[String]) -> Result<CheckOptions, String> {
    let mut options = CheckOptions::default();
    let mut positional_only = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if positional_only {
            options.paths.push(arg.to_string());
        } else if arg == "--" {
            positional_only = true;
        } else if arg == "--json" {
            options.json = true;
        } else if arg == "--all" {
            options.all = true;
        } else if arg == "--help" || arg == "-h" {
            options.help = true;
        } else if arg == "--vault" {
            match args.get(i + 1) {
                Some(value) if !value.trim().is_empty() => {
                    options.vault = Some(PathBuf::from(value));
                    i += 2;
                    continue;
                }
                _ => return Err("--vault 需要一个路径".to_string()),
            }
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            if value.trim().is_empty() {
                return Err("--vault 需要一个路径".to_string());
            }
            options.vault = Some(PathBuf::from(value));
        } else if arg.starts_with('-') && arg != "-" {
            return Err(format!("未知参数: {arg}"));
        } else {
            options.paths.push(arg.to_string());
        }
        i += 1;
    }
    if options.all && !options.paths.is_empty() {
        return Err("--all 与具体路径不能同时使用".to_string());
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

/// A note path must be a safe vault-relative `.md` path (no absolute prefix,
/// no `.`/`..`, no empty component).
fn validate_rel(rel: &str) -> Result<PathBuf, String> {
    let safe = vault::safe_rel(rel)
        .ok_or_else(|| format!("必须是 vault 内的相对路径（不能是绝对路径或包含 ..）: {rel}"))?;
    if safe.as_os_str().is_empty() {
        return Err("路径不能为空".to_string());
    }
    let is_md = safe
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    if !is_md {
        return Err(format!("必须指向 .md 文件: {rel}"));
    }
    Ok(safe)
}

/// Frontmatter value that actually carries content: empty strings, `[]`, `{}`,
/// `null` and `~` count as missing (e.g. the template's `evidence: []`).
fn field_filled(fields: &[(String, String)], key: &str) -> bool {
    fields
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, value)| {
            let value = value.trim().trim_matches(['"', '\'']);
            !value.is_empty() && !matches!(value, "[]" | "{}" | "null" | "~")
        })
        .unwrap_or(false)
}

/// A required section is present as a heading (`## 证据`) or a labelled line
/// (`- 机器：`, `**目标**：`). Prose that merely mentions the term does not count.
fn has_section(body: &str, term: &str) -> bool {
    body.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return false;
        }
        if trimmed.starts_with('#') {
            return trimmed.trim_start_matches('#').trim().contains(term);
        }
        let label = trimmed
            .trim_start_matches(|c: char| matches!(c, '-' | '*' | '+' | '>' | ' ' | '\t'))
            .trim();
        let head = match label.find([':', '：']) {
            Some(index) => &label[..index],
            None => return false,
        };
        head.contains(term)
    })
}

/// Numbered ordered-list lines (`1.`, `2)`, `3、`), optionally nested in a list.
fn has_numbered_step(body: &str) -> bool {
    body.lines().any(|line| {
        let trimmed =
            line.trim_start_matches(|c: char| matches!(c, '-' | '*' | '+' | '>' | ' ' | '\t'));
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return false;
        }
        matches!(
            trimmed[digits..].chars().next(),
            Some('.') | Some(')') | Some('、')
        )
    })
}

/// Unchecked Markdown task items (`- [ ]`, `* [ ]`, `+ [ ]`).
fn unchecked_items(body: &str) -> usize {
    body.lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("- [ ]")
                || trimmed.starts_with("* [ ]")
                || trimmed.starts_with("+ [ ]")
        })
        .count()
}

fn hint(rule: &str, message: impl Into<String>) -> Hint {
    Hint {
        rule: rule.to_string(),
        message: message.into(),
    }
}

/// Push a missing-section hint unless the section (or an optional frontmatter
/// field alternative) is present.
fn require(
    hints: &mut Vec<Hint>,
    body: &str,
    fields: &[(String, String)],
    term: &str,
    rule: &str,
    message: &str,
    field: Option<&str>,
) {
    if has_section(body, term) {
        return;
    }
    if let Some(key) = field {
        if field_filled(fields, key) {
            return;
        }
    }
    hints.push(hint(rule, message));
}

/// Rules for one note body. Unknown kinds arrive as `note` and stay silent.
fn hints_for(kind: &str, body: &str, fields: &[(String, String)]) -> Vec<Hint> {
    let mut hints = Vec::new();
    match kind {
        "report" => {
            require(
                &mut hints,
                body,
                fields,
                "一句话结论",
                "report.conclusion",
                "缺少「一句话结论」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "证据",
                "report.evidence",
                "缺少「证据」（小节或 frontmatter evidence）",
                Some("evidence"),
            );
        }
        "ledger" => {
            require(
                &mut hints,
                body,
                fields,
                "机器",
                "ledger.machine",
                "缺少「机器」",
                Some("machine"),
            );
            require(
                &mut hints,
                body,
                fields,
                "回滚",
                "ledger.rollback",
                "缺少「回滚」（回滚方式或 frontmatter rollback）",
                Some("rollback"),
            );
        }
        "daily" => {
            require(
                &mut hints,
                body,
                fields,
                "结论",
                "daily.conclusion",
                "缺少「结论」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "遗留",
                "daily.leftover",
                "缺少「遗留」",
                None,
            );
        }
        "decision" => {
            require(
                &mut hints,
                body,
                fields,
                "决定",
                "decision.decision",
                "缺少「决定」",
                None,
            );
        }
        "checklist" => {
            let unchecked = unchecked_items(body);
            if unchecked > 0 {
                hints.push(hint(
                    "checklist.unchecked",
                    format!("还有 {unchecked} 项未勾选"),
                ));
            }
        }
        "handoff" => {
            require(
                &mut hints,
                body,
                fields,
                "目标",
                "handoff.goal",
                "缺少「目标」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "验收",
                "handoff.acceptance",
                "缺少「验收」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "红线",
                "handoff.redline",
                "缺少「红线」",
                None,
            );
        }
        "runbook" => {
            if !has_section(body, "步骤") && !has_numbered_step(body) {
                hints.push(hint(
                    "runbook.steps",
                    "缺少可执行步骤（「## 步骤」或编号行）",
                ));
            }
        }
        "lesson" => {
            require(
                &mut hints,
                body,
                fields,
                "现象",
                "lesson.symptom",
                "缺少「现象」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "根因",
                "lesson.root_cause",
                "缺少「根因」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "修法",
                "lesson.fix",
                "缺少「修法」",
                None,
            );
        }
        "glossary" => {
            require(
                &mut hints,
                body,
                fields,
                "术语",
                "glossary.term",
                "缺少「术语」",
                None,
            );
            require(
                &mut hints,
                body,
                fields,
                "定义",
                "glossary.definition",
                "缺少「定义」",
                None,
            );
        }
        // `note` and any unknown kind: deliberately silent (plan: 未知当 note 不提示).
        _ => {}
    }
    hints
}

/// Check one note's text. `path` is only echoed into the result.
pub fn check_text(path: &str, content: &str) -> FileCheck {
    let kind = templates::parse_kind(content);
    let fields = vault::parse_frontmatter_fields(content);
    let (_, body) = vault::split_frontmatter(content);
    FileCheck {
        path: path.to_string(),
        kind: kind.clone(),
        hints: hints_for(&kind, &body, &fields),
    }
}

/// Error exit: JSON payload on stdout with `--json`, otherwise a message on stderr.
fn fail(json: bool, out: &mut dyn Write, err: &mut dyn Write, code: i32, message: &str) -> i32 {
    if json {
        let _ = writeln!(
            out,
            "{}",
            serde_json::json!({"ok": false, "error": message})
        );
    } else {
        let _ = writeln!(err, "错误: {message}");
    }
    code
}

/// `runenote check-note` entry point: returns the process exit code.
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_io(
        args,
        app_dir,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

fn cli_with_io(args: &[String], app_dir: &Path, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // `parse_args` may fail before the options exist; still honour `--json` for errors.
    let json = args.iter().any(|arg| arg == "--json");
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => return fail(json, out, err, 2, &error),
    };
    if options.help {
        let _ = write!(out, "{}", check_help());
        return 0;
    }
    if !options.all && options.paths.is_empty() {
        return fail(
            json,
            out,
            err,
            2,
            "请给出 --all 或至少一个 vault 相对 .md 路径（--help 查看用法）",
        );
    }
    let vault = match resolve_vault(options.vault.as_deref(), app_dir) {
        Ok(vault) => vault,
        Err(error) => return fail(json, out, err, 1, &error),
    };
    let rels: Vec<String> = if options.all {
        // Same walk as the GUI: hidden/build dirs, conflict copies and symlinks
        // escaping the vault are already excluded.
        vault::scan(&vault)
            .0
            .into_iter()
            .map(|note| note.rel)
            .collect()
    } else {
        options.paths
    };

    let mut files = Vec::with_capacity(rels.len());
    for rel in rels {
        let safe = match validate_rel(&rel) {
            Ok(safe) => safe,
            Err(error) => return fail(json, out, err, 2, &error),
        };
        let path = vault.join(&safe);
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return fail(json, out, err, 1, &format!("文件不存在: {rel}"));
            }
            Err(error) => {
                return fail(json, out, err, 1, &format!("读取失败 {rel}: {error}"));
            }
        };
        let rel = rel.replace('\\', "/");
        files.push(check_text(&rel, &content));
    }

    if json {
        let payload = CheckOutput { ok: true, files };
        match serde_json::to_string_pretty(&payload) {
            Ok(text) => {
                let _ = writeln!(out, "{text}");
                0
            }
            Err(error) => fail(true, out, err, 1, &format!("序列化失败: {error}")),
        }
    } else {
        if files.is_empty() {
            let _ = writeln!(out, "没有找到 .md 文件");
        }
        for file in &files {
            if file.hints.is_empty() {
                let _ = writeln!(out, "{}: {}: ok", file.path, file.kind);
            } else {
                for hint in &file.hints {
                    let _ = writeln!(
                        out,
                        "{}: {}: {} [{}]",
                        file.path, file.kind, hint.message, hint.rule
                    );
                }
            }
        }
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
        let dir =
            std::env::temp_dir().join(format!("runenote-check-{name}-{}", std::process::id()));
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

    fn file(content: &str) -> FileCheck {
        check_text("n.md", content)
    }

    fn rules(content: &str) -> Vec<String> {
        file(content)
            .hints
            .into_iter()
            .map(|hint| hint.rule)
            .collect()
    }

    #[test]
    fn note_and_unknown_kinds_are_silent() {
        for content in [
            "# plain markdown",
            "---\nkind: note\n---\n# n",
            "---\nkind: frobnicate\n---\n# n",
            "---\nstatus: draft\n---\n",
            "",
        ] {
            let checked = file(content);
            assert_eq!(checked.kind, "note", "{content:?}");
            assert!(
                checked.hints.is_empty(),
                "{content:?} -> {:?}",
                checked.hints
            );
        }
    }

    #[test]
    fn report_hints_conclusion_and_evidence() {
        assert_eq!(
            rules("---\nkind: report\n---\n# R\n"),
            vec!["report.conclusion", "report.evidence"]
        );
        let complete =
            "---\nkind: report\n---\n# R\n\n## 一句话结论\n\n没事。\n\n## 证据\n\n- commit:abc\n";
        assert!(rules(complete).is_empty(), "{:?}", rules(complete));
        // frontmatter evidence is an alternative to the section.
        let field = "---\nkind: report\nevidence: commit:abc\n---\n# R\n\n## 一句话结论\n";
        assert!(rules(field).is_empty(), "{:?}", rules(field));
        // an empty list is not evidence.
        let empty = "---\nkind: report\nevidence: []\n---\n# R\n\n## 一句话结论\n";
        assert_eq!(rules(empty), vec!["report.evidence"]);
    }

    #[test]
    fn ledger_hints_machine_and_rollback() {
        assert_eq!(
            rules("---\nkind: ledger\n---\n# L\n"),
            vec!["ledger.machine", "ledger.rollback"]
        );
        let complete = "---\nkind: ledger\n---\n# L\n\n- 机器：m1\n- 回滚方式：git revert abc\n";
        assert!(rules(complete).is_empty(), "{:?}", rules(complete));
        // rollback frontmatter is an alternative to the section.
        let field = "---\nkind: ledger\nrollback: git revert abc\n---\n# L\n\n## 机器\n";
        assert!(rules(field).is_empty(), "{:?}", rules(field));
        let empty = "---\nkind: ledger\nrollback: \"\"\n---\n# L\n\n## 机器\n";
        assert_eq!(rules(empty), vec!["ledger.rollback"]);
    }

    #[test]
    fn kind_sections_are_hinted() {
        let cases: &[(&str, &[(&str, &str)])] = &[
            (
                "daily",
                &[("结论", "daily.conclusion"), ("遗留", "daily.leftover")],
            ),
            ("decision", &[("决定", "decision.decision")]),
            (
                "handoff",
                &[
                    ("目标", "handoff.goal"),
                    ("验收", "handoff.acceptance"),
                    ("红线", "handoff.redline"),
                ],
            ),
            (
                "lesson",
                &[
                    ("现象", "lesson.symptom"),
                    ("根因", "lesson.root_cause"),
                    ("修法", "lesson.fix"),
                ],
            ),
            (
                "glossary",
                &[("术语", "glossary.term"), ("定义", "glossary.definition")],
            ),
        ];
        for (kind, terms) in cases {
            let bare = format!("---\nkind: {kind}\n---\n# T\n");
            let expected: Vec<&str> = terms.iter().map(|(_, rule)| *rule).collect();
            assert_eq!(rules(&bare), expected, "{kind} bare");
            let mut full = format!("---\nkind: {kind}\n---\n# T\n");
            for (term, _) in *terms {
                full.push_str(&format!("\n## {term}\n\n内容\n"));
            }
            assert!(rules(&full).is_empty(), "{kind} full: {:?}", rules(&full));
        }
    }

    #[test]
    fn runbook_needs_steps() {
        assert_eq!(
            rules("---\nkind: runbook\n---\n# R\n"),
            vec!["runbook.steps"]
        );
        assert!(rules("---\nkind: runbook\n---\n# R\n\n## 步骤\n\n做。\n").is_empty());
        assert!(rules("---\nkind: runbook\n---\n# R\n\n1. 第一步\n2. 第二步\n").is_empty());
    }

    #[test]
    fn checklist_counts_unchecked_items() {
        let checked = file(
            "---\nkind: checklist\n---\n# C\n\n- [ ] #01\n- [ ] #02\n  - [ ] nested\n- [x] done\n",
        );
        assert_eq!(checked.hints.len(), 1);
        assert_eq!(checked.hints[0].rule, "checklist.unchecked");
        assert!(
            checked.hints[0].message.contains('3'),
            "{:?}",
            checked.hints
        );
        assert!(
            file("---\nkind: checklist\n---\n# C\n\n- [x] done\n")
                .hints
                .is_empty()
        );
    }

    #[test]
    fn all_scans_notes_and_skips_hidden_and_conflicts() {
        let vault = tmp("all-vault");
        let app = tmp("all-app");
        write(&vault, "a.md", "---\nkind: report\n---\n# A\n");
        write(
            &vault,
            "sub/b.md",
            "---\nkind: lesson\n---\n# B\n\n## 现象\n## 根因\n## 修法\n",
        );
        write(&vault, ".hidden/c.md", "---\nkind: report\n---\n");
        write(
            &vault,
            "d.sync-conflict-20261220-x.md",
            "---\nkind: report\n---\n",
        );
        write(&vault, "notes.txt", "not markdown");

        let (code, out, err) = run(
            &args(&["--all", "--json", "--vault", vault.to_str().unwrap()]),
            &app,
        );
        assert_eq!(code, 0, "err={err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        let files = value["files"].as_array().unwrap();
        let paths: Vec<&str> = files
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, vec!["a.md", "sub/b.md"]);
    }

    #[test]
    fn explicit_paths_and_errors() {
        let vault = tmp("paths-vault");
        let app = tmp("paths-app");
        write(&vault, "ok.md", "---\nkind: note\n---\n# ok\n");
        let v = vault.to_str().unwrap();

        let (code, out, err) = run(&args(&["ok.md", "--vault", v]), &app);
        assert_eq!(code, 0, "err={err}");
        assert!(out.contains("ok.md: note: ok"), "{out}");

        // Unsafe / non-markdown / missing paths all fail, with nothing on stdout.
        for bad in [
            "../evil.md",
            "/abs/evil.md",
            "note.txt",
            "missing.md",
            "sub/../../x.md",
        ] {
            let (code, out, err) = run(&args(&[bad, "--vault", v]), &app);
            assert_ne!(code, 0, "{bad} should fail");
            assert!(out.is_empty(), "{bad}: {out}");
            assert!(!err.is_empty(), "{bad} should explain on stderr");
        }

        // Parameter errors.
        for bad in [
            vec!["--vault", v],
            vec!["--all", "a.md", "--vault", v],
            vec!["--vault"],
            vec!["--bogus"],
        ] {
            let (code, _out, err) = run(&args(&bad), &app);
            assert_ne!(code, 0, "{bad:?}");
            assert!(!err.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn json_structure_is_machine_readable() {
        let vault = tmp("json-vault");
        let app = tmp("json-app");
        write(&vault, "r.md", "---\nkind: report\n---\n# R\n\n## 证据\n");

        let (code, out, _) = run(
            &args(&["r.md", "--json", "--vault", vault.to_str().unwrap()]),
            &app,
        );
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        let files = value["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["path"], "r.md");
        assert_eq!(files[0]["kind"], "report");
        let hints = files[0]["hints"].as_array().unwrap();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["rule"], "report.conclusion");
        assert!(hints[0]["message"].as_str().unwrap().contains("一句话结论"));
    }

    #[test]
    fn help_and_global_vault_dispatch() {
        let vault = tmp("help-vault");
        let app = tmp("help-app");
        write(&vault, "h.md", "---\nkind: note\n---\n");

        let (code, out, _) = run(&args(&["--help"]), &app);
        assert_eq!(code, 0);
        assert!(out.contains("check-note"));
        assert!(out.contains("--all"));
        assert!(out.contains("--json"));

        // main normalizes `runenote --vault V check-note h.md` to this order.
        let normalized = crate::normalize_global_vault(&args(&[
            "--vault",
            vault.to_str().unwrap(),
            "check-note",
            "h.md",
        ]));
        assert_eq!(normalized.first().map(String::as_str), Some("check-note"));
        let (code, out, err) = run(&normalized[1..], &app);
        assert_eq!(code, 0, "err={err}");
        assert!(out.contains("h.md: note: ok"), "{out}");
    }
}
