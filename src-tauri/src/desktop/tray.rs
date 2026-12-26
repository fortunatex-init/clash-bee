//! 左键恢复主窗口，右键或快捷键打开快捷面板。代理操作和页面导航统一交给主窗口。
use super::{Action, Desktop};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WindowEvent, Wry,
    image::Image,
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

/// 同步托盘图标、提示和快捷键录制状态，不传递策略组或节点列表。
#[derive(Deserialize)]
pub(crate) struct Status {
    #[serde(default)]
    english: bool,
    #[serde(default)]
    dark: bool,
    connected: bool,
    tooltip: String,
    recording: bool,
    /// 授权确认和操作失败时恢复主窗口。
    reveal: bool,
}

/// 复用托盘图标，Linux 另保留桌面环境代管的面板入口。
pub(super) struct Tray {
    icon: TrayIcon<Wry>,
    /// 主线程仅在保存样式或内核状态切换时读取，速率刷新不重复解码图标。
    icons: Mutex<Icons>,
    connected: AtomicBool,
    #[cfg(target_os = "linux")]
    english: AtomicBool,
    #[cfg(target_os = "linux")]
    panel_item: tauri::menu::MenuItem<Wry>,
}

/// 恢复已隐藏或最小化的主窗口，包含快捷键操作触发的服务授权提示。
pub(super) fn show(app: &AppHandle) {
    super::panel::hide(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// 只有托盘已可用才隐藏窗口，避免用户失去重新打开应用的入口。
fn hide(app: &AppHandle) -> bool {
    app.try_state::<Desktop>()
        .is_some_and(|state| state.tray.is_some())
        && app
            .get_webview_window("main")
            .is_some_and(|window| window.hide().is_ok())
}

/// 录制期间系统可能拦截已注册的组合，只将原绑定通知录制框，绝不执行原操作。
pub(super) fn dispatch(app: &AppHandle, action: Action) {
    let Some(state) = app.try_state::<Desktop>() else {
        return;
    };
    if state.paused.load(Ordering::Relaxed) {
        if state.accepted.load(Ordering::Acquire) {
            let _ = app.emit_to("main", "desktop-recorded", action);
        }
        return;
    }
    if action == Action::Window {
        if let Some(window) = app.get_webview_window("main")
            && window.is_visible().unwrap_or(false)
            && !window.is_minimized().unwrap_or(false)
            && window.is_focused().unwrap_or(false)
            && hide(app)
        {
            return;
        }
        show(app);
    } else if action == Action::Panel {
        // 快捷键没有托盘点击坐标，按光标所在屏幕定位，复用面板的工作区边界检查。
        super::panel::open(app, app.cursor_position().unwrap_or_default());
    } else {
        let _ = app.emit_to("main", "desktop-action", action);
    }
}

/// 系统关闭按钮可选隐藏，显式“退出”直接进入应用已有的 RunEvent::Exit 清理路径。
pub(super) fn listen(app: &AppHandle) {
    // macOS 从 Dock 再次点击应用时恢复主窗口，即使菜单栏托盘暂时不可见。
    #[cfg(target_os = "macos")]
    let _ = app.plugin(
        tauri::plugin::Builder::<Wry>::new("bee-reopen")
            .on_event(|handle, event| {
                if matches!(
                    event,
                    tauri::RunEvent::Reopen {
                        has_visible_windows: false,
                        ..
                    }
                ) {
                    show(handle);
                }
            })
            .build(),
    );
    if let Some(window) = app.get_webview_window("main") {
        let handle = app.clone();
        window.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if super::accepted(&handle)
                    && handle.state::<Desktop>().close.load(Ordering::Relaxed)
                    && hide(&handle)
                {
                    api.prevent_close();
                } else {
                    // 辅助窗口不能在关闭主窗口后单独维持进程。
                    for label in ["panel", "probe"] {
                        if let Some(window) = handle.get_webview_window(label) {
                            let _ = window.destroy();
                        }
                    }
                }
            }
        });
    }
}

/// 两种内核状态互相独立，旧版未配置时保留紫色和灰色。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Icons {
    running: Style,
    stopped: Style,
}

impl Default for Icons {
    fn default() -> Self {
        Self {
            running: Style::Purple,
            stopped: Style::Gray,
        }
    }
}

/// 自定义图片由前端等比例缩放，只接收无路径的 PNG 数据。
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "style", content = "png", rename_all = "lowercase")]
enum Style {
    Original,
    Purple,
    Gray,
    Black,
    White,
    Custom(String),
}

/// 与文件选择器导出的 64 像素画布一致，限定解码缓冲区，保留透明边缘。
fn custom_icon(data: &str) -> Option<Image<'static>> {
    // 64×64 RGBA 原始像素为 16 KiB，为 PNG 头、压缩及 Base64 编码保留余量。
    if data.len() > 32768 {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    if reader.info().size() != (64, 64) {
        return None;
    }
    let mut rgba = vec![0; 64 * 64 * 4];
    let frame = reader.next_frame(&mut rgba).ok()?;
    if frame.color_type != png::ColorType::Rgba || frame.buffer_size() != rgba.len() {
        return None;
    }
    Some(Image::new_owned(rgba, 64, 64))
}

/// 内置样式保留蜜蜂轮廓。配置里的图片损坏时按对应状态回退，仍可使用托盘。
fn status_icon(source: &Image<'_>, icons: &Icons, connected: bool) -> Image<'static> {
    let style = if connected {
        &icons.running
    } else {
        &icons.stopped
    };
    if let Style::Custom(data) = style {
        return custom_icon(data)
            .unwrap_or_else(|| status_icon(source, &Icons::default(), connected));
    }
    let mut rgba = source.rgba().to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u16::from);
        let gray = ((54 * r + 183 * g + 19 * b) >> 8) as u8;
        let rgb = match style {
            Style::Original | Style::Custom(_) => [pixel[0], pixel[1], pixel[2]],
            Style::Black => [0; 3],
            Style::White => [255; 3],
            Style::Purple => [
                gray.saturating_add(24),
                gray.saturating_sub(32),
                245 + gray / 26,
            ],
            Style::Gray => [gray; 3],
        };
        pixel[..3].copy_from_slice(&rgb);
    }
    Image::new_owned(rgba, source.width(), source.height())
}

/// 由后台设置任务调用。托盘绘制和内核状态通知都在主线程串行处理，避免覆盖刚切换的状态。
pub(super) fn apply_icons(app: &AppHandle, icons: Icons) -> Result<(), String> {
    for style in [&icons.running, &icons.stopped] {
        if let Style::Custom(data) = style
            && custom_icon(data).is_none()
        {
            return Err("trayImage".into());
        }
    }
    let handle = app.clone();
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let state = handle.state::<Desktop>();
        let result = state.tray.as_ref().is_some_and(|tray| {
            let Some(source) = handle.default_window_icon() else {
                return false;
            };
            let image = status_icon(source, &icons, tray.connected.load(Ordering::Relaxed));
            if tray.icon.set_icon(Some(image)).is_err() {
                return false;
            }
            *tray.icons.lock().unwrap_or_else(|e| e.into_inner()) = icons;
            true
        });
        let _ = send.send(result);
    })
    .map_err(|_| "trayIcon")?;
    if receive.recv() == Ok(true) {
        Ok(())
    } else {
        Err("trayIcon".into())
    }
}

/// 只处理松开事件，避免一次按下和松开连续切换两次窗口。
pub(super) fn click(app: &AppHandle, button: MouseButton, point: PhysicalPosition<f64>) {
    match button {
        MouseButton::Left => show(app),
        MouseButton::Right => super::panel::open(app, point),
        _ => {}
    }
}

impl Tray {
    /// 关闭原生自动菜单，让右键与左键都由客户端分发。
    pub(super) fn install(app: &AppHandle, icons: Icons) -> tauri::Result<Self> {
        let mut builder = TrayIconBuilder::with_id("clash-bee")
            .tooltip("Clash Bee")
            .show_menu_on_left_click(false)
            .show_menu_on_right_click(false)
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } = event
                {
                    click(tray.app_handle(), button, position);
                }
            });
        // KSNI 只上报左键与中键，右键由桌面环境展示菜单，保留单个面板入口。
        #[cfg(target_os = "linux")]
        let panel_item = {
            use tauri::menu::{Menu, MenuItem};
            let item = MenuItem::with_id(app, "bee-panel", "快捷面板", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&item])?;
            builder = builder.menu(&menu).on_menu_event(|app, event| {
                if event.id().as_ref() == "bee-panel" {
                    let point = app.cursor_position().unwrap_or_default();
                    super::panel::open(app, point);
                }
            });
            item
        };
        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(status_icon(icon, &icons, false));
        }
        Ok(Self {
            icon: builder.build(app)?,
            icons: Mutex::new(icons),
            connected: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            english: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            panel_item,
        })
    }

    /// 只在语言或连接状态改变时更新对应资源，悬浮提示可独立刷新。
    fn update(&self, status: &Status) -> tauri::Result<()> {
        #[cfg(target_os = "linux")]
        if self.english.load(Ordering::Relaxed) != status.english {
            self.panel_item.set_text(if status.english {
                "Quick panel"
            } else {
                "快捷面板"
            })?;
            self.english.store(status.english, Ordering::Relaxed);
        }
        if self.connected.load(Ordering::Relaxed) != status.connected
            && let Some(source) = self.icon.app_handle().default_window_icon()
        {
            let icons = self.icons.lock().unwrap_or_else(|e| e.into_inner());
            self.icon
                .set_icon(Some(status_icon(source, &icons, status.connected)))?;
            self.connected.store(status.connected, Ordering::Relaxed);
        }
        self.icon.set_tooltip(Some(&status.tooltip))
    }
}

/// 快捷键录制和授权提示不依赖托盘是否可用。
pub(super) fn sync(app: &AppHandle, status: Status) {
    let state = app.state::<Desktop>();
    state.probe.sync(status.english, status.dark);
    state.paused.store(status.recording, Ordering::Relaxed);
    if status.reveal {
        show(app);
    }
    if let Some(tray) = &state.tray {
        let _ = tray.update(&status);
    }
}

/// 模拟浏览器画布生成的半透明 PNG，原生测试不需要访问用户图片。
#[cfg(test)]
fn test_png() -> String {
    let pixels = [12, 34, 56, 128].repeat(64 * 64);
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    STANDARD.encode(bytes)
}

/// 自定义图片经过配置序列化仍保留透明度，两种状态单独生效，损坏图片不影响另一种状态。
#[test]
fn custom_tray_icons_round_trip() {
    let pixels = [12, 34, 56, 128].repeat(64 * 64);
    let change = serde_json::json!({
        "kind":"trayIcons", "icons":{
            "running":{"style":"custom", "png":test_png()},
            "stopped":{"style":"white"}
        }
    });
    let super::Change::TrayIcons { icons } = serde_json::from_value(change).unwrap() else {
        panic!("托盘图标设置命令识别错误");
    };
    let yaml = serde_yaml_ng::to_string(&icons).unwrap();
    let mut icons: Icons = serde_yaml_ng::from_str(&yaml).unwrap();
    let source = Image::new(&[21, 33, 99, 120], 1, 1);
    assert_eq!(status_icon(&source, &icons, true).rgba(), pixels);
    assert_eq!(
        status_icon(&source, &icons, false).rgba(),
        [255, 255, 255, 120]
    );
    std::mem::swap(&mut icons.running, &mut icons.stopped);
    icons.running = Style::Black;
    assert_eq!(status_icon(&source, &icons, false).rgba(), pixels);
    assert_eq!(status_icon(&source, &icons, true).rgba(), [0, 0, 0, 120]);
    icons.running = Style::Original;
    icons.stopped = Style::Custom("invalid".into());
    assert_eq!(status_icon(&source, &icons, true).rgba(), source.rgba());
    assert_eq!(
        status_icon(&source, &icons, false).rgba(),
        status_icon(&source, &Icons::default(), false).rgba()
    );
}

/// 在真实 Windows 桌面检查无原生菜单的托盘图标状态，不启动代理。
#[cfg(all(test, windows))]
#[test]
#[ignore = "需要交互式 Windows 桌面"]
fn native_tray_follows_connection() {
    let mut context: tauri::Context<Wry> = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .build(context)
        .unwrap();
    let handle = app.handle();
    let tray = Tray::install(handle, Icons::default()).unwrap();
    // 测试仅安装临时托盘，不读取本机偏好、不注册快捷键或系统登录项。
    app.manage(Desktop {
        accepted: AtomicBool::new(true),
        tray: Some(tray),
        close: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        probe: Default::default(),
        registered: Default::default(),
    });
    let state = app.state::<Desktop>();
    let tray = state.tray.as_ref().unwrap();
    for connected in [false, true, true, false] {
        let status = Status {
            english: false,
            dark: false,
            connected,
            tooltip: "Clash Bee".into(),
            recording: false,
            reveal: false,
        };
        tray.update(&status).unwrap();
        assert_eq!(tray.connected.load(Ordering::Relaxed), connected);
        apply_icons(
            handle,
            Icons {
                running: Style::Custom(test_png()),
                stopped: Style::Original,
            },
        )
        .unwrap();
        assert_eq!(tray.connected.load(Ordering::Relaxed), connected);
    }
}

/// 两种状态共用同一轮廓，断开后还原灰色，不能改变原始窗口图标。
#[test]
fn tray_colors_preserve_the_bee_shape() {
    let pixels = [110, 215, 255, 255, 72, 86, 232, 128, 0, 0, 0, 0];
    let source = Image::new(&pixels, 3, 1);
    let icons = Icons::default();
    let idle = status_icon(&source, &icons, false);
    let active = status_icon(&source, &icons, true);
    for (index, original) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let offset = index * 4;
        let gray = &idle.rgba()[offset..offset + 4];
        let purple = &active.rgba()[offset..offset + 4];
        assert_eq!(gray[3], original[3]);
        assert_eq!(purple[3], original[3]);
        assert!(gray[0] == gray[1] && gray[1] == gray[2]);
        if original[3] > 0 {
            assert!(purple[2] > purple[0] && purple[0] > purple[1]);
        }
    }
    assert!(idle.rgba()[0] > idle.rgba()[4]);
    assert_eq!(source.rgba(), pixels);
}
