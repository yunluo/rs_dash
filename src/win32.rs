//! 极简 Win32 弹框。
//!
//! 应用是 GUI 子系统（见 `main.rs` 的 `windows_subsystem`），没有控制台，
//! 启动阶段的失败（已有实例、目录初始化失败、日志初始化失败）必须靠弹框才能被用户看到。

/// 用系统默认关联程序打开 URL（浏览器）。
///
/// 失败时静默返回（状态栏「截图」按钮打开截图链接用）。
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: verb/target 都指向以 NUL 结尾、调用期间存活的 UTF-16 缓冲区；
    // 其余参数为 null（无所有者窗口、无参数、无工作目录）。
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 弹出错误提示框（MB_OK | MB_ICONERROR | MB_SETFOREGROUND）。
///
/// 失败时静默返回：弹框本身不可用不应导致进程 panic。
pub fn message_box_error(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };

    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 两个指针都指向以 NUL 结尾的 UTF-16 缓冲区，在调用期间保持存活；
    // hwnd 传 null 表示无所有者窗口（此时仍会置前，依赖 MB_SETFOREGROUND）。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}
