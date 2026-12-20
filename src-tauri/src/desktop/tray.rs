//! 托盘只负责恢复主窗口和退出。代理操作由主窗口或用户已注册的全局快捷键处理。
use super::{Action, Desktop};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    AppHandle, Emitter, Manager, WindowEvent, Wry,
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

/// 同步托盘图标、提示和快捷键录制状态，不传递策略组或节点列表。
#[derive(Deserialize)]
pub(crate) struct Status {
    english: bool,
    connected: bool,
    tooltip: String,
    recording: bool,
    /// 授权确认和操作失败时恢复主窗口。
    reveal: bool,
}

/// 复用已挂载的菜单项，连接状态和速率变化不重建菜单。
pub(super) struct Tray {
    icon: TrayIcon<Wry>,
    connected: AtomicBool,
    english: AtomicBool,
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    #[cfg(all(test, windows))]
    menu: Menu<Wry>,
}

/// 恢复已隐藏或最小化的主窗口，包含快捷键操作触发的服务授权提示。
pub(super) fn show(app: &AppHandle) {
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

/// 只有全局快捷键可切换窗口显隐或发起代理操作。录制按键时暂停分发。
pub(super) fn dispatch(app: &AppHandle, action: Action) {
    if app
        .try_state::<Desktop>()
        .is_none_or(|s| s.paused.load(Ordering::Relaxed))
    {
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
            if let WindowEvent::CloseRequested { api, .. } = event
                && super::accepted(&handle)
                && handle.state::<Desktop>().close.load(Ordering::Relaxed)
                && hide(&handle)
            {
                api.prevent_close();
            }
        });
    }
}

/// 用原图亮度保留翅膀与身体的渐变和边缘透明度，未连接为灰色，已连接为紫色。
fn status_icon(source: &Image<'_>, connected: bool) -> Image<'static> {
    let mut rgba = source.rgba().to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u16::from);
        let gray = ((54 * r + 183 * g + 19 * b) >> 8) as u8;
        let rgb = if connected {
            [
                gray.saturating_add(24),
                gray.saturating_sub(32),
                245 + gray / 26,
            ]
        } else {
            [gray; 3]
        };
        pixel[..3].copy_from_slice(&rgb);
    }
    Image::new_owned(rgba, source.width(), source.height())
}

/// 无论窗口是否可见，菜单都明确区分恢复主窗口与退出整个应用。
fn labels(english: bool) -> (&'static str, &'static str) {
    if english {
        ("Show main window", "Quit Clash Bee")
    } else {
        ("显示主窗口", "退出 Clash Bee")
    }
}

impl Tray {
    /// 右键只提供两个原生菜单项。左键与显示主窗口共用同一恢复逻辑。
    pub(super) fn install(app: &AppHandle) -> tauri::Result<Self> {
        let (show_text, quit_text) = labels(false);
        let open = MenuItem::with_id(app, "bee-show", show_text, true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "bee-quit", quit_text, true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &quit])?;
        let mut builder = TrayIconBuilder::with_id("clash-bee")
            .tooltip("Clash Bee")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .show_menu_on_right_click(true)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "bee-show" => show(app),
                "bee-quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    show(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(status_icon(icon, false));
        }
        Ok(Self {
            icon: builder.build(app)?,
            connected: AtomicBool::new(false),
            english: AtomicBool::new(false),
            open,
            quit,
            #[cfg(all(test, windows))]
            menu,
        })
    }

    /// 只在语言或连接状态改变时更新对应资源，悬浮提示可独立刷新。
    fn update(&self, status: &Status) -> tauri::Result<()> {
        if self.english.load(Ordering::Relaxed) != status.english {
            let (show_text, quit_text) = labels(status.english);
            self.open.set_text(show_text)?;
            self.quit.set_text(quit_text)?;
            self.english.store(status.english, Ordering::Relaxed);
        }
        if self.connected.load(Ordering::Relaxed) != status.connected
            && let Some(source) = self.icon.app_handle().default_window_icon()
        {
            self.icon
                .set_icon(Some(status_icon(source, status.connected)))?;
            self.connected.store(status.connected, Ordering::Relaxed);
        }
        self.icon.set_tooltip(Some(&status.tooltip))
    }
}

/// 快捷键录制和授权提示不依赖托盘是否可用。
pub(super) fn sync(app: &AppHandle, status: Status) {
    let state = app.state::<Desktop>();
    state.paused.store(status.recording, Ordering::Relaxed);
    if status.reveal {
        show(app);
    }
    if let Some(tray) = &state.tray {
        let _ = tray.update(&status);
    }
}

/// 菜单文案清楚指向主窗口和整个应用，不受窗口状态影响。
#[test]
fn tray_labels_describe_their_targets() {
    assert_eq!(labels(false), ("显示主窗口", "退出 Clash Bee"));
    assert_eq!(labels(true), ("Show main window", "Quit Clash Bee"));
}

/// 在真实 Windows 桌面检查原生菜单数量、顺序及语言切换，不启动代理。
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
    let tray = Tray::install(app.handle()).unwrap();
    for (english, connected) in [(false, false), (true, true), (false, true), (false, false)] {
        let status = Status {
            english,
            connected,
            tooltip: "Clash Bee".into(),
            recording: false,
            reveal: false,
        };
        tray.update(&status).unwrap();
        let items = tray.menu.items().unwrap();
        assert_eq!(items.len(), 2);
        let (show_text, quit_text) = labels(english);
        for (item, id, text) in [
            (&items[0], "bee-show", show_text),
            (&items[1], "bee-quit", quit_text),
        ] {
            let entry = item.as_menuitem().unwrap();
            assert_eq!(entry.id().as_ref(), id);
            assert_eq!(entry.text().unwrap(), text);
            assert!(entry.is_enabled().unwrap());
        }
        assert_eq!(tray.connected.load(Ordering::Relaxed), connected);
    }
}

/// 两种状态共用同一轮廓，断开后还原灰色，不能改变原始窗口图标。
#[test]
fn tray_colors_preserve_the_bee_shape() {
    let pixels = [110, 215, 255, 255, 72, 86, 232, 128, 0, 0, 0, 0];
    let source = Image::new(&pixels, 3, 1);
    let idle = status_icon(&source, false);
    let active = status_icon(&source, true);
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
