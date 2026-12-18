//! Optional git auto-commit for the open vault.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// True only when `root` itself is the repository top level (a vault nested inside a parent
/// repo is not treated as its own git vault, so auto-commit never touches the outer repo).
pub fn is_git_repo(root: &Path) -> bool {
    let inside = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false);
    if !inside {
        return false;
    }
    let top = Command::new("git")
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
    let out = Command::new("git")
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

pub fn auto_commit_message(note_name: &str, time: &str) -> String {
    format!("runenote: {note_name} {time}")
}

/// Stage everything and commit. Returns the new short sha. A clean tree is not an error.
pub fn commit_all(root: &Path, message: &str) -> Result<String, String> {
    if !is_git_repo(root) {
        return Err("不是 git 仓库".into());
    }
    let add = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["add", "-A"])
        .output()
        .map_err(|e| format!("git add 失败: {e}"))?;
    if !add.status.success() {
        return Err(format!("git add 失败: {}", String::from_utf8_lossy(&add.stderr).trim()));
    }
    let commit = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["commit", "-m", message])
        .output()
        .map_err(|e| format!("git commit 失败: {e}"))?;
    if !commit.status.success() {
        // Nothing staged: treat as a no-op and report current HEAD.
        if let Some(sha) = last_commit_short(root) {
            return Ok(sha);
        }
        return Err(format!("git commit 失败: {}", String::from_utf8_lossy(&commit.stderr).trim()));
    }
    Ok(last_commit_short(root).unwrap_or_default())
}

/// The debounce-loop entry: commit with the standard message and timestamp.
pub fn run_auto_commit(root: &Path, note_name: &str, time: &str) -> Result<String, String> {
    let msg = auto_commit_message(note_name, time);
    commit_all(root, &msg)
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
        Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap();
        Command::new("git").args(["config", "user.name", "RuneNote Test"]).current_dir(&dir).status().unwrap();
        Command::new("git").args(["config", "user.email", "test@example.com"]).current_dir(&dir).status().unwrap();
        fs::write(dir.join("a.md"), "# A\n").unwrap();
        Command::new("git").args(["add", "-A"]).current_dir(&dir).status().unwrap();
        Command::new("git").args(["commit", "-q", "-m", "init"]).current_dir(&dir).status().unwrap();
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
        let sha = run_auto_commit(&repo, "b", "2026-12-18 12:00:00").unwrap();
        assert_eq!(sha.len(), 7);
        let subj = Command::new("git")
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
}
