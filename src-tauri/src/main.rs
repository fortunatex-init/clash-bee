// Windows 调试版和发行版均不创建控制台，开发桥由父进程传入标准输入输出管道。
#![cfg_attr(windows, windows_subsystem = "windows")]

/// 仅桌面程序嵌入 Tauri 窗口配置与前端资源。
fn main() {
    clash_bee::run_desktop(|| tauri::generate_context!());
}

/// 检查构建后实际解析的权限，开发服务器仅在被 Tauri 识别为本地来源时可用。
#[test]
fn desktop_permissions_are_local_to_main() {
    use tauri::ipc::Origin;

    let mut context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let remote = Origin::Remote {
        url: context.config().build.dev_url.clone().unwrap(),
    };
    let acl = context.runtime_authority_mut();
    for command in [
        "client",
        "desktop_preferences",
        "desktop_update",
        "desktop_status",
        "plugin:event|listen",
        "plugin:event|unlisten",
        "plugin:window|start_dragging",
        "plugin:window|internal_toggle_maximize",
        "plugin:window|minimize",
        "plugin:window|toggle_maximize",
        "plugin:window|is_maximized",
        "plugin:window|close",
    ] {
        let allows = |label, origin| acl.resolve_access(command, label, label, origin).is_some();
        assert!(allows("main", &Origin::Local), "{command}");
        assert!(!allows("other", &Origin::Local), "{command}");
        assert!(!allows("main", &remote), "{command}");
    }
}
