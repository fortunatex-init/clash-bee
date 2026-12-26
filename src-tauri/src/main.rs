// Windows 调试版和发行版均不创建控制台，开发桥由父进程传入标准输入输出管道。
#![cfg_attr(windows, windows_subsystem = "windows")]

/// 入口和权限测试共用一次宏展开，避免 macOS 测试程序重复嵌入 Info.plist。
fn desktop_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

/// 桌面启动时才构造上下文，开发桥无需初始化窗口。
fn main() {
    clash_bee::run_desktop(desktop_context);
}

/// 检查构建后实际解析的权限，开发服务器仅在被 Tauri 识别为本地来源时可用。
#[test]
fn desktop_permissions_are_local_and_window_scoped() {
    use tauri::ipc::Origin;

    let mut context = desktop_context();
    // 构建后的主窗口只运行自带脚本、加载本地图片，保留 Tauri 的 IPC 通道。
    let csp = context
        .config()
        .app
        .security
        .csp
        .as_ref()
        .unwrap()
        .to_string();
    let rules: Vec<_> = csp.split(';').map(str::trim).collect();
    assert!(rules.contains(&"default-src 'none'"));
    assert!(rules.contains(&"script-src 'self'"));
    assert!(rules.contains(&"img-src 'self' data: blob:"));
    assert!(rules.contains(&"connect-src 'self' ipc: http://ipc.localhost"));
    let remote = Origin::Remote {
        url: context.config().build.dev_url.clone().unwrap(),
    };
    let acl = context.runtime_authority_mut();
    for command in [
        "client",
        "install_update",
        "desktop_notice",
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
        assert_eq!(
            allows("panel", &Origin::Local),
            matches!(command, "plugin:event|listen" | "plugin:event|unlisten"),
            "{command}"
        );
        assert!(!allows("other", &Origin::Local), "{command}");
        assert!(!allows("main", &remote), "{command}");
    }
    let panel_action = |label, origin| {
        acl.resolve_access("panel_action", label, label, origin)
            .is_some()
    };
    assert!(panel_action("panel", &Origin::Local));
    assert!(!panel_action("main", &Origin::Local));
    assert!(!panel_action("panel", &remote));
    // 探针可以移动和关闭自身，不能调用通用客户端或直接保存分流规则。
    for (command, labels) in [
        ("open_probe", &["main", "panel"][..]),
        ("probe_action", &["probe"][..]),
    ] {
        for label in ["main", "panel", "probe", "other"] {
            assert_eq!(
                acl.resolve_access(command, label, label, &Origin::Local)
                    .is_some(),
                labels.contains(&label)
            );
            assert!(acl.resolve_access(command, label, label, &remote).is_none());
        }
    }
    assert!(
        acl.resolve_access("client", "probe", "probe", &Origin::Local)
            .is_none()
    );
}
