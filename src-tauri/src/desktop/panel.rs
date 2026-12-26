//! 面板按需创建并复用。主窗口独占配置、订阅和内核，面板只接收展示数据。
use super::tray;
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

/// 避免快速连点时同时创建两个同名 WebView。
static OPENING: AtomicBool = AtomicBool::new(false);
const WIDTH: f64 = 348.;
const HEIGHT: f64 = 488.;

/// 坐标均为物理像素。优先贴近托盘，工作区已排除任务栏，副屏原点可能为负。
fn origin(point: (f64, f64), bounds: (i32, i32, u32, u32), scale: f64) -> PhysicalPosition<i32> {
    let (left, top, width, height) = bounds;
    let gap = 8. * scale;
    let w = WIDTH * scale;
    let h = HEIGHT * scale;
    let x = point.0 - w / 2.;
    let y = if point.1 < top as f64 + height as f64 / 2. {
        point.1 + gap
    } else {
        point.1 - h - gap
    };
    let fit = |v: f64, start: i32, span: u32, size: f64| {
        let start = start as f64;
        v.clamp(start + gap, start + (span as f64 - size - gap).max(gap))
            .round() as i32
    };
    PhysicalPosition::new(fit(x, left, width, w), fit(y, top, height, h))
}

/// 在后台线程构建 WebView，避免 Windows 在托盘事件回调中同步等待窗口创建。
pub(super) fn open(app: &AppHandle, point: PhysicalPosition<f64>) {
    if !super::accepted(app) || app.state::<super::Desktop>().paused.load(Ordering::Relaxed) {
        tray::show(app);
        return;
    }
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if present(&app, point).is_err() {
            tray::show(&app);
        }
        OPENING.store(false, Ordering::Release);
    });
}

/// 失焦或按系统关闭快捷键时只隐藏面板；首次加载由前端就绪消息补发快照。
fn present(app: &AppHandle, point: PhysicalPosition<f64>) -> tauri::Result<()> {
    let window = if let Some(window) = app.get_webview_window("panel") {
        if window.is_visible()? {
            hide(app);
            return Ok(());
        }
        window
    } else {
        let window = WebviewWindowBuilder::new(app, "panel", WebviewUrl::default())
            .title("Clash Bee")
            .inner_size(WIDTH, HEIGHT)
            .visible(false)
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .shadow(true)
            .build()?;
        let handle = app.clone();
        // Windows 宿主窗口的 is_focused() 不包含取得焦点的 WebView2 子窗口。
        let focus_epoch = Arc::new(AtomicU64::new(0));
        window.on_window_event(move |event| match event {
            WindowEvent::Focused(focused) => {
                let epoch = focus_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                if *focused {
                    return;
                }
                // WebView2 初次接管焦点时会先失焦再聚焦，只响应最后一次失焦。
                let focus_epoch = focus_epoch.clone();
                let app = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                    let _ = app.clone().run_on_main_thread(move || {
                        if focus_epoch.load(Ordering::SeqCst) == epoch {
                            hide(&app);
                        }
                    });
                });
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                hide(&handle);
            }
            _ => {}
        });
        window
    };
    if let Some(monitor) = app
        .monitor_from_point(point.x, point.y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
    {
        let area = monitor.work_area();
        window.set_position(origin(
            (point.x, point.y),
            (
                area.position.x,
                area.position.y,
                area.size.width,
                area.size.height,
            ),
            monitor.scale_factor(),
        ))?;
    } else {
        window.center()?;
    }
    if app.get_webview_window("main").is_none() {
        return window.destroy();
    }
    window.show()?;
    window.set_focus()?;
    app.emit_to("main", "panel-action", Action::Ready)
}

/// 收起后立即停止向辅助窗口发送速率和节点列表。
pub(super) fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("panel")
        && window.is_visible().unwrap_or(false)
    {
        let _ = window.hide();
        let _ = app.emit_to("panel", "panel-snapshot", ());
        let _ = app.emit_to("main", "panel-action", Action::Hidden);
    }
}

/// 只有主窗口的 desktop_status 有权发送面板快照。
pub(super) fn publish(app: &AppHandle, snapshot: serde_json::Value) {
    if let Some(window) = app.get_webview_window("panel")
        && window.is_visible().unwrap_or(false)
    {
        let _ = app.emit_to("panel", "panel-snapshot", snapshot);
    }
}

/// 快捷操作限定为固定种类；版本号由主窗口核对，避免误用旧订阅的选择。
#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Action {
    Ready,
    #[serde(skip_deserializing)]
    Hidden,
    Hide,
    Main,
    Quit,
    Settings,
    Group {
        token: u32,
        value: String,
    },
    Choose {
        token: u32,
        value: String,
    },
    Mode {
        token: u32,
        value: String,
    },
    Power {
        token: u32,
    },
    System {
        token: u32,
    },
    Tun {
        token: u32,
    },
    Test {
        token: u32,
    },
    Update {
        token: u32,
    },
}

/// 由窗口权限和标签双重限定来源，配置变更仍通过主窗口的业务校验。
#[tauri::command]
pub(crate) fn panel_action(window: WebviewWindow, action: Action) -> Result<(), String> {
    let app = window.app_handle();
    if window.label() != "panel" || !super::accepted(app) {
        return Err("notReady".into());
    }
    match action {
        Action::Hide => hide(app),
        Action::Main => tray::show(app),
        // 显式退出沿用应用的 Exit 清理流程，不触发关闭到托盘或单独停核。
        Action::Quit if window.is_visible().unwrap_or(false) => app.exit(0),
        _ if window.is_visible().unwrap_or(false) => {
            app.emit_to("main", "panel-action", action)
                .map_err(|_| "unavailable".to_owned())?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 覆盖下方任务栏、顶部菜单栏以及高 DPI 的左侧副屏。
    #[test]
    fn stays_in_work_area() {
        assert_eq!(
            origin((1900., 1060.), (0, 0, 1920, 1040), 1.),
            PhysicalPosition::new(1564, 544)
        );
        assert_eq!(
            origin((600., 10.), (0, 30, 1440, 870), 1.),
            PhysicalPosition::new(426, 38)
        );
        assert_eq!(
            origin((-2500., 1410.), (-2560, 0, 2560, 1380), 2.),
            PhysicalPosition::new(-2544, 388)
        );
    }

    /// 面板不能伪造主窗口生命周期事件或提交任意命令。
    #[test]
    fn restricted_actions() {
        for kind in ["hidden", "client", "exit"] {
            assert!(serde_json::from_value::<Action>(serde_json::json!({"kind": kind})).is_err());
        }
        assert!(serde_json::from_str::<Action>(r#"{"kind":"power"}"#).is_err());
    }
}
