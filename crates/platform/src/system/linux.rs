//! Linux standalone binary installation and update helpers.
use crate::{Error, Result};
use std::path::{Path, PathBuf};

pub(crate) fn bundle_executable(bundle: &Path) -> PathBuf {
    bundle.join("soara")
}

pub(crate) fn bundle_path(executable: &Path) -> Result<PathBuf> {
    executable.parent().map(Path::to_path_buf).ok_or_else(|| {
        Error::invalid(
            "application executable",
            "executable has no parent directory",
        )
    })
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
