//! 桌面集成只在 Tauri 主进程中初始化。浏览器调试桥、Windows 服务和独立测速不加载插件。
pub(crate) mod panel;
#[cfg(all(test, windows, debug_assertions))]
mod panel_test;
pub(crate) mod probe;
mod tray;

use crate::config;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_autostart::AutoLaunchManager;
use tauri_plugin_global_shortcut::{GlobalShortcut, Shortcut, ShortcutState};

/// 桌面动作不接收任意命令或网址。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    Window,
    Panel,
    Power,
    System,
    Tun,
    Nodes,
}

/// 只给系统登录项传入此标记，手动启动时始终显示主窗口。
const AUTOSTART_ARG: &str = "--from-autostart";

/// 桌面集成偏好。系统自启动和快捷键只在用户主动设置后注册。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Preferences {
    /// 托盘可用时，关闭窗口默认隐藏到托盘。
    close_to_tray: bool,
    /// 仅记录上次成功设置的值；展示时重新读取操作系统的状态。
    autostart: bool,
    /// 仅在系统登录启动时隐藏主窗口，与关闭按钮行为相互独立。
    silent_autostart: bool,
    /// 托盘图标仅保存样式或缩放后的图片，原图路径留在系统文件选择器内。
    #[serde(skip_serializing_if = "Option::is_none")]
    tray_icons: Option<tray::Icons>,
    shortcuts: BTreeMap<Action, String>,
}

impl Default for Preferences {
    /// 新安装和旧版缺少的字段共用默认值，已保存的关闭选项由反序列化保留。
    fn default() -> Self {
        Self {
            close_to_tray: true,
            autostart: false,
            silent_autostart: false,
            tray_icons: None,
            shortcuts: BTreeMap::new(),
        }
    }
}

impl Preferences {
    /// 登录项传入启动来源，托盘安装成功后才允许隐藏，避免失去恢复窗口的入口。
    fn start_hidden(&self, from_autostart: bool, tray_available: bool) -> bool {
        from_autostart && self.silent_autostart && tray_available
    }
}

/// 单次命令只修改一个字段，保存时保留同文件中的其它偏好。
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Change {
    CloseToTray { enabled: bool },
    Autostart { enabled: bool },
    SilentAutostart { enabled: bool },
    TrayIcons { icons: tray::Icons },
    Shortcut { action: Action, accelerator: String },
}

/// 缺失的系统能力和注册失败的快捷键独立显示，不把磁盘偏好误认为已生效。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    tray: bool,
    close_to_tray: bool,
    autostart: Option<bool>,
    /// 只有托盘可用时才展示为静默启动。
    silent_autostart: bool,
    tray_icons: tray::Icons,
    shortcuts_available: bool,
    /// 当前插件在 Linux 只接入 X11，XWayland 下不应承诺对所有应用生效。
    x11_only: bool,
    shortcuts: BTreeMap<Action, String>,
    conflicts: Vec<Action>,
}

/// 托盘事件在主线程执行，不申请配置锁；快捷键增删和系统自启动修改在后台串行提交。
struct Desktop {
    /// 未确认时窗口必须可见，关闭即退出，不能在托盘后台运行。
    accepted: AtomicBool,
    tray: Option<tray::Tray>,
    close: AtomicBool,
    paused: AtomicBool,
    /// 辅助窗口只读主窗口同步的外观，不重新加载用户配置。
    probe: probe::Preferences,
    registered: Mutex<BTreeMap<Action, Shortcut>>,
}

/// global-hotkey 的 X11 事件线程在纯 Wayland 上会静默退出，避免把无效注册显示为成功。
fn shortcut_backend() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// 快捷方式重复启动只唤起现有窗口。系统重复派发登录启动时保留原窗口状态。
pub(crate) fn reopen(app: &AppHandle, args: Vec<String>, _cwd: String) {
    if !args.iter().skip(1).any(|arg| arg == AUTOSTART_ARG) {
        tray::show(app);
    }
}

/// 只在主实例初始化日志和桌面集成。隔离调试不访问桌面注册项或全局热键。
pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    crate::journal::init();
    let isolated =
        cfg!(test) || (cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some());
    let handle = app.handle();
    let prefs = config::desktop_preferences().unwrap_or_default();
    let mut registered = BTreeMap::new();
    let mut tray = None;
    if !isolated {
        tray = tray::Tray::install(handle, prefs.tray_icons.clone().unwrap_or_default()).ok();
        // 单一平台能力不可用时，其余功能和主窗口仍然可用。
        let _ = handle.plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(AUTOSTART_ARG)
                .build(),
        );
        if shortcut_backend()
            && handle
                .plugin(tauri_plugin_global_shortcut::Builder::new().build())
                .is_ok()
            && let Some(manager) = handle.try_state::<GlobalShortcut<Wry>>()
        {
            for (&action, value) in &prefs.shortcuts {
                if let Ok(key) = value.parse::<Shortcut>()
                    && !manager.is_registered(key)
                    && register(&manager, action, key).is_ok()
                {
                    registered.insert(action, key);
                }
            }
        }
    }
    let from_autostart = std::env::args_os().skip(1).any(|arg| arg == AUTOSTART_ARG);
    let accepted = config::usage_notice(false).unwrap_or(false);
    let start_hidden = accepted && prefs.start_hidden(from_autostart, tray.is_some());
    app.manage(Desktop {
        accepted: AtomicBool::new(accepted),
        tray,
        close: AtomicBool::new(prefs.close_to_tray),
        paused: AtomicBool::new(!accepted),
        probe: Default::default(),
        registered: Mutex::new(registered),
    });
    tray::listen(handle);
    // 主窗口初始不可见，完成托盘初始化再决定是否显示，避免静默启动时闪窗。
    if !start_hidden && let Some(window) = handle.get_webview_window("main") {
        window.show()?;
    }
    Ok(())
}

/// 只有按下事件触发动作。释放同一按键时不能重复开关代理。
fn register(manager: &GlobalShortcut<Wry>, action: Action, key: Shortcut) -> Result<(), String> {
    manager
        .on_shortcut(key, move |app, _, event| {
            if event.state() == ShortcutState::Pressed {
                tray::dispatch(app, action);
            }
        })
        .map_err(|_| "shortcutUnavailable".to_owned())
}

/// 每次打开设置时以系统自启动状态为准，不因用户在系统偏好中关闭了它而强制重开。
fn view(app: &AppHandle, prefs: Preferences, active: &BTreeMap<Action, Shortcut>) -> View {
    let tray = app.state::<Desktop>().tray.is_some();
    let conflicts = prefs
        .shortcuts
        .keys()
        .copied()
        .filter(|a| {
            active
                .get(a)
                .is_none_or(|key| prefs.shortcuts[a].parse::<Shortcut>().ok() != Some(*key))
        })
        .collect();
    View {
        tray,
        close_to_tray: tray && app.state::<Desktop>().close.load(Ordering::Relaxed),
        autostart: app
            .try_state::<AutoLaunchManager>()
            .and_then(|m| m.is_enabled().ok()),
        silent_autostart: tray && prefs.silent_autostart,
        tray_icons: prefs.tray_icons.unwrap_or_default(),
        shortcuts_available: app.try_state::<GlobalShortcut<Wry>>().is_some(),
        x11_only: cfg!(target_os = "linux"),
        shortcuts: prefs.shortcuts,
        conflicts,
    }
}

/// 统一使用固定错误代码，让界面根据当前语言给出提示，不回显系统路径和注册表内容。
fn save(prefs: &Preferences) -> Result<(), String> {
    config::save_desktop_preferences(prefs.clone()).map_err(|_| "save".to_owned())
}

/// 系统变更后回读确认；验证或写入失败时将自启动恢复到操作前的真实状态。
fn set_autostart(app: &AppHandle, prefs: &mut Preferences, enabled: bool) -> Result<(), String> {
    let manager = app.try_state::<AutoLaunchManager>().ok_or("unsupported")?;
    let previous = manager.is_enabled().map_err(|_| "autostart")?;
    let apply = |on| {
        if on {
            manager.enable()
        } else {
            manager.disable()
        }
    };
    prefs.autostart = enabled;
    if previous == enabled {
        return save(prefs);
    }
    apply(enabled).map_err(|_| "autostart")?;
    let result = if manager.is_enabled().ok() == Some(enabled) {
        save(prefs)
    } else {
        Err("autostart".into())
    };
    if result.is_err() && apply(previous).is_err() {
        return Err("rollback".into());
    }
    result
}

/// 静默启动只改变显示偏好，不重新注册系统登录项。
fn set_silent_autostart(
    app: &AppHandle,
    prefs: &mut Preferences,
    enabled: bool,
) -> Result<(), String> {
    if enabled {
        if app.state::<Desktop>().tray.is_none() {
            return Err("unsupported".into());
        }
        let manager = app.try_state::<AutoLaunchManager>().ok_or("unsupported")?;
        if !manager.is_enabled().map_err(|_| "autostart")? {
            return Err("autostart".into());
        }
    }
    prefs.silent_autostart = enabled;
    save(prefs)
}

/// 按系统插件解析后的按键比较，修饰键顺序或别名不同也能定位到原操作。
fn shortcut_owner(prefs: &Preferences, action: Action, key: Shortcut) -> Option<Action> {
    prefs.shortcuts.iter().find_map(|(&owner, text)| {
        (owner != action && text.parse::<Shortcut>().ok() == Some(key)).then_some(owner)
    })
}

/// 先尝试新组合，再解除旧组合，避免按键冲突时丢掉原来的绑定。空值表示清除。
fn set_shortcut(
    app: &AppHandle,
    prefs: &mut Preferences,
    active: &mut BTreeMap<Action, Shortcut>,
    action: Action,
    accelerator: String,
) -> Result<(), String> {
    let manager = app
        .try_state::<GlobalShortcut<Wry>>()
        .ok_or("unsupported")?;
    let old = active.get(&action).copied();
    let next = if accelerator.is_empty() {
        prefs.shortcuts.remove(&action);
        None
    } else {
        let key = accelerator
            .parse::<Shortcut>()
            .map_err(|_| "invalidShortcut")?;
        if let Some(owner) = shortcut_owner(prefs, action, key) {
            // 保存时重新检查磁盘偏好，防止录制期间其他操作改变绑定。
            return Err(match owner {
                Action::Window => "duplicate:window",
                Action::Panel => "duplicate:panel",
                Action::Power => "duplicate:power",
                Action::System => "duplicate:system",
                Action::Tun => "duplicate:tun",
                Action::Nodes => "duplicate:nodes",
            }
            .into());
        }
        prefs.shortcuts.insert(action, accelerator);
        Some(key)
    };
    if old == next {
        return save(prefs);
    }
    if let Some(key) = next {
        register(&manager, action, key)?;
    }
    if let Some(key) = old {
        if manager.unregister(key).is_err() {
            if let Some(k) = next {
                manager.unregister(k).map_err(|_| "rollback")?;
            }
            return Err("shortcutUnavailable".into());
        }
        active.remove(&action);
    }
    if let Err(message) = save(prefs) {
        if let Some(key) = next {
            manager.unregister(key).map_err(|_| "rollback")?;
        }
        if let Some(key) = old {
            register(&manager, action, key).map_err(|_| "rollback")?;
            active.insert(action, key);
        }
        return Err(message);
    }
    if let Some(key) = next {
        active.insert(action, key);
    }
    Ok(())
}

/// 桌面偏好独立读写，不携带订阅内容。后台执行避免自启动状态查询阻塞主窗口。
async fn access(app: AppHandle, change: Option<Change>) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let mut active = state.registered.lock().map_err(|_| "read")?;
        let mut prefs = config::desktop_preferences().map_err(|_| "read")?;
        match change {
            Some(Change::CloseToTray { enabled }) => {
                if enabled && state.tray.is_none() {
                    return Err("unsupported".into());
                }
                prefs.close_to_tray = enabled;
                save(&prefs)?;
                state.close.store(enabled, Ordering::Relaxed);
            }
            Some(Change::Autostart { enabled }) => set_autostart(&app, &mut prefs, enabled)?,
            Some(Change::SilentAutostart { enabled }) => {
                set_silent_autostart(&app, &mut prefs, enabled)?;
            }
            Some(Change::TrayIcons { icons }) => {
                let previous = prefs.tray_icons.clone().unwrap_or_default();
                tray::apply_icons(&app, icons.clone())?;
                prefs.tray_icons = Some(icons);
                if let Err(message) = save(&prefs) {
                    tray::apply_icons(&app, previous)?;
                    return Err(message);
                }
            }
            Some(Change::Shortcut {
                action,
                accelerator,
            }) => {
                set_shortcut(&app, &mut prefs, &mut active, action, accelerator)?;
            }
            None => {}
        }
        Ok(view(&app, prefs, &active))
    })
    .await
    .map_err(|_| "read".to_owned())?
}

/// 客户端命令在确认前不可执行，避免未确认时恢复代理或发出网络请求。
pub(crate) fn accepted(app: &AppHandle) -> bool {
    app.state::<Desktop>().accepted.load(Ordering::Acquire)
}

/// 只允许本地主窗口查询和确认。关闭声明走窗口本身的退出流程。
#[tauri::command]
pub(crate) async fn desktop_notice(app: AppHandle, accept: bool) -> Result<bool, String> {
    if !accept || accepted(&app) {
        return Ok(accepted(&app));
    }
    let saved = tauri::async_runtime::spawn_blocking(|| config::usage_notice(true))
        .await
        .map_err(|_| "save".to_owned())??;
    if saved {
        let state = app.state::<Desktop>();
        state.accepted.store(true, Ordering::Release);
        state.paused.store(false, Ordering::Relaxed);
    }
    Ok(saved)
}

/// 查询桌面能力和生效状态。
#[tauri::command]
pub(crate) async fn desktop_preferences(app: AppHandle) -> Result<View, String> {
    access(app, None).await
}

/// 应用并保存单项桌面偏好。
#[tauri::command]
pub(crate) async fn desktop_update(app: AppHandle, change: Change) -> Result<View, String> {
    if !accepted(&app) {
        return Err("notReady".into());
    }
    access(app, Some(change)).await
}

/// 托盘语言、连接提示及快捷键录制状态跟随主窗口。
#[tauri::command]
pub(crate) fn desktop_status(
    app: AppHandle,
    status: tray::Status,
    panel: Option<serde_json::Value>,
) {
    if accepted(&app) {
        tray::sync(&app, status);
        if let Some(snapshot) = panel {
            panel::publish(&app, snapshot);
        }
    }
}

/// 用托盘相同的窗口 API 验证重复登录不打扰用户，手动重开恢复原窗口。
#[cfg(all(test, windows))]
#[test]
#[ignore = "需要交互式 Windows 桌面"]
fn reopen_hidden_window() {
    let mut context: tauri::Context<Wry> = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "com.clashbee.reopen-test".into();
    let app = tauri::Builder::default()
        .any_thread()
        .build(context)
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let window = tauri::WebviewWindowBuilder::new(
        &app,
        "main",
        tauri::WebviewUrl::External("about:blank".parse().unwrap()),
    )
    .data_directory(data.path().into())
    .visible(false)
    .build()
    .unwrap();
    window.show().unwrap();
    window.hide().unwrap();
    reopen(
        app.handle(),
        vec!["clash-bee".into(), AUTOSTART_ARG.into()],
        String::new(),
    );
    assert!(!window.is_visible().unwrap());
    reopen(app.handle(), vec!["clash-bee".into()], String::new());
    assert!(window.is_visible().unwrap());
    assert_eq!(app.webview_windows().len(), 1);
    window.destroy().unwrap();
}

/// 新安装和旧版配置都不补绑新动作，手动设置后保留已有组合并参与冲突检测。
#[test]
fn new_shortcuts_are_opt_in() {
    assert!(Preferences::default().shortcuts.is_empty());
    let old = serde_json::json!({
        "window":"Ctrl+F1", "power":"Ctrl+F2", "system":"Ctrl+F3"
    });
    let mut prefs: Preferences =
        serde_json::from_value(serde_json::json!({"shortcuts": old})).unwrap();
    assert_eq!(serde_json::to_value(&prefs.shortcuts).unwrap(), old);
    for (action, name, key) in [
        (Action::Panel, "panel", "Ctrl+F4"),
        (Action::Tun, "tun", "Ctrl+F5"),
        (Action::Nodes, "nodes", "Ctrl+F6"),
    ] {
        assert!(!prefs.shortcuts.contains_key(&action));
        assert_eq!(serde_json::to_value(action).unwrap(), name);
        prefs.shortcuts.insert(action, key.into());
        assert!(shortcut_owner(&prefs, Action::Window, key.parse().unwrap()) == Some(action));
    }
    let yaml = serde_yaml_ng::to_string(&prefs).unwrap();
    let restored: Preferences = serde_yaml_ng::from_str(&yaml).unwrap();
    assert!(restored.shortcuts == prefs.shortcuts);
}

/// 修改自己的组合不冲突，其他操作使用同一组合时返回具体占用者。
#[test]
fn shortcut_conflict_identifies_the_other_action() {
    let mut prefs = Preferences::default();
    prefs
        .shortcuts
        .insert(Action::Window, "Alt+Control+H".into());
    let key = "Ctrl+Alt+KeyH".parse::<Shortcut>().unwrap();
    assert!(shortcut_owner(&prefs, Action::Window, key).is_none());
    assert!(shortcut_owner(&prefs, Action::Power, key) == Some(Action::Window));
    assert!(shortcut_owner(&prefs, Action::System, "Alt+KeyH".parse().unwrap()).is_none());
}

/// 只允许带登录项标记且托盘可用的静默启动隐藏主窗口，关闭到托盘开关不参与判断。
#[test]
fn silent_start_requires_login_and_tray() {
    let mut prefs = Preferences::default();
    assert!(prefs.close_to_tray);
    assert!(!prefs.autostart);
    assert!(!prefs.start_hidden(true, true));
    prefs.close_to_tray = false;
    prefs.silent_autostart = true;
    assert!(!prefs.start_hidden(false, true));
    assert!(!prefs.start_hidden(true, false));
    assert!(prefs.start_hidden(true, true));
}
