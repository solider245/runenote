#![deny(unsafe_code)]
// Windows GUI subsystem: no console window when launched from Explorer/shortcuts/updater.
// CLI stdout/stderr still works when redirected/piped (CI, scripts, serve > log); an
// interactive terminal needs a pipe/redirect because we deliberately avoid unsafe FFI
// to AttachConsole. Test binaries keep the console subsystem so `cargo test` output works.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod ai;
mod ai_config;
mod ai_confirm;
mod ai_vision;
mod embed;
mod layout;
mod links;
mod views;
mod app;
#[cfg(test)]
mod acceptance_tests;
#[cfg(test)]
mod smoke_tests;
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
mod notify;
mod plugins;
mod search;
mod skills;
mod state;
mod sync;
mod templates;
mod theme;
mod update;
mod vault;
mod view;
mod winproc;

fn help_text() -> String {
    format!(
        "RuneNote {ver} — local-first Markdown notes with AI, MCP and skills\n\n\
USAGE:\n  runenote [--vault <path>]\n  runenote sync [--vault <path>] [--json]\n  runenote serve [--bind <addr>] [--data <dir>] [--token <token>]\n  runenote capture [--vault <dir>] [--file <rel>] [--json] [--clipboard] [text...]\n  runenote check-note [--vault <dir>] [--json] [--all | <rel>...]\n  runenote conflicts [--vault <dir>] [--json]\n\n\
OPTIONS:\n  --vault <path>   open a vault directory (created only if it is the default vault)\n  -V, --version    print version and exit\n  -h, --help       print this help and exit\n\n\
SUBCOMMANDS:\n  sync             run one sync now (Hub/S3, no window); see `runenote sync --help`\n  serve            run the sync hub (HTTP + SSE, no window); see `runenote serve --help`\n  capture          quick-capture text (or --clipboard) into a vault note (no window); see `runenote capture --help`\n  check-note       按 kind 检查笔记的 AI-first 协议提示（只提示不阻止，no window）\n  conflicts        只读列出本地同步冲突副本（不删除，no window）；see `runenote conflicts --help`\n  init             prepare the vault + app dir (idempotent, no secrets); see `runenote init --help`\n  template         create notes from built-in/plugin/vault templates; see `runenote template --help`\n  plugins          list / validate / add / remove / test / enable / disable / run plugins (see `runenote plugins --help`)\n  publish          publish a note through an enabled publish plugin\n\n\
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

        // A bare vault flag is not a subcommand request.
        let normalized = crate::normalize_global_vault(&args(&["--vault", "/tmp/v"]));
        assert!(!crate::template_cli_requested(&normalized));
        assert!(!crate::plugin_cli_requested(&normalized));
        assert!(!crate::init_cli_requested(&normalized));
        assert!(!crate::check_cli_requested(&normalized));
        assert!(!crate::conflicts_cli_requested(&normalized));
        assert!(!crate::capture_cli_requested(&normalized));
    }
}
