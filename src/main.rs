#![deny(unsafe_code)]
// Windows GUI subsystem: no console window when launched from Explorer/shortcuts/updater.
// CLI stdout/stderr still works when redirected/piped (CI, scripts, serve > log); an
// interactive terminal needs a pipe/redirect because we deliberately avoid unsafe FFI
// to AttachConsole. Test binaries keep the console subsystem so `cargo test` output works.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod agent_tools;
mod ai;
mod ai_config;
mod ai_confirm;
mod ai_vision;
mod embed;
mod embed_cli;
mod layout;
mod links;
mod views;
mod app;
mod bootstrap;
#[cfg(test)]
mod acceptance_tests;
#[cfg(test)]
mod smoke_tests;
mod v0_4_eval_tests;
mod capture;
mod check;
mod conflicts;
mod daily;
mod git;
mod init;
mod instance;
mod log;
mod hub;
mod mcp;
mod mcp_server;
mod notify;
mod plugins;
mod search;
mod search_index;
mod search_worker;
mod skills;
mod state;
mod sync;
mod templates;
mod theme;
mod update;
mod vault;
mod vault_cache;
mod view;
mod winproc;

fn help_text() -> String {
    format!(
        "RuneNote {ver} — local-first Markdown notes with AI, MCP and skills\n\n\
USAGE:\n  runenote [--vault <path>]\n  runenote sync [--vault <path>] [--json]\n  runenote serve [--bind <addr>] [--data <dir>] [--token <token>]\n  runenote capture [--vault <dir>] [--file <rel>] [--json] [--clipboard] [text...]\n  runenote check-note [--vault <dir>] [--json] [--all | <rel>...]\n  runenote conflicts [--vault <dir>] [--json]\n  runenote ai-config [--json] [--check]\n  runenote layout [--list] [--use <name>] [--json]\n  runenote mcp-serve [--vault <dir>] [--data-dir <dir>] [--access observe|allow-all] [--allow-tool <name>]...\n  runenote embed-index [--status|--dry-run|--apply] [--limit N] [--batch N] [--json] [--vault <path>]\n\n\
OPTIONS:\n  --vault <path>   open a vault directory (created only if it is the default vault)\n  -V, --version    print version and exit\n  -h, --help       print this help and exit\n\n\
SUBCOMMANDS:\n  sync             run one sync now (Hub/S3, no window); see `runenote sync --help`\n  serve            run the sync hub (HTTP + SSE, no window); see `runenote serve --help`\n  capture          quick-capture text (or --clipboard) into a vault note (no window); see `runenote capture --help`\n  check-note       按 kind 检查笔记的 AI-first 协议提示（只提示不阻止，no window）\n  conflicts        只读列出本地同步冲突副本（不删除，no window）；see `runenote conflicts --help`\n  ai-config        查看 / 校验 AI 三槽位（chat / embedding / vision）配置，永不输出 key\n  layout           列出 / 切换布局（app_dir/layouts.json），不打开窗口\n  mcp-serve        以 stdio MCP 服务暴露 8 个 agent 工具（默认只读 observe），不打开窗口\n  embed-index      规划 / 断点续跑地构建本地 embedding 索引（默认只读，--apply 才请求）\n  init             prepare the vault + app dir (idempotent, no secrets); see `runenote init --help`\n  setup            one-shot AI-first setup: init + AI/Hub config, idempotent; see `runenote setup --help`\n  doctor           read-only health check with `--json` and exit codes; see `runenote doctor --help`\n  template         create notes from built-in/plugin/vault templates; see `runenote template --help`\n  plugins          list / validate / add / remove / test / enable / disable / run plugins (see `runenote plugins --help`)\n  publish          publish a note through an enabled publish plugin\n\n\
ENVIRONMENT:\n  RUNENOTE_APP_DIR  app data directory (config.json / mcp.json / skills / bin)\n  RUNENOTE_VAULT    default vault path when --vault is not given\n  RUNENOTE_HUB_TOKEN / RUNENOTE_HUB_DATA  defaults for `runenote serve` and Hub sync\n\n\
DEV:\n  --scene <name> --snap <png>   render a headless scene (debug builds)\n",
        ver = state::APP_VERSION
    )
}

/// True when the first positional argument is a plugin-host subcommand. Global
/// flags such as `--vault <path>` may come before it (`runenote --vault V plugins list`).
fn plugin_cli_requested(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--vault" {
            i += 2;
            continue;
        }
        if arg.starts_with("--vault=") {
            i += 1;
            continue;
        }
        return matches!(arg, "plugins" | "publish");
    }
    false
}

/// True when the first argument is `template` (after [`normalize_global_vault`]).
fn template_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("template")
}

/// True when the first argument is `init` (after [`normalize_global_vault`]).
fn init_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("init")
}

/// True when the first argument is `setup` (after [`normalize_global_vault`]).
fn setup_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("setup")
}

/// True when the first argument is `doctor` (after [`normalize_global_vault`]).
fn doctor_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("doctor")
}

/// True when the first argument is `capture` (after [`normalize_global_vault`]).
fn capture_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("capture")
}

/// True when the first argument is `sync` (after [`normalize_global_vault`]).
fn sync_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("sync")
}

/// True when the first argument is `check-note` (after [`normalize_global_vault`]).
fn check_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("check-note")
}

/// True when the first argument is `conflicts` (after [`normalize_global_vault`]).
fn conflicts_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("conflicts")
}

/// True when the first argument is `ai-config` (after [`normalize_global_vault`]).
fn ai_config_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("ai-config")
}

/// True when the first argument is `layout` (after [`normalize_global_vault`]).
fn layout_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("layout")
}

/// `runenote ai-config [--json|--check]`: the three AI roles (chat / embedding / vision)
/// with their effective base_url / model / source and whether a key is configured.
/// **Never prints a key.** `--check` exits non-zero when the config has an error.
fn ai_config_cli(args: &[String], app_dir: &std::path::Path) -> i32 {
    let check = args.iter().any(|a| a == "--check");
    let ok = state::load_config(app_dir).ai.validate().is_ok();
    if args.iter().any(|a| a == "--json") {
        match ai_config_json(app_dir) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        }
    } else {
        print!("{}", ai_config_text(app_dir));
    }
    if check && !ok { 1 } else { 0 }
}

/// Machine-readable AI role summary for `ai-config --json`. Keys appear only as
/// `{"configured": bool, "len": n}`.
fn ai_config_json(app_dir: &std::path::Path) -> Result<String, String> {
    let cfg = state::load_config(app_dir);
    let report = cfg.ai.validate();
    let payload = serde_json::json!({
        "config": state::config_path(app_dir).display().to_string(),
        "confirm_before_send": cfg.ai.confirm_before_send,
        "roles": cfg.ai.redacted_roles().to_vec(),
        "ok": report.is_ok(),
        "issues": report.issues(),
    });
    serde_json::to_string_pretty(&payload).map_err(|e| format!("无法序列化 AI 配置摘要：{e}"))
}

/// Human-readable AI role summary for `ai-config`. Redacted: no key content.
fn ai_config_text(app_dir: &std::path::Path) -> String {
    let cfg = state::load_config(app_dir);
    let report = cfg.ai.validate();
    let mut out = format!("AI 配置：{}\n", state::config_path(app_dir).display());
    for role in cfg.ai.redacted_roles() {
        let key = if role.api_key.configured {
            format!("已配置（{} 字符）", role.api_key.len)
        } else {
            "未配置".to_string()
        };
        out.push_str(&format!(
            "  {:<9} 模型={} 地址={} 来源=地址:{} / key:{} / 模型:{} key={} {}\n",
            role.role.as_str(),
            if role.model.is_empty() { "（未设置，禁用）" } else { role.model.as_str() },
            if role.base_url.is_empty() { "（未设置）" } else { role.base_url.as_str() },
            role.base_url_source.as_str(),
            role.api_key_source.as_str(),
            role.model_source.as_str(),
            key,
            match role.disabled_reason {
                Some(reason) => format!("[{}]", reason.message()),
                None => String::new(),
            }
        ));
    }
    out.push_str(&format!(
        "发送前确认：{}（应用前 diff 确认始终开启）\n",
        if cfg.ai.confirm_before_send { "开" } else { "关" }
    ));
    if !report.is_empty() {
        out.push_str(&format!("{report}\n"));
    }
    out
}

/// `runenote layout [--list|--use NAME|--json]`: list the layouts in `app_dir/layouts.json`
/// (creating nothing), switch the active one, or dump the effective layout as JSON.
fn layout_cli(args: &[String], app_dir: &std::path::Path) -> i32 {
    let mut config = layout::LayoutConfig::load(app_dir);
    if let Some(pos) = args.iter().position(|a| a == "--use") {
        let Some(name) = args.get(pos + 1).map(String::as_str).map(str::trim) else {
            eprintln!("--use 需要一个布局名：{}", layout_names(&config));
            return 2;
        };
        if !config.set_active(name) {
            eprintln!("没有名为 {name} 的布局：{}", layout_names(&config));
            return 1;
        }
        if let Err(e) = config.save(app_dir) {
            eprintln!("写入 layouts.json 失败：{e}");
            return 1;
        }
        println!("布局已切换为 {name}（{}）", config.effective_preset().label);
        return 0;
    }
    if args.iter().any(|a| a == "--json") {
        let preset = config.effective_preset();
        let payload = serde_json::json!({
            "path": layout::layout_path(app_dir).display().to_string(),
            "active": config.active_name(),
            "names": config.preset_names(),
            "preset": {
                "label": preset.label,
                "ribbon": preset.ribbon,
                "tabs": preset.tabs,
                "left": { "visible": preset.left.visible, "width": preset.left.width,
                          "saved_views": preset.left.saved_views },
                "center": { "mode": preset.center.mode.as_str(),
                            "reading_width": preset.center.reading_width,
                            "split_ratio": preset.center.split_ratio },
                "right": { "visible": preset.right.visible, "width": preset.right.width,
                           "tabs": preset.right.tabs.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
                           "active_tab": preset.right.active_tab.as_str() },
            },
            "notes": config.notes(),
        });
        match serde_json::to_string_pretty(&payload) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("无法序列化布局摘要：{e}");
                return 2;
            }
        }
        return 0;
    }
    println!(
        "布局（{}）：当前 {}",
        layout::layout_path(app_dir).display(),
        config.active_name()
    );
    for name in config.preset_names() {
        let label = config.preset(name).map(|p| p.label.clone()).unwrap_or_default();
        let marker = if name == config.active_name() { "*" } else { " " };
        println!(" {marker} {name:<12} {label}");
    }
    for note in config.notes() {
        println!("  ! {note}");
    }
    0
}

/// One-line list of the available layout names, for CLI error messages.
fn layout_names(config: &layout::LayoutConfig) -> String {
    config.preset_names().join(" / ")
}

/// Move leading global `--vault <path>` / `--vault=<path>` flags behind the
/// subcommand, so `runenote --vault V template list` is dispatched exactly like
/// `runenote template list --vault V`. Everything after `--` (plugin args) keeps
/// its order; flags already after the subcommand are untouched.
fn normalize_global_vault(args: &[String]) -> Vec<String> {
    let mut leading: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--vault" {
            match args.get(i + 1) {
                Some(value) => {
                    leading.push(arg.clone());
                    leading.push(value.clone());
                    i += 2;
                }
                None => break,
            }
        } else if arg.starts_with("--vault=") {
            leading.push(arg.clone());
            i += 1;
        } else {
            break;
        }
    }
    if leading.is_empty() {
        return args.to_vec();
    }
    let mut rest: Vec<String> = args[i..].to_vec();
    // Keep the moved flags out of `-- <插件参数...>`.
    let insert_at = rest.iter().position(|arg| arg == "--").unwrap_or(rest.len());
    rest.splice(insert_at..insert_at, leading);
    rest
}

/// True when the first argument is `mcp-serve` (after [`normalize_global_vault`]).
fn mcp_serve_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("mcp-serve")
}

/// True when the first argument is `embed-index` (after [`normalize_global_vault`]).
fn embed_index_cli_requested(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("embed-index")
}

fn mcp_serve_help() -> String {
    "用法：runenote mcp-serve [--vault <dir>] [--data-dir <dir>] [--access observe|allow-all] [--allow-tool <name>]...\n\n\
以 stdio 换行 JSON-RPC 暴露 8 个只读/写入工具给 MCP 客户端（无窗口、不抢 GUI 单实例锁）。\n\n\
选项：\n\
  --vault <dir>         vault 目录（缺省取 RUNENOTE_VAULT 或 config.json 的 vault_path）\n\
  --data-dir <dir>      应用数据目录（审计 agent-audit.log 等；缺省 RUNENOTE_APP_DIR）\n\
  --access <mode>       observe（默认，只允许 Read 工具）| allow-all（允许 Write）\n\
  --allow-tool <name>   细粒度放行某个 Write 工具，可重复（如 --allow-tool write_note）\n\
  -h, --help            显示本帮助\n\n\
协议版本：2025-06-18 / 2025-03-26 / 2024-11-05。工具：search_notes read_note list_notes check_notes list_conflicts list_templates preview_note_change write_note\n".to_string()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct McpServeOptions {
    vault: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    allow_all: bool,
    allow_tools: Vec<String>,
    help: bool,
}

fn parse_mcp_serve_args(args: &[String]) -> Result<McpServeOptions, String> {
    let mut opts = McpServeOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let take_value = |i: &mut usize, flag: &str| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| format!("{flag} 需要一个值"))
        };
        if arg == "-h" || arg == "--help" {
            opts.help = true;
        } else if arg == "--vault" {
            opts.vault = Some(std::path::PathBuf::from(take_value(&mut i, "--vault")?));
        } else if let Some(v) = arg.strip_prefix("--vault=") {
            if v.trim().is_empty() { return Err("--vault= 需要一个值".to_string()); }
            opts.vault = Some(std::path::PathBuf::from(v));
        } else if arg == "--data-dir" {
            opts.data_dir = Some(std::path::PathBuf::from(take_value(&mut i, "--data-dir")?));
        } else if let Some(v) = arg.strip_prefix("--data-dir=") {
            if v.trim().is_empty() { return Err("--data-dir= 需要一个值".to_string()); }
            opts.data_dir = Some(std::path::PathBuf::from(v));
        } else if arg == "--access" {
            set_mcp_access(&mut opts, &take_value(&mut i, "--access")?)?;
        } else if let Some(v) = arg.strip_prefix("--access=") {
            set_mcp_access(&mut opts, v)?;
        } else if arg == "--allow-tool" {
            opts.allow_tools.push(take_value(&mut i, "--allow-tool")?);
        } else if let Some(v) = arg.strip_prefix("--allow-tool=") {
            if v.trim().is_empty() { return Err("--allow-tool= 需要一个工具名".to_string()); }
            opts.allow_tools.push(v.to_string());
        } else {
            return Err(format!("未知参数: {arg}（--help 查看用法）"));
        }
        i += 1;
    }
    Ok(opts)
}

fn set_mcp_access(opts: &mut McpServeOptions, value: &str) -> Result<(), String> {
    match value {
        "observe" => {
            opts.allow_all = false;
            Ok(())
        }
        "allow-all" => {
            opts.allow_all = true;
            Ok(())
        }
        other => Err(format!("--access 只支持 observe 或 allow-all，收到: {other}")),
    }
}

/// `runenote mcp-serve`: stdio MCP server exposing the v1 agent tools.
fn mcp_serve_cli(args: &[String], default_app_dir: &std::path::Path) -> i32 {
    let opts = match parse_mcp_serve_args(args) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if opts.help {
        print!("{}", mcp_serve_help());
        return 0;
    }
    let app_dir = opts.data_dir.clone().unwrap_or_else(|| default_app_dir.to_path_buf());
    let vault = if let Some(v) = opts.vault.clone() {
        v
    } else if let Ok(env_vault) = std::env::var("RUNENOTE_VAULT") {
        if env_vault.trim().is_empty() {
            std::path::PathBuf::new()
        } else {
            std::path::PathBuf::from(env_vault)
        }
    } else {
        state::load_config(&app_dir).vault_path.map(std::path::PathBuf::from).unwrap_or_default()
    };
    if vault.as_os_str().is_empty() {
        eprintln!("mcp-serve 需要一个 vault：请传 --vault <dir>，或设置 RUNENOTE_VAULT / config.json 的 vault_path");
        return 2;
    }
    if !vault.is_dir() {
        eprintln!("vault 不存在或不是目录: {}", vault.display());
        return 1;
    }
    let mut policy = if opts.allow_all {
        agent_tools::AccessPolicy::allow_all()
    } else {
        agent_tools::AccessPolicy::observe()
    };
    for tool in &opts.allow_tools {
        policy = policy.with_allow_tool(tool.clone());
    }
    match mcp_server::run_stdio(vault, app_dir, policy) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("mcp-serve 失败: {e}");
            1
        }
    }
}

fn handle_cli_meta(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("RuneNote {}", state::APP_VERSION);
        return true;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", help_text());
        return true;
    }
    false
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    // `runenote serve …` runs the headless sync hub: no window, no GPU warmup.
    // It keeps the raw args: `serve` has its own flag parsing.
    if raw_args.first().map(String::as_str) == Some("serve") {
        std::process::exit(hub::cli_serve(&raw_args[1..]));
    }
    // Global `--vault` may precede the subcommand (`runenote --vault V template list`);
    // normalize before dispatch so every CLI sees it after the subcommand.
    let args = normalize_global_vault(&raw_args);
    // `init …` is headless: dispatch before `handle_cli_meta` so `runenote init --help`
    // prints init's help instead of the global one.
    if init_cli_requested(&args) {
        std::process::exit(init::cli(&args[1..], &state::app_dir()));
    }
    // `setup …` / `doctor …` are headless too: no window, no single-instance lock.
    if setup_cli_requested(&args) {
        std::process::exit(bootstrap::setup_cli(&args[1..], &state::app_dir()));
    }
    if doctor_cli_requested(&args) {
        std::process::exit(bootstrap::doctor_cli(&args[1..], &state::app_dir()));
    }
    // `sync …` is a headless one-shot sync: no window, no single-instance lock, no icon.
    if sync_cli_requested(&args) {
        std::process::exit(sync::cli(&args[1..], &state::app_dir()));
    }
    // Plugin host CLI: `runenote plugins …` / `runenote publish …` never open a window.
    if plugin_cli_requested(&args) {
        std::process::exit(plugins::cli(&args, &state::app_dir()));
    }
    // `template …` is a headless CLI command: dispatch before GUI setup and before
    // `handle_cli_meta` so `runenote template --help` uses the template help text.
    // `--version`/`-V` stay handled globally for the bare command.
    if template_cli_requested(&args) {
        std::process::exit(templates::cli(&args[1..], &state::app_dir()));
    }
    // `capture …` is a headless quick capture: no window, no single-instance lock, no icon.
    if capture_cli_requested(&args) {
        std::process::exit(capture::cli(&args[1..], &state::app_dir()));
    }
    // `check-note …` is headless too: hints only, no window, no single-instance lock.
    if check_cli_requested(&args) {
        std::process::exit(check::cli(&args[1..], &state::app_dir()));
    }
    // `conflicts …` is a read-only listing: no window, no single-instance lock.
    if conflicts_cli_requested(&args) {
        std::process::exit(conflicts::cli(&args[1..], &state::app_dir()));
    }
    // `ai-config …` / `layout …`: read (and for `layout --use`, write) app_dir config
    // only — no window, no vault, no single-instance lock.
    if ai_config_cli_requested(&args) {
        std::process::exit(ai_config_cli(&args[1..], &state::app_dir()));
    }
    if layout_cli_requested(&args) {
        std::process::exit(layout_cli(&args[1..], &state::app_dir()));
    }
    // `mcp-serve …`: headless stdio MCP server, no window / no single-instance lock.
    if mcp_serve_cli_requested(&args) {
        std::process::exit(mcp_serve_cli(&args[1..], &state::app_dir()));
    }
    // `embed-index …`: headless embedding index build; read-only unless `--apply`.
    if embed_index_cli_requested(&args) {
        std::process::exit(embed_cli::cli(&args[1..], &state::app_dir()));
    }
    if handle_cli_meta(&args) {
        return;
    }
    // Headless scene renders (`--scene` / `--snap`) stay side-effect free: no lock, no log file.
    let headless = app::headless_scene_run();
    let app_dir = state::app_dir();
    // #88: one RuneNote per app dir. The lock is released on drop (normal exit).
    let _lock = if headless {
        None
    } else {
        match instance::acquire(&app_dir) {
            instance::Acquire::Acquired(lock) => Some(lock),
            instance::Acquire::Busy(pid) => {
                log::log_line(&app_dir, &format!("已有实例在运行 (pid {pid})，本次启动退出"));
                eprintln!("RuneNote 已在运行（pid {pid}）。应用目录: {}", app_dir.display());
                return;
            }
        }
    };
    // #90: a panic is written to the log (redacted) and flagged for the next launch.
    if !headless {
        log::install_panic_hook(app_dir.clone());
        // #85: one line per launch, written before the window exists so a failed start is visible.
        log::log_line(
            &app_dir,
            &format!("启动 RuneNote {} (pid {})，应用目录 {}", state::APP_VERSION, std::process::id(), app_dir.display()),
        );
    }
    if !headless {
        // App icon (Kubai Icons `book-sparkle`, MIT): set before `run` so Windows/Linux
        // windows carry it in the title bar/taskbar and macOS applies it to the Dock.
        if let Err(e) = rune::set_app_icon(include_bytes!("../assets/icon.png")) {
            log::log_line(&app_dir, &format!("设置应用图标失败: {e}"));
        }
    }
    rune::prewarm_gpu();
    let mut restored = false;
    let mut app = rune::App::new(app::spec())
        // #71: the shell is on screen once the first frame is up; the vault scan starts there.
        .on_ready(move |handle| {
            state::mark_ui_ready();
            if !restored {
                restored = true;
                // #42: clamp the saved frame to the real displays and apply it.
                app::restore_window(handle);
            }
        })
        // #42: track moves/resizes (persisted on a debounce and again at close).
        .on_placement(app::on_placement)
        .on_close(|s: &mut state::AppState, _| s.persist_config())
        // #76: coming back to the window re-checks the vault for external modifications.
        .on_focus(|s: &mut state::AppState, focused: bool, _tx: &mut rune::Tx| {
            if focused {
                s.request_focus_check();
                // Plugin dirs edited outside the app show up as soon as we are back.
                s.reload_plugins();
                // MCP servers / skills edited on disk are picked up without a restart (#32).
                s.reload_mcp_skills_if_changed();
                // v0.4.0: `layouts.json` edited outside the app applies on the next focus.
                s.reload_layout_config();
            }
        })
        .on_close_request(|s: &mut state::AppState, _| {
            s.save_all_tabs();
            s.persist_config();
            rune::CloseResponse::Close
        })
        .script_fallback(*b"Hani", "PingFang SC")
        .script_fallback(*b"Hant", "PingFang TC");
    // Pre-place the window from the saved origin so an on-screen window does not jump;
    // `restore_window` re-clamps it to the real displays in `on_ready`.
    if let Some((x, y)) = app::saved_window_position() {
        app = app.logical_position((f64::from(x), f64::from(y)));
    }
    app.run();
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_spec_exposes_all_scenes() {
        let names: Vec<&str> = crate::app::SCENES.iter().map(|(n, _)| *n).collect();
        for expected in [
            "home", "preview", "light", "palette", "settings", "ai", "mcp", "skills",
            "sync-settings", "search", "daily", "keys-help", "focus-mode", "search-empty",
            "plugins",
        ] {
            assert!(names.contains(&expected), "missing scene {expected}");
        }
        assert_eq!(names.len(), 15);
    }

    fn tmp_app_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // v0.4.0: `ai-config` prints the three roles (source + key status) and never a key.
    #[test]
    fn ai_config_cli_redacts_keys_and_checks_the_config() {
        let dir = tmp_app_dir("ai-config");
        std::fs::write(
            crate::state::config_path(&dir),
            r#"{
              "ai": {
                "base_url": "http://127.0.0.1:3435/v1",
                "api_key": "sk-real-chat-secret-12345",
                "model": "gemini-2.5-flash-lite",
                "embedding": { "base_url": "", "api_key": "sk-real-embed-secret", "model": "qwen3-embedding-8b" }
              }
            }"#,
        )
        .unwrap();

        let json = crate::ai_config_json(&dir).expect("json summary");
        for secret in ["sk-real-chat-secret-12345", "sk-real-embed-secret"] {
            assert!(!json.contains(secret), "{secret} leaked into {json}");
        }
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["confirm_before_send"], true);
        let roles = value["roles"].as_array().unwrap();
        assert_eq!(roles.len(), 3);
        assert_eq!(roles[0]["role"], "chat");
        assert_eq!(roles[0]["api_key"]["configured"], true);
        assert_eq!(roles[1]["role"], "embedding");
        assert_eq!(roles[1]["api_key_source"], "role", "密钥来自角色对象");
        assert_eq!(roles[1]["base_url_source"], "top_level", "地址继承顶层");
        assert_eq!(roles[2]["role"], "vision");
        assert_eq!(roles[2]["enabled"], false, "未配置 model → 禁用");
        assert_eq!(value["ok"], true);

        let text = crate::ai_config_text(&dir);
        for secret in ["sk-real-chat-secret-12345", "sk-real-embed-secret"] {
            assert!(!text.contains(secret), "{secret} leaked into {text}");
        }
        assert!(text.contains("已配置"), "{text}");
        assert!(text.contains("qwen3-embedding-8b"), "{text}");

        // A valid config passes `--check`; an invalid one exits non-zero.
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(crate::ai_config_cli(&args(&["--check"]), &dir), 0);
        std::fs::write(
            crate::state::config_path(&dir),
            r#"{"ai":{"base_url":"not-a-url","model":"m"}}"#,
        )
        .unwrap();
        assert_eq!(crate::ai_config_cli(&args(&["--check"]), &dir), 1);
        assert_eq!(crate::ai_config_cli(&args(&["--json"]), &dir), 0, "--json alone still exits 0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // v0.4.0: `layout --list/--use/--json` reads and writes app_dir/layouts.json only.
    #[test]
    fn layout_cli_lists_switches_and_rejects_unknown_names() {
        let dir = tmp_app_dir("layout");
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let path = crate::layout::layout_path(&dir);

        // Listing never creates the file.
        assert_eq!(crate::layout_cli(&args(&["--list"]), &dir), 0);
        assert!(!path.exists(), "--list must not write layouts.json");

        // Switching persists the choice.
        assert_eq!(crate::layout_cli(&args(&["--use", "reading"]), &dir), 0);
        assert_eq!(crate::layout::LayoutConfig::load(&dir).active_name(), "reading");

        // An unknown name is rejected and leaves the file alone.
        assert_eq!(crate::layout_cli(&args(&["--use", "nope"]), &dir), 1);
        assert_eq!(crate::layout::LayoutConfig::load(&dir).active_name(), "reading");
        assert_eq!(crate::layout_cli(&args(&["--use"]), &dir), 2, "missing name");

        // `--json` reports the effective layout.
        assert_eq!(crate::layout_cli(&args(&["--json"]), &dir), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_cli_dispatch_skips_global_vault_flag() {
        let args = |items: &[&str]| items.iter().map(|item| item.to_string()).collect::<Vec<String>>();
        assert!(crate::plugin_cli_requested(&args(&["plugins", "list"])));
        assert!(crate::plugin_cli_requested(&args(&["--vault", "/tmp/v", "publish", "x", "n.md"])));
        assert!(crate::plugin_cli_requested(&args(&["--vault=/tmp/v", "plugins", "list"])));
        assert!(!crate::plugin_cli_requested(&args(&["--help"])));
        assert!(!crate::plugin_cli_requested(&args(&["--vault", "/tmp/v"])));
    }

    #[test]
    fn help_text_mentions_version_and_vault_flag() {
        let h = crate::help_text();
        assert!(h.contains(crate::state::APP_VERSION));
        assert!(h.contains("--vault"));
        assert!(h.contains("--version"));
        assert!(h.contains("init"));
        assert!(h.contains("conflicts"));
        assert!(h.contains("capture") && h.contains("--clipboard"));
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn normalize_global_vault_moves_only_leading_flags() {
        assert_eq!(
            crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "template", "list", "--json"])),
            args(&["template", "list", "--json", "--vault", "/tmp/v"])
        );
        assert_eq!(
            crate::normalize_global_vault(&args(&["--vault=/tmp/v", "plugins", "list"])),
            args(&["plugins", "list", "--vault=/tmp/v"])
        );
        assert_eq!(
            crate::normalize_global_vault(&args(&["--vault", "a", "--vault=b", "init", "--json"])),
            args(&["init", "--json", "--vault", "a", "--vault=b"])
        );
        // Already in subcommand position (or no subcommand): untouched.
        let existing = args(&["template", "list", "--vault", "/tmp/v"]);
        assert_eq!(crate::normalize_global_vault(&existing), existing);
        let bare = args(&["--vault", "/tmp/v"]);
        assert_eq!(crate::normalize_global_vault(&bare), bare);
        // Moved flags stay before `--` so they never become plugin args.
        assert_eq!(
            crate::normalize_global_vault(&args(&[
                "--vault", "/tmp/v", "plugins", "run", "id", "--", "--vault", "x"
            ])),
            args(&["plugins", "run", "id", "--vault", "/tmp/v", "--", "--vault", "x"])
        );
    }

    #[test]
    fn global_vault_before_subcommand_routes_to_cli() {
        // Without normalization the template dispatcher misses the subcommand (the
        // reproducible bug: `runenote --vault V template list` opened the GUI).
        let raw = args(&["--vault", "/tmp/v", "template", "list", "--json"]);
        assert!(!crate::template_cli_requested(&raw));
        let normalized = crate::normalize_global_vault(&raw);
        assert!(crate::template_cli_requested(&normalized));

        let normalized = crate::normalize_global_vault(&args(&["--vault=/tmp/v", "plugins", "list"]));
        assert!(crate::plugin_cli_requested(&normalized));
        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "publish", "id", "n.md"]));
        assert!(crate::plugin_cli_requested(&normalized));
        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "init", "--json"]));
        assert!(crate::init_cli_requested(&normalized));
        let normalized =
            crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "check-note", "--all"]));
        assert!(crate::check_cli_requested(&normalized));
        let normalized =
            crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "conflicts", "--json"]));
        assert!(crate::conflicts_cli_requested(&normalized));
        // capture's fast path keeps working after normalization (and with --clipboard).
        let normalized = crate::normalize_global_vault(&args(&[
            "--vault",
            "/tmp/v",
            "capture",
            "--clipboard",
        ]));
        assert!(crate::capture_cli_requested(&normalized));

        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "ai-config", "--json"]));
        assert!(crate::ai_config_cli_requested(&normalized));
        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "layout", "--list"]));
        assert!(crate::layout_cli_requested(&normalized));
        let normalized =
            crate::normalize_global_vault(&args(&["--vault", "/tmp/v", "embed-index", "--status"]));
        assert!(crate::embed_index_cli_requested(&normalized));

        // A bare vault flag is not a subcommand request.
        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v"]));
        assert!(!crate::template_cli_requested(&normalized));
        assert!(!crate::plugin_cli_requested(&normalized));
        assert!(!crate::init_cli_requested(&normalized));
        assert!(!crate::check_cli_requested(&normalized));
        assert!(!crate::conflicts_cli_requested(&normalized));
        assert!(!crate::capture_cli_requested(&normalized));
    }
    #[test]
    fn mcp_serve_cli_parses_flags_and_normalizes_global_vault() {
        let parsed = crate::parse_mcp_serve_args(&args(&[
            "--vault", "/tmp/v", "--data-dir=/tmp/a", "--access", "allow-all",
            "--allow-tool", "write_note", "--allow-tool=other",
        ]))
        .unwrap();
        assert_eq!(parsed.vault, Some(std::path::PathBuf::from("/tmp/v")));
        assert_eq!(parsed.data_dir, Some(std::path::PathBuf::from("/tmp/a")));
        assert!(parsed.allow_all);
        assert_eq!(parsed.allow_tools, vec!["write_note".to_string(), "other".to_string()]);
        let default = crate::parse_mcp_serve_args(&args(&[])).unwrap();
        assert!(!default.allow_all);
        assert!(default.allow_tools.is_empty());
        assert!(!default.help);
        assert!(crate::parse_mcp_serve_args(&args(&["--access", "ask"])).is_err());
        assert!(crate::parse_mcp_serve_args(&args(&["--vault"])).is_err());
        assert!(crate::parse_mcp_serve_args(&args(&["--bogus"])).is_err());
        assert!(crate::parse_mcp_serve_args(&args(&["--vault", "/tmp/v", "--data-dir"])).is_err());

        let normalized = crate::normalize_global_vault(&args(&[
            "--vault", "/tmp/v", "mcp-serve", "--access", "observe",
        ]));
        assert_eq!(normalized, args(&["mcp-serve", "--access", "observe", "--vault", "/tmp/v"]));
        assert!(crate::mcp_serve_cli_requested(&normalized));
        assert_eq!(crate::mcp_serve_cli(&args(&["--help"]), std::path::Path::new("/tmp")), 0);
    }

    #[test]
    fn mcp_serve_cli_rejects_missing_vault_dir() {
        let dir = tmp_app_dir("mcp-serve");
        let missing = dir.join("not-a-vault");
        let code = crate::mcp_serve_cli(&args(&[
            "--vault", missing.to_str().unwrap(), "--data-dir", dir.to_str().unwrap(),
        ]), &dir);
        assert_eq!(code, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
