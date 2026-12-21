//! `runenote setup` / `runenote doctor`：AI 优先的仓库级接入（v0.5.1）。
//!
//! - `setup` 复用 [`crate::init::init_at`] 准备 vault 与应用目录，再把 AI / Hub 配置写进
//!   `config.json`（幂等、可 `--dry-run`、可 `--json`），写前备份原文件。
//! - `doctor` 只读体检（`--json`），回答「装好了没有」，带退出码。
//!
//! 两者都不发网络请求、不打印 key/token 明文；key/token 只从环境变量读入。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::init;
use crate::state;

/// `setup` 的可读输出。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SetupReport {
    ok: bool,
    app_dir: String,
    vault: String,
    config_path: String,
    backup: Option<String>,
    dry_run: bool,
    created_config: bool,
    changed: Vec<String>,
    ai: SetupAi,
    sync: SetupSync,
    onboarding_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SetupAi {
    base_url: String,
    model: String,
    key_configured: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SetupSync {
    hub_url: String,
    token_configured: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct DoctorReport {
    ok: bool,
    version: String,
    app_dir: String,
    config_path: String,
    config_exists: bool,
    vault: String,
    vault_exists: bool,
    note_count: u64,
    templates_dir: bool,
    ai_chat_ready: bool,
    sync_configured: bool,
    sync_token_configured: bool,
    onboarding_done: bool,
    issues: Vec<DoctorIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct DoctorIssue {
    level: &'static str,
    code: &'static str,
    message: String,
}

/// 一次目录扫描最多计多少篇笔记；超过就停下并报 warning（防止误指到超大目录）。
const NOTE_COUNT_CAP: u64 = 20_000;

fn setup_help() -> String {
    format!(
        "用法：runenote setup [--vault <path>] [--ai-base-url <url>] [--ai-model <model>]\n\
                 [--ai-key-env <ENV>] [--hub-url <url>] [--hub-token-env <ENV>]\n\
                 [--dry-run] [--json] [--force] [--help]\n\n\
一次性准备 vault、应用目录与 AI/同步配置（幂等、可静默；不发网络请求）：\n\
  - 复用 init：创建 vault、vault/templates/、欢迎笔记与默认 config.json\n\
  - 把 AI / Hub 配置写进 config.json 并设置 onboarding_done = true\n\
  - 写前把已有 config.json 备份为 config.json.bak-<时间戳>\n\
  - 已有非空值默认保留；--force 才覆盖\n\n\
选项：\n\
  --vault <path>         vault 目录（优先于 RUNENOTE_VAULT，默认 {}）\n\
  --ai-base-url <url>    AI 接口地址（如 http://127.0.0.1:3435/v1）\n\
  --ai-model <model>     AI 模型名\n\
  --ai-key-env <ENV>     从环境变量 ENV 读取 API key（不打印、不落日志）\n\
  --hub-url <url>        Hub 同步地址（只写配置，不联网）\n\
  --hub-token-env <ENV>  从环境变量 ENV 读取 Hub token\n\
  --dry-run              只计算将要做的事，不创建/不写文件\n\
  --json                 输出机器可读 JSON（失败时为 {{\"ok\":false,\"error\":\"...\"}}）\n\
  --force                覆盖已有非空配置值\n\
  -h, --help             显示本帮助\n",
        state::default_vault_path().display()
    )
}

fn doctor_help() -> String {
    "用法：runenote doctor [--vault <path>] [--json] [--help]\n\n\
只读体检：检查应用目录、config.json、vault、模板目录、AI 对话与同步是否就绪。\n\
不写任何文件、不发网络请求、不打印 key/token。\n\n\
选项：\n\
  --vault <path>  检查指定 vault（优先于 RUNENOTE_VAULT / config.json 的 vault_path）\n\
  --json          输出机器可读 JSON\n\
  -h, --help      显示本帮助\n\n\
退出码：0 = 无 error；1 = 有 error；2 = 参数错误\n"
        .to_string()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct SetupOptions {
    vault: Option<PathBuf>,
    ai_base_url: Option<String>,
    ai_model: Option<String>,
    ai_key_env: Option<String>,
    hub_url: Option<String>,
    hub_token_env: Option<String>,
    dry_run: bool,
    json: bool,
    force: bool,
    help: bool,
}

fn parse_setup_args(args: &[String]) -> Result<SetupOptions, String> {
    let mut options = SetupOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--dry-run" {
            options.dry_run = true;
        } else if arg == "--json" {
            options.json = true;
        } else if arg == "--force" {
            options.force = true;
        } else if arg == "--help" || arg == "-h" {
            options.help = true;
        } else if arg == "--vault" {
            options.vault = Some(PathBuf::from(take_value(args, &mut i, "--vault")?));
        } else if arg == "--ai-base-url" {
            options.ai_base_url = Some(take_value(args, &mut i, "--ai-base-url")?);
        } else if arg == "--ai-model" {
            options.ai_model = Some(take_value(args, &mut i, "--ai-model")?);
        } else if arg == "--ai-key-env" {
            options.ai_key_env = Some(take_value(args, &mut i, "--ai-key-env")?);
        } else if arg == "--hub-url" {
            options.hub_url = Some(take_value(args, &mut i, "--hub-url")?);
        } else if arg == "--hub-token-env" {
            options.hub_token_env = Some(take_value(args, &mut i, "--hub-token-env")?);
        } else if let Some((flag, value)) = arg.split_once('=') {
            if value.trim().is_empty() {
                return Err(format!("{flag} 需要一个值"));
            }
            match flag {
                "--vault" => options.vault = Some(PathBuf::from(value)),
                "--ai-base-url" => options.ai_base_url = Some(value.to_string()),
                "--ai-model" => options.ai_model = Some(value.to_string()),
                "--ai-key-env" => options.ai_key_env = Some(value.to_string()),
                "--hub-url" => options.hub_url = Some(value.to_string()),
                "--hub-token-env" => options.hub_token_env = Some(value.to_string()),
                _ => return Err(format!("未知参数: {arg}")),
            }
        } else {
            return Err(format!("未知参数: {arg}"));
        }
        i += 1;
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

/// `--vault` > `RUNENOTE_VAULT`（非空）> 默认 vault。
fn resolve_vault(cli_vault: Option<PathBuf>, env_vault: Option<String>) -> PathBuf {
    cli_vault
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            env_vault
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(state::default_vault_path)
}

/// 只读加载配置：直接读 `config.json`，不触发权限收紧或日志写入（doctor / dry-run 用）。
fn load_config_readonly(app_dir: &Path) -> (bool, Option<state::Config>) {
    let path = state::config_path(app_dir);
    match fs::read_to_string(&path) {
        Ok(text) => (path.is_file(), serde_json::from_str::<state::Config>(&text).ok()),
        Err(_) => (path.is_file(), None),
    }
}

fn write_error(out: &mut dyn Write, json: bool, code: i32, message: &str) -> i32 {
    if json {
        let value = serde_json::json!({ "ok": false, "error": message });
        let _ = writeln!(out, "{value}");
    } else {
        let _ = writeln!(out, "错误: {message}");
    }
    code
}

fn emit_json<T: Serialize>(out: &mut dyn Write, value: &T, fallback_code: i32) -> i32 {
    match serde_json::to_string_pretty(value) {
        Ok(text) => {
            let _ = writeln!(out, "{text}");
            0
        }
        Err(error) => write_error(out, true, fallback_code, &format!("序列化失败: {error}")),
    }
}

/// 把参数里的配置写进 `cfg`，返回实际改变的字段名。
fn apply_updates(
    cfg: &mut state::Config,
    options: &SetupOptions,
    key: Option<&str>,
    token: Option<&str>,
    vault: &Path,
) -> Vec<String> {
    let mut changed = Vec::new();
    let force = options.force;
    // 默认配置里的占位值（OpenAI 地址 / 默认模型）不算「用户已配置」，可以被 setup 改写；
    // 真正非空的用户值只有 --force 才覆盖。
    let defaults = state::Config::default();
    let should_set = |value: &str, default: &str| force || value.trim().is_empty() || value == default;

    let vault_str = vault.display().to_string();
    match cfg.vault_path.as_deref() {
        Some(existing) if !existing.trim().is_empty() => {
            if force && options.vault.is_some() && existing != vault_str {
                cfg.vault_path = Some(vault_str);
                changed.push("vault_path".to_string());
            }
        }
        _ => {
            cfg.vault_path = Some(vault_str);
            changed.push("vault_path".to_string());
        }
    }

    if let Some(value) = options.ai_base_url.as_deref() {
        if should_set(&cfg.ai.base_url, &defaults.ai.base_url) && cfg.ai.base_url != value {
            cfg.ai.base_url = value.to_string();
            changed.push("ai.base_url".to_string());
        }
    }
    if let Some(value) = options.ai_model.as_deref() {
        if should_set(&cfg.ai.model, &defaults.ai.model) && cfg.ai.model != value {
            cfg.ai.model = value.to_string();
            changed.push("ai.model".to_string());
        }
    }
    if let Some(value) = key {
        if should_set(&cfg.ai.api_key, &defaults.ai.api_key) && cfg.ai.api_key != value {
            cfg.ai.api_key = value.to_string();
            changed.push("ai.api_key".to_string());
        }
    }
    if let Some(value) = options.hub_url.as_deref() {
        if should_set(&cfg.sync.hub_url, &defaults.sync.hub_url) && cfg.sync.hub_url != value {
            cfg.sync.hub_url = value.to_string();
            changed.push("sync.hub_url".to_string());
        }
    }
    if let Some(value) = token {
        if should_set(&cfg.sync.hub_token, &defaults.sync.hub_token) && cfg.sync.hub_token != value {
            cfg.sync.hub_token = value.to_string();
            changed.push("sync.hub_token".to_string());
        }
    }
    if !cfg.onboarding_done {
        cfg.onboarding_done = true;
        changed.push("onboarding_done".to_string());
    }
    changed
}

fn setup_summary(cfg: &state::Config) -> (SetupAi, SetupSync) {
    (
        SetupAi {
            base_url: cfg.ai.base_url.clone(),
            model: cfg.ai.model.clone(),
            key_configured: !cfg.ai.api_key.trim().is_empty(),
        },
        SetupSync {
            hub_url: cfg.sync.hub_url.clone(),
            token_configured: !cfg.sync.hub_token.trim().is_empty(),
        },
    )
}

fn backup_config(config_path: &Path) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut candidate = config_path.with_file_name(format!("config.json.bak-{stamp}"));
    let mut n = 1;
    while candidate.exists() {
        candidate = config_path.with_file_name(format!("config.json.bak-{stamp}-{n}"));
        n += 1;
    }
    fs::copy(config_path, &candidate)
        .map_err(|e| format!("无法备份 {}: {e}", config_path.display()))?;
    Ok(candidate)
}

/// `setup` 的实现（可注入 env 读取器与输出，便于测试）。
fn setup_cli_with(
    args: &[String],
    app_dir: &Path,
    getenv: &dyn Fn(&str) -> Option<String>,
    out: &mut dyn Write,
) -> i32 {
    let json = args.iter().any(|arg| arg == "--json");
    let options = match parse_setup_args(args) {
        Ok(options) => options,
        Err(error) => return write_error(out, json, 2, &error),
    };
    if options.help {
        let _ = writeln!(out, "{}", setup_help());
        return 0;
    }

    let vault = resolve_vault(options.vault.clone(), getenv("RUNENOTE_VAULT"));
    let key = match options.ai_key_env.as_deref() {
        Some(name) => match getenv(name) {
            Some(value) if !value.trim().is_empty() => Some(value),
            _ => {
                return write_error(
                    out,
                    options.json,
                    2,
                    &format!("环境变量 {name} 未设置或为空（--ai-key-env）"),
                );
            }
        },
        None => None,
    };
    let token = match options.hub_token_env.as_deref() {
        Some(name) => match getenv(name) {
            Some(value) if !value.trim().is_empty() => Some(value),
            _ => {
                return write_error(
                    out,
                    options.json,
                    2,
                    &format!("环境变量 {name} 未设置或为空（--hub-token-env）"),
                );
            }
        },
        None => None,
    };

    let config_path = state::config_path(app_dir);
    let backup: Option<PathBuf>;

    let (created_config, mut cfg) = if options.dry_run {
        let (exists, parsed) = load_config_readonly(app_dir);
        ( !exists, parsed.unwrap_or_default())
    } else {
        let init_report = match init::init_at(&vault, app_dir) {
            Ok(report) => report,
            Err(error) => return write_error(out, options.json, 1, &error),
        };
        (init_report.created_config, state::load_config(app_dir))
    };

    let changed = apply_updates(&mut cfg, &options, key.as_deref(), token.as_deref(), &vault);

    if options.dry_run || changed.is_empty() {
        backup = None;
    } else {
        // 写前备份原文件；刚由 init 创建出来的 config 没有「原内容」可备份。
        backup = if created_config {
            None
        } else {
            match backup_config(&config_path) {
                Ok(path) => Some(path),
                Err(error) => return write_error(out, options.json, 1, &error),
            }
        };
        if let Err(error) = state::save_config(app_dir, &cfg) {
            return write_error(out, options.json, 1, &error);
        }
    }

    let (ai, sync) = setup_summary(&cfg);
    let report = SetupReport {
        ok: true,
        app_dir: app_dir.display().to_string(),
        vault: vault.display().to_string(),
        config_path: config_path.display().to_string(),
        backup: backup.map(|path| path.display().to_string()),
        dry_run: options.dry_run,
        created_config,
        changed,
        ai,
        sync,
        onboarding_done: cfg.onboarding_done,
    };

    if options.json {
        emit_json(out, &report, 1)
    } else {
        let _ = writeln!(
            out,
            "{}RuneNote setup",
            if report.dry_run { "[dry-run] " } else { "" }
        );
        let _ = writeln!(out, "  vault:       {}", report.vault);
        let _ = writeln!(out, "  app_dir:     {}", report.app_dir);
        let _ = writeln!(
            out,
            "  config:      {}{}",
            report.config_path,
            if report.created_config { "（新建）" } else { "" }
        );
        if let Some(backup) = &report.backup {
            let _ = writeln!(out, "  backup:      {backup}");
        }
        let _ = writeln!(
            out,
            "  AI:          {} / {} / key={}",
            if report.ai.base_url.is_empty() { "（未设置）" } else { report.ai.base_url.as_str() },
            if report.ai.model.is_empty() { "（未设置）" } else { report.ai.model.as_str() },
            if report.ai.key_configured { "已配置" } else { "未配置" }
        );
        let _ = writeln!(
            out,
            "  Hub:         {} / token={}",
            if report.sync.hub_url.is_empty() { "（未设置）" } else { report.sync.hub_url.as_str() },
            if report.sync.token_configured { "已配置" } else { "未配置" }
        );
        let _ = writeln!(
            out,
            "  changed:     {}",
            if report.changed.is_empty() { "（无，已是目标状态）".to_string() } else { report.changed.join(", ") }
        );
        let _ = writeln!(out, "  onboarding:  {}", if report.onboarding_done { "完成（不再弹引导）" } else { "未完成" });
        if report.dry_run {
            let _ = writeln!(out, "\n（--dry-run：没有创建或修改任何文件）");
        } else {
            let _ = writeln!(out, "\n下一步：runenote doctor --json  # 体检；runenote --vault {}  # 打开 GUI", report.vault);
        }
        0
    }
}

/// CLI 入口：`runenote setup …`。
pub fn setup_cli(args: &[String], app_dir: &Path) -> i32 {
    setup_cli_with(args, app_dir, &|name: &str| std::env::var(name).ok(), &mut std::io::stdout())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DoctorOptions {
    vault: Option<PathBuf>,
    json: bool,
    help: bool,
}

fn parse_doctor_args(args: &[String]) -> Result<DoctorOptions, String> {
    let mut options = DoctorOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--json" {
            options.json = true;
        } else if arg == "--help" || arg == "-h" {
            options.help = true;
        } else if arg == "--vault" {
            options.vault = Some(PathBuf::from(take_value(args, &mut i, "--vault")?));
        } else if let Some(value) = arg.strip_prefix("--vault=") {
            if value.trim().is_empty() {
                return Err("--vault 需要一个路径".to_string());
            }
            options.vault = Some(PathBuf::from(value));
        } else {
            return Err(format!("未知参数: {arg}"));
        }
        i += 1;
    }
    Ok(options)
}

/// 只读统计 vault 里的 `.md`（跳过 `.runenote` / `.git` 等隐藏目录），带上限保护。
fn count_notes(root: &Path, cap: u64) -> (u64, bool) {
    let mut stack = vec![root.to_path_buf()];
    let mut count = 0u64;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() && name.ends_with(".md") {
                count += 1;
                if count >= cap {
                    return (count, true);
                }
            }
        }
    }
    (count, false)
}

fn doctor_cli_with(
    args: &[String],
    app_dir: &Path,
    getenv: &dyn Fn(&str) -> Option<String>,
    out: &mut dyn Write,
) -> i32 {
    let json = args.iter().any(|arg| arg == "--json");
    let options = match parse_doctor_args(args) {
        Ok(options) => options,
        Err(error) => return write_error(out, json, 2, &error),
    };
    if options.help {
        let _ = writeln!(out, "{}", doctor_help());
        return 0;
    }

    let config_path = state::config_path(app_dir);
    let config_exists = config_path.is_file();
    let (_, parsed) = load_config_readonly(app_dir);
    let config_parsed = parsed.is_some();
    let cfg = parsed.unwrap_or_default();

    let vault = options
        .vault
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            getenv("RUNENOTE_VAULT")
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            cfg.vault_path
                .clone()
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(state::default_vault_path);
    let vault_exists = vault.is_dir();
    let templates_dir = vault.join("templates").is_dir();
    let (note_count, note_count_capped) = if vault_exists {
        count_notes(&vault, NOTE_COUNT_CAP)
    } else {
        (0, false)
    };

    // 「就绪」= base_url + model 有效，且要么有 key、要么不是 OpenAI 默认占位地址
    // （本地网关可以免 key；默认占位地址没 key 时不算就绪）。
    let chat = cfg.ai.to_module().role(crate::ai_config::AiRole::Chat);
    let ai_chat_ready = chat.is_enabled()
        && (!chat.api_key().is_empty()
            || chat.base_url() != crate::ai_config::DEFAULT_BASE_URL);
    let sync_configured = !cfg.sync.hub_url.trim().is_empty();
    let sync_token_configured = !cfg.sync.hub_token.trim().is_empty()
        || getenv("RUNENOTE_HUB_TOKEN").is_some_and(|value| !value.trim().is_empty());

    let mut issues: Vec<DoctorIssue> = Vec::new();
    let mut push = |level: &'static str, code: &'static str, message: String| {
        issues.push(DoctorIssue { level, code, message });
    };
    if !config_exists {
        push(
            "warning",
            "config_missing",
            "config.json 不存在：先运行 runenote setup".to_string(),
        );
    } else if !config_parsed {
        push(
            "warning",
            "config_unreadable",
            "config.json 无法解析：检查 JSON 或重新运行 runenote setup".to_string(),
        );
    }
    if !vault_exists {
        push(
            "error",
            "vault_missing",
            format!("vault 不存在：{}", vault.display()),
        );
    } else if !templates_dir {
        push(
            "warning",
            "templates_missing",
            "vault/templates/ 不存在：运行 runenote setup 补齐".to_string(),
        );
    }
    if !ai_chat_ready {
        push(
            "warning",
            "ai_not_ready",
            "AI 对话未就绪：base_url 或 model 为空（runenote setup --ai-base-url … --ai-model …）"
                .to_string(),
        );
    }
    if !sync_configured {
        push("warning", "sync_not_configured", "未配置 Hub 同步（可选）".to_string());
    } else if !sync_token_configured {
        push(
            "warning",
            "sync_token_missing",
            "已配置 Hub 地址但没有 token（可选）".to_string(),
        );
    }
    if !cfg.onboarding_done {
        push(
            "warning",
            "onboarding_pending",
            "首次引导未完成：runenote setup 或打开 GUI 跳过".to_string(),
        );
    }
    if note_count_capped {
        push(
            "warning",
            "note_count_capped",
            format!("笔记超过 {} 篇，计数已截断", NOTE_COUNT_CAP),
        );
    }

    let ok = !issues.iter().any(|issue| issue.level == "error");
    let report = DoctorReport {
        ok,
        version: state::APP_VERSION.to_string(),
        app_dir: app_dir.display().to_string(),
        config_path: config_path.display().to_string(),
        config_exists,
        vault: vault.display().to_string(),
        vault_exists,
        note_count,
        templates_dir,
        ai_chat_ready,
        sync_configured,
        sync_token_configured,
        onboarding_done: cfg.onboarding_done,
        issues,
    };

    if options.json {
        emit_json(out, &report, 1);
    } else {
        let _ = writeln!(out, "RuneNote {} 体检", report.version);
        let _ = writeln!(out, "  app_dir:       {}", report.app_dir);
        let _ = writeln!(
            out,
            "  config:        {} ({})",
            report.config_path,
            if report.config_exists { "存在" } else { "缺失" }
        );
        let _ = writeln!(
            out,
            "  vault:         {} ({}, {} 篇 .md)",
            report.vault,
            if report.vault_exists { "存在" } else { "缺失" },
            report.note_count
        );
        let _ = writeln!(out, "  templates:     {}", if report.templates_dir { "存在" } else { "缺失" });
        let _ = writeln!(out, "  AI 对话:       {}", if report.ai_chat_ready { "就绪" } else { "未就绪" });
        let _ = writeln!(
            out,
            "  Hub 同步:      {}（token {}）",
            if report.sync_configured { "已配置" } else { "未配置" },
            if report.sync_token_configured { "已配置" } else { "未配置" }
        );
        let _ = writeln!(out, "  引导完成:      {}", report.onboarding_done);
        if report.issues.is_empty() {
            let _ = writeln!(out, "\n没有发现问题。");
        } else {
            let _ = writeln!(out, "\n问题：");
            for issue in &report.issues {
                let _ = writeln!(out, "  [{}] {}: {}", issue.level, issue.code, issue.message);
            }
        }
        let _ = writeln!(out, "\n结论：{}", if report.ok { "OK" } else { "有 error，需要处理" });
    }
    if ok { 0 } else { 1 }
}

/// CLI 入口：`runenote doctor …`。
pub fn doctor_cli(args: &[String], app_dir: &Path) -> i32 {
    doctor_cli_with(args, app_dir, &|name: &str| std::env::var(name).ok(), &mut std::io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "runenote-bootstrap-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    fn run_setup(args: &[&str], app_dir: &Path, pairs: &[(&str, &str)]) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let mut buf: Vec<u8> = Vec::new();
        let code = setup_cli_with(&args, app_dir, &env(pairs), &mut buf);
        (code, String::from_utf8_lossy(&buf).to_string())
    }

    fn run_doctor(args: &[&str], app_dir: &Path, pairs: &[(&str, &str)]) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let mut buf: Vec<u8> = Vec::new();
        let code = doctor_cli_with(&args, app_dir, &env(pairs), &mut buf);
        (code, String::from_utf8_lossy(&buf).to_string())
    }

    #[test]
    fn setup_dry_run_creates_nothing() {
        let vault = tmp("dry-vault");
        let app_dir = tmp("dry-app");
        let (code, out) = run_setup(
            &["--vault", vault.to_str().unwrap(), "--ai-model", "m", "--json", "--dry-run"],
            &app_dir,
            &[],
        );
        assert_eq!(code, 0, "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["created_config"], true);
        assert!(value["changed"].as_array().unwrap().contains(&serde_json::json!("ai.model")));
        assert!(!vault.exists(), "dry-run must not create the vault");
        assert!(!app_dir.exists(), "dry-run must not create the app dir");
    }

    #[test]
    fn setup_first_run_writes_and_second_run_is_idempotent() {
        let vault = tmp("first-vault");
        let app_dir = tmp("first-app");
        let args = [
            "--vault", vault.to_str().unwrap(), "--ai-base-url", "http://127.0.0.1:3435/v1",
            "--ai-model", "gemini-2.5-flash-lite", "--json",
        ];
        let (code, out) = run_setup(&args, &app_dir, &[]);
        assert_eq!(code, 0, "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["created_config"], true);
        assert_eq!(value["backup"], serde_json::Value::Null);
        assert_eq!(value["ai"]["base_url"], "http://127.0.0.1:3435/v1");
        assert_eq!(value["ai"]["model"], "gemini-2.5-flash-lite");
        assert_eq!(value["onboarding_done"], true);
        assert!(vault.join("欢迎.md").is_file(), "init's welcome note is created");
        assert!(vault.join("templates").is_dir());

        let cfg = state::load_config(&app_dir);
        assert_eq!(cfg.vault_path.as_deref(), Some(vault.to_str().unwrap()));
        assert!(cfg.onboarding_done);

        // 第二次：同样的参数，没有变化，也不产生备份。
        let (code, out) = run_setup(&args, &app_dir, &[]);
        assert_eq!(code, 0, "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["created_config"], false);
        assert_eq!(value["changed"], serde_json::json!([]));
        assert_eq!(value["backup"], serde_json::Value::Null);
        let backups = fs::read_dir(&app_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("config.json.bak-"))
            .count();
        assert_eq!(backups, 0, "no-op setup must not create backups");
    }

    #[test]
    fn setup_preserves_existing_values_until_forced_and_backs_up() {
        let vault = tmp("keep-vault");
        let app_dir = tmp("keep-app");
        run_setup(&["--vault", vault.to_str().unwrap(), "--json"], &app_dir, &[]);
        let config_path = state::config_path(&app_dir);
        let mut cfg = state::load_config(&app_dir);
        cfg.ai.base_url = "http://old.example/v1".to_string();
        cfg.ai.model = "old-model".to_string();
        state::save_config(&app_dir, &cfg).unwrap();
        let before = fs::read_to_string(&config_path).unwrap();

        // 新参数默认不覆盖已有非空值。
        let (code, out) = run_setup(
            &["--vault", vault.to_str().unwrap(), "--ai-model", "new-model", "--json"],
            &app_dir,
            &[],
        );
        assert_eq!(code, 0, "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["backup"], serde_json::Value::Null);
        assert_eq!(state::load_config(&app_dir).ai.model, "old-model");

        // --force 才覆盖，并且写前备份了原内容。
        let (code, out) = run_setup(
            &["--vault", vault.to_str().unwrap(), "--ai-model", "new-model", "--force", "--json"],
            &app_dir,
            &[],
        );
        assert_eq!(code, 0, "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let backup = value["backup"].as_str().expect("backup path in JSON");
        assert_eq!(fs::read_to_string(backup).unwrap(), before);
        assert_eq!(state::load_config(&app_dir).ai.model, "new-model");
    }

    #[test]
    fn setup_key_env_reads_env_and_missing_env_writes_nothing() {
        let vault = tmp("key-vault");
        let app_dir = tmp("key-app");

        let (code, out) = run_setup(
            &["--vault", vault.to_str().unwrap(), "--ai-key-env", "MISSING_KEY", "--json"],
            &app_dir,
            &[],
        );
        assert_ne!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("MISSING_KEY"));
        assert!(!app_dir.exists(), "a missing key env must not write anything");
        assert!(!vault.exists(), "a missing key env must not initialise the vault");

        let (code, out) = run_setup(
            &["--vault", vault.to_str().unwrap(), "--ai-key-env", "MY_KEY", "--json"],
            &app_dir,
            &[("MY_KEY", "sk-test-secret-value")],
        );
        assert_eq!(code, 0, "{out}");
        assert!(!out.contains("sk-test-secret-value"), "key leaked: {out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ai"]["key_configured"], true);
        assert_eq!(state::load_config(&app_dir).ai.api_key, "sk-test-secret-value");
    }

    #[test]
    fn setup_json_never_contains_token_plaintext() {
        let vault = tmp("token-vault");
        let app_dir = tmp("token-app");
        let (code, out) = run_setup(
            &[
                "--vault", vault.to_str().unwrap(), "--hub-url", "http://127.0.0.1:8787",
                "--hub-token-env", "HUB_TOKEN", "--json",
            ],
            &app_dir,
            &[("HUB_TOKEN", "hub-secret-token")],
        );
        assert_eq!(code, 0, "{out}");
        assert!(!out.contains("hub-secret-token"), "token leaked: {out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["sync"]["hub_url"], "http://127.0.0.1:8787");
        assert_eq!(value["sync"]["token_configured"], true);
        assert_eq!(state::load_config(&app_dir).sync.hub_token, "hub-secret-token");
    }

    #[test]
    fn doctor_reports_shape_and_exit_codes() {
        let app_dir = tmp("doctor-app");
        fs::create_dir_all(&app_dir).unwrap();
        let missing_vault = app_dir.join("no-vault");
        let (code, out) = run_doctor(
            &["--vault", missing_vault.to_str().unwrap(), "--json"],
            &app_dir,
            &[],
        );
        assert_eq!(code, 1, "missing vault is an error: {out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        for field in [
            "ok", "version", "app_dir", "config_path", "config_exists", "vault", "vault_exists",
            "note_count", "templates_dir", "ai_chat_ready", "sync_configured", "onboarding_done",
            "issues",
        ] {
            assert!(value.get(field).is_some(), "missing field {field}: {out}");
        }
        assert_eq!(value["ok"], false);
        assert_eq!(value["vault_exists"], false);
        let codes: Vec<&str> = value["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["code"].as_str().unwrap())
            .collect();
        assert!(codes.contains(&"vault_missing"));
        assert!(codes.contains(&"config_missing"));
        assert!(codes.contains(&"ai_not_ready"));

        // 参数错误：退出码 2，仍是合法 JSON。
        let (code, out) = run_doctor(&["--bogus", "--json"], &app_dir, &[]);
        assert_eq!(code, 2);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);
    }

    #[test]
    fn doctor_is_clean_after_setup_and_never_prints_secrets() {
        let vault = tmp("doctor-ok-vault");
        let app_dir = tmp("doctor-ok-app");
        run_setup(
            &[
                "--vault", vault.to_str().unwrap(), "--ai-base-url", "http://127.0.0.1:3435/v1",
                "--ai-model", "m", "--ai-key-env", "MY_KEY", "--hub-url", "http://127.0.0.1:8787",
                "--hub-token-env", "HUB_TOKEN", "--json",
            ],
            &app_dir,
            &[("MY_KEY", "sk-secret-key"), ("HUB_TOKEN", "hub-secret-token")],
        );
        fs::write(vault.join("note.md"), "# hi\n").unwrap();
        fs::create_dir_all(vault.join(".runenote")).unwrap();
        fs::write(vault.join(".runenote/hidden.md"), "hidden\n").unwrap();

        let (code, out) = run_doctor(&["--vault", vault.to_str().unwrap(), "--json"], &app_dir, &[]);
        assert_eq!(code, 0, "configured vault has no errors: {out}");
        assert!(!out.contains("sk-secret-key") && !out.contains("hub-secret-token"), "{out}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["config_exists"], true);
        assert_eq!(value["vault_exists"], true);
        assert_eq!(value["templates_dir"], true);
        assert_eq!(value["ai_chat_ready"], true);
        assert_eq!(value["sync_configured"], true);
        assert_eq!(value["sync_token_configured"], true);
        assert_eq!(value["onboarding_done"], true);
        // 欢迎.md + 使用说明.md + note.md；隐藏目录里的不计。
        assert_eq!(value["note_count"], 3);
    }

    #[test]
    fn help_prints_usage_without_touching_disk() {
        let app_dir = tmp("help-app");
        let (code, out) = run_setup(&["--help"], &app_dir, &[]);
        assert_eq!(code, 0);
        assert!(out.contains("runenote setup"));
        assert!(!app_dir.exists());
        let (code, out) = run_doctor(&["--help"], &app_dir, &[]);
        assert_eq!(code, 0);
        assert!(out.contains("runenote doctor"));
        assert!(!app_dir.exists());
    }
}
