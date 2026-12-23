//! 桌面会话锁屏状态查询。Windows 与 macOS 提供真实实现，其余平台恒为未锁屏。
//!
//! 这里只做无副作用的即时查询，不注册系统钩子；调用方按需低频轮询。

/// 当前桌面会话是否处于锁屏状态。
///
/// Windows 上安全桌面（锁屏、Ctrl+Alt+Del、UAC 提示）也会返回 `true`；
/// 查询失败时按未锁屏处理，避免误隐藏窗口。
pub fn session_locked() -> bool {
    #[cfg(windows)]
    {
        windows_locked()
    }
    #[cfg(target_os = "macos")]
    {
        macos_locked()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(windows)]
fn windows_locked() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError};
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop,
    };
    // SAFETY: OpenInputDesktop returns either NULL or a desktop handle owned by
    // the caller; a valid handle is closed before returning.
    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP) };
    if !desktop.is_null() {
        // SAFETY: desktop is a valid handle returned by OpenInputDesktop.
        unsafe {
            CloseDesktop(desktop);
        }
        return false;
    }
    // 锁屏或安全桌面会以 ERROR_ACCESS_DENIED 拒绝打开输入桌面；其他失败
    // （例如会话断开或调用环境异常）按未锁屏处理，避免误隐藏悬浮窗。
    // SAFETY: GetLastError reads the calling thread's last error without side effects.
    let error = unsafe { GetLastError() };
    error == ERROR_ACCESS_DENIED
}

#[cfg(target_os = "macos")]
fn macos_locked() -> bool {
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};
    use objc2_core_graphics::CGSessionCopyCurrentDictionary;
    let Some(dictionary) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    // SAFETY: CGSessionCopyCurrentDictionary returns a CFDictionary keyed by
    // CFString with CoreFoundation values; the session lock flag is a boolean.
    let dictionary =
        unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dictionary) };
    dictionary
        .get(&CFString::from_static_str("CGSSessionScreenIsLocked"))
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .is_some_and(|value| value.value())
}
