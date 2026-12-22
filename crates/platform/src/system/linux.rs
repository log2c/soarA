//! Linux standalone binary installation and update helpers.
use crate::{Error, Result};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct TerminalLauncher {
    program: PathBuf,
    arguments: &'static [&'static str],
}

impl TerminalLauncher {
    pub(super) fn command(&self, executable: &Path, args: &[OsString]) -> Command {
        let mut command = Command::new(&self.program);
        // These terminals accept a program and distinct argv after the marker.
        // In particular, never use `sh -c`, $TERMINAL, or a string-valued -e.
        command.args(self.arguments).arg(executable).args(args);
        command
    }
}

const TERMINALS: &[(&str, &[&str])] = &[
    ("alacritty", &["-e"]),
    ("kitty", &["--"]),
    ("foot", &["--"]),
    ("xterm", &["-e"]),
    ("gnome-terminal", &["--wait", "--"]),
    ("konsole", &["--nofork", "-e"]),
];

#[cfg(target_os = "linux")]
pub(super) fn terminal_launcher() -> Result<TerminalLauncher> {
    find_terminal_launcher(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("DISPLAY").as_deref(),
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
    )
}

fn find_terminal_launcher(
    search_path: Option<&OsStr>,
    display: Option<&OsStr>,
    wayland_display: Option<&OsStr>,
) -> Result<TerminalLauncher> {
    if ![display, wayland_display]
        .into_iter()
        .flatten()
        .any(|value| !value.is_empty())
    {
        return Err(Error::native(
            "restart Ratatui",
            "no graphical terminal session (DISPLAY/WAYLAND_DISPLAY); the installation and downloaded archive are retained; reopen SoarA manually",
        ));
    }
    for (name, arguments) in TERMINALS {
        if (*name == "foot" && wayland_display.is_none_or(OsStr::is_empty))
            || (*name == "xterm" && display.is_none_or(OsStr::is_empty))
        {
            continue;
        }
        for directory in search_path
            .into_iter()
            .flat_map(std::env::split_paths)
            .filter(|path| path.is_absolute())
        {
            let program = directory.join(name);
            if executable_file(&program) {
                return Ok(TerminalLauncher { program, arguments });
            }
        }
    }
    Err(Error::native(
        "restart Ratatui",
        "no supported terminal emulator (alacritty, kitty, foot, xterm, gnome-terminal, konsole) on PATH; the installation and downloaded archive are retained; reopen SoarA manually",
    ))
}

fn executable_file(program: &Path) -> bool {
    std::fs::metadata(program).is_ok_and(|metadata| {
        #[cfg(unix)]
        let executable = metadata.permissions().mode() & 0o111 != 0;
        #[cfg(not(unix))]
        let executable = true; // Lets Windows unit tests exercise argv/selection logic.
        metadata.is_file() && executable
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn bundle_executable(bundle: &Path) -> PathBuf {
    bundle.join("soara")
}

#[cfg(target_os = "linux")]
pub(crate) fn bundle_path(executable: &Path) -> Result<PathBuf> {
    let executable_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("application executable", "invalid executable name"))?;
    if executable_name != "soara" {
        return Err(Error::invalid(
            "application executable",
            "self-update requires the packaged soara executable",
        ));
    }
    let parent = executable.parent().ok_or_else(|| {
        Error::invalid(
            "application executable",
            "executable has no parent directory",
        )
    })?;
    let bundle_name = parent
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("application bundle", "bundle directory has no name"))?;
    if !bundle_name.eq_ignore_ascii_case("SoarA") {
        return Err(Error::invalid(
            "application bundle",
            "self-update requires a dedicated SoarA directory",
        ));
    }
    Ok(parent.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_handoff_rejects_headless_or_missing_emulator_with_recovery_guidance() {
        for (display, wayland) in [(None, None), (Some(OsStr::new("")), None)] {
            let error = find_terminal_launcher(None, display, wayland)
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains("no graphical terminal session"));
            assert!(error.contains("archive are retained"));
            assert!(error.contains("manually"));
        }
        let root = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([root.path()]).unwrap();
        let error = find_terminal_launcher(Some(&path), Some(OsStr::new(":1")), None)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("no supported terminal emulator"));
        assert!(error.contains("manually"));
    }

    #[test]
    fn known_terminal_handoff_preserves_program_and_each_argument_without_shell_parsing() {
        let root = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([root.path()]).unwrap();
        let executable = root.path().join("SoarA path; $(literal)").join("soara");
        let launch_args = vec![
            OsString::from("--data-dir"),
            OsString::from("data path; $(literal)"),
            OsString::from("--settings"),
        ];
        for (name, prefix) in TERMINALS {
            let program = root.path().join(name);
            std::fs::write(&program, b"mock terminal").unwrap();
            #[cfg(unix)]
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let launcher = find_terminal_launcher(
                Some(&path),
                Some(OsStr::new(":1")),
                Some(OsStr::new("wayland-1")),
            )
            .unwrap();
            let command = launcher.command(&executable, &launch_args);
            assert_eq!(command.get_program(), program.as_os_str());
            let expected: Vec<_> = prefix
                .iter()
                .map(OsString::from)
                .chain([executable.as_os_str().to_owned()])
                .chain(launch_args.clone())
                .collect();
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                expected.iter().map(OsString::as_os_str).collect::<Vec<_>>()
            );
            std::fs::remove_file(program).unwrap();
        }
    }

    #[test]
    fn terminal_selection_skips_relative_path_and_incompatible_display_backend() {
        let root = tempfile::tempdir().unwrap();
        for name in ["foot", "xterm"] {
            let program = root.path().join(name);
            std::fs::write(&program, b"mock terminal").unwrap();
            #[cfg(unix)]
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([Path::new("."), root.path()]).unwrap();
        assert_eq!(
            find_terminal_launcher(Some(&path), Some(OsStr::new(":1")), None)
                .unwrap()
                .program,
            root.path().join("xterm")
        );
        assert_eq!(
            find_terminal_launcher(Some(&path), None, Some(OsStr::new("wayland-1")))
                .unwrap()
                .program,
            root.path().join("foot")
        );
        assert!(
            find_terminal_launcher(Some(OsStr::new(".")), Some(OsStr::new(":1")), None).is_err()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bundle_path_accepts_only_packaged_dedicated_directory() {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("SoarA");
        std::fs::create_dir(&bundle).unwrap();
        let executable = bundle.join("soara");
        std::fs::write(&executable, b"binary").unwrap();
        assert_eq!(bundle_path(&executable).unwrap(), bundle);

        let shared_bin = root.path().join("bin");
        std::fs::create_dir(&shared_bin).unwrap();
        let direct_executable = shared_bin.join("soara");
        std::fs::write(&direct_executable, b"binary").unwrap();
        assert!(bundle_path(&direct_executable).is_err());
        assert!(bundle_path(&bundle.join("other")).is_err());
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_for_process_exit(pid: u32) -> Result<()> {
    if pid > i32::MAX as u32 {
        return Err(Error::invalid(
            "parent process",
            "process id is out of range",
        ));
    }
    for _ in 0..60 {
        // SAFETY: kill(pid, 0) only probes process existence and sends no signal.
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err(Error::native(
        "wait for previous application",
        "previous process did not exit within 30 seconds",
    ))
}
