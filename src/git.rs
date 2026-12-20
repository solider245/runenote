//! Optional git auto-commit for the open vault.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Build a git command with console-window suppression on Windows (GUI-subsystem parent).
fn git_command() -> Command {
    let mut cmd = Command::new("git");
    crate::winproc::hide_console(&mut cmd);
    cmd
}

/// True only when `root` itself is the repository top level (a vault nested inside a parent
/// repo is not treated as its own git vault, so auto-commit never touches the outer repo).
pub fn is_git_repo(root: &Path) -> bool {
    // Fast path: a vault without `.git` is not a repository. This also avoids spawning git.exe
    // (a console-subsystem wrapper) on every app startup for ordinary non-git vaults.
    if !root.join(".git").exists() {
        return false;
    }
    let inside = git_command()
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false);
    if !inside {
        return false;
    }
    let top = git_command()
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--show-toplevel"])
        .output();
    let Ok(top) = top else { return false };
    if !top.status.success() {
        return false;
    }
    let top_path = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let root_canon = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let top_canon = fs::canonicalize(&top_path).unwrap_or(top_path);
    root_canon == top_canon
}

pub fn last_commit_short(root: &Path) -> Option<String> {
    let out = git_command()
        .arg("-C")
        .arg(root)
        .args(["log", "-1", "--format=%h"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// Resolve a (possibly short) commit id to the full 40-char SHA. `None` for an empty or
/// unknown revision, or when `root` is not a repository.
pub fn full_sha(root: &Path, rev: &str) -> Option<String> {
    let rev = rev.trim();
    if rev.is_empty() {
        return None;
    }
    let out = git_command()
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--verify", &format!("{rev}^{{commit}}")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()) { Some(sha) } else { None }
}

/// Default commit message template; `{note}` and `{time}` are the placeholders.
pub const DEFAULT_COMMIT_TEMPLATE: &str = "runenote: {note} {time}";

pub fn auto_commit_message(note_name: &str, time: &str) -> String {
    format!("runenote: {note_name} {time}")
}

/// Expand a commit-message template. An empty template falls back to
/// [`DEFAULT_COMMIT_TEMPLATE`]; unknown placeholders are left alone.
pub fn render_template(template: &str, note: &str, time: &str) -> String {
    let t = template.trim();
    let t = if t.is_empty() { DEFAULT_COMMIT_TEMPLATE } else { t };
    let out = t.replace("{note}", note).replace("{time}", time).trim().to_string();
    if out.is_empty() { auto_commit_message(note, time) } else { out }
}

/// Minimal `.gitignore` seeded after `git init`: internal app state and conflict copies
/// must never be committed.
pub const DEFAULT_GITIGNORE: &str = ".runenote/\n*.conflict-*\n";

/// Create `.gitignore` when the vault has none; an existing file is never touched.
fn ensure_gitignore(root: &Path) {
    let path = root.join(".gitignore");
    if path.exists() {
        return;
    }
    let _ = fs::write(&path, DEFAULT_GITIGNORE);
}

/// One-click `git init` for a vault that is not a repository yet. Also seeds a minimal
/// `.gitignore` (only when missing) so internal state and conflict copies stay out of commits.
pub fn init_repo(root: &Path) -> Result<(), String> {
    if !is_git_repo(root) {
        let out = git_cmd(root).args(["init", "-q"]).output().map_err(|e| format!("git init 失败: {e}"))?;
        if !out.status.success() {
            return Err(format!("git init 失败: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    ensure_gitignore(root);
    Ok(())
}

fn git_config_value(root: &Path, key: &str) -> Option<String> {
    let out = git_command().arg("-C").arg(root).args(["config", "--get", key]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if v.is_empty() { None } else { Some(v) }
}

/// True when `user.name` or `user.email` resolves to nothing, so `git commit` would refuse.
pub fn missing_git_identity(root: &Path) -> bool {
    if !is_git_repo(root) {
        return false;
    }
    git_config_value(root, "user.email").is_none() || git_config_value(root, "user.name").is_none()
}

/// Recognise git's "who are you" refusal in a commit stderr. The English text is what we get
/// with `LC_ALL=C`; the Chinese strings cover git builds that ignore the locale.
pub fn is_missing_identity_error(stderr: &str) -> bool {
    stderr.contains("Please tell me who you are")
        || stderr.contains("unable to auto-detect email address")
        || stderr.contains("empty ident name")
        || stderr.contains("请告诉我您是谁")
        || stderr.contains("无法自动探测邮件地址")
}

/// Run a mutating git command with a C locale so error text can be recognised.
fn git_cmd(root: &Path) -> Command {
    let mut c = git_command();
    c.arg("-C").arg(root).env("LC_ALL", "C").env("LANG", "C");
    c
}

/// One recent commit for the history popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub subject: String,
    pub when: String,
}

/// The most recent `limit` commits of `root` (empty when not a repo / no commits yet).
pub fn recent_commits(root: &Path, limit: usize) -> Vec<CommitInfo> {
    let out = git_command()
        .arg("-C")
        .arg(root)
        .args(["log", &format!("-{limit}"), "--format=%h%x09%s%x09%ad", "--date=format:%m-%d %H:%M"])
        .output();
    let Ok(out) = out else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut it = line.splitn(3, '\t');
            let sha = it.next()?.trim().to_string();
            if sha.is_empty() {
                return None;
            }
            let subject = it.next().unwrap_or_default().trim().to_string();
            let when = it.next().unwrap_or_default().trim().to_string();
            Some(CommitInfo { sha, subject, when })
        })
        .collect()
}

/// Stage everything and commit. Returns the new short sha. A clean tree is not an error.
pub fn commit_all(root: &Path, message: &str) -> Result<String, String> {
    if !is_git_repo(root) {
        return Err("不是 git 仓库".into());
    }
    let add = git_cmd(root).args(["add", "-A"]).output().map_err(|e| format!("git add 失败: {e}"))?;
    if !add.status.success() {
        return Err(format!("git add 失败: {}", String::from_utf8_lossy(&add.stderr).trim()));
    }
    let commit = git_cmd(root)
        .args(["commit", "-m", message])
        .output()
        .map_err(|e| format!("git commit 失败: {e}"))?;
    if !commit.status.success() {
        let stderr = String::from_utf8_lossy(&commit.stderr).trim().to_string();
        if is_missing_identity_error(&stderr) {
            return Err("未配置 git user.name / user.email，提交被拒绝（git config --global user.email 你的邮箱）".into());
        }
        // Nothing staged: treat as a no-op and report current HEAD.
        if let Some(sha) = last_commit_short(root) {
            return Ok(sha);
        }
        return Err(format!("git commit 失败: {stderr}"));
    }
    Ok(last_commit_short(root).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn tmp_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-git-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git_command().args(["init", "-q"]).current_dir(&dir).status().unwrap();
        git_command().args(["config", "user.name", "RuneNote Test"]).current_dir(&dir).status().unwrap();
        git_command().args(["config", "user.email", "test@example.com"]).current_dir(&dir).status().unwrap();
        fs::write(dir.join("a.md"), "# A\n").unwrap();
        git_command().args(["add", "-A"]).current_dir(&dir).status().unwrap();
        git_command().args(["commit", "-q", "-m", "init"]).current_dir(&dir).status().unwrap();
        dir
    }

    #[test]
    fn detects_git_repo() {
        let repo = tmp_repo("detect");
        assert!(is_git_repo(&repo));
        let plain = std::env::temp_dir().join(format!("runenote-nogit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&plain);
        fs::create_dir_all(&plain).unwrap();
        assert!(!is_git_repo(&plain));
        let _ = fs::remove_dir_all(&repo);
        let _ = fs::remove_dir_all(&plain);
    }

    #[test]
    fn auto_commit_creates_new_commit_with_message() {
        let repo = tmp_repo("commit");
        fs::write(repo.join("b.md"), "new note").unwrap();
        let msg = auto_commit_message("b", "2026-12-18 12:00:00");
        let sha = commit_all(&repo, &msg).unwrap();
        assert_eq!(sha.len(), 7);
        let subj = git_command()
            .arg("-C")
            .arg(&repo)
            .args(["log", "-1", "--format=%s"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&subj.stdout).trim(), "runenote: b 2026-12-18 12:00:00");
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn commit_on_non_git_dir_returns_error_not_panic() {
        let plain = std::env::temp_dir().join(format!("runenote-git-plain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&plain);
        fs::create_dir_all(&plain).unwrap();
        assert!(commit_all(&plain, "x").is_err());
        let _ = fs::remove_dir_all(&plain);
    }

    #[test]
    fn commit_template_substitutes_note_and_time() {
        assert_eq!(render_template("", "欢迎", "10:00"), "runenote: 欢迎 10:00");
        assert_eq!(render_template("  ", "欢迎", "10:00"), "runenote: 欢迎 10:00");
        assert_eq!(render_template("notes: {note}", "欢迎", "10:00"), "notes: 欢迎");
        assert_eq!(render_template("sync {time} / {note}", "a", "09:30"), "sync 09:30 / a");
        assert_eq!(render_template("plain message", "a", "b"), "plain message");
        assert_eq!(
            render_template(DEFAULT_COMMIT_TEMPLATE, "a", "b"),
            auto_commit_message("a", "b")
        );
    }

    #[test]
    fn init_repo_turns_a_plain_dir_into_a_repository() {
        let dir = std::env::temp_dir().join(format!("runenote-git-init-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), "# A\n").unwrap();
        assert!(!is_git_repo(&dir));
        init_repo(&dir).unwrap();
        assert!(is_git_repo(&dir));
        assert!(dir.join(".git").exists());
        // #60: init seeds a minimal .gitignore for internal state and conflict copies.
        let ignore = fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert!(ignore.contains(".runenote/"), "{ignore:?}");
        assert!(ignore.contains("*.conflict-*"), "{ignore:?}");
        // Idempotent: a second call keeps the existing repo and never overwrites .gitignore.
        fs::write(dir.join(".gitignore"), "custom.md\n").unwrap();
        init_repo(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join(".gitignore")).unwrap(), "custom.md\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_repo_creates_missing_gitignore_in_an_existing_repo() {
        let repo = tmp_repo("ignore-existing");
        assert!(is_git_repo(&repo));
        fs::remove_file(repo.join(".gitignore")).ok();
        init_repo(&repo).unwrap();
        let ignore = fs::read_to_string(repo.join(".gitignore")).unwrap();
        assert_eq!(ignore, DEFAULT_GITIGNORE);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn missing_identity_error_text_is_recognized() {
        assert!(is_missing_identity_error(
            "*** Please tell me who you are.\n\nRun\n  git config --global user.email"
        ));
        assert!(is_missing_identity_error("fatal: unable to auto-detect email address (got 'x@y.(none)')"));
        assert!(!is_missing_identity_error("nothing added to commit but untracked files present"));
    }

    #[test]
    fn recent_commits_lists_newest_first_and_stops_at_the_limit() {
        let repo = tmp_repo("history");
        for i in 1..=7 {
            fs::write(repo.join(format!("n{i}.md")), "x\n").unwrap();
            commit_all(&repo, &format!("runenote: n{i} 10:0{i}")).unwrap();
        }
        let commits = recent_commits(&repo, 5);
        assert_eq!(commits.len(), 5, "limit honoured: {commits:?}");
        assert_eq!(commits[0].subject, "runenote: n7 10:07");
        assert_eq!(commits[4].subject, "runenote: n3 10:03");
        assert!(commits[0].sha.len() >= 7);
        assert!(!commits[0].when.is_empty());
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn full_sha_resolves_the_short_history_id() {
        let repo = tmp_repo("full-sha");
        let short = recent_commits(&repo, 1)[0].sha.clone();
        let full = full_sha(&repo, &short).expect("short sha resolves");
        assert_eq!(full.len(), 40);
        assert!(full.starts_with(&short));
        assert!(full.chars().all(|c| c.is_ascii_hexdigit()));
        // The full SHA resolves to itself; empty and unknown revisions do not.
        assert_eq!(full_sha(&repo, &full).as_deref(), Some(full.as_str()));
        assert_eq!(full_sha(&repo, ""), None);
        assert_eq!(full_sha(&repo, "deadbeef"), None);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn recent_commits_on_plain_dir_is_empty() {
        let plain = std::env::temp_dir().join(format!("runenote-git-nohist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&plain);
        fs::create_dir_all(&plain).unwrap();
        assert!(recent_commits(&plain, 5).is_empty());
        let _ = fs::remove_dir_all(&plain);
    }
}
