#![deny(unsafe_code)]

mod ai;
mod app;
#[cfg(test)]
mod acceptance_tests;
#[cfg(test)]
mod smoke_tests;
mod daily;
mod git;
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

fn help_text() -> String {
    format!(
        "RuneNote {ver} — local-first Markdown notes with AI, MCP and skills\n\n\
USAGE:\n  runenote [--vault <path>]\n  runenote serve [--bind <addr>] [--data <dir>] [--token <token>]\n\n\
OPTIONS:\n  --vault <path>   open a vault directory (created only if it is the default vault)\n  -V, --version    print version and exit\n  -h, --help       print this help and exit\n\n\
SUBCOMMANDS:\n  serve            run the sync hub (HTTP + SSE, no window); see `runenote serve --help`\n  template         create notes from built-in/plugin/vault templates; see `runenote template --help`\n  plugins          list / validate / test / enable / disable / run plugins (see `runenote plugins --help`)\n  publish          publish a note through an enabled publish plugin\n\n\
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `runenote serve …` runs the headless sync hub: no window, no GPU warmup.
    if args.first().map(String::as_str) == Some("serve") {
        std::process::exit(hub::cli_serve(&args[1..]));
    }
    // Plugin host CLI: `runenote plugins …` / `runenote publish …` never open a window.
    if plugin_cli_requested(&args) {
        std::process::exit(plugins::cli(&args, &state::app_dir()));
    }
    // `template …` is a headless CLI command: dispatch before GUI setup and before
    // `handle_cli_meta` so `runenote template --help` uses the template help text.
    // `--version`/`-V` stay handled globally for the bare command.
    if args.first().map(String::as_str) == Some("template") {
        std::process::exit(templates::cli(&args[1..], &state::app_dir()));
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
    let spec = app::spec();
    rune::App::new(spec)
        // #71: the shell is on screen once the first frame is up; the vault scan starts there.
        .on_ready(|_| state::mark_ui_ready())
        // #76: coming back to the window re-checks the vault for external modifications.
        .on_focus(|s: &mut state::AppState, focused: bool, _tx: &mut rune::Tx| {
            if focused {
                s.request_focus_check();
                // Plugin dirs edited outside the app show up as soon as we are back.
                s.reload_plugins();
            }
        })
        .on_close_request(|s: &mut state::AppState, _| {
            s.save_all_tabs();
            rune::CloseResponse::Close
        })
        .script_fallback(*b"Hani", "PingFang SC")
        .script_fallback(*b"Hant", "PingFang TC")
        .run();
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
    }
}
