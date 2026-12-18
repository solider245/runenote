//! Single-instance lock (`app_dir/lock`): one RuneNote per app-data directory (#88).
//!
//! The lock file holds the owning PID. A leftover lock whose process is gone is treated as stale
//! and reclaimed, so a crash (or `kill -9`) never keeps the app from starting.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Lock files older than this are assumed stale on platforms without `/proc`.
#[cfg(not(target_os = "linux"))]
const STALE_AFTER_SECS: u64 = 12 * 60 * 60;

pub fn lock_path(dir: &Path) -> PathBuf {
    dir.join("lock")
}

/// Held lock. Removing the file on drop keeps the next launch clean.
pub struct InstanceLock {
    /// `None` when the lock could not be created at all (read-only app dir): we fail open.
    path: Option<PathBuf>,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

/// Result of [`acquire`].
pub enum Acquire {
    Acquired(InstanceLock),
    /// Another RuneNote owns the app dir (`0` when the PID could not be read).
    Busy(u32),
}

pub fn acquire(app_dir: &Path) -> Acquire {
    let path = lock_path(app_dir);
    let _ = fs::create_dir_all(app_dir);
    for _ in 0..2 {
        match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(mut f) => {
                let _ = write!(f, "{}", std::process::id());
                return Acquire::Acquired(InstanceLock { path: Some(path) });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let pid = read_pid(&path);
                if process_alive(pid, &path) {
                    return Acquire::Busy(pid);
                }
                // Stale lock from a crashed run: reclaim it and retry once.
                let _ = fs::remove_file(&path);
            }
            Err(_) => return Acquire::Acquired(InstanceLock { path: None }),
        }
    }
    Acquire::Busy(read_pid(&path))
}

fn read_pid(path: &Path) -> u32 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

fn process_alive(pid: u32, path: &Path) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = path;
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        // No procfs: fall back to the lock's age.
        fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age.as_secs() < STALE_AFTER_SECS)
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-lock-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn second_acquire_reports_the_running_pid() {
        let dir = tmp("busy");
        let first = acquire(&dir);
        assert!(matches!(first, Acquire::Acquired(_)));
        match acquire(&dir) {
            Acquire::Busy(pid) => assert_eq!(pid, std::process::id()),
            Acquire::Acquired(_) => panic!("second acquire must report busy"),
        }
        assert_eq!(read_pid(&lock_path(&dir)), std::process::id());
        drop(first);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_lock_file_is_replaced() {
        let dir = tmp("stale");
        // A PID that cannot exist: nobody owns it, so the leftover lock is stale.
        fs::write(lock_path(&dir), "4294967290").unwrap();
        match acquire(&dir) {
            Acquire::Acquired(lock) => {
                assert_eq!(read_pid(&lock_path(&dir)), std::process::id());
                drop(lock);
            }
            Acquire::Busy(pid) => panic!("stale lock must not block startup (pid {pid})"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_file_is_removed_on_drop() {
        let dir = tmp("drop");
        let lock = match acquire(&dir) {
            Acquire::Acquired(l) => l,
            Acquire::Busy(_) => panic!("fresh dir must be acquirable"),
        };
        assert!(lock_path(&dir).exists());
        drop(lock);
        assert!(!lock_path(&dir).exists(), "drop must release the lock");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_does_not_linger_between_runs() {
        let dir = tmp("reuse");
        {
            let _lock = match acquire(&dir) {
                Acquire::Acquired(l) => l,
                Acquire::Busy(_) => panic!("fresh dir must be acquirable"),
            };
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(matches!(acquire(&dir), Acquire::Acquired(_)));
        let _ = fs::remove_dir_all(&dir);
    }
}
