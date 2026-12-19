//! `runenote init`：一次性准备 vault 与应用目录（幂等、不覆盖已有内容、不写密钥）。
//!
//! vault 解析顺序：`--vault` > `RUNENOTE_VAULT` > [`state::default_vault_path`]。
//! `--json` 模式下成功与失败都输出合法 JSON（失败为 `{"ok":false,"error":"..."}`）。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::state;

/// `runenote init --json` 的成功输出。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InitReport {
    pub ok: bool,
    pub vault: String,
    pub app_dir: String,
    pub templates_dir: String,
    pub created_vault: bool,
    pub created_config: bool,
}

/// 初始化 `vault` 与 `app_dir`，返回可序列化的报告。
///
/// - 创建 vault 目录与 `vault/templates/`
/// - 通过 [`state::create_default_vault`] 补齐 `欢迎.md` / `使用说明.md`（已存在则保留）
/// - 创建 app_dir；`config.json` 不存在时写入默认配置（已有配置 round-trip 保留）
/// - 不写任何密钥或真实外部服务配置
pub fn init_at(vault: &Path, app_dir: &Path) -> Result<InitReport, String> {
    let created_vault = !vault.exists();
    fs::create_dir_all(vault)
        .map_err(|e| format!("无法创建 vault 目录 {}: {e}", vault.display()))?;
    let templates_dir = vault.join("templates");
    fs::create_dir_all(&templates_dir)
        .map_err(|e| format!("无法创建模板目录 {}: {e}", templates_dir.display()))?;
    state::create_default_vault(vault)
        .map_err(|e| format!("无法初始化欢迎笔记: {e}"))?;

    fs::create_dir_all(app_dir)
        .map_err(|e| format!("无法创建应用目录 {}: {e}", app_dir.display()))?;
    let config_path = state::config_path(app_dir);
    let created_config = !config_path.exists();
    if created_config {
        // load_config 对已有配置做 round-trip，缺省时给默认值；save_config 原子写入且权限 0600。
        let config = state::load_config(app_dir);
        state::save_config(app_dir, &config)
            .map_err(|e| format!("无法写入 {}: {e}", config_path.display()))?;
    }

    Ok(InitReport {
        ok: true,
        vault: vault.display().to_string(),
        app_dir: app_dir.display().to_string(),
        templates_dir: templates_dir.display().to_string(),
        created_vault,
        created_config,
    })
}

fn init_help() -> String {
    format!(
        "用法：runenote init [--vault <path>] [--json]\n\n\
初始化 vault 与应用目录（幂等，不覆盖已有内容，不写密钥）：\n\
  - 创建 vault 与 vault/templates/\n\
  - 补齐 欢迎.md / 使用说明.md（已存在则保留）\n\
  - 创建应用目录；config.json 缺失时写入默认配置\n\n\
选项：\n\
  --vault <path>   指定 vault（优先于 RUNENOTE_VAULT，默认 {}）\n\
  --json           输出机器可读 JSON（失败时为 {{\"ok\":false,\"error\":\"...\"}}）\n\
  -h, --help       显示本帮助\n",
        state::default_vault_path().display()
    )
}

#[derive(Debug, Default, PartialEq, Eq)]
struct InitOptions {
    vault: Option<PathBuf>,
    json: bool,
}

/// 解析 `init` 参数；未知参数与缺失的 `--vault` 值都是错误。
fn parse_args(args: &[String]) -> Result<InitOptions, String> {
    let mut options = InitOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            options.json = true;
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

fn write_error(out: &mut dyn Write, json: bool, code: i32, message: &str) -> i32 {
    if json {
        let value = serde_json::json!({"ok": false, "error": message});
        let _ = writeln!(out, "{value}");
    } else {
        let _ = writeln!(out, "错误: {message}");
    }
    code
}

/// CLI 入口：`runenote init [--vault <path>] [--json] [--help]`。
pub fn cli(args: &[String], app_dir: &Path) -> i32 {
    cli_with_writer(args, app_dir, &mut std::io::stdout())
}

fn cli_with_writer(args: &[String], app_dir: &Path, out: &mut dyn Write) -> i32 {
    let json = args.iter().any(|arg| arg == "--json");
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        let _ = writeln!(out, "{}", init_help());
        return 0;
    }
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => return write_error(out, json, 2, &error),
    };
    let vault = resolve_vault(options.vault, std::env::var("RUNENOTE_VAULT").ok());
    match init_at(&vault, app_dir) {
        Ok(report) => {
            if options.json {
                match serde_json::to_string_pretty(&report) {
                    Ok(text) => {
                        let _ = writeln!(out, "{text}");
                    }
                    Err(error) => return write_error(out, true, 1, &format!("序列化失败: {error}")),
                }
            } else {
                let _ = writeln!(out, "已初始化 RuneNote");
                let _ = writeln!(out, "  vault:       {}", report.vault);
                let _ = writeln!(out, "  templates:   {}", report.templates_dir);
                let _ = writeln!(out, "  应用目录:    {}", report.app_dir);
                let _ = writeln!(
                    out,
                    "  config.json: {}",
                    if report.created_config {
                        "已创建（默认配置）"
                    } else {
                        "已存在，保持原样"
                    }
                );
                let _ = writeln!(out);
                let _ = writeln!(out, "下一步：");
                let _ = writeln!(out, "  runenote --vault {}                       # 打开 GUI", report.vault);
                let _ = writeln!(out, "  runenote --vault {} template list         # 列出模板", report.vault);
            }
            0
        }
        Err(error) => write_error(out, options.json, 1, &error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("runenote-init-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn run_cli(args: &[&str], app_dir: &Path) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let mut buf: Vec<u8> = Vec::new();
        let code = cli_with_writer(&args, app_dir, &mut buf);
        (code, String::from_utf8_lossy(&buf).to_string())
    }

    #[test]
    fn init_creates_vault_templates_config_and_notes_then_is_idempotent() {
        let vault = tmp("vault");
        let app_dir = tmp("app");
        let report = init_at(&vault, &app_dir).unwrap();
        assert!(report.ok);
        assert!(report.created_vault);
        assert!(report.created_config);
        assert!(vault.is_dir());
        assert!(vault.join("templates").is_dir());
        assert!(vault.join("欢迎.md").is_file());
        assert!(vault.join("使用说明.md").is_file());
        assert!(app_dir.is_dir());
        assert!(state::config_path(&app_dir).is_file());

        // 已有笔记/配置不被覆盖：改内容后重复 init 应原样保留。
        fs::write(vault.join("欢迎.md"), "custom welcome\n").unwrap();
        let before = fs::read_to_string(state::config_path(&app_dir)).unwrap();
        let report = init_at(&vault, &app_dir).unwrap();
        assert!(!report.created_vault);
        assert!(!report.created_config);
        assert_eq!(fs::read_to_string(vault.join("欢迎.md")).unwrap(), "custom welcome\n");
        assert_eq!(fs::read_to_string(state::config_path(&app_dir)).unwrap(), before);
    }

    #[test]
    fn init_round_trips_existing_config() {
        let vault = tmp("roundtrip-vault");
        let app_dir = tmp("roundtrip-app");
        let mut config = state::load_config(&app_dir);
        config.theme = state::ThemePref::Dark;
        config.autosave = false;
        config.left_width = 321.0;
        state::save_config(&app_dir, &config).unwrap();

        let report = init_at(&vault, &app_dir).unwrap();
        assert!(!report.created_config);
        assert_eq!(state::load_config(&app_dir), config);
    }

    #[test]
    fn resolve_vault_prefers_cli_then_env_then_default() {
        let cli = PathBuf::from("/tmp/from-cli");
        let env = Some("/tmp/from-env".to_string());
        assert_eq!(resolve_vault(Some(cli.clone()), env.clone()), cli);
        assert_eq!(resolve_vault(None, env), PathBuf::from("/tmp/from-env"));
        assert_eq!(resolve_vault(None, Some("   ".to_string())), state::default_vault_path());
        assert_eq!(resolve_vault(None, None), state::default_vault_path());
    }

    #[test]
    fn cli_json_success_parses_and_reports_paths() {
        let vault = tmp("json-vault");
        let app_dir = tmp("json-app");
        let (code, out) = run_cli(&["--vault", vault.to_str().unwrap(), "--json"], &app_dir);
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).expect("init --json must be valid JSON");
        assert_eq!(value["ok"], true);
        assert_eq!(value["vault"], vault.display().to_string());
        assert_eq!(value["app_dir"], app_dir.display().to_string());
        assert_eq!(value["templates_dir"], vault.join("templates").display().to_string());
        assert_eq!(value["created_vault"], true);
        assert_eq!(value["created_config"], true);

        // 第二次运行：目录已存在，字段为 false，但仍是合法 JSON。
        let (code, out) = run_cli(&["--vault", vault.to_str().unwrap(), "--json"], &app_dir);
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["created_vault"], false);
        assert_eq!(value["created_config"], false);
    }

    #[test]
    fn cli_json_failures_parse_and_exit_nonzero() {
        let app_dir = tmp("json-fail-app");
        // 参数错误：未知参数。
        let (code, out) = run_cli(&["--json", "--bogus"], &app_dir);
        assert_ne!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).expect("error must be valid JSON");
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("--bogus"));

        // 缺少 --vault 的值。
        let (code, out) = run_cli(&["--json", "--vault"], &app_dir);
        assert_ne!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);

        // IO 失败：vault 路径是文件而不是目录。
        fs::create_dir_all(&app_dir).unwrap();
        let file = app_dir.join("not-a-dir");
        fs::write(&file, "x").unwrap();
        let (code, out) = run_cli(&["--json", "--vault", file.to_str().unwrap()], &app_dir);
        assert_ne!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], false);
        assert!(!value["error"].as_str().unwrap().is_empty());
    }

    #[test]
    fn cli_help_prints_usage_without_touching_disk() {
        let app_dir = tmp("help-app");
        let (code, out) = run_cli(&["--help"], &app_dir);
        assert_eq!(code, 0);
        assert!(out.contains("runenote init"));
        assert!(out.contains("--vault"));
        assert!(out.contains("--json"));
        assert!(!app_dir.exists(), "init --help must not create directories");
    }
}
