//! Daily note paths and templates.

use std::fs;
use std::path::Path;

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Local wall-clock time as `HH:MM`, used for the `{{time}}` template token.
pub fn now_time() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

pub fn daily_rel(date: &str) -> String {
    format!("daily/{date}.md")
}

/// `YYYY-MM-DD` for `daily/<date>.md`, `None` for anything else.
pub fn date_from_rel(rel: &str) -> Option<String> {
    let date = rel.strip_prefix("daily/")?.strip_suffix(".md")?;
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(date.to_string())
}

/// Shift an ISO date by `delta` days (`-1` = previous day, `+1` = next day).
pub fn shift_date(date: &str, delta: i64) -> Option<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let shifted = parsed.checked_add_signed(chrono::Duration::days(delta))?;
    Some(shifted.format("%Y-%m-%d").to_string())
}

/// Chinese weekday label for an ISO date (`周一` … `周日`).
pub fn weekday_cn(date: &str) -> Option<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(match chrono::Datelike::weekday(&parsed) {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
    .to_string())
}

/// Render `templates/daily.md` (or the built-in heading) for `date`, replacing the
/// `{{date}}`, `{{title}}`, `{{time}}` and `{{weekday}}` tokens.
pub fn daily_content(root: &Path, date: &str) -> String {
    daily_content_at(root, date, &now_time())
}

/// [`daily_content`] with an explicit `HH:MM` time, so tests stay deterministic.
pub fn daily_content_at(root: &Path, date: &str, time: &str) -> String {
    if let Ok(template) = fs::read_to_string(root.join("templates/daily.md")) {
        let weekday = weekday_cn(date).unwrap_or_default();
        return template
            .replace("{{date}}", date)
            .replace("{{title}}", date)
            .replace("{{time}}", time)
            .replace("{{weekday}}", &weekday);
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
        crate::vault::write_file_atomic(&path, daily_content(root, date).as_bytes())?;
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

    #[test]
    fn daily_template_replaces_time_and_weekday() {
        let root = tmp("time-weekday");
        fs::create_dir_all(root.join("templates")).unwrap();
        fs::write(
            root.join("templates/daily.md"),
            "# {{date}} {{weekday}}\n\n开始 {{time}}\n",
        )
        .unwrap();
        let content = daily_content_at(&root, "2026-12-19", "09:05");
        assert_eq!(content, "# 2026-12-19 周六\n\n开始 09:05\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn weekday_cn_maps_every_day_of_a_week() {
        assert_eq!(weekday_cn("2026-12-14").as_deref(), Some("周一"));
        assert_eq!(weekday_cn("2026-12-15").as_deref(), Some("周二"));
        assert_eq!(weekday_cn("2026-12-16").as_deref(), Some("周三"));
        assert_eq!(weekday_cn("2026-12-17").as_deref(), Some("周四"));
        assert_eq!(weekday_cn("2026-12-18").as_deref(), Some("周五"));
        assert_eq!(weekday_cn("2026-12-19").as_deref(), Some("周六"));
        assert_eq!(weekday_cn("2026-12-20").as_deref(), Some("周日"));
        assert_eq!(weekday_cn("not-a-date"), None);
    }

    #[test]
    fn shift_date_moves_across_month_and_year_boundaries() {
        assert_eq!(shift_date("2026-12-19", 1).as_deref(), Some("2026-12-20"));
        assert_eq!(shift_date("2026-12-31", 1).as_deref(), Some("2027-01-01"));
        assert_eq!(shift_date("2026-01-01", -1).as_deref(), Some("2025-12-31"));
        assert_eq!(shift_date("2026-03-01", -1).as_deref(), Some("2026-02-28"));
        assert_eq!(shift_date("bogus", 1), None);
    }

    #[test]
    fn date_from_rel_only_accepts_daily_iso_paths() {
        assert_eq!(date_from_rel("daily/2026-12-19.md").as_deref(), Some("2026-12-19"));
        assert_eq!(date_from_rel("notes/2026-12-19.md"), None);
        assert_eq!(date_from_rel("daily/not-a-date.md"), None);
        assert_eq!(date_from_rel("daily/2026-12-19"), None);
    }
}
