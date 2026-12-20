//! 桌面端与 Windows 服务共享内核运行和协议实现，两个程序分别初始化各自入口。
mod config;
mod desktop;
mod journal;
mod mihomo;
mod platform;
mod subscriptions;

use std::sync::atomic::{AtomicBool, Ordering};

/// 后端分页的默认每页条数。导出批量大小与界面分页互相独立。
const DEFAULT_PAGE_SIZE: u16 = 10;

/// 原生窗口和本机预览共用相同的受限命令集合。
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Command {
    History(journal::Request),
    Core(mihomo::Operation),
    Config(config::Request),
}

impl Command {
    /// 内核管理不依赖当前是否已经导入订阅。
    fn execute(self) -> Result<serde_json::Value, String> {
        let event = self.event();
        let retention = match &self {
            Self::Config(config::Request::HistoryRetention { scope, .. }) => Some(*scope),
            _ => None,
        };
        let result = match self {
            Self::History(req) => req.execute(false),
            Self::Config(req) => config::execute(req),
            Self::Core(req) => config::core(req),
        };
        if let Some(scope) = retention
            && result.is_ok()
        {
            journal::prune_history(scope);
        }
        journal::events::finish(event, &result);
        result
    }
}

/// 用户未确认即退出时，不能把上次连接状态改写成断开。
static FIRST_LOAD: AtomicBool = AtomicBool::new(true);

/// 只在桌面进程首次成功载入配置时提供恢复和更新检查指令。
fn mark_startup(snapshot: &mut serde_json::Value, first_load: &AtomicBool) {
    if !first_load.swap(false, Ordering::Relaxed) {
        return;
    }
    if !(cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some())
        && snapshot["settings"]["autoCheckUpdates"] != false
    {
        snapshot["checkUpdates"] = true.into();
    }
    if snapshot["settings"]["lastConnected"] == true {
        snapshot["restoreConnection"] = true.into();
    }
}

/// 文件、网络和内核请求在后台执行，不阻塞桌面窗口。开发桥不参与桌面启动恢复。
#[tauri::command]
async fn client(app: tauri::AppHandle, request: Command) -> Result<serde_json::Value, String> {
    if !desktop::accepted(&app) {
        return Err("请先确认使用声明".into());
    }
    let loading = matches!(request, Command::Config(config::Request::Load));
    let mut result = tauri::async_runtime::spawn_blocking(move || request.execute())
        .await
        .map_err(|_| "本机操作未完成".to_owned())??;
    if loading {
        mark_startup(&mut result, &FIRST_LOAD);
    }
    Ok(result)
}

/// 开发桥用标准输入逐行传 JSON，命令行不出现订阅数据。共享进程便于验证内核生命周期。
#[cfg(debug_assertions)]
fn development_session() {
    use std::io::{BufRead, Write};
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let result = serde_json::from_str::<Command>(&line)
            .map_err(|_| "请求格式不正确".to_string())
            .and_then(|request| match request {
                Command::History(req) => req.execute(true),
                Command::Config(config::Request::Backup { password }) => {
                    config::backup::export(password, true)
                }
                Command::Config(config::Request::ExportYaml { .. }) => {
                    Err("请使用浏览器下载本地副本".into())
                }
                Command::Core(
                    mihomo::Operation::ServiceInstall
                    | mihomo::Operation::ServiceRestart
                    | mihomo::Operation::ServiceUninstall,
                ) => Err("请在桌面客户端管理系统服务".into()),
                other => other.execute(),
            });
        let response = match result {
            Ok(data) => serde_json::json!({"data":data}),
            Err(error) => serde_json::json!({"error":error}),
        };
        if writeln!(output, "{response}")
            .and_then(|_| output.flush())
            .is_err()
        {
            break;
        }
    }
    mihomo::shutdown();
    journal::shutdown();
}

/// 独立服务只接受 SCM 启动参数，禁止初始化客户端、桌面插件或用户配置。
#[cfg(windows)]
pub fn run_windows_service() -> i32 {
    platform::windows::service::run_host()
}

/// 客户端仅保留显式提权的维护入口，服务进程不会创建前端资源。
pub fn run_desktop(context: impl FnOnce() -> tauri::Context<tauri::Wry>) {
    #[cfg(windows)]
    if let Some(code) = platform::windows::service::maintenance_entry() {
        std::process::exit(code);
    }
    #[cfg(debug_assertions)]
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--dev-session" | "--dev-request")
    ) {
        journal::init();
        return development_session();
    }
    let mut context = context();
    // 便携版 WebView 缓存和应用配置一同放入专用子目录，不能让作用域覆盖可执行文件。
    if let Some(path) = config::portable_dir() {
        context.config_mut().app.app_directories_override = Some(
            tauri::utils::config::AppDirectoriesOverride::Root(path.to_owned()),
        );
    }
    tauri::Builder::default()
        // 先判断单实例，重复启动不初始化日志、托盘、订阅或代理连接。
        .plugin(tauri_plugin_single_instance::init(desktop::reopen))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(desktop::setup)
        .invoke_handler(tauri::generate_handler![
            client,
            config::updates::install_update,
            desktop::desktop_notice,
            desktop::desktop_preferences,
            desktop::desktop_update,
            desktop::desktop_status
        ])
        .build(context)
        .expect("Clash Bee 窗口启动失败")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                shutdown_desktop();
            }
        });
}

/// Windows 更新器不触发普通退出事件，启动安装前也必须先保存连接意愿并释放代理。
fn shutdown_desktop() {
    if !FIRST_LOAD.load(Ordering::Relaxed) && config::remember_before_exit().is_err() {
        journal::client(
            "error",
            "无法保存退出时的连接状态",
            "Could not save connection state on exit",
        );
    }
    mihomo::shutdown();
    journal::shutdown();
}

/// 旧开关不触发连接，恢复指令只在本次进程首次加载时产生，后续重载保持原状。
#[test]
fn restore_once_per_desktop_launch() {
    for online in [false, true] {
        let first = AtomicBool::new(true);
        let snapshot =
            serde_json::json!({"settings":{"connectionEnabled":true, "lastConnected":online}});
        let mut initial = snapshot.clone();
        mark_startup(&mut initial, &first);
        assert_eq!(initial["restoreConnection"] == true, online);
        let mut reload = serde_json::json!({"settings":{"lastConnected":true}});
        mark_startup(&mut reload, &first);
        assert!(reload.get("checkUpdates").is_none());
        assert!(reload.get("restoreConnection").is_none());
    }
}

/// 旧配置没有开关时默认检查，关闭后首次载入也不能产生自动检查指令。
#[test]
fn startup_update_preference() {
    for enabled in [None, Some(true), Some(false)] {
        let mut snapshot = serde_json::json!({"settings":{}});
        if let Some(value) = enabled {
            snapshot["settings"]["autoCheckUpdates"] = value.into();
        }
        mark_startup(&mut snapshot, &AtomicBool::new(true));
        let isolated = cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some();
        assert_eq!(
            snapshot["checkUpdates"] == true,
            enabled.unwrap_or(true) && !isolated
        );
    }
}
