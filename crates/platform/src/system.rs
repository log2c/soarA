//! 系统 URL/目录打开和通知。所有操作均显式返回 OS 错误，不启动 shell。
use crate::{Error, Result};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Hidden arguments consumed by the application entry point's update helper.
/// They are passed as separate process arguments; no shell command is built.
pub const APPLY_UPDATE_ARGUMENT: &str = "--apply-update";
pub const UPDATE_STAGING_ARGUMENT: &str = "--update-staging";
pub const UPDATE_TARGET_ARGUMENT: &str = "--update-target";
pub const UPDATE_PARENT_PID_ARGUMENT: &str = "--update-parent-pid";
pub const UPDATE_WORKING_DIR_ARGUMENT: &str = "--update-working-dir";
pub const UPDATE_LAUNCH_ARGUMENTS_MARKER: &str = "--update-launch-args";

#[derive(Clone, Debug)]
pub struct UpdateRestart {
    pub helper_path: PathBuf,
    pub staged_bundle: PathBuf,
    pub target_bundle: PathBuf,
    pub parent_pid: u32,
    pub launch_args: Vec<OsString>,
    /// Original application working directory. The helper runs from the
    /// target's parent directory so Windows can rename the target directory.
    pub working_dir: Option<PathBuf>,
}

/// Resolve the running executable to its real path, following invocation symlinks.
///
/// Installed `soara` commands on macOS/Linux are symlinks into the app bundle, and
/// `current_exe()` may keep the symlink path. Updates must operate on the real
/// executable inside the bundle rather than rejecting the invocation symlink.
pub fn current_executable() -> Result<PathBuf> {
    let executable =
        std::env::current_exe().map_err(|error| Error::io("locate current executable", error))?;
    resolve_executable_path(&executable)
}

fn resolve_executable_path(executable: &Path) -> Result<PathBuf> {
    let resolved = executable
        .canonicalize()
        .map_err(|error| Error::io("resolve current executable", error))?;
    if !resolved.is_file() {
        return Err(Error::invalid(
            "application executable",
            "executable must be a regular file",
        ));
    }
    Ok(resolved)
}

/// Return the installed application bundle containing an executable.
///
/// On Windows this is the executable's parent directory (`SoarA/`); on
/// Linux it is the dedicated packaged `SoarA/` directory; on macOS it is the
/// enclosing `.app` directory. The executable must already exist and may not
/// be a symlink.
pub fn current_application_bundle(executable: impl AsRef<Path>) -> Result<PathBuf> {
    let executable = executable.as_ref();
    let metadata = std::fs::symlink_metadata(executable)
        .map_err(|error| Error::io("resolve application executable", error))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(Error::invalid(
            "application executable",
            "executable must be a regular file",
        ));
    }
    let executable = executable
        .canonicalize()
        .map_err(|error| Error::io("canonicalize application executable", error))?;
    #[cfg(target_os = "macos")]
    {
        macos::bundle_path(&executable)
    }
    #[cfg(target_os = "linux")]
    {
        linux::bundle_path(&executable)
    }
    #[cfg(windows)]
    {
        windows::bundle_path(&executable)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = executable;
        Err(Error::unsupported("application bundle updates"))
    }
}

/// Resolve the launch executable inside an application bundle and verify it exists.
pub fn application_bundle_executable(bundle: impl AsRef<Path>) -> Result<PathBuf> {
    let bundle = require_absolute_path(bundle.as_ref(), "application bundle")?;
    #[cfg(target_os = "macos")]
    let executable = macos::bundle_executable(&bundle);
    #[cfg(target_os = "linux")]
    let executable = linux::bundle_executable(&bundle);
    #[cfg(windows)]
    let executable = windows::bundle_executable(&bundle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = bundle;
        return Err(Error::unsupported("application bundle updates"));
    }
    if !executable.is_file() {
        return Err(Error::invalid(
            "application executable",
            "application bundle executable is missing",
        ));
    }
    Ok(executable)
}

/// Remove update helper executables left next to an installed application
/// bundle. Returns `true` while a matching helper still exists, allowing the
/// just-launched application to retry cleanup after the helper exits.
pub fn cleanup_update_helpers(executable: impl AsRef<Path>) -> Result<bool> {
    let bundle = current_application_bundle(executable.as_ref())?;
    let parent = bundle
        .parent()
        .ok_or_else(|| Error::invalid("application bundle", "bundle has no parent"))?;
    let mut remaining = false;
    let entries = std::fs::read_dir(parent)
        .map_err(|error| Error::io("scan update helper directory", error))?;
    for entry in entries {
        let entry = entry.map_err(|error| Error::io("scan update helper directory", error))?;
        let name = entry.file_name();
        if !name.to_string_lossy().contains(".soara-update-helper-") {
            continue;
        }
        let path = entry.path();
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(Error::io("read update helper", error)),
        };
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            continue;
        }
        if std::fs::remove_file(&path).is_err() {
            remaining = true;
        }
    }
    Ok(remaining)
}

/// Copy the currently running executable to a unique helper path and prepare
/// the direct-process arguments used to apply a staged update after exit.
/// `launch_args` should be the original process arguments excluding argv[0].
pub fn prepare_update_restart(
    executable: impl AsRef<Path>,
    staged_bundle: impl AsRef<Path>,
    target_bundle: impl AsRef<Path>,
    launch_args: &[OsString],
) -> Result<UpdateRestart> {
    let executable = executable.as_ref();
    let source_metadata = std::fs::symlink_metadata(executable)
        .map_err(|error| Error::io("read update helper source", error))?;
    if !source_metadata.is_file() || source_metadata.file_type().is_symlink() {
        return Err(Error::invalid(
            "update helper source",
            "source must be a regular file",
        ));
    }
    let executable = executable
        .canonicalize()
        .map_err(|error| Error::io("canonicalize update helper source", error))?;
    let staged_bundle = require_absolute_directory(staged_bundle.as_ref(), "staged bundle")?;
    let target_bundle = require_absolute_path(target_bundle.as_ref(), "target bundle")?;
    if staged_bundle == target_bundle {
        return Err(Error::invalid(
            "target bundle",
            "staged and target bundles must differ",
        ));
    }
    // Keep the helper outside the bundle being replaced so backing up the
    // target directory does not move the process performing the replacement.
    let helper_parent = target_bundle
        .parent()
        .ok_or_else(|| Error::invalid("target bundle", "target bundle has no parent"))?;
    let helper_path = copy_helper(&executable, helper_parent)?;
    Ok(UpdateRestart {
        helper_path,
        staged_bundle,
        target_bundle,
        parent_pid: std::process::id(),
        launch_args: launch_args.to_vec(),
        working_dir: std::env::current_dir().ok(),
    })
}

/// Spawn the prepared helper with direct argv passing. The caller must stop
/// using the target bundle and exit promptly after this returns successfully.
pub fn spawn_update_restart(request: &UpdateRestart) -> Result<Child> {
    request.validate()?;
    let helper_working_dir = request
        .target_bundle
        .parent()
        .filter(|directory| directory.is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let mut command = Command::new(&request.helper_path);
    command
        .current_dir(helper_working_dir)
        .arg(APPLY_UPDATE_ARGUMENT)
        .arg(UPDATE_STAGING_ARGUMENT)
        .arg(&request.staged_bundle)
        .arg(UPDATE_TARGET_ARGUMENT)
        .arg(&request.target_bundle)
        .arg(UPDATE_PARENT_PID_ARGUMENT)
        .arg(request.parent_pid.to_string());
    if let Some(working_dir) = &request.working_dir {
        command.arg(UPDATE_WORKING_DIR_ARGUMENT).arg(working_dir);
    }
    command
        .arg(UPDATE_LAUNCH_ARGUMENTS_MARKER)
        .args(&request.launch_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .spawn()
        .map_err(|error| Error::io("spawn update helper", error))
}

impl UpdateRestart {
    fn validate(&self) -> Result<()> {
        require_absolute_file(&self.helper_path, "update helper")?;
        require_absolute_directory(&self.staged_bundle, "staged bundle")?;
        require_absolute_path(&self.target_bundle, "target bundle")?;
        if self.staged_bundle == self.target_bundle {
            return Err(Error::invalid(
                "target bundle",
                "staged and target bundles must differ",
            ));
        }
        Ok(())
    }
}

fn require_absolute_path(path: &Path, field: &'static str) -> Result<PathBuf> {
    if path.as_os_str().is_empty() || path.to_string_lossy().contains('\0') || !path.is_absolute() {
        return Err(Error::invalid(
            field,
            "an absolute path without NUL is required",
        ));
    }
    Ok(path.to_path_buf())
}

fn require_absolute_file(path: &Path, field: &'static str) -> Result<PathBuf> {
    let path = require_absolute_path(path, field)?;
    let metadata =
        std::fs::symlink_metadata(&path).map_err(|error| Error::io("read update helper", error))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(Error::invalid(field, "a regular file is required"));
    }
    Ok(path)
}

fn require_absolute_directory(path: &Path, field: &'static str) -> Result<PathBuf> {
    let path = require_absolute_path(path, field)?;
    let metadata =
        std::fs::symlink_metadata(&path).map_err(|error| Error::io("read staged bundle", error))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::invalid(field, "a regular directory is required"));
    }
    Ok(path)
}

fn copy_helper(executable: &Path, parent: &Path) -> Result<PathBuf> {
    let stem = executable
        .file_name()
        .unwrap_or_else(|| OsStr::new("soara"))
        .to_string_lossy();
    for sequence in 0..100u32 {
        let path = parent.join(format!(
            ".{stem}.soara-update-helper-{}-{sequence}",
            std::process::id()
        ));
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        match created {
            Ok(file) => drop(file),
            Err(_) => continue,
        }
        if let Err(error) = std::fs::copy(executable, &path) {
            let _ = std::fs::remove_file(&path);
            return Err(Error::io("copy update helper", error));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(metadata) = std::fs::metadata(executable) {
                let _ = std::fs::set_permissions(&path, metadata.permissions());
            } else {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
            }
        }
        return Ok(path);
    }
    Err(Error::native(
        "copy update helper",
        "could not allocate a unique helper path",
    ))
}

#[derive(Clone, Debug)]
pub struct UpdateApplyRequest {
    pub staged_bundle: PathBuf,
    pub target_bundle: PathBuf,
    pub parent_pid: u32,
    pub launch_args: Vec<OsString>,
    pub working_dir: Option<PathBuf>,
}

/// Apply a staged bundle after the old process exits, then launch the new
/// executable with the original arguments. Replacement is rollback-safe: the
/// old bundle is restored if either rename or launch fails.
pub fn apply_update_and_restart(request: &UpdateApplyRequest) -> Result<Child> {
    let staged = require_absolute_directory(&request.staged_bundle, "staged bundle")?;
    let target = require_absolute_path(&request.target_bundle, "target bundle")?;
    if staged == target {
        return Err(Error::invalid(
            "target bundle",
            "staged and target bundles must differ",
        ));
    }
    let staged_parent = staged
        .parent()
        .ok_or_else(|| Error::invalid("staged bundle", "bundle has no parent"))?;
    let target_parent = target
        .parent()
        .ok_or_else(|| Error::invalid("target bundle", "bundle has no parent"))?;
    let _staged_parent = staged_parent
        .canonicalize()
        .map_err(|error| Error::io("resolve staged bundle parent", error))?;
    let target_parent = target_parent
        .canonicalize()
        .map_err(|error| Error::io("resolve target bundle parent", error))?;
    if staged.starts_with(&target) || target.starts_with(&staged) {
        return Err(Error::invalid(
            "target bundle",
            "staged and target bundles must not contain each other",
        ));
    }
    if request.parent_pid == std::process::id() {
        return Err(Error::invalid(
            "parent process",
            "update helper cannot wait for itself",
        ));
    }
    // A Windows process with its current directory inside the target bundle
    // prevents that directory from being renamed. Leave the target before
    // waiting for the old application to exit and replacing it.
    std::env::set_current_dir(&target_parent)
        .map_err(|error| Error::io("leave target bundle working directory", error))?;
    wait_for_parent(request.parent_pid)?;
    let backup = unique_sibling(&target, "backup")?;
    let had_target = std::fs::symlink_metadata(&target).is_ok();
    if had_target {
        let metadata = std::fs::symlink_metadata(&target)
            .map_err(|error| Error::io("read current application bundle", error))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(Error::invalid(
                "target bundle",
                "target must be a regular directory",
            ));
        }
        std::fs::rename(&target, &backup)
            .map_err(|error| Error::io("backup current application bundle", error))?;
    }
    if let Err(error) = std::fs::rename(&staged, &target) {
        if had_target {
            let _ = std::fs::rename(&backup, &target);
        }
        return Err(Error::io("install staged application bundle", error));
    }

    let executable = {
        #[cfg(windows)]
        {
            windows::bundle_executable(&target)
        }
        #[cfg(target_os = "macos")]
        {
            macos::bundle_executable(&target)
        }
        #[cfg(target_os = "linux")]
        {
            linux::bundle_executable(&target)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = &target;
            return Err(Error::unsupported("application bundle updates"));
        }
    };
    let mut launch_command = Command::new(&executable);
    launch_command
        .args(&request.launch_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(working_dir) = request.working_dir.as_ref().filter(|path| path.is_dir()) {
        launch_command.current_dir(working_dir);
    }
    let launch = launch_command.spawn();
    #[allow(unused_mut)] // Mutable only for the macOS launcher handoff check.
    let mut child = match launch {
        Ok(child) => child,
        Err(error) => {
            let _ = std::fs::rename(&target, &staged);
            if had_target {
                let _ = std::fs::rename(&backup, &target);
            }
            return Err(Error::io("launch updated application", error));
        }
    };
    #[cfg(target_os = "macos")]
    if let Err(error) = confirm_macos_launcher_started(&mut child) {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::rename(&target, &staged);
        if had_target {
            let _ = std::fs::rename(&backup, &target);
        }
        return Err(error);
    }
    if had_target {
        let _ = std::fs::remove_dir_all(&backup);
    }
    if let Some(parent) = staged.parent()
        && parent != target_parent
        && parent
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".soara-update-"))
    {
        let _ = std::fs::remove_dir(parent);
    }
    Ok(child)
}

#[cfg(target_os = "macos")]
fn confirm_macos_launcher_started(child: &mut Child) -> Result<()> {
    // Packaged macOS bundles use a small launcher script. `spawn()` can succeed
    // even when its later `exec`/osascript handoff fails, so catch immediate
    // failures while leaving long-running GPUI and Terminal launches alone.
    let deadline = std::time::Instant::now() + Duration::from_millis(600);
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| Error::io("check updated application launch", error))?
        {
            if status.success() {
                return Ok(());
            }
            return Err(Error::native(
                "launch updated application",
                format!("macOS launcher exited early with {status}"),
            ));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn unique_sibling(path: &Path, suffix: &str) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::invalid("target bundle", "bundle has no parent"))?;
    let name = path
        .file_name()
        .unwrap_or_else(|| OsStr::new("SoarA"))
        .to_string_lossy();
    for sequence in 0..100u32 {
        let candidate = parent.join(format!(
            ".{name}.soara-{suffix}-{}-{sequence}",
            std::process::id()
        ));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(Error::native(
        "prepare application bundle replacement",
        "could not allocate a unique backup path",
    ))
}

fn wait_for_parent(pid: u32) -> Result<()> {
    if pid == 0 {
        return Ok(());
    }
    #[cfg(windows)]
    {
        windows::wait_for_process_exit(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::wait_for_process_exit(pid)
    }
    #[cfg(target_os = "linux")]
    {
        linux::wait_for_process_exit(pid)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        Ok(())
    }
}

/// Apply a global terminal font size to the hosting terminal when supported.
///
/// Only macOS Terminal.app exposes a reliable scriptable font size for the exact
/// tab (matched by its TTY device); other terminals control font size themselves,
/// so the setting is persisted but this function is a no-op there.
pub fn apply_terminal_font_size(size: i32) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::{process::Stdio, sync::OnceLock};
        static BASELINE: OnceLock<Option<i32>> = OnceLock::new();
        if std::env::var("TERM_PROGRAM").ok().as_deref() != Some("Apple_Terminal") {
            return Ok(());
        }
        let Some(tty) = current_tty() else {
            return Ok(());
        };
        if !valid_terminal_tty(&tty) {
            return Ok(());
        }
        let baseline = *BASELINE.get_or_init(|| query_apple_terminal_font_size(&tty));
        let target = if size > 0 {
            size.clamp(4, 72)
        } else {
            match baseline {
                Some(size) if size > 0 => size,
                _ => return Ok(()),
            }
        };
        let script = format!(
            "tell application \"Terminal\"\n  repeat with w in windows\n    repeat with t in tabs of w\n      if tty of t is \"{tty}\" then\n        set font size of t to {target}\n      end if\n    end repeat\n  end repeat\nend tell"
        );
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| Error::io("apply terminal font size", error))?;
        if !output.success() {
            return Err(Error::native(
                "apply terminal font size",
                "Terminal.app rejected font size update",
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = size;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn valid_terminal_tty(tty: &str) -> bool {
    tty.starts_with("/dev/tty")
        && tty.len() > "/dev/tty".len()
        && tty
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'/')
}

#[cfg(target_os = "macos")]
fn current_tty() -> Option<String> {
    // SAFETY: ttyname returns either null or a valid NUL-terminated string owned
    // by libc for the lifetime of the current thread's file descriptor table.
    let pointer = unsafe { libc::ttyname(0) };
    if pointer.is_null() {
        return None;
    }
    // SAFETY: pointer is non-null and NUL-terminated per ttyname(3).
    let value = unsafe { std::ffi::CStr::from_ptr(pointer) };
    value.to_str().ok().map(str::to_owned)
}

#[cfg(target_os = "macos")]
fn query_apple_terminal_font_size(tty: &str) -> Option<i32> {
    let script = format!(
        "tell application \"Terminal\"\n  repeat with w in windows\n    repeat with t in tabs of w\n      if tty of t is \"{tty}\" then\n        return font size of t\n      end if\n    end repeat\n  end repeat\nend tell\nreturn 0"
    );
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<i32>()
        .ok()
}

/// Open a validated external URL without invoking a shell.
pub fn open_url_background(url: &str) -> Result<()> {
    validate_url(url)?;
    #[cfg(windows)]
    {
        windows::open_url(url)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_url(url)
    }
    #[cfg(target_os = "linux")]
    {
        open_with_program("xdg-open", url.as_ref())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Err(Error::unsupported("system URL opener"))
    }
}

/// Open an existing path using the platform's configured opener.
pub fn open_path_background(path: impl AsRef<Path>) -> Result<()> {
    let path = path
        .as_ref()
        .canonicalize()
        .map_err(|e| Error::io("resolve system path", e))?;
    #[cfg(windows)]
    {
        windows::open_path(&path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_path(&path)
    }
    #[cfg(target_os = "linux")]
    {
        open_with_program("xdg-open", path.as_os_str())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err(Error::unsupported("system path opener"))
    }
}

pub fn open_directory_background(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if path.as_os_str().is_empty() {
        return Err(Error::invalid("directory", "empty path"));
    }
    std::fs::create_dir_all(path).map_err(|e| Error::io("create directory", e))?;
    open_path_background(path)
}

#[cfg(target_os = "linux")]
fn open_with_program(program: &str, target: &OsStr) -> Result<()> {
    let output = Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| Error::io("start system opener", error))?;
    if !output.status.success() {
        return Err(Error::native(
            "system opener",
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<()> {
    if url.is_empty() || url.chars().any(char::is_control) {
        return Err(Error::invalid("URL", "empty URL or control character"));
    }
    let (scheme, tail) = url
        .split_once(':')
        .ok_or_else(|| Error::invalid("URL", "a URL scheme is required"))?;
    if tail.is_empty() {
        return Err(Error::invalid("URL", "URL target is empty"));
    }
    if !["http", "https", "mailto"]
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    {
        return Err(Error::invalid(
            "URL",
            "supported schemes are http, https and mailto",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn write_test_executable(destination: &Path, source: &Path) {
        #[cfg(windows)]
        {
            std::fs::copy(source, destination).unwrap();
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let _ = source;
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(destination, b"#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(destination, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn system_url_input_is_not_a_shell_command() {
        assert!(validate_url("https://example.com/a?q=$HOME").is_ok());
        assert!(validate_url("mailto:a@example.com").is_ok());
        for invalid in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https:",
            "https://a\nopen",
        ] {
            assert!(validate_url(invalid).is_err());
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn terminal_font_script_rejects_unsafe_tty_names() {
        assert!(valid_terminal_tty("/dev/ttys004"));
        assert!(!valid_terminal_tty("/dev/ttys004\" & do shell script \"x"));
        assert!(!valid_terminal_tty("/dev/null"));
        assert!(!valid_terminal_tty(""));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_launcher_early_failure_is_not_treated_as_a_successful_restart() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let launcher = root.path().join("failed-launcher");
        std::fs::write(&launcher, b"#!/bin/sh\nexit 23\n").unwrap();
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut child = Command::new(&launcher).spawn().unwrap();
        assert!(confirm_macos_launcher_started(&mut child).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn current_executable_resolution_follows_invocation_symlink() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("soara-bin");
        std::fs::write(&real, b"binary").unwrap();
        let link = root.path().join("soara");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            resolve_executable_path(&link).unwrap(),
            real.canonicalize().unwrap()
        );
        // Explicit bundle API still rejects a symlink path passed directly.
        assert!(current_application_bundle(&link).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn self_update_cleanup_removes_stale_helpers_only() {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("SoarA");
        std::fs::create_dir(&bundle).unwrap();
        let executable = bundle.join("SoarA.exe");
        std::fs::write(&executable, b"binary").unwrap();
        let helper = root.path().join(".SoarA.exe.soara-update-helper-1-0");
        std::fs::write(&helper, b"helper").unwrap();
        let unrelated = root.path().join("user-file.txt");
        std::fs::write(&unrelated, b"keep").unwrap();

        assert!(!cleanup_update_helpers(&executable).unwrap());
        assert!(!helper.exists());
        assert!(unrelated.exists());
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn update_helper_is_created_outside_target_bundle() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("SoarA");
        std::fs::create_dir(&target).unwrap();
        let staged_parent = root.path().join(".soara-update-test");
        std::fs::create_dir(&staged_parent).unwrap();
        let staged = staged_parent.join("SoarA");
        std::fs::create_dir(&staged).unwrap();
        let source = root.path().join("source-helper");
        std::fs::write(&source, b"helper").unwrap();
        let launch_args = vec![OsString::from("--settings")];

        let request = prepare_update_restart(&source, &staged, &target, &launch_args).unwrap();
        assert_eq!(request.helper_path.parent(), Some(root.path()));
        assert!(!request.helper_path.starts_with(&target));
        assert_eq!(request.parent_pid, std::process::id());
        assert_eq!(request.launch_args, launch_args);
        let _ = std::fs::remove_file(request.helper_path);
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn update_apply_rejects_nested_staging_and_self_parent() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("SoarA");
        std::fs::create_dir(&target).unwrap();
        let nested = target.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let staged = nested.join("SoarA");
        std::fs::create_dir(&staged).unwrap();
        let nested_request = UpdateApplyRequest {
            staged_bundle: staged,
            target_bundle: target.clone(),
            parent_pid: 0,
            launch_args: vec![],
            working_dir: None,
        };
        assert!(apply_update_and_restart(&nested_request).is_err());

        let sibling_staged = root.path().join("second").join("SoarA");
        std::fs::create_dir_all(&sibling_staged).unwrap();
        let self_parent = UpdateApplyRequest {
            staged_bundle: sibling_staged,
            target_bundle: target,
            parent_pid: std::process::id(),
            launch_args: vec![],
            working_dir: None,
        };
        assert!(apply_update_and_restart(&self_parent).is_err());
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn applies_staged_bundle_and_launches_updated_executable() {
        let root = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let (target_name, executable_rel, source_executable, parent_program, parent_args) = (
            "SoarA",
            "SoarA.exe",
            std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:Windows"))
                .join("System32")
                .join("whoami.exe"),
            "cmd",
            vec!["/C", "exit", "0"],
        );
        #[cfg(target_os = "macos")]
        let (target_name, executable_rel, source_executable, parent_program, parent_args) = (
            "SoarA.app",
            "Contents/MacOS/SoarA",
            PathBuf::from("/usr/bin/true"),
            "/usr/bin/true",
            Vec::<&str>::new(),
        );
        #[cfg(target_os = "linux")]
        let (target_name, executable_rel, source_executable, parent_program, parent_args) = (
            "SoarA",
            "soara",
            PathBuf::from("/usr/bin/true"),
            "/usr/bin/true",
            Vec::<&str>::new(),
        );
        let target = root.path().join(target_name);
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old.txt"), b"old").unwrap();
        let staged_parent = root.path().join(".soara-update-test");
        let staged = staged_parent.join(target_name);
        let staged_executable = staged.join(executable_rel);
        std::fs::create_dir_all(staged_executable.parent().unwrap()).unwrap();
        write_test_executable(&staged_executable, &source_executable);
        std::fs::write(staged.join("new.txt"), b"new").unwrap();
        let parent_pid = {
            let mut parent = Command::new(parent_program)
                .args(parent_args)
                .spawn()
                .unwrap();
            let pid = parent.id();
            let _ = parent.wait();
            pid
        };

        let mut child = apply_update_and_restart(&UpdateApplyRequest {
            staged_bundle: staged,
            target_bundle: target.clone(),
            parent_pid,
            launch_args: vec![],
            working_dir: None,
        })
        .unwrap();
        let status = child.wait().unwrap();
        assert!(
            status.success(),
            "updated executable exited with {status:?}"
        );
        assert_eq!(std::fs::read(target.join("new.txt")).unwrap(), b"new");
        assert!(!target.join("old.txt").exists());
        assert!(target.join(executable_rel).is_file());
        assert!(!staged_parent.exists());
        assert!(
            !root
                .path()
                .join(format!(
                    ".{target_name}.soara-backup-{}",
                    std::process::id()
                ))
                .exists()
        );
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn update_apply_child_entry() {
        let Some(root) = std::env::var_os("SOARA_UPDATE_APPLY_CHILD_ROOT").map(PathBuf::from)
        else {
            return;
        };
        let target_name = if cfg!(target_os = "macos") {
            "SoarA.app"
        } else {
            "SoarA"
        };
        let target = root.join(target_name);
        let staged = root.join(".soara-update-test").join(target_name);
        let mut child = apply_update_and_restart(&UpdateApplyRequest {
            staged_bundle: staged,
            target_bundle: target,
            parent_pid: 0,
            launch_args: vec![],
            working_dir: Some(root),
        })
        .expect("update apply from a target working directory must succeed");
        assert!(child.wait().unwrap().success());
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn update_apply_releases_target_working_directory_before_rename() {
        let root = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let (target_name, executable_rel, source_executable) = (
            "SoarA",
            "SoarA.exe",
            std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("System32")
                .join("whoami.exe"),
        );
        #[cfg(target_os = "macos")]
        let (target_name, executable_rel, source_executable) = (
            "SoarA.app",
            "Contents/MacOS/SoarA",
            PathBuf::from("/usr/bin/true"),
        );
        #[cfg(target_os = "linux")]
        let (target_name, executable_rel, source_executable) =
            ("SoarA", "soara", PathBuf::from("/usr/bin/true"));
        let target = root.path().join(target_name);
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old.txt"), b"old").unwrap();
        let staged_parent = root.path().join(".soara-update-test");
        let staged = staged_parent.join(target_name);
        let staged_executable = staged.join(executable_rel);
        std::fs::create_dir_all(staged_executable.parent().unwrap()).unwrap();
        write_test_executable(&staged_executable, &source_executable);
        std::fs::write(staged.join("new.txt"), b"new").unwrap();

        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::update_apply_child_entry"),
                "--nocapture",
            ])
            .current_dir(&target)
            .env("SOARA_UPDATE_APPLY_CHILD_ROOT", root.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read(target.join("new.txt")).unwrap(), b"new");
        assert!(!target.join("old.txt").exists());
        assert!(target.join(executable_rel).is_file());
        assert!(!staged_parent.exists());
    }
}
