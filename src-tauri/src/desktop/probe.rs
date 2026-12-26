//! 独立代理探针。录制只临时调整日志级别，只有主窗口能够确认和写入分流规则。
use super::{Desktop, accepted, panel, tray};
use crate::mihomo::{proxy, traffic::probe::App};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

#[derive(Default)]
pub(super) struct Preferences {
    english: AtomicBool,
    dark: AtomicBool,
    /// 快速重复点击不能创建两个同名 WebView。
    opening: AtomicBool,
    /// 仅保留本窗口最后一次开始的实例和录制起点，便于窗口销毁时定向释放。
    recording: std::sync::Mutex<Option<(uuid::Uuid, i64)>>,
}

impl Preferences {
    /// 与托盘共用语言、主题信息，探针切换深浅色时仅影响本窗口。
    pub(super) fn sync(&self, english: bool, dark: bool) {
        self.english.store(english, Ordering::Relaxed);
        self.dark.store(dark, Ordering::Relaxed);
    }
}

const WIDTH: f64 = 420.;
const HEIGHT: f64 = 612.;

/// 只在调用者所在显示器的工作区内展示，收起后仍能拖动准星。
fn resize(window: &WebviewWindow, mini: bool) -> tauri::Result<()> {
    let scale = window.scale_factor()?;
    let max = window
        .current_monitor()?
        .map(|m| m.work_area().size.height as f64 / scale - 16.)
        .unwrap_or(HEIGHT);
    let height = if mini {
        168.
    } else {
        HEIGHT.min(max.max(168.))
    };
    window.set_size(tauri::LogicalSize::new(WIDTH, height))?;
    if let Some(monitor) = window.current_monitor()? {
        let area = monitor.work_area();
        let mut position = window.outer_position()?;
        let bottom = area.position.y + area.size.height as i32;
        position.y = position
            .y
            .min(bottom - (height * scale).ceil() as i32 - 8)
            .max(area.position.y);
        window.set_position(position)?;
    }
    Ok(())
}

/// 在后台创建窗口，避免 Windows WebView2 等待 UI 线程造成死锁。
fn present(source: WebviewWindow) -> tauri::Result<()> {
    let app = source.app_handle();
    let window = if let Some(window) = app.get_webview_window("probe") {
        window.unminimize()?;
        window
    } else {
        let window = WebviewWindowBuilder::new(app, "probe", WebviewUrl::default())
            .title("Clash Bee · Proxy probe")
            .inner_size(WIDTH, HEIGHT)
            .decorations(false)
            .resizable(false)
            .visible(false)
            .always_on_top(true)
            .shadow(true)
            .build()?;
        if let Some(monitor) = source.current_monitor()? {
            let area = monitor.work_area();
            let scale = monitor.scale_factor();
            let x = (area.size.width as f64 - (WIDTH + 24.) * scale).max(0.);
            let y = ((area.size.height as f64 - HEIGHT * scale) / 2.).max(0.);
            window.set_position(tauri::PhysicalPosition::new(
                area.position.x + x as i32,
                area.position.y + y as i32,
            ))?;
        }
        resize(&window, false)?;
        track_close(&window);
        // 从首页打开时暂时让出桌面；从托盘打开不能唤醒隐藏的主窗口。
        if source.label() == "main" && source.minimize().is_ok() {
            let main = source.clone();
            window.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed)
                    && main.is_visible().unwrap_or(false)
                    && main.is_minimized().unwrap_or(false)
                {
                    let _ = main.unminimize();
                }
            });
        }
        window
    };
    if app.get_webview_window("main").is_none() {
        return window.destroy();
    }
    panel::hide(app);
    window.show()?;
    window.set_focus()
}

/// 只在窗口销毁时释放录制，收起浮窗和切换显示器都不影响临时级别。
fn track_close(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed)
            && let Some(state) = app.try_state::<Desktop>()
            && let Ok(mut slot) = state.probe.recording.lock()
            && let Some((instance, from)) = slot.take()
        {
            tauri::async_runtime::spawn_blocking(move || proxy::close_recording(instance, from));
        }
    });
}

/// 使用声明确认前和外部页面不能打开窗口。
#[tauri::command]
pub(crate) async fn open_probe(window: WebviewWindow) -> Result<(), String> {
    let app = window.app_handle().clone();
    if !matches!(window.label(), "main" | "panel") || !accepted(&app) {
        return Err("notReady".into());
    }
    let state = app.state::<Desktop>();
    if state.probe.opening.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let result = tauri::async_runtime::spawn_blocking(move || present(window)).await;
    state.probe.opening.store(false, Ordering::Release);
    result
        .map_err(|_| "unavailable")?
        .map_err(|_| "unavailable".into())
}

/// 只接受本次实例、录制区间与增量游标，应用标识沿用探针当前选择。
#[derive(Deserialize)]
pub(crate) struct Interval {
    instance: uuid::Uuid,
    from: i64,
    until: Option<i64>,
    after: u64,
}

/// 不接受窗口句柄、进程号、可执行文件路径、规则内容或网络地址。
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Action {
    Read {
        selected: Option<String>,
        capture: Option<Interval>,
    },
    Begin {
        instance: uuid::Uuid,
        selected: String,
    },
    Finish {
        instance: uuid::Uuid,
        from: i64,
    },
    Windows,
    Pick,
    Icons {
        ids: Vec<String>,
        known: Option<u64>,
    },
    Resize {
        mini: bool,
    },
    Route {
        id: String,
        instance: uuid::Uuid,
    },
}

/// 用连接管理的同一归属算法识别窗口。明文路径不发送给探针。
#[cfg(windows)]
fn identify(images: Vec<crate::platform::windows::parents::WindowImage>) -> Vec<(App, String)> {
    use crate::mihomo::applications::{file, window_owner};
    let mut ids = std::collections::HashSet::new();
    images
        .into_iter()
        .filter_map(|image| {
            let owner = window_owner(&image.path, image.host.as_deref());
            let path = image.path;
            if owner.key.is_empty() || !ids.insert(owner.key.clone()) {
                return None;
            }
            Some((
                App {
                    id: owner.key,
                    name: owner.name,
                    process: file("", &path).into(),
                    count: 0,
                },
                path,
            ))
        })
        .collect()
}

/// 桌面环境不开放跨窗口定位时，仍可从近期已识别的应用列表中选择。
fn windows() -> Vec<(App, String)> {
    #[cfg(windows)]
    return identify(crate::platform::windows::windows_list::visible());
    #[cfg(not(windows))]
    Vec::new()
}

/// 拾取只在用户释放准星时进行，失败时不沿用旧应用的结果。
fn pick() -> Result<Value, String> {
    #[cfg(windows)]
    if let Some(image) = crate::platform::windows::windows_list::pick()
        && let Some((app, _)) = identify(vec![image]).pop()
    {
        return Ok(json!(app));
    }
    Err("noWindow".into())
}

/// 仅读出所选应用的流向，过期或已切换的实例不能发起规则编辑。
fn execute(window: WebviewWindow, action: Action) -> Result<Value, String> {
    let app = window.app_handle();
    let state = app.state::<Desktop>();
    match action {
        Action::Begin { instance, selected } => {
            let policies = proxy::probe_policies(instance)?;
            let from = proxy::begin_recording(instance, &selected)?;
            *state.probe.recording.lock().map_err(|_| "unavailable")? = Some((instance, from));
            Ok(json!({ "from": from, "policies": policies }))
        }
        Action::Finish { instance, from } => {
            proxy::close_recording(instance, from);
            if let Ok(mut slot) = state.probe.recording.lock()
                && *slot == Some((instance, from))
            {
                *slot = None;
            }
            Ok(Value::Null)
        }
        Action::Read { selected, capture } => {
            let mut view = json!({
                "dark": state.probe.dark.load(Ordering::Relaxed),
                "english": state.probe.english.load(Ordering::Relaxed),
                "picker": cfg!(windows)
            });
            if let Some((instance, _, recent)) = proxy::probe_source()? {
                view["instance"] = json!(instance);
                let id = selected.as_deref().unwrap_or_default();
                if let Some(interval) = capture {
                    if interval.instance == instance {
                        if !proxy::poll_recording(
                            instance,
                            interval.from,
                            interval.until.is_some(),
                        )? {
                            // 失联的旧录制已被回收，不能借迟到的读取重新开启临时日志。
                            view["instance"] = Value::Null;
                            return Ok(view);
                        }
                        let events = recent.lock().map_err(|_| "unavailable")?.capture(
                            id,
                            interval.from,
                            interval.until.unwrap_or(i64::MAX),
                            interval.after,
                        );
                        view["capture"] = json!(events);
                    }
                } else {
                    let report = recent.lock().map_err(|_| "unavailable")?.read(id);
                    view["report"] = json!(report);
                }
                if proxy::probe_source()?.is_none_or(|(current, _, _)| current != instance) {
                    return Err("changed".into());
                }
            }
            Ok(view)
        }
        Action::Windows => Ok(json!(
            windows()
                .into_iter()
                .map(|(item, _)| item)
                .collect::<Vec<_>>()
        )),
        Action::Pick => pick(),
        Action::Icons { ids, known } => {
            crate::journal::Request::AppIcons { ids, known }.execute(false)
        }
        Action::Resize { mini } => {
            resize(&window, mini).map_err(|_| "unavailable")?;
            Ok(Value::Null)
        }
        Action::Route { id, instance } => {
            let (current, profile, recent) = proxy::probe_source()?.ok_or("changed")?;
            if current != instance {
                return Err("changed".into());
            }
            let report = recent
                .lock()
                .map_err(|_| "unavailable")?
                .read(&id)
                .ok_or("unavailable")?;
            let observed = report.routing_summary();
            let mut targets = report.targets;
            let mut name = report
                .apps
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.name.clone());
            if targets.is_empty()
                && let Some((item, path)) = windows().into_iter().find(|(a, _)| a.id == id)
            {
                targets.insert(path);
                name = Some(item.name);
            }
            if targets.is_empty() {
                return Err("unknown".into());
            }
            if proxy::probe_source()?.is_none_or(|(active, _, _)| active != instance) {
                return Err("changed".into());
            }
            app.emit_to(
                "main",
                "probe-route",
                json!({
                    "id": id, "name": name, "targets": targets,
                    "profile": profile, "instance": instance, "observed": observed
                }),
            )
            .map_err(|_| "unavailable")?;
            tray::show(app);
            let _ = window.destroy();
            Ok(Value::Null)
        }
    }
}

/// 所有读取都在后台进行。辅助窗口没有通用 client 权限。
#[tauri::command]
pub(crate) async fn probe_action(window: WebviewWindow, action: Action) -> Result<Value, String> {
    if window.label() != "probe" || !accepted(window.app_handle()) {
        return Err("notReady".into());
    }
    tauri::async_runtime::spawn_blocking(move || execute(window, action))
        .await
        .map_err(|_| "unavailable".to_owned())?
}
