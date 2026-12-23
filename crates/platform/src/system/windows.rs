//! 不安全 Win32 Shell 调用集中在此；所有字符串均使用 NUL 结尾 UTF-16。
use crate::{Error, Result};
use std::path::Path;
use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL};

pub(crate) fn bundle_path(executable: &Path) -> Result<std::path::PathBuf> {
    let executable_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("application executable", "invalid executable name"))?;
    if !executable_name.eq_ignore_ascii_case("SoarA.exe") {
        return Err(Error::invalid(
            "application executable",
            format!(
                "self-update requires the packaged SoarA.exe executable, found {executable_name}"
            ),
        ));
    }
    let parent = executable
        .parent()
        .ok_or_else(|| Error::invalid("application executable", "executable has no parent"))?;
    // The install step replaces individual package files and never renames or
    // removes the directory itself, so the executable may live in any directory
    // (for example a folder shared with other downloads).
    Ok(parent.to_path_buf())
}

pub(crate) fn bundle_executable(bundle: &Path) -> std::path::PathBuf {
    bundle.join("SoarA.exe")
}

// Keep the few console APIs here without broadening platform dependencies.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetStdHandle(kind: u32, handle: windows_sys::Win32::Foundation::HANDLE) -> i32;
    fn GetConsoleMode(handle: windows_sys::Win32::Foundation::HANDLE, mode: *mut u32) -> i32;
}

pub(crate) fn reopen_console_stdio() -> Result<()> {
    use std::{fs::OpenOptions, os::windows::io::IntoRawHandle};
    use windows_sys::Win32::Foundation::CloseHandle;

    // Open against this child's newly allocated console, rather than inheriting
    // the helper's NUL handles. Open all three before changing any standard slot.
    let input = OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")
        .map_err(|error| Error::io("open fresh console input", error))?;
    let output = OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")
        .map_err(|error| Error::io("open fresh console output", error))?;
    let error_output = output
        .try_clone()
        .map_err(|error| Error::io("duplicate fresh console output", error))?;
    for (kind, file) in [(-10i32, input), (-11, output), (-12, error_output)] {
        let handle = file.into_raw_handle();
        let mut mode = 0;
        // SAFETY: this module owns an open console device handle. SetStdHandle
        // retains it for the process lifetime; close only if installation fails.
        let installed = unsafe {
            GetConsoleMode(handle, &mut mode) != 0 && SetStdHandle(kind as u32, handle) != 0
        };
        if !installed {
            let error = std::io::Error::last_os_error();
            // SAFETY: a failed standard-handle installation did not transfer ownership.
            unsafe { CloseHandle(handle) };
            return Err(Error::io("bind fresh console standard handles", error));
        }
    }
    Ok(())
}

pub(crate) fn wait_for_process_exit(pid: u32) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    // SAFETY: PID is supplied by the current process; the handle is closed on every path.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return Ok(());
    }
    // SAFETY: handle is a valid synchronization handle returned by OpenProcess.
    let result = unsafe { WaitForSingleObject(handle, 30_000) };
    // SAFETY: this module owns the opened handle.
    unsafe { CloseHandle(handle) };
    if result == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(Error::native(
            "wait for previous application",
            "timeout or wait failure",
        ))
    }
}

pub(super) fn open_url(url: &str) -> Result<()> {
    let url = wide(url)?;
    let verb = wide("open")?;
    // SAFETY: both strings are NUL terminated and ShellExecuteW does not retain them.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        Err(Error::native(
            "open URL",
            format!("ShellExecuteW returned {}", result as isize),
        ))
    } else {
        Ok(())
    }
}

pub(super) fn open_path(path: &Path) -> Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| Error::invalid("path", "path is not valid UTF-8"))?;
    let path = wide(path)?;
    let verb = wide("open")?;
    // SAFETY: both strings are NUL terminated and ShellExecuteW does not retain them.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        Err(Error::native(
            "open path",
            format!("ShellExecuteW returned {}", result as isize),
        ))
    } else {
        Ok(())
    }
}

fn wide(value: &str) -> Result<Vec<u16>> {
    if value.contains('\0') {
        return Err(Error::invalid("system target", "NUL is not allowed"));
    }
    Ok(value.encode_utf16().chain(std::iter::once(0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_update_console_child_entry() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        if std::env::var_os(super::super::UPDATE_CONSOLE_ENV).as_deref()
            != Some(std::ffi::OsStr::new("1"))
        {
            return;
        }
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct KeyEvent {
            down: i32,
            repeat: u16,
            virtual_key: u16,
            scan_code: u16,
            character: u16,
            modifiers: u32,
        }
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct InputRecord {
            event_type: u16,
            key: KeyEvent,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn WriteConsoleW(
                handle: HANDLE,
                buffer: *const u16,
                count: u32,
                written: *mut u32,
                reserved: *mut std::ffi::c_void,
            ) -> i32;
            fn FlushConsoleInputBuffer(handle: HANDLE) -> i32;
            fn WriteConsoleInputW(
                handle: HANDLE,
                records: *const InputRecord,
                count: u32,
                written: *mut u32,
            ) -> i32;
            fn ReadConsoleInputW(
                handle: HANDLE,
                records: *mut InputRecord,
                count: u32,
                read: *mut u32,
            ) -> i32;
        }
        reopen_console_stdio().unwrap();
        let input = std::io::stdin().as_raw_handle();
        let output = std::io::stdout().as_raw_handle();
        let stderr = std::io::stderr().as_raw_handle();
        for handle in [input, output, stderr] {
            let mut mode = 0;
            // SAFETY: the reopened standard handles are live in this child.
            assert_ne!(unsafe { GetConsoleMode(handle, &mut mode) }, 0);
        }
        let text: Vec<_> = "SoarA console output test\r\n".encode_utf16().collect();
        let mut written = 0;
        assert_ne!(
            // SAFETY: the UTF-16 buffer has text.len() units and output is a live console handle.
            unsafe {
                WriteConsoleW(
                    output,
                    text.as_ptr(),
                    text.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        assert_eq!(written as usize, text.len());
        let key = InputRecord {
            event_type: 1,
            key: KeyEvent {
                down: 1,
                repeat: 1,
                virtual_key: 0x51,
                character: b'q' as u16,
                ..Default::default()
            },
        };
        // SAFETY: the input console is owned by this test child; the record has
        // the Win32 INPUT_RECORD/KEY_EVENT_RECORD ABI and lives across each call.
        unsafe {
            assert_ne!(FlushConsoleInputBuffer(input), 0);
            assert_ne!(WriteConsoleInputW(input, &key, 1, &mut written), 0);
            assert_eq!(written, 1);
            let mut received = InputRecord::default();
            assert_ne!(ReadConsoleInputW(input, &mut received, 1, &mut written), 0);
            assert_eq!(written, 1);
            assert_eq!(received.event_type, 1);
            assert_eq!(received.key.character, b'q' as u16);
        }
        let result = std::env::var_os("SOARA_UPDATE_CONSOLE_TEST_RESULT").unwrap();
        std::fs::write(result, b"console input and output verified").unwrap();
    }

    #[test]
    fn self_update_accepts_the_executable_directory_without_a_dedicated_name() {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("SoarA");
        std::fs::create_dir(&bundle).unwrap();
        let executable = bundle.join("SoarA.exe");
        std::fs::write(&executable, b"binary").unwrap();
        assert_eq!(bundle_path(&executable).unwrap(), bundle);

        // Extracting the ZIP into a shared folder must not block self-update.
        let shared = root.path().join("Downloads");
        std::fs::create_dir(&shared).unwrap();
        std::fs::write(shared.join("SoarA.exe"), b"binary").unwrap();
        assert_eq!(bundle_path(&shared.join("SoarA.exe")).unwrap(), shared);
        assert!(bundle_path(&shared.join("other.exe")).is_err());
    }
}
