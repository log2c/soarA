//! Linux standalone binary installation and update helpers.
use crate::{Error, Result};
use std::path::{Path, PathBuf};

pub(crate) fn bundle_executable(bundle: &Path) -> PathBuf {
    bundle.join("soara")
}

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
