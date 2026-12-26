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

/// 只在桌面进程首次成功载入配置时指定启动页、恢复连接和检查更新。
fn mark_startup(snapshot: &mut serde_json::Value, first_load: &AtomicBool) {
    if !first_load.swap(false, Ordering::Relaxed) {
        return;
    }
    if let Some(page) = snapshot["settings"]["startupPage"].get("page") {
        snapshot["openPage"] = page.clone();
    }
    if !(cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some())
        && snapshot["settings"]["autoCheckUpdates"] != false
    {
        snapshot["checkUpdates"] = true.into();
    }
    // 旧配置沿用启动恢复行为，只有上次确实在线且用户未关闭恢复时才尝试重连。
    if snapshot["settings"]["lastConnected"] == true
        && snapshot["settings"]["restoreConnectionOnStartup"] != false
    {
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

/// 开发桥单独处理带序号的下载和测速任务，普通命令及无序号的调试请求仍顺序执行。
#[cfg(debug_assertions)]
fn development_session() {
    use std::io::BufRead;
    std::thread::scope(|scope| {
        let (send, jobs) = std::sync::mpsc::channel();
        scope.spawn(move || {
            for (id, command) in jobs {
                if development_reply(Some(id), Ok(command)).is_err() {
                    break;
                }
            }
        });
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let (id, body) = line
                .split_once('\t')
                .and_then(|(id, body)| Some((Some(id.parse::<u64>().ok()?), body)))
                .unwrap_or((None, &line));
            let command =
                serde_json::from_str::<Command>(body).map_err(|_| "请求格式不正确".to_string());
            match (id, command) {
                // 与桌面端一致，等待测速或图标时仍要处理选点、停止和状态回读。
                (
                    Some(id),
                    Ok(
                        cmd @ (Command::Core(
                            mihomo::Operation::ArenaTest { .. }
                            | mihomo::Operation::ServiceIcon { .. },
                        )
                        | Command::Config(config::Request::Delay { .. })),
                    ),
                ) => {
                    scope.spawn(move || {
                        let _ = development_reply(Some(id), Ok(cmd));
                    });
                }
                (
                    Some(id),
                    Ok(
                        cmd @ Command::Config(
                            config::Request::Import { .. } | config::Request::Refresh { .. },
                        ),
                    ),
                ) => {
                    if send.send((id, cmd)).is_err() {
                        break;
                    }
                }
                (id, result) => {
                    if development_reply(id, result).is_err() {
                        break;
                    }
                }
            }
        }
    });
    mihomo::shutdown();
    journal::shutdown();
}

/// 只在完整应答写出时锁定标准输出，避免慢请求阻塞其他回复或两行交错。
#[cfg(debug_assertions)]
fn development_reply(id: Option<u64>, command: Result<Command, String>) -> std::io::Result<()> {
    use std::io::Write;
    let result = command.and_then(|request| match request {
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
    let mut output = std::io::stdout().lock();
    if let Some(id) = id {
        write!(output, "{id}\t")?;
    }
    writeln!(output, "{response}")?;
    output.flush()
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
            desktop::desktop_status,
            desktop::panel::panel_action,
            desktop::probe::open_probe,
            desktop::probe::probe_action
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

/// 缺省开启恢复，显式关闭或上次离线时不连接，后续重载也不能补发恢复指令。
#[test]
fn restore_once_per_desktop_launch() {
    for enabled in [None, Some(true), Some(false)] {
        for online in [false, true] {
            let first = AtomicBool::new(true);
            let mut initial =
                serde_json::json!({"settings":{"connectionEnabled":true, "lastConnected":online}});
            if let Some(value) = enabled {
                initial["settings"]["restoreConnectionOnStartup"] = value.into();
            }
            mark_startup(&mut initial, &first);
            assert_eq!(
                initial["restoreConnection"] == true,
                online && enabled.unwrap_or(true)
            );
            let mut reload = serde_json::json!({"settings":{"lastConnected":true}});
            mark_startup(&mut reload, &first);
            assert!(reload.get("checkUpdates").is_none());
            assert!(reload.get("restoreConnection").is_none());
        }
    }
}

/// 刷新窗口或恢复备份时不可再次跳转。
#[test]
fn open_page_only_on_first_load() {
    let first = AtomicBool::new(true);
    let mut snapshot = serde_json::json!({"settings":{"startupPage":{"page":"logs"}}});
    let mut reload = snapshot.clone();
    mark_startup(&mut snapshot, &first);
    assert_eq!(snapshot["openPage"], "logs");
    mark_startup(&mut reload, &first);
    assert!(reload.get("openPage").is_none());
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
