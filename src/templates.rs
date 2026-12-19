//! 模板与 frontmatter kind 模块（AI-first 文本协议 §2）。
//!
//! 提供 9 种内置模板（report/ledger/daily/decision/checklist/handoff/runbook/lesson/glossary），
//! 每种自带合法 YAML frontmatter（`kind` / `status: draft` / `date: {{date}}` 等）和
//! 计划 §2.1 定义的中文固定小节骨架。
//!
//! 模板发现顺序（同名后者覆盖前者）：
//!   1. `vault/templates/<name>.md`            用户模板（优先级最高）
//!   2. `app_dir/plugins/<id>/templates/<name>.md`  插件模板
//!   3. 内置模板                               core 兜底（优先级最低）

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::daily::{now_time, today, weekday_cn};
use crate::state;
use crate::vault;

/// 计划 §2.1 定义的 9 种 kind。
pub const KINDS: &[&str] = &[
    "report",
    "ledger",
    "daily",
    "decision",
    "checklist",
    "handoff",
    "runbook",
    "lesson",
    "glossary",
];

/// 缺失或未知 kind 时兜底为 `note`。
pub const NOTE_KIND: &str = "note";

/// 内置模板的文件名（与 kind 一致）。
pub const BUILTIN_NAMES: &[&str] = KINDS;

/// 模板来源：`"vault"` / `"plugin"` / `"builtin"`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateSource {
    Vault,
    Plugin,
    Builtin,
}

impl TemplateSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            TemplateSource::Vault => "vault",
            TemplateSource::Plugin => "plugin",
            TemplateSource::Builtin => "builtin",
        }
    }
}

/// 可发现的模板信息，供 `template list --json` 和 UI 列表消费。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateInfo {
    pub name: String,
    pub kind: String,
    pub description: String,
    pub source: TemplateSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

impl TemplateInfo {
    pub fn source_str(&self) -> &'static str {
        self.source.as_str()
    }
}

/// 从 frontmatter 提取 `kind`；缺失、为空或不在 [`KINDS`] 内时均归为 [`NOTE_KIND`]。
/// 复用 [`vault::parse_frontmatter_fields`]。
pub fn parse_kind(content: &str) -> String {
    let mut kind: Option<String> = None;
    for (key, value) in vault::parse_frontmatter_fields(content) {
        if key == "kind" {
            let value = value.trim();
            if !value.is_empty() {
                kind = Some(value.to_string());
            }
        }
    }
    match kind {
        Some(k) if is_known_kind(&k) => k,
        _ => NOTE_KIND.to_string(),
    }
}

/// 判断 `kind` 是否为计划 §2.1 定义的 9 种之一。
pub fn is_known_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// 内置模板内容之 `report`：通用报告，结论先行，带证据与展望。
const TEMPLATE_REPORT: &str = r#"---
kind: report
status: draft
date: {{date}}
description: 通用报告模板：结论先行，带证据与成果·教训·展望
tags: []
---

# {{title}}

## 一句话结论

## 证据

## 成果·教训·展望
"#;
/// 内置模板内容之 `ledger`：变更台账，含回滚方式与复盘链接。
const TEMPLATE_LEDGER: &str = r#"---
kind: ledger
status: draft
date: {{date}}
description: 变更台账：记录改了什么、影响、回滚方式与复盘链接
tags: []
---

# {{title}}

- 日期：{{date}}
- 机器：
- 改了什么：
- 影响：
- 回滚方式：
- 复盘链接：
"#;
/// 内置模板内容之 `daily`：日笔记，证据五段式。
const TEMPLATE_DAILY: &str = r#"---
kind: daily
status: draft
date: {{date}}
description: 日笔记：索引 + 证据五段式（结论 / 动了什么 / 验证了什么 / 没做什么 / 遗留入口）
tags: []
---

# {{title}}（{{weekday}}）

## 结论

## 动了什么

## 验证了什么

## 没做什么

## 遗留入口
"#;
/// 内置模板内容之 `decision`：ADR 风格决策记录。
const TEMPLATE_DECISION: &str = r#"---
kind: decision
status: draft
date: {{date}}
description: 决策记录：背景、选项 A·B·C、取舍、决定与复盘条件
tags: []
---

# {{title}}

## 背景

## 选项

### A

### B

### C

## 取舍

## 决定

## 复盘条件
"#;
/// 内置模板内容之 `checklist`：可被 AI 按 `#编号` 解析/勾选的清单。
const TEMPLATE_CHECKLIST: &str = r#"---
kind: checklist
status: draft
date: {{date}}
description: 检查清单：`- [ ] #编号 ★ 条目`，可被 AI 按编号解析与勾选
tags: []
---

# {{title}}

- [ ] #01 ★ 
- [ ] #02 ★ 
- [ ] #03 ★ 
"#;
/// 内置模板内容之 `handoff`：多 agent / 人机交接。
const TEMPLATE_HANDOFF: &str = r#"---
kind: handoff
status: draft
date: {{date}}
description: 交接单：目标、边界、验收、红线与文件所有权
tags: []
---

# {{title}}

## 目标

## 边界

## 验收

## 红线

## 文件所有权
"#;
/// 内置模板内容之 `runbook`：可执行步骤 + 精确命令 + 期望输出。
const TEMPLATE_RUNBOOK: &str = r#"---
kind: runbook
status: draft
date: {{date}}
description: 运维手册：可执行步骤、精确命令与期望输出
tags: []
---

# {{title}}

## 步骤

1. 

## 精确命令

```bash

```

## 期望输出

```

"
"#;
/// 内置模板内容之 `lesson`：复盘教训。
const TEMPLATE_LESSON: &str = r#"---
kind: lesson
status: draft
date: {{date}}
description: 复盘教训：现象、根因、修法、下次避坑
tags: []
---

# {{title}}

## 现象

## 根因

## 修法

## 下次避坑
"#;
/// 内置模板内容之 `glossary`：术语表。
const TEMPLATE_GLOSSARY: &str = r#"---
kind: glossary
status: draft
date: {{date}}
description: 术语表：术语、定义与口径来源
tags: []
---

# {{title}}

## 术语

## 定义

## 口径来源
"#;
/// 按名查找内置模板。
fn builtin_template(name: &str) -> Option<&'static str> {
    Some(match name {
        "report" => TEMPLATE_REPORT,
        "ledger" => TEMPLATE_LEDGER,
        "daily" => TEMPLATE_DAILY,
        "decision" => TEMPLATE_DECISION,
        "checklist" => TEMPLATE_CHECKLIST,
        "handoff" => TEMPLATE_HANDOFF,
        "runbook" => TEMPLATE_RUNBOOK,
        "lesson" => TEMPLATE_LESSON,
        "glossary" => TEMPLATE_GLOSSARY,
        _ => return None,
    })
}

/// 从 frontmatter 提取单个顶层字段（去值两端空白，空值视为无）。
fn frontmatter_field(content: &str, key: &str) -> Option<String> {
    vault::parse_frontmatter_fields(content)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 从 frontmatter 提取 `description`，无则空字符串。
fn extract_description(content: &str) -> String {
    frontmatter_field(content, "description").unwrap_or_default()
}

/// 模板名合法性：单个普通路径分量，不含 `/`、`..`、空字符等。
fn valid_template_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('/')
        && !name.contains('\0')
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// 列出所有可用模板，按 name 排序、去重；同名按 `vault > 插件 > 内置` 覆盖。
pub fn list_templates(vault: &Path, app_dir: &Path) -> Vec<TemplateInfo> {
    let mut map: BTreeMap<String, TemplateInfo> = BTreeMap::new();

    // 3. 内置模板（优先级最低，会被同名的插件/ vault 模板覆盖）。
    for name in BUILTIN_NAMES {
        if let Some(content) = builtin_template(name) {
            map.insert(
                name.to_string(),
                TemplateInfo {
                    name: name.to_string(),
                    kind: parse_kind(content),
                    description: extract_description(content),
                    source: TemplateSource::Builtin,
                    path: None,
                },
            );
        }
    }

    // 2. 插件模板：app_dir/plugins/<id>/templates/<name>.md
    let plugins_dir = app_dir.join("plugins");
    if let Ok(read) = fs::read_dir(&plugins_dir) {
        for entry in read.flatten() {
            let plugin_dir = entry.path();
            if !plugin_dir.is_dir() {
                continue;
            }
            let templates_dir = plugin_dir.join("templates");
            if let Ok(read) = fs::read_dir(&templates_dir) {
                for entry in read.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) != Some("md") {
                        continue;
                    }
                    let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if !valid_template_name(name) {
                        continue;
                    }
                    if let Ok(content) = fs::read_to_string(&path) {
                        map.insert(
                            name.to_string(),
                            TemplateInfo {
                                name: name.to_string(),
                                kind: parse_kind(&content),
                                description: extract_description(&content),
                                source: TemplateSource::Plugin,
                                path: Some(path),
                            },
                        );
                    }
                }
            }
        }
    }

    // 1. vault 用户模板（优先级最高）。
    let templates_dir = vault.join("templates");
    if let Ok(read) = fs::read_dir(&templates_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !valid_template_name(name) {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&path) {
                map.insert(
                    name.to_string(),
                    TemplateInfo {
                        name: name.to_string(),
                        kind: parse_kind(&content),
                        description: extract_description(&content),
                        source: TemplateSource::Vault,
                        path: Some(path),
                    },
                );
            }
        }
    }

    map.into_iter().map(|(_, info)| info).collect()
}

/// 在已列出的模板中按名查找。
pub fn find_template<'a>(templates: &'a [TemplateInfo], name: &str) -> Option<&'a TemplateInfo> {
    templates.iter().find(|t| t.name == name)
}

/// 读取模板内容（内置模板返回内嵌字符串；vault/插件模板读磁盘文件）。
pub fn read_template(vault: &Path, app_dir: &Path, name: &str) -> std::io::Result<String> {
    let templates = list_templates(vault, app_dir);
    let info = find_template(&templates, name).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, format!("template {name} not found"))
    })?;
    match info.source {
        TemplateSource::Builtin => builtin_template(&info.name).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("builtin template {name} missing"))
        }).map(|s| s.to_string()),
        TemplateSource::Vault | TemplateSource::Plugin => {
            let path = info
                .path
                .as_deref()
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("template {name} has no path")))?;
            fs::read_to_string(path)
        }
    }
}

/// 渲染模板占位符 `{{date}}` `{{time}}` `{{weekday}}` `{{title}}`。
/// `weekday` 使用中文（周一…周日），由调用方传入（见 [`crate::daily::weekday_cn`]）。
pub fn render_template(content: &str, title: &str, date: &str, time: &str, weekday: &str) -> String {
    content
        .replace("{{date}}", date)
        .replace("{{time}}", time)
        .replace("{{weekday}}", weekday)
        .replace("{{title}}", title)
}

/// 从模板新建笔记，返回 vault 相对路径（正斜杠）。
///
/// - 默认输出 `<vault>/<name>-<date>.md`；给出 `--title` 且标题不同于模板名时，文件名带
///   上清理后的标题（如 `lesson-2026-12-19-复盘登录.md`）。
/// - 拒绝绝对路径及 `..` 越出 vault（复用 [`vault::safe_rel`]）。
/// - 自动建父目录，用 [`vault::write_file_atomic`] 写入。
pub fn create_from_template(
    vault: &Path,
    app_dir: &Path,
    name: &str,
    title: Option<&str>,
    out_rel: Option<&str>,
) -> std::io::Result<String> {
    let content = read_template(vault, app_dir, name)?;
    let date = today();
    let time = now_time();
    let weekday = weekday_cn(&date).unwrap_or_default();
    let title = title.unwrap_or(name);
    let rendered = render_template(&content, title, &date, &time, &weekday);

    let default_rel = default_out_rel(name, title, &date);
    let out_rel = out_rel.unwrap_or(default_rel.as_str());
    let rel = vault::safe_rel(out_rel).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("非法输出路径（拒绝绝对路径与 .. 越 vault）: {out_rel}"),
        )
    })?;
    if rel.as_os_str().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "输出路径为空",
        ));
    }

    let path = vault.join(&rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    vault::write_file_atomic(&path, rendered.as_bytes())?;
    Ok(rel.to_string_lossy().replace('\\', "/").to_string())
}

/// 默认输出文件名：`<name>-<date>.md`；标题与模板名不同且合法时带上标题。
fn default_out_rel(name: &str, title: &str, date: &str) -> String {
    let safe = vault::sanitize_file_name(title);
    let use_title = !safe.is_empty() && safe != name && safe != "未命名";
    if use_title {
        format!("{name}-{date}-{safe}.md")
    } else {
        format!("{name}-{date}.md")
    }
}

// ----------------------------------------------------------------------
// CLI：`runenote template <list|show|new> ...`
// ----------------------------------------------------------------------

pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_writer(args, app_dir, &mut std::io::stdout())
}

fn cli_with_writer(args: &[String], app_dir: &Path, out: &mut dyn Write) -> i32 {
    let has_help = args.iter().any(|a| a == "--help" || a == "-h");
    let has_version = args.iter().any(|a| a == "--version" || a == "-V");
    let json = has_flag(args, "--json");
    if args.is_empty() || has_help {
        let _ = writeln!(out, "{}", template_help());
        return 0;
    }
    if has_version {
        let _ = writeln!(out, "RuneNote {}", state::APP_VERSION);
        return 0;
    }
    match args[0].as_str() {
        "list" => cli_list(&args[1..], app_dir, out),
        "show" => cli_show(&args[1..], app_dir, out),
        "new" => cli_new(&args[1..], app_dir, out),
        other => {
            if json {
                return cli_error(out, true, 2, &format!("未知的子命令: {other}"));
            }
            let _ = writeln!(out, "未知的子命令: {other}");
            let _ = writeln!(out, "{}", template_help());
            2
        }
    }
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// `--vault` 后必须有非空路径；`--vault --json` 这类也视为缺值。
fn vault_arg_error(args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--vault" {
            match args.get(i + 1) {
                Some(value) if !value.is_empty() && !value.starts_with("--") => i += 2,
                _ => return Some("--vault 需要一个路径".to_string()),
            }
        } else if let Some(value) = args[i].strip_prefix("--vault=") {
            if value.is_empty() {
                return Some("--vault 需要一个路径".to_string());
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    None
}

/// CLI 错误出口：`--json` 时输出 `{"ok":false,"error":...}`，否则输出人类可读文本。
fn cli_error(out: &mut dyn Write, json: bool, code: i32, message: &str) -> i32 {
    if json {
        let value = serde_json::json!({"ok": false, "error": message});
        let _ = writeln!(out, "{value}");
    } else {
        let _ = writeln!(out, "{message}");
    }
    code
}

fn template_help() -> String {
    concat!(
        "用法：runenote template <子命令> [选项]\n\n\
        子命令：\n\
          list [--json]                  列出可用模板（发现顺序：vault > 插件 > 内置）\n\
          show <name> [--json]           打印指定模板的内容\n\
          new <name> [--title <title>] [--out <rel>] [--vault <path>] [--json]\n\
                                         从模板新建笔记，默认输出 <vault>/<name>-<date>.md\n\n\
        选项：\n\
          --vault <path>                 指定 vault（优先于 RUNENOTE_VAULT 和默认 vault ~/Documents/RuneVault）\n\
          --title <title>                笔记标题，默认为模板名\n\
          --out <rel>                    vault 相对输出路径（拒绝绝对路径与 .. 越界）\n\
          --json                         机器可读输出\n\n\
        内置模板：report, ledger, daily, decision, checklist, handoff, runbook, lesson, glossary\n",
    )
    .to_string()
}

fn new_help() -> String {
    "用法: runenote template new <name> [--title <title>] [--out <rel>] [--vault <path>] [--json]".to_string()
}

/// 从参数里抽出 `--vault <path>` / `--vault=<path>`，返回（其余参数，可选 vault）。
fn extract_vault(args: &[String]) -> (Vec<String>, Option<String>) {
    let mut out = Vec::with_capacity(args.len());
    let mut vault = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--vault" {
            vault = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(v) = a.strip_prefix("--vault=") {
            vault = Some(v.to_string());
            i += 1;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    (out, vault)
}

/// 解析使用的 vault：`--vault` / `--vault=` > `RUNENOTE_VAULT` > `state::default_vault_path()`。
fn vault_from_args(args: &[String]) -> PathBuf {
    let (_args, vault) = extract_vault(args);
    vault
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var("RUNENOTE_VAULT")
                .ok()
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| state::default_vault_path())
}

fn cli_list(args: &[String], app_dir: &Path, out: &mut dyn Write) -> i32 {
    let (remaining, _) = extract_vault(args);
    let json = has_flag(args, "--json");
    if let Some(error) = vault_arg_error(args) {
        return cli_error(out, json, 2, &error);
    }
    if let Some(unexpected) = remaining.iter().find(|a| a.as_str() != "--json") {
        return cli_error(out, json, 2, &format!("意外的参数: {unexpected}"));
    }
    let vault = vault_from_args(args);
    let infos = list_templates(&vault, app_dir);
    if json {
        match serde_json::to_string_pretty(&infos) {
            Ok(s) => {
                let _ = writeln!(out, "{s}");
                0
            }
            Err(e) => cli_error(out, true, 1, &format!("序列化失败: {e}")),
        }
    } else {
        if infos.is_empty() {
            let _ = writeln!(out, "(无可用模板)");
            return 0;
        }
        for t in &infos {
            let desc = if t.description.is_empty() {
                String::new()
            } else {
                format!(" — {}", t.description)
            };
            let _ = writeln!(out, "{}  {}  {}{}", t.name, t.kind, t.source_str(), desc);
        }
        0
    }
}

fn cli_show(args: &[String], app_dir: &Path, out: &mut dyn Write) -> i32 {
    let (remaining, _) = extract_vault(args);
    let json = has_flag(args, "--json");
    if let Some(error) = vault_arg_error(args) {
        return cli_error(out, json, 2, &error);
    }
    let positional: Vec<&String> = remaining.iter().filter(|a| a.as_str() != "--json").collect();
    let Some(name) = positional.first().map(|name| (*name).clone()) else {
        return cli_error(out, json, 2, "用法: runenote template show <name> [--vault <path>] [--json]");
    };
    if let Some(unexpected) = positional.get(1) {
        return cli_error(out, json, 2, &format!("意外的参数: {unexpected}"));
    }
    let vault = vault_from_args(args);
    match read_template(&vault, app_dir, &name) {
        Ok(content) => {
            let _ = write!(out, "{content}");
            if !content.ends_with('\n') {
                let _ = writeln!(out);
            }
            0
        }
        Err(e) => cli_error(out, json, 1, &format!("模板未找到: {name} ({e})")),
    }
}

fn cli_new(args: &[String], app_dir: &Path, out: &mut dyn Write) -> i32 {
    let (remaining, _) = extract_vault(args);
    if let Some(error) = vault_arg_error(args) {
        return cli_error(out, has_flag(args, "--json"), 2, &error);
    }
    let vault = vault_from_args(args);

    let mut title: Option<String> = None;
    let mut out_rel: Option<String> = None;
    let mut json = has_flag(args, "--json");
    let mut name: Option<String> = None;

    let mut i = 0;
    while i < remaining.len() {
        let a = &remaining[i];
        if a == "--title" {
            match remaining.get(i + 1) {
                Some(value) => title = Some(value.clone()),
                None => return cli_error(out, json, 2, "--title 需要一个值"),
            }
            i += 2;
            continue;
        }
        if a == "--out" {
            match remaining.get(i + 1) {
                Some(value) => out_rel = Some(value.clone()),
                None => return cli_error(out, json, 2, "--out 需要一个值"),
            }
            i += 2;
            continue;
        }
        if a == "--vault" {
            i += 2;
            continue;
        }
        if a == "--json" {
            json = true;
            i += 1;
            continue;
        }
        if let Some(t) = a.strip_prefix("--title=") {
            title = Some(t.to_string());
        } else if let Some(o) = a.strip_prefix("--out=") {
            out_rel = Some(o.to_string());
        } else if let Some(v) = a.strip_prefix("--vault=") {
            let _ = v; // 已被 vault_from_args 读取
        } else if a.starts_with('-') {
            return cli_error(out, json, 2, &format!("未知选项: {a}"));
        } else if name.is_none() {
            name = Some(a.clone());
        } else {
            return cli_error(out, json, 2, &format!("意外的参数: {a}\n{}", new_help()));
        }
        i += 1;
    }

    let Some(name) = name else {
        return cli_error(out, json, 2, &new_help());
    };

    let date = today();
    let title = title.as_deref().unwrap_or(&name);
    let default_rel = default_out_rel(name.as_str(), title, date.as_str());
    let out_rel = out_rel.as_deref().unwrap_or(default_rel.as_str());
    match create_from_template(&vault, app_dir, &name, Some(title), Some(out_rel)) {
        Ok(rel) => {
            if json {
                let payload = serde_json::to_string(&serde_json::json!({ "path": rel })).unwrap();
                let _ = writeln!(out, "{payload}");
            } else {
                let _ = writeln!(out, "created: {rel}");
            }
            0
        }
        Err(e) => cli_error(out, json, 1, &format!("创建失败: {e}")),
    }
}

// ----------------------------------------------------------------------
// 单元测试（临时目录，不碰真实 vault）
// ----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-templates-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: PathBuf, content: &str) -> PathBuf {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&path, content).unwrap();
        path
    }

    fn run_cli<const N: usize>(args: [&str; N], app_dir: &Path) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut buf: Vec<u8> = Vec::new();
        let code = cli_with_writer(&args, app_dir, &mut buf);
        (code, String::from_utf8_lossy(&buf).to_string())
    }

    #[test]
    fn nine_builtins_exist_sorted_and_parse_kind() {
        let vault = tmp_dir("builtins-vault");
        let app_dir = tmp_dir("builtins-app");
        let infos = list_templates(&vault, &app_dir);
        assert_eq!(infos.len(), KINDS.len(), "expect 9 builtin templates");
        let names: Vec<&str> = infos.iter().map(|t| t.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "list_templates must be sorted by name");
        for t in &infos {
            assert_eq!(t.source, TemplateSource::Builtin);
            assert!(t.path.is_none());
            assert_eq!(t.kind, t.name);
            assert!(is_known_kind(&t.kind));
            assert!(!t.description.is_empty());
        }
        for k in KINDS {
            assert!(names.contains(k), "missing builtin {k}");
        }
    }

    #[test]
    fn unknown_or_missing_kind_becomes_note() {
        assert_eq!(parse_kind("---\nkind: not-a-kind\n---\n\nbody"), NOTE_KIND);
        assert_eq!(parse_kind("---\nstatus: draft\n---\n\nbody"), NOTE_KIND);
        assert_eq!(parse_kind("just plain markdown"), NOTE_KIND);
        assert_eq!(parse_kind("---\nkind:   \n---\n\nx"), NOTE_KIND);
        assert_eq!(
            parse_kind("---\nkind: report\nstatus: draft\ndate: {{date}}\n---\n\nx"),
            "report"
        );
    }

    #[test]
    fn vault_overrides_plugin_overrides_builtin() {
        let vault = tmp_dir("override-vault");
        let app_dir = tmp_dir("override-app");
        fs::create_dir_all(app_dir.join("plugins/p1/templates")).unwrap();
        write_file(
            app_dir.join("plugins/p1/templates/report.md"),
            "---\nkind: report\nstatus: draft\ndate: {{date}}\n---\n\n# plugin report\n",
        );
        write_file(
            vault.join("templates/report.md"),
            "---\nkind: report\nstatus: draft\ndate: {{date}}\n---\n\n# vault report\n",
        );

        let infos = list_templates(&vault, &app_dir);
        let report = find_template(&infos, "report").unwrap();
        assert_eq!(report.source, TemplateSource::Vault);
        assert!(read_template(&vault, &app_dir, "report").unwrap().contains("vault report"));

        let _ = fs::remove_file(vault.join("templates/report.md"));
        let infos = list_templates(&vault, &app_dir);
        let report = find_template(&infos, "report").unwrap();
        assert_eq!(report.source, TemplateSource::Plugin);
        assert!(read_template(&vault, &app_dir, "report").unwrap().contains("plugin report"));

        let _ = fs::remove_dir_all(app_dir.join("plugins/p1/templates"));
        let infos = list_templates(&vault, &app_dir);
        let report = find_template(&infos, "report").unwrap();
        assert_eq!(report.source, TemplateSource::Builtin);
        assert!(read_template(&vault, &app_dir, "report").unwrap().contains("kind: report"));
    }

    #[test]
    fn plugin_template_discovered_with_source_plugin() {
        let vault = tmp_dir("plugin-vault");
        let app_dir = tmp_dir("plugin-app");
        fs::create_dir_all(app_dir.join("plugins/edgeever/templates")).unwrap();
        write_file(
            app_dir.join("plugins/edgeever/templates/glossary.md"),
            "---\nkind: glossary\nstatus: draft\ndate: {{date}}\ndescription: 术语表（插件）\n---\n\n# {{title}}\n",
        );
        let infos = list_templates(&vault, &app_dir);
        let g = find_template(&infos, "glossary").unwrap();
        assert_eq!(g.source, TemplateSource::Plugin);
        assert_eq!(g.description, "术语表（插件）");
        assert!(g.path.is_some());
        assert_eq!(parse_kind(&read_template(&vault, &app_dir, "glossary").unwrap()), "glossary");
    }

    #[test]
    fn placeholder_rendering_replaces_all_tokens() {
        let content = "---\nkind: daily\ndate: {{date}}\n---\n# {{title}} · {{weekday}} {{time}}\n\n{{date}} 开始\n";
        let rendered = render_template(content, "周复盘", "2026-12-19", "09:05", "周六");
        assert!(!rendered.contains("{{"));
        assert!(rendered.contains("2026-12-19"));
        assert!(rendered.contains("09:05"));
        assert!(rendered.contains("周六"));
        assert!(rendered.contains("周复盘"));
        assert_eq!(weekday_cn("2026-12-14").as_deref(), Some("周一"));
        assert_eq!(weekday_cn("2026-12-20").as_deref(), Some("周日"));
    }

    #[test]
    fn create_from_template_writes_rendered_file_and_returns_rel() {
        let vault = tmp_dir("create-vault");
        let app_dir = tmp_dir("create-app");
        let date = today();
        let rel = create_from_template(&vault, &app_dir, "lesson", Some("复盘登录"), None).unwrap();
        assert_eq!(rel, format!("lesson-{date}-复盘登录.md"));
        let path = vault.join(&rel);
        assert!(path.exists());
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("# 复盘登录"));
        assert!(content.contains(&date));
        assert!(!content.contains("{{"));
        assert_eq!(parse_kind(&content), "lesson");

        // 默认 title 为模板名：<name>-<date>.md
        let rel2 = create_from_template(&vault, &app_dir, "report", None, None).unwrap();
        assert_eq!(rel2, format!("report-{date}.md"));
        let content2 = fs::read_to_string(vault.join(&rel2)).unwrap();
        assert!(content2.contains("# report"));
    }

    #[test]
    fn create_from_template_rejects_traversal_and_creates_parents() {
        let vault = tmp_dir("traversal-vault");
        let app_dir = tmp_dir("traversal-app");
        for bad in ["/etc/evil.md", "../outside.md", "sub/../../x.md", ""] {
            assert!(
                create_from_template(&vault, &app_dir, "report", None, Some(bad)).is_err(),
                "reject {bad:?}"
            );
        }
        // 合法子目录：自动建父目录
        let rel = create_from_template(&vault, &app_dir, "report", Some("标题"), Some("a/b/c.md")).unwrap();
        assert_eq!(rel, "a/b/c.md");
        assert!(vault.join("a/b/c.md").exists());
    }

    #[test]
    fn create_from_template_overwrites_existing() {
        let vault = tmp_dir("overwrite-vault");
        let app_dir = tmp_dir("overwrite-app");
        let rel1 = create_from_template(&vault, &app_dir, "report", Some("A"), None).unwrap();
        let rel2 = create_from_template(&vault, &app_dir, "report", Some("A"), None).unwrap();
        assert_eq!(rel1, rel2);
        let content = fs::read_to_string(vault.join(&rel1)).unwrap();
        assert!(content.contains("# A"));
        // 第二次写入会覆盖
        let rel3 = create_from_template(&vault, &app_dir, "report", Some("B"), Some(&rel1)).unwrap();
        assert_eq!(rel3, rel1);
        let content = fs::read_to_string(vault.join(&rel1)).unwrap();
        assert!(content.contains("# B"));
        assert!(!content.contains("# A"));
    }

    #[test]
    fn cli_list_json_parses() {
        let vault = tmp_dir("cli-vault");
        let app_dir = tmp_dir("cli-app");
        let (code, out) = run_cli(
            ["list", "--json", "--vault", vault.to_str().unwrap()],
            &app_dir,
        );
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).expect("list --json must be valid JSON");
        let arr = value.as_array().expect("list --json should be a JSON array");
        assert_eq!(arr.len(), 9);
        for item in arr {
            assert!(item["name"].is_string());
            assert!(item["kind"].is_string());
            assert!(item["source"].is_string());
            assert!(matches!(
                item["source"].as_str().unwrap(),
                "vault" | "plugin" | "builtin"
            ));
        }
    }

    #[test]
    fn cli_show_and_new() {
        let vault = tmp_dir("cli2-vault");
        let app_dir = tmp_dir("cli2-app");
        let date = today();
        let (code, out) = run_cli(["show", "report", "--vault", vault.to_str().unwrap()], &app_dir);
        assert_eq!(code, 0);
        assert!(out.contains("kind: report"));
        assert!(out.contains("report"));

        let (code, out) = run_cli(
            ["new", "lesson", "--title", "复盘登录", "--out", "notes/lt.md", "--vault", vault.to_str().unwrap()],
            &app_dir,
        );
        assert_eq!(code, 0);
        assert!(out.contains("created: notes/lt.md"));
        let content = fs::read_to_string(vault.join("notes/lt.md")).unwrap();
        assert!(content.contains("# 复盘登录"));
        assert!(content.contains(&date));
        assert_eq!(parse_kind(&content), "lesson");
    }

    #[test]
    fn cli_new_rejects_bad_out_and_missing_name() {
        let vault = tmp_dir("cli3-vault");
        let app_dir = tmp_dir("cli3-app");
        let (code, _out) = run_cli(
            ["new", "report", "--out", "../evil.md", "--vault", vault.to_str().unwrap()],
            &app_dir,
        );
        assert_ne!(code, 0);
        let (code, _out) = run_cli(["new", "report", "--out", "/abs/evil.md", "--vault", vault.to_str().unwrap()], &app_dir);
        assert_ne!(code, 0);
        let (code, _out) = run_cli(["new"], &app_dir);
        assert_eq!(code, 2);
    }

    #[test]
    fn cli_parameter_errors_are_json_with_json_flag() {
        let vault = tmp_dir("cli-errors-vault");
        let app_dir = tmp_dir("cli-errors-app");
        let vault = vault.to_str().unwrap();

        // show 缺 name。
        let (code, out) = run_cli(["show", "--json", "--vault", vault], &app_dir);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).expect("show error must be JSON");
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("show"));

        // new 缺 name。
        let (code, out) = run_cli(["new", "--json"], &app_dir);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).expect("new error must be JSON");
        assert_eq!(value["ok"], false);

        // new 非法输出路径。
        let (code, out) = run_cli(["new", "report", "--out", "../evil.md", "--json", "--vault", vault], &app_dir);
        assert_ne!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).expect("create error must be JSON");
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("创建失败"));

        // list 未知参数。
        let (code, out) = run_cli(["list", "--bogus", "--json", "--vault", vault], &app_dir);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).expect("list error must be JSON");
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("--bogus"));

        // 未知子命令。
        let (code, out) = run_cli(["frobnicate", "--json"], &app_dir);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).expect("unknown subcommand must be JSON");
        assert_eq!(value["ok"], false);

        // 缺少 --vault 的值（即使后面跟着 --json）。
        let (code, out) = run_cli(["list", "--vault", "--json"], &app_dir);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).expect("vault error must be JSON");
        assert_eq!(value["ok"], false);
    }

    #[test]
    fn cli_help_and_version() {
        let app_dir = tmp_dir("cli4-app");
        let (code, out) = run_cli(["--help"], &app_dir);
        assert_eq!(code, 0);
        assert!(out.contains("list"));
        assert!(out.contains("show"));
        assert!(out.contains("new"));
        let (code, out) = run_cli(["--version"], &app_dir);
        assert_eq!(code, 0);
        assert!(out.contains("RuneNote"));
        let (code, _out) = run_cli(["frobnicate"], &app_dir);
        assert_eq!(code, 2);
    }
}
