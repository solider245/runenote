//! Windows child-process helpers.
//!
//! RuneNote is a GUI-subsystem executable. On Windows, spawning a console program (`git`,
//! `tasklist`, `cmd`, `python`, ...) from a GUI process allocates a fresh console window unless
//! `CREATE_NO_WINDOW` is set, which makes the app look like it is flashing a cmd window. Every
//! background helper we spawn should go through [`hide_console`].

/// Hide the console window a console-subsystem child would otherwise allocate.
///
/// No-op on non-Windows targets. `CommandExt::creation_flags` is safe; no `unsafe` is needed.
pub fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_console_accepts_a_command_on_every_platform() {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("--version");
        hide_console(&mut cmd);
    }
}
