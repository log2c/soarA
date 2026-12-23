//! 系统 URL/目录打开和通知。所有操作均显式返回 OS 错误，不启动 shell。
use crate::{Error, Result};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
#[cfg(any(target_os = "linux", test))]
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
pub const UPDATE_LAUNCH_MODE_ARGUMENT: &str = "--update-launch-mode";
pub const UPDATE_LAUNCH_ARGUMENTS_MARKER: &str = "--update-launch-args";
/// Set only on a fresh Windows Ratatui console child, before its UI starts.
pub const UPDATE_CONSOLE_ENV: &str = "SOARA_UPDATE_NEW_CONSOLE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateLaunchMode {
    Ratatui,
    GpuiKit,
}

impl UpdateLaunchMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ratatui => "ratatui",
            Self::GpuiKit => "gpui-kit",
        }
    }

    pub fn parse(value: &OsStr) -> Result<Self> {
        match value.to_str() {
            Some("ratatui") => Ok(Self::Ratatui),
            Some("gpui-kit") => Ok(Self::GpuiKit),
            _ => Err(Error::invalid(
                "update launch mode",
                "expected ratatui or gpui-kit",
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub struct UpdateRestart {
    pub helper_path: PathBuf,
    pub staged_bundle: PathBuf,
    pub target_bundle: PathBuf,
    pub parent_pid: u32,
    pub launch_args: Vec<OsString>,
    pub launch_mode: UpdateLaunchMode,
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

/// Return the installed application directory containing an executable.
///
/// On macOS this is the enclosing `.app` directory, which is replaced as a unit
/// during an update. On Windows and Linux it is the executable's parent
/// directory: the update replaces the package files inside it, so the directory
/// may also contain unrelated files. The executable must already exist and may
/// not be a symlink.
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
    launch_mode: UpdateLaunchMode,
) -> Result<UpdateRestart> {
    // Fail while the original UI can still explain an unsupported/headless
    // restart. The downloaded archive is never removed by this preparation.
    validate_update_launch_mode(launch_mode)?;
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
        launch_mode,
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
        .arg(request.parent_pid.to_string())
        .arg(UPDATE_LAUNCH_MODE_ARGUMENT)
        .arg(request.launch_mode.as_str());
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
        validate_update_launch_mode(self.launch_mode)?;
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
    pub launch_mode: UpdateLaunchMode,
    pub working_dir: Option<PathBuf>,
}

fn validate_update_launch_mode(mode: UpdateLaunchMode) -> Result<()> {
    #[cfg(target_os = "linux")]
    if mode == UpdateLaunchMode::Ratatui {
        linux::terminal_launcher()?;
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    if mode == UpdateLaunchMode::Ratatui {
        return Err(Error::unsupported(
            "interactive terminal restart; reopen the retained installation manually",
        ));
    }
    let _ = mode;
    Ok(())
}

/// Launch both an updated bundle and a restored installation using the same
/// UI-specific terminal/desktop handoff. No shell command is assembled here.
pub fn launch_application_bundle(
    bundle: impl AsRef<Path>,
    launch_args: &[OsString],
    working_dir: Option<&Path>,
    mode: UpdateLaunchMode,
) -> Result<Child> {
    let executable = application_bundle_executable(bundle)?;
    #[cfg(target_os = "linux")]
    let mut command = if mode == UpdateLaunchMode::Ratatui {
        linux::terminal_launcher()?.command(&executable, launch_args)
    } else {
        let mut command = Command::new(&executable);
        command.args(launch_args);
        command
    };
    #[cfg(not(target_os = "linux"))]
    let mut command = {
        let mut command = Command::new(&executable);
        command.args(launch_args);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove(UPDATE_CONSOLE_ENV);
    if let Some(directory) = working_dir.filter(|path| path.is_dir()) {
        command.current_dir(directory);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, DETACHED_PROCESS};
        if mode == UpdateLaunchMode::Ratatui {
            // CREATE_NEW_CONSOLE alone leaves Rust's explicitly redirected
            // standard handles pointing at NUL. Startup reopens CONIN$/CONOUT$.
            command
                .creation_flags(CREATE_NEW_CONSOLE)
                .env(UPDATE_CONSOLE_ENV, "1");
        } else {
            command.creation_flags(DETACHED_PROCESS);
        }
    }
    let mut child = command
        .spawn()
        .map_err(|error| Error::io("launch updated application", error))?;
    #[cfg(target_os = "macos")]
    let confirmation = confirm_macos_launcher_started(&mut child);
    #[cfg(any(windows, target_os = "linux"))]
    let confirmation = if mode == UpdateLaunchMode::Ratatui {
        confirm_launcher_started(&mut child, "terminal launcher")
    } else {
        Ok(())
    };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let confirmation = validate_update_launch_mode(mode);
    if let Err(error) = confirmation {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

/// Rebind the fresh Windows console child's standard handles before any
/// terminal library caches them. Called only by the Ratatui application entry.
#[cfg(windows)]
pub fn reopen_update_console() -> Result<()> {
    windows::reopen_console_stdio()
}

/// Apply a staged bundle after the old process exits, then launch the new
/// executable with the original arguments. Replacement is rollback-safe: the
/// old bundle is restored if either rename or launch fails.
pub fn apply_update_and_restart(request: &UpdateApplyRequest) -> Result<Child> {
    apply_update_with_launcher(request, |bundle| {
        launch_application_bundle(
            bundle,
            &request.launch_args,
            request.working_dir.as_deref(),
            request.launch_mode,
        )
    })
}

fn apply_update_with_launcher(
    request: &UpdateApplyRequest,
    launch: impl FnOnce(&Path) -> Result<Child>,
) -> Result<Child> {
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
    // The helper must not keep the target directory as its working directory:
    // Windows cannot rename a directory that is in use, which would also break
    // the rollback of a macOS bundle swap. Leave it before waiting for the old
    // application to exit and replacing it.
    std::env::set_current_dir(&target_parent)
        .map_err(|error| Error::io("leave target bundle working directory", error))?;
    wait_for_parent(request.parent_pid)?;
    // A macOS install is an `.app` bundle that must move as a unit. Windows and
    // Linux packages are plain files, so they are replaced individually; that
    // also supports an executable extracted into a directory shared with other
    // files, without renaming or removing the directory itself.
    #[cfg(target_os = "macos")]
    let child = install_bundle(&staged, &target, launch)?;
    #[cfg(not(target_os = "macos"))]
    let child = install_files(&staged, &target, launch)?;
    remove_staging_directory(&staged);
    Ok(child)
}

#[cfg(target_os = "macos")]
fn install_bundle(
    staged: &Path,
    target: &Path,
    launch: impl FnOnce(&Path) -> Result<Child>,
) -> Result<Child> {
    let backup = unique_sibling(target, "backup")?;
    let had_target = std::fs::symlink_metadata(target).is_ok();
    if had_target {
        let metadata = std::fs::symlink_metadata(target)
            .map_err(|error| Error::io("read current application bundle", error))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(Error::invalid(
                "target bundle",
                "target must be a regular directory",
            ));
        }
        std::fs::rename(target, &backup)
            .map_err(|error| Error::io("backup current application bundle", error))?;
    }
    if let Err(error) = std::fs::rename(staged, target) {
        if had_target {
            let _ = std::fs::rename(&backup, target);
        }
        return Err(Error::io("install staged application bundle", error));
    }
    match launch(target) {
        Ok(child) => {
            if had_target {
                let _ = std::fs::remove_dir_all(&backup);
            }
            Ok(child)
        }
        Err(error) => {
            // Keep the staged installation for diagnosis/manual retry, and put
            // the old installation back before the helper tries to reopen it.
            let restore = (|| {
                std::fs::rename(target, staged)?;
                if had_target {
                    std::fs::rename(&backup, target)?;
                }
                std::io::Result::Ok(())
            })();
            if let Err(restore_error) = restore {
                return Err(Error::native(
                    "restore application after failed launch",
                    format!(
                        "{error}; rollback failed: {restore_error}; backup: {}",
                        backup.display()
                    ),
                ));
            }
            Err(error)
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn install_files(
    staged: &Path,
    target: &Path,
    launch: impl FnOnce(&Path) -> Result<Child>,
) -> Result<Child> {
    let metadata = std::fs::symlink_metadata(target)
        .map_err(|error| Error::io("read current application directory", error))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::invalid(
            "target bundle",
            "target must be a regular directory",
        ));
    }
    // Fail before touching the installation when the package cannot be started.
    application_bundle_executable(staged)?;
    let files = staged_files(staged)?;
    let backup = staged
        .parent()
        .ok_or_else(|| Error::invalid("staged bundle", "bundle has no parent"))?
        .join(format!(".soara-update-backup-{}", std::process::id()));
    std::fs::create_dir_all(&backup)
        .map_err(|error| Error::io("create update backup directory", error))?;
    let mut installed = Vec::new();
    let mut saved = Vec::new();
    for relative in &files {
        let source = staged.join(relative);
        let destination = target.join(relative);
        if let Some(parent) = destination.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            let _ = rollback_files(&backup, staged, target, &installed, &saved);
            return Err(Error::io("create application directory", error));
        }
        match std::fs::symlink_metadata(&destination) {
            Ok(existing) => {
                if !existing.is_file() || existing.file_type().is_symlink() {
                    let error = Error::invalid(
                        "target bundle",
                        format!("{} is not a regular file", destination.display()),
                    );
                    let _ = rollback_files(&backup, staged, target, &installed, &saved);
                    return Err(error);
                }
                let previous = backup.join(relative);
                if let Some(parent) = previous.parent()
                    && let Err(error) = std::fs::create_dir_all(parent)
                {
                    let _ = rollback_files(&backup, staged, target, &installed, &saved);
                    return Err(Error::io("create update backup directory", error));
                }
                if let Err(error) = std::fs::rename(&destination, &previous) {
                    let _ = rollback_files(&backup, staged, target, &installed, &saved);
                    return Err(Error::io("back up current application file", error));
                }
                saved.push(relative.clone());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                let _ = rollback_files(&backup, staged, target, &installed, &saved);
                return Err(Error::io("read current application file", error));
            }
        }
        if let Err(error) = std::fs::rename(&source, &destination) {
            let _ = rollback_files(&backup, staged, target, &installed, &saved);
            return Err(Error::io("install staged application file", error));
        }
        installed.push(relative.clone());
    }
    match launch(target) {
        Ok(child) => {
            let _ = std::fs::remove_dir_all(&backup);
            Ok(child)
        }
        Err(error) => {
            // Files already replaced are moved back into the staging directory so
            // the downloaded package stays available for a manual retry.
            if let Err(rollback_error) = rollback_files(&backup, staged, target, &installed, &saved)
            {
                return Err(Error::native(
                    "restore application after failed launch",
                    format!(
                        "{error}; rollback failed: {rollback_error}; backup: {}",
                        backup.display()
                    ),
                ));
            }
            Err(error)
        }
    }
}

/// Restore installed files from the staging directory and move the previous
/// versions back out of the backup directory. Every step is best effort so one
/// failed rename does not strand the remaining files.
#[cfg(not(target_os = "macos"))]
fn rollback_files(
    backup: &Path,
    staged: &Path,
    target: &Path,
    installed: &[PathBuf],
    saved: &[PathBuf],
) -> std::io::Result<()> {
    for relative in installed.iter().rev() {
        let destination = staged.join(relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(target.join(relative), &destination)?;
    }
    for relative in saved.iter().rev() {
        let destination = target.join(relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(backup.join(relative), &destination)?;
    }
    Ok(())
}

/// List every regular file in a staged bundle as a path relative to its root.
#[cfg(not(target_os = "macos"))]
fn staged_files(staged: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let entries = std::fs::read_dir(staged.join(&relative))
            .map_err(|error| Error::io("scan staged application bundle", error))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| Error::io("scan staged application bundle", error))?;
            let path = relative.join(entry.file_name());
            let metadata = std::fs::symlink_metadata(entry.path())
                .map_err(|error| Error::io("read staged application file", error))?;
            if metadata.file_type().is_symlink() {
                return Err(Error::invalid(
                    "staged bundle",
                    "symbolic links are not supported",
                ));
            }
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                files.push(path);
            } else {
                return Err(Error::invalid(
                    "staged bundle",
                    "only regular files and directories are supported",
                ));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Remove the private staging directory an update was extracted into, leaving
/// caller-provided directories untouched.
fn remove_staging_directory(staged: &Path) {
    let Some(parent) = staged.parent() else {
        return;
    };
    if parent
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(".soara-update-"))
    {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[cfg(target_os = "macos")]
fn confirm_macos_launcher_started(child: &mut Child) -> Result<()> {
    // The packaged launcher selects Terminal.app for Ratatui and direct exec
    // for GPUI. Preserve that behavior and catch a failed script handoff.
    confirm_launcher_started(child, "macOS launcher")
}

fn confirm_launcher_started(child: &mut Child, description: &str) -> Result<()> {
    use std::time::{Duration, Instant};
    // A running emulator owns its PTY/session/job control; never attach an
    // orphaned raw binary to /dev/tty and assume it is in the foreground.
    let deadline = Instant::now() + Duration::from_millis(600);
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
                format!(
                    "{description} exited early with {status}; reopen the retained installation manually"
                ),
            ));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(target_os = "macos")]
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

        let request = prepare_update_restart(
            &source,
            &staged,
            &target,
            &launch_args,
            UpdateLaunchMode::GpuiKit,
        )
        .unwrap();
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
            launch_mode: UpdateLaunchMode::GpuiKit,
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
            launch_mode: UpdateLaunchMode::GpuiKit,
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
            launch_mode: UpdateLaunchMode::GpuiKit,
            working_dir: None,
        })
        .unwrap();
        let status = child.wait().unwrap();
        assert!(
            status.success(),
            "updated executable exited with {status:?}"
        );
        assert_eq!(std::fs::read(target.join("new.txt")).unwrap(), b"new");
        #[cfg(target_os = "macos")]
        assert!(!target.join("old.txt").exists());
        // Windows and Linux only replace files carried by the package; files the
        // directory already contained are left alone.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(std::fs::read(target.join("old.txt")).unwrap(), b"old");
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
            launch_mode: UpdateLaunchMode::GpuiKit,
            working_dir: Some(root),
        })
        .expect("update apply from a target working directory must succeed");
        assert!(child.wait().unwrap().success());
    }

    #[cfg(windows)]
    #[test]
    fn update_console_apply_child_entry() {
        let Some(root) = std::env::var_os("SOARA_UPDATE_CONSOLE_TEST_ROOT").map(PathBuf::from)
        else {
            return;
        };
        let (_, module) = module_path!().split_once("::").unwrap();
        let console_test = format!(
            "{}::windows::tests::fresh_update_console_child_entry",
            module.trim_end_matches("::tests")
        );
        let mut child = apply_update_and_restart(&UpdateApplyRequest {
            staged_bundle: root.join(".soara-update-test/SoarA"),
            target_bundle: root.join("SoarA"),
            parent_pid: 0,
            launch_args: vec!["--exact".into(), console_test.into(), "--nocapture".into()],
            launch_mode: UpdateLaunchMode::Ratatui,
            working_dir: Some(root),
        })
        .unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[cfg(windows)]
    #[test]
    fn ratatui_update_opens_fresh_console_with_working_input_and_output() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("SoarA");
        let staged = root.path().join(".soara-update-test/SoarA");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old.txt"), b"old").unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), staged.join("SoarA.exe")).unwrap();
        std::fs::write(staged.join("new.txt"), b"new").unwrap();
        let result = root.path().join("console-result.txt");
        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::update_console_apply_child_entry"),
                "--nocapture",
            ])
            .current_dir(root.path())
            .env("SOARA_UPDATE_CONSOLE_TEST_ROOT", root.path())
            .env("SOARA_UPDATE_CONSOLE_TEST_RESULT", &result)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read(result).unwrap(),
            b"console input and output verified"
        );
        assert!(target.join("new.txt").is_file());
        assert!(target.join("old.txt").is_file());
        assert!(!staged.exists());
    }

    #[test]
    fn update_rollback_child_entry() {
        let Some(root) = std::env::var_os("SOARA_UPDATE_ROLLBACK_TEST_ROOT").map(PathBuf::from)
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
        let request = UpdateApplyRequest {
            staged_bundle: staged.clone(),
            target_bundle: target.clone(),
            parent_pid: 0,
            launch_args: vec![],
            launch_mode: UpdateLaunchMode::GpuiKit,
            working_dir: Some(root.clone()),
        };
        #[cfg(target_os = "macos")]
        let result = apply_update_and_restart(&request);
        #[cfg(not(target_os = "macos"))]
        let result = apply_update_with_launcher(&request, |installed| {
            assert!(installed.join("new.txt").exists());
            // A shared directory keeps files the package does not carry.
            assert!(installed.join("old.txt").exists());
            #[cfg(windows)]
            let mut child = Command::new("cmd")
                .args(["/C", "exit", "23"])
                .spawn()
                .unwrap();
            #[cfg(not(windows))]
            let mut child = Command::new("/bin/sh")
                .args(["-c", "exit 23"])
                .spawn()
                .unwrap();
            confirm_launcher_started(&mut child, "mock terminal launcher")?;
            Ok(child)
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("exited early"));
        assert_eq!(std::fs::read(target.join("old.txt")).unwrap(), b"old");
        assert!(!target.join("new.txt").exists());
        assert_eq!(std::fs::read(staged.join("new.txt")).unwrap(), b"new");
        assert_eq!(
            std::fs::read(root.join("download.zip")).unwrap(),
            b"archive retained"
        );
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    #[test]
    fn failed_launcher_rolls_back_applied_bundle_and_preserves_staging_and_archive() {
        let root = tempfile::tempdir().unwrap();
        let target_name = if cfg!(target_os = "macos") {
            "SoarA.app"
        } else {
            "SoarA"
        };
        let target = root.path().join(target_name);
        let staged = root.path().join(".soara-update-test").join(target_name);
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old.txt"), b"old").unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("new.txt"), b"new").unwrap();
        std::fs::write(root.path().join("download.zip"), b"archive retained").unwrap();
        #[cfg(windows)]
        std::fs::write(staged.join("SoarA.exe"), b"new executable").unwrap();
        #[cfg(target_os = "linux")]
        std::fs::write(staged.join("soara"), b"new executable").unwrap();
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::PermissionsExt;
            let executable = macos::bundle_executable(&staged);
            std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
            std::fs::write(&executable, b"#!/bin/sh\nexit 23\n").unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::update_rollback_child_entry"),
                "--nocapture",
            ])
            .current_dir(root.path())
            .env("SOARA_UPDATE_ROLLBACK_TEST_ROOT", root.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(target.join("old.txt").exists());
        assert!(staged.join("new.txt").exists());
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    #[test]
    fn update_apply_releases_target_working_directory_before_installing() {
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
        #[cfg(target_os = "macos")]
        assert!(!target.join("old.txt").exists());
        // Windows and Linux only replace files carried by the package; files the
        // directory already contained are left alone.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(std::fs::read(target.join("old.txt")).unwrap(), b"old");
        assert!(target.join(executable_rel).is_file());
        assert!(!staged_parent.exists());
    }

    #[cfg(not(target_os = "macos"))]
    fn spawn_exiting_process(status: i32) -> Child {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", &format!("exit {status}")])
                .spawn()
                .unwrap()
        }
        #[cfg(not(windows))]
        {
            Command::new("/bin/sh")
                .args(["-c", &format!("exit {status}")])
                .spawn()
                .unwrap()
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn platform_executable_name() -> &'static str {
        #[cfg(windows)]
        {
            "SoarA.exe"
        }
        #[cfg(target_os = "linux")]
        {
            "soara"
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn shared_directory_request(
        root: &Path,
    ) -> (std::path::PathBuf, std::path::PathBuf, UpdateApplyRequest) {
        let target = root.join("bin");
        std::fs::create_dir(&target).unwrap();
        let executable = platform_executable_name();
        std::fs::write(target.join(executable), b"old executable").unwrap();
        std::fs::write(target.join("notes.txt"), b"keep").unwrap();
        let staged = root.join(".soara-update-test").join("SoarA");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join(executable), b"new executable").unwrap();
        std::fs::write(staged.join("LICENSE"), b"license").unwrap();
        let request = UpdateApplyRequest {
            staged_bundle: staged,
            target_bundle: target.clone(),
            parent_pid: 0,
            launch_args: vec![],
            launch_mode: UpdateLaunchMode::GpuiKit,
            working_dir: None,
        };
        (target, root.join(".soara-update-test"), request)
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn shared_directory_update_replaces_packaged_files_and_keeps_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        let previous_dir = std::env::current_dir().unwrap();
        let (target, staged_parent, request) = shared_directory_request(root.path());
        let executable = platform_executable_name();

        let mut child = apply_update_with_launcher(&request, |installed| {
            assert_eq!(
                std::fs::read(installed.join(executable)).unwrap(),
                b"new executable"
            );
            assert_eq!(
                std::fs::read(installed.join("LICENSE")).unwrap(),
                b"license"
            );
            assert_eq!(std::fs::read(installed.join("notes.txt")).unwrap(), b"keep");
            Ok(spawn_exiting_process(0))
        })
        .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(
            std::fs::read(target.join(executable)).unwrap(),
            b"new executable"
        );
        assert_eq!(std::fs::read(target.join("LICENSE")).unwrap(), b"license");
        assert_eq!(std::fs::read(target.join("notes.txt")).unwrap(), b"keep");
        assert!(!staged_parent.exists());
        // Another test may already have removed the directory this process was
        // in when it started, so restoring the working directory is best effort.
        let _ = std::env::set_current_dir(previous_dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn shared_directory_update_restores_previous_files_when_launch_fails() {
        let root = tempfile::tempdir().unwrap();
        let previous_dir = std::env::current_dir().unwrap();
        let (target, staged_parent, request) = shared_directory_request(root.path());
        let executable = platform_executable_name();
        let staged = request.staged_bundle.clone();

        let result = apply_update_with_launcher(&request, |installed| {
            assert_eq!(
                std::fs::read(installed.join(executable)).unwrap(),
                b"new executable"
            );
            let mut child = spawn_exiting_process(23);
            confirm_launcher_started(&mut child, "mock launcher")?;
            Ok(child)
        });
        assert!(result.unwrap_err().to_string().contains("exited early"));
        assert_eq!(
            std::fs::read(target.join(executable)).unwrap(),
            b"old executable"
        );
        assert!(!target.join("LICENSE").exists());
        assert_eq!(std::fs::read(target.join("notes.txt")).unwrap(), b"keep");
        // The staged package survives a failed launch for a manual retry.
        assert!(staged_parent.exists());
        assert_eq!(
            std::fs::read(staged.join(executable)).unwrap(),
            b"new executable"
        );
        assert_eq!(std::fs::read(staged.join("LICENSE")).unwrap(), b"license");
        // Another test may already have removed the directory this process was
        // in when it started, so restoring the working directory is best effort.
        let _ = std::env::set_current_dir(previous_dir);
    }
}
