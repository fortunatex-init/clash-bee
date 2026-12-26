//! Windows 双窗口集成测试。仅连接本地前端，使用独立且空的调试数据目录。
use super::{panel, tray};
use crate::{config, desktop};
use std::time::Duration;
use tauri::{Manager, PhysicalPosition, WebviewWindow, tray::MouseButton};

mod probe;

/// 主窗口随事件循环创建，托盘面板则在首次点击后由后台线程创建。
fn wait_window(app: &tauri::AppHandle, label: &str) -> WebviewWindow {
    (0..100)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            app.get_webview_window(label)
        })
        .unwrap_or_else(|| panic!("窗口未创建：{label}"))
}

/// 等待 WebView2 完成异步挂载，并验证用户实际看到的 DOM。
fn wait(window: &WebviewWindow, condition: &str) {
    for _ in 0..80 {
        let (send, receive) = std::sync::mpsc::channel();
        window
            .eval_with_callback(format!("Boolean({condition})"), move |text| {
                let _ = send.send(text);
            })
            .unwrap();
        if receive.recv_timeout(Duration::from_secs(2)).unwrap() == "true" {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let (send, receive) = std::sync::mpsc::channel();
    window
        .eval_with_callback("document.body.innerText.slice(0,250)", move |text| {
            let _ = send.send(text);
        })
        .unwrap();
    panic!(
        "等待窗口 {} 超时：{condition}, visible={:?}, body={:?}",
        window.label(),
        window.is_visible(),
        receive.recv_timeout(Duration::from_secs(2))
    );
}

/// 隔离环境不安装系统托盘，从左右键分发入口验证窗口切换、离线选点和完整退出。
#[test]
#[ignore = "需要本地前端及独立空的 CLASH_BEE_TEST_DIR，单独运行"]
fn native_quick_panel() {
    let dir = std::path::PathBuf::from(std::env::var_os("CLASH_BEE_TEST_DIR").unwrap());
    assert!(dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    config::usage_notice(true).unwrap();
    config::execute(config::Request::ImportFile {
        name: "Panel test".into(),
        content: "mode: rule\nproxies:\n  - {name: 香港 01, type: http, server: 127.0.0.1, port: 9}\n  - {name: Local B, type: http, server: 127.0.0.1, port: 10}\nproxy-groups:\n  - {name: Group, type: select, proxies: [香港 01, Local B]}\nrules: ['MATCH,Group']".into(),
    }).unwrap();
    let mut context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    context.config_mut().identifier = "com.clashbee.panel-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(dir.join("webview")),
    );
    let app = tauri::Builder::default()
        .any_thread()
        .setup(desktop::setup)
        .invoke_handler(tauri::generate_handler![
            crate::client,
            desktop::desktop_notice,
            desktop::desktop_preferences,
            desktop::desktop_status,
            panel::panel_action,
            desktop::probe::open_probe,
            desktop::probe::probe_action
        ])
        .build(context)
        .unwrap();
    let handle = app.handle().clone();
    let (exited, exit_event) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let main = wait_window(&handle, "main");
            wait(&main, "document.querySelector('.quick-group')");
            // 首页打开再关闭，托盘入口不唤起主窗口。离线状态不得误报直连。
            main.eval("document.querySelector('.probe-entry').click()")
                .unwrap();
            let probe = wait_window(&handle, "probe");
            wait(&probe, "document.querySelector('.probe-offline')");
            // 收起和再次打开复用同一窗口，关闭时恢复原先可见的主窗口。
            probe
                .eval("document.querySelector('header button:nth-of-type(2)').click()")
                .unwrap();
            wait(
                &probe,
                "document.querySelector('.probe.mini') && innerHeight < 220",
            );
            main.eval("document.querySelector('.probe-entry').click()")
                .unwrap();
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(handle.webview_windows().len(), 2);
            probe
                .eval("document.querySelector('header button:nth-of-type(2)').click()")
                .unwrap();
            wait(
                &probe,
                "document.querySelector('.probe-offline') && innerHeight > 220",
            );
            probe
                .eval("document.querySelector('.probe-close').click()")
                .unwrap();
            wait(&main, "document.querySelector('.probe-entry')");
            for _ in 0..60 {
                if handle.get_webview_window("probe").is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(handle.get_webview_window("probe").is_none());
            assert!(!main.is_minimized().unwrap());
            main.hide().unwrap();
            let point = PhysicalPosition::new(700., 550.);
            tray::click(&handle, MouseButton::Right, point);
            let panel = wait_window(&handle, "panel");
            wait(&panel, "document.querySelector('.node:not(:disabled)')");
            // 等 WebView2 完成首次焦点交接，不能刚打开就自动收起。
            std::thread::sleep(Duration::from_millis(450));
            assert!(panel.is_visible().unwrap());
            assert!(!main.is_visible().unwrap());
            panel
                .eval("document.querySelector('.probe-entry').click()")
                .unwrap();
            let floating = wait_window(&handle, "probe");
            wait(&floating, "document.querySelector('.probe-offline')");
            assert!(!panel.is_visible().unwrap());
            assert!(!main.is_visible().unwrap());
            floating.destroy().unwrap();
            tray::click(&handle, MouseButton::Right, point);
            wait(&panel, "document.querySelector('.node:not(:disabled)')");
            panel
                .eval("document.querySelector('.node').click()")
                .unwrap();
            wait(
                &panel,
                "document.querySelectorAll('.entries button').length===2",
            );
            // 真实快照携带协议，地区代码与主窗口使用相同的名称识别逻辑。
            let search = |text: &str| {
                panel.eval(format!(
                    "(() => {{ const input = document.querySelector('.search input'); input.value = {text:?}; input.dispatchEvent(new Event('input')); }})()"
                )).unwrap();
            };
            search(" HK ");
            wait(
                &panel,
                "document.querySelectorAll('.entries button').length===1 && document.querySelector('.entries button').title==='香港 01'",
            );
            search("HtTp");
            wait(
                &panel,
                "document.querySelectorAll('.entries button').length===2",
            );
            search("missing");
            wait(&panel, "document.querySelector('.entries [role=status]')");
            panel
                .eval("window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))")
                .unwrap();
            wait(
                &panel,
                "document.querySelectorAll('.entries button').length===2 && document.querySelector('.search input').value===''",
            );
            search("local b");
            wait(
                &panel,
                "document.querySelectorAll('.entries button').length===1 && document.querySelector('.entries button').title==='Local B'",
            );
            panel
                .eval("document.querySelector('.entries button').click()")
                .unwrap();
            wait(
                &panel,
                "document.querySelector('.node:not(:disabled)')?.innerText.includes('Local B')",
            );
            wait(
                &main,
                "document.querySelector('.quick-group')?.innerText.includes('Local B')",
            );
            panel.eval("document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape', bubbles:true}))").unwrap();
            wait(&panel, "!document.querySelector('.node')");
            assert!(!panel.is_visible().unwrap());
            tray::click(&handle, MouseButton::Right, point);
            wait(
                &panel,
                "document.querySelector('.node')?.innerText.includes('Local B')",
            );
            panel
                .eval("document.querySelectorAll('.segments button')[2].click()")
                .unwrap();
            wait(
                &panel,
                "document.querySelectorAll('.segments button')[2]?.getAttribute('aria-pressed')==='true' && document.querySelector('.node:disabled')",
            );
            // 主窗口取得焦点后面板要自动收起，再次打开仍使用已保存的模式。
            main.show().unwrap();
            main.set_focus().unwrap();
            wait(&panel, "!document.querySelector('.node')");
            assert!(!panel.is_visible().unwrap());
            main.hide().unwrap();
            tray::click(&handle, MouseButton::Right, point);
            wait(&panel, "document.querySelector('.node:disabled')");
            panel
                .eval("document.querySelector('.settings').click()")
                .unwrap();
            wait(&main, "location.hash.includes('overrides')");
            assert!(main.is_visible().unwrap());
            assert!(!panel.is_visible().unwrap());
            main.hide().unwrap();
            tray::click(&handle, MouseButton::Right, point);
            wait(&panel, "document.querySelector('.node:disabled')");
            tray::click(&handle, MouseButton::Left, point);
            wait(&panel, "!document.querySelector('.node')");
            assert!(main.is_visible().unwrap());
            assert!(!panel.is_visible().unwrap());
            main.hide().unwrap();
            tray::click(&handle, MouseButton::Right, point);
            wait(
                &panel,
                "document.querySelector('.node') && document.querySelector('footer .quit')?.innerText.includes('Clash Bee')",
            );
            panel
                .eval("document.querySelector('footer .quit').click()")
                .unwrap();
            exit_event
                .recv_timeout(Duration::from_secs(5))
                .expect("退出按钮未触发应用退出");
        }));
        if result.is_err() {
            handle.exit(1);
        }
        result
    });
    app.run_return(move |_, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            let _ = exited.send(());
        }
    });
    test.join().unwrap().unwrap();
}
