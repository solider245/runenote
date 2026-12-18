//! Daily note paths and templates.

use std::fs;
use std::path::Path;

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub fn daily_rel(date: &str) -> String {
    format!("daily/{date}.md")
}

pub fn daily_content(root: &Path, date: &str) -> String {
    if let Ok(template) = fs::read_to_string(root.join("templates/daily.md")) {
        return template.replace("{{date}}", date).replace("{{title}}", date);
    }
    format!("# {date}\n\n")
}

/// Ensure `daily/<date>.md` exists (creating it from `templates/daily.md` or built-in default)
/// and return its vault-relative path.
pub fn ensure_daily(root: &Path, date: &str) -> std::io::Result<String> {
    let rel = daily_rel(date);
    let path = root.join(&rel);
    if !path.exists() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, daily_content(root, date))?;
    }
    Ok(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-daily-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn daily_path_is_daily_date_md() {
        assert_eq!(daily_rel("2026-12-18"), "daily/2026-12-18.md");
    }

    #[test]
    fn daily_without_template_uses_default_heading() {
        let root = tmp("default");
        let rel = ensure_daily(&root, "2026-12-18").unwrap();
        assert_eq!(rel, "daily/2026-12-18.md");
        assert_eq!(fs::read_to_string(root.join(&rel)).unwrap(), "# 2026-12-18\n\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn daily_applies_template_and_replaces_date() {
        let root = tmp("template");
        fs::create_dir_all(root.join("templates")).unwrap();
        fs::write(root.join("templates/daily.md"), "# {{title}}\n\n## Tasks\n- [ ] review\n\nDate: {{date}}").unwrap();
        ensure_daily(&root, "2026-01-02").unwrap();
        let content = fs::read_to_string(root.join("daily/2026-01-02.md")).unwrap();
        assert!(content.contains("# 2026-01-02"));
        assert!(content.contains("Date: 2026-01-02"));
        assert!(!content.contains("{{"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_daily_does_not_overwrite_existing() {
        let root = tmp("existing");
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::write(root.join("daily/2026-03-04.md"), "custom").unwrap();
        ensure_daily(&root, "2026-03-04").unwrap();
        assert_eq!(fs::read_to_string(root.join("daily/2026-03-04.md")).unwrap(), "custom");
        let _ = fs::remove_dir_all(&root);
    }
}
