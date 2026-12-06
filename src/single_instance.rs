use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// CreateMutexW 单实例保护；返回 false 表示已有实例在运行。
///
/// 命名的 mutex 句柄随进程存活（不主动关闭），进程退出时由系统回收。
pub fn acquire() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let exe = std::env::current_exe().unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    exe.to_string_lossy().hash(&mut hasher);
    let name: Vec<u16> = format!("rs_dash_{{{:016x}}}", hasher.finish())
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: name.as_ptr() 指向上面构造的、以 NUL 结尾的 UTF-16 缓冲区，
    // 调用期间保持存活；lpMutexAttributes 传 null 表示默认安全属性。
    // GetLastError 必须紧跟 CreateMutexW 读取，中间不得插入其他 Win32 调用，
    // 故两个调用合并进同一个块（共享同一前置条件）。
    let (handle, err) = unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        (h, GetLastError())
    };
    if handle.is_null() {
        // 创建互斥体失败（资源耗尽/名字非法等）：保护不可用。
        // 不能因此拒绝启动，放行并留下日志便于排查。
        log::warn!("CreateMutexW 失败（错误码 {err}），单实例保护未生效");
        return true;
    }
    err != ERROR_ALREADY_EXISTS
}
