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
mod vault;
mod view;

fn main() {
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
}
