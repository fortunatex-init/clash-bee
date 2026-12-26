//! 探针按窗口所属进程定位程序，不采集窗口标题、截图、命令行或输入内容。
use super::parents;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT},
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};

/// 只解析当前用户可以查询的进程，排除桌面、任务栏和客户端自身。
fn owner(window: HWND) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: 系统句柄仅在此处查询，窗口已销毁时 API 返回空或失败。
    unsafe {
        if window.is_invalid()
            || window == GetShellWindow()
            || window == GetDesktopWindow()
            || !IsWindowVisible(window).as_bool()
            || window == FindWindowW(windows::core::w!("Shell_TrayWnd"), None).unwrap_or_default()
        {
            return None;
        }
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    (pid != 0 && pid != std::process::id()).then_some(pid)
}

/// 松开准星时使用系统物理坐标，不用 WebView 的缩放比例推算跨屏坐标。
pub(crate) fn pick() -> Option<String> {
    let mut point = POINT::default();
    // SAFETY: point 由本线程分配。只查找指针下的顶层窗口，不发送窗口消息。
    let root = unsafe {
        GetCursorPos(&mut point).ok()?;
        GetAncestor(WindowFromPoint(point), GA_ROOT)
    };
    let pid = owner(root)?;
    let (path, _) = parents::image(pid)?;
    (owner(root) == Some(pid)).then_some(path)
}

/// 枚举回调只收集可见普通窗口的进程号，按前后顺序去重。
unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: EnumWindows 同步逐一调用，data 指向调用方在整个枚举期间独占的向量。
    unsafe {
        if let Some(pid) = owner(hwnd)
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowTextLengthW(hwnd) > 0
        {
            let list = &mut *(data.0 as *mut Vec<u32>);
            if !list.contains(&pid) {
                list.push(pid);
            }
        }
    }
    BOOL(1)
}

/// 只有打开选择列表时读取应用，进程已退出或无权访问就跳过。
pub(crate) fn visible() -> Vec<String> {
    let mut ids = Vec::<u32>::new();
    // SAFETY: 参数在同步回调完成前保持有效，回调不会保留指针。
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(std::ptr::from_mut(&mut ids) as isize));
    }
    ids.into_iter()
        .filter_map(|pid| parents::image(pid).map(|p| p.0))
        .collect()
}
