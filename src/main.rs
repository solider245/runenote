#![deny(unsafe_code)]

mod ai;
mod app;
#[cfg(test)]
mod acceptance_tests;
#[cfg(test)]
mod smoke_tests;
mod daily;
mod git;
mod mcp;
mod notify;
mod search;
mod skills;
mod state;
mod sync;
mod theme;
mod update;
mod vault;
mod view;

fn help_text() -> String {
    format!(
        "RuneNote {ver} — local-first Markdown notes with AI, MCP and skills\n\n\
USAGE:\n  runenote [--vault <path>]\n\n\
OPTIONS:\n  --vault <path>   open a vault directory (created only if it is the default vault)\n  -V, --version    print version and exit\n  -h, --help       print this help and exit\n\n\
ENVIRONMENT:\n  RUNENOTE_APP_DIR  app data directory (config.json / mcp.json / skills / bin)\n  RUNENOTE_VAULT    default vault path when --vault is not given\n\n\
DEV:\n  --scene <name> --snap <png>   render a headless scene (debug builds)\n",
        ver = state::APP_VERSION
    )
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
    if handle_cli_meta(&args) {
        return;
    }
    rune::prewarm_gpu();
    let spec = app::spec();
    rune::App::new(spec)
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
    fn app_spec_exposes_all_eleven_scenes() {
        let names: Vec<&str> = crate::app::SCENES.iter().map(|(n, _)| *n).collect();
        for expected in [
            "home", "preview", "light", "palette", "settings", "ai", "mcp", "skills",
            "sync-settings", "search", "daily",
        ] {
            assert!(names.contains(&expected), "missing scene {expected}");
        }
        assert_eq!(names.len(), 11);
    }

    #[test]
    fn help_text_mentions_version_and_vault_flag() {
        let h = crate::help_text();
        assert!(h.contains(crate::state::APP_VERSION));
        assert!(h.contains("--vault"));
        assert!(h.contains("--version"));
    }
}
