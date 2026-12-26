//! 管理客户端随包提供的正式版内核。控制器仅监听本机，测速按批次提交代理定义。
pub(crate) mod applications;
pub mod proxy;
mod rule_hits;
pub(crate) mod storage;
pub mod traffic;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::Write,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const CONTROL_TIMEOUT_MS: u64 = 7000;

/// 管理命令不提供下载、版本替换或卸载入口。
#[derive(serde::Deserialize)]
#[serde(tag = "action")]
pub enum Operation {
    #[serde(rename = "coreApi")]
    Api { call: proxy::api::Call },
    /// 内置或用户已保存站点的网页响应测量仅使用当前转发实例。
    #[serde(rename = "checkService")]
    CheckService { instance: Uuid, site: String },
    /// 根据已保存的站点标识获取网站图标，不接受前端传入下载地址。
    #[serde(rename = "serviceIcon")]
    ServiceIcon { instance: Uuid, site: String },
    /// 每次仅在临时内核中测试一个已保存的节点，站点只接收设置中的 ID。
    #[serde(rename = "arenaTest")]
    ArenaTest {
        run: Uuid,
        id: Uuid,
        name: String,
        provider: Option<String>,
        sites: Vec<String>,
    },
    /// 仅取消匹配本次请求标识的测试。
    #[serde(rename = "arenaStop")]
    ArenaStop { run: Uuid },
    /// 每次仅诊断一个内置项目，不接收任意目标、端口或系统命令。
    #[serde(rename = "networkDiagnosis")]
    NetworkDiagnosis {
        item: proxy::diagnostics::Item,
        profile: Option<Uuid>,
        instance: Option<Uuid>,
    },
    #[serde(rename = "serviceStatus")]
    ServiceStatus,
    #[serde(rename = "serviceInstall")]
    ServiceInstall,
    #[serde(rename = "serviceRestart")]
    ServiceRestart,
    #[serde(rename = "serviceUninstall")]
    ServiceUninstall,
    #[serde(rename = "coreStatus")]
    Status,
    #[serde(rename = "coreRestart")]
    Restart,
    #[serde(rename = "connection")]
    Connect {
        enabled: bool,
        /// 仅在用户确认自动处理后认领已经指向本端口的系统代理。
        #[serde(default)]
        adopt: bool,
    },
    #[serde(rename = "clearTraffic")]
    ClearTraffic,
    #[serde(rename = "traffic")]
    Traffic {
        start: Option<u64>,
        end: Option<u64>,
    },
}

/// 只定位随包内核。直接执行和 Linux 封存映像分别在使用前核对实际内容。
fn binary_path() -> Result<std::path::PathBuf, String> {
    #[cfg(not(test))]
    let path = std::env::current_exe()
        .map_err(|_| "无法定位内置内核")?
        .with_file_name(format!("mihomo{}", std::env::consts::EXE_SUFFIX));
    // 测试可执行文件在 deps 或构建输出子目录，随包内核由 Tauri 放在同一构建的目标目录。
    #[cfg(test)]
    let path = Path::new(env!("OUT_DIR"))
        .ancestors()
        .find(|dir| dir.ends_with("build"))
        .and_then(Path::parent)
        .ok_or("无法定位内置内核")?
        .join(format!("mihomo{}", std::env::consts::EXE_SUFFIX));
    if !path.is_file() {
        return Err("内置内核缺失，请重新安装客户端".into());
    }
    Ok(path)
}

/// 直接启动的实例只接受与构建时摘要一致的内核。
pub(crate) fn binary() -> Result<std::path::PathBuf, String> {
    let path = binary_path()?;
    // macOS 签名会改变二进制内容，其完整性由应用包签名保证。
    #[cfg(not(target_os = "macos"))]
    {
        use sha2::{Digest, Sha256};
        use std::fmt::Write as _;
        let mut hash = Sha256::new();
        let mut file = std::fs::File::open(&path).map_err(|_| "无法校验本机内核")?;
        use std::io::Read;
        let mut bytes = [0; 65536];
        loop {
            let count = file.read(&mut bytes).map_err(|_| "无法校验本机内核")?;
            if count == 0 {
                break;
            }
            hash.update(&bytes[..count]);
        }
        let mut result = String::with_capacity(64);
        for b in hash.finalize() {
            let _ = write!(result, "{b:02x}");
        }
        if result != env!("MIHOMO_HASH") {
            return Err("内置内核校验失败，请重新安装客户端".into());
        }
    }
    Ok(path)
}

/// 先验证随包文件。跨系统复制丢失执行位时只为当前进程准备副本，不改签名应用包或只读安装目录。
fn executable() -> Result<(std::path::PathBuf, Option<tempfile::TempPath>), String> {
    let path = binary()?;
    #[cfg(unix)]
    if let Some(copy) = executable_copy(&path).map_err(|_| "无法准备内核执行文件")? {
        return Ok((copy.to_path_buf(), Some(copy)));
    }
    Ok((path, None))
}

/// 仅所有者可读写和执行。关闭写句柄后才能执行，TempPath 在子进程退出后清理。
#[cfg(unix)]
fn executable_copy(path: &Path) -> std::io::Result<Option<tempfile::TempPath>> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let mut source = fs::File::open(path)?;
    if source.metadata()?.permissions().mode() & 0o111 != 0 {
        return Ok(None);
    }
    let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&base)?;
    let mut copy = tempfile::Builder::new()
        .prefix("clash-bee-mihomo-")
        .tempfile_in(base)?;
    std::io::copy(&mut source, &mut copy)?;
    copy.as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))?;
    Ok(Some(copy.into_temp_path()))
}

/// 版本从内核实际输出中读取。启动版本查询时不加载订阅，不启用监听端口。
fn information() -> Result<Value, String> {
    static INFO: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    if let Some(value) = INFO.get() {
        return Ok(value.clone());
    }
    let (binary, _copy) = executable()?;
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.arg("-v").output().map_err(|_| "无法读取内核版本信息")?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or_default();
    let mut words = line.split_whitespace();
    let version = words.find(|part| part.starts_with('v'));
    if !output.status.success() || version != Some(env!("MIHOMO_VERSION")) {
        return Err("内置内核版本不匹配".into());
    }
    let os = words.next();
    let arch = words.next();
    let go = words.find(|part| part.starts_with("go"));
    let date = words.collect::<Vec<_>>().join(" ");
    let value = json!({"version":version,"os":os,"arch":arch,"go":go,"builtAt":date});
    Ok(INFO.get_or_init(|| value).clone())
}

/// 所有退出路径都会回收本次创建的进程，不按进程名停止其他客户端。
struct Probe(
    Child,
    #[cfg(windows)] Option<std::os::windows::io::OwnedHandle>,
    #[cfg(target_os = "linux")] Option<std::sync::Arc<crate::platform::tun::Session>>,
);

impl Probe {
    /// Linux 授权启动时外层进程只用于回收，信号和诊断必须使用实际内核 PID。
    fn id(&self) -> u32 {
        #[cfg(target_os = "linux")]
        if let Some(session) = &self.1 {
            return session.pid;
        }
        self.0.id()
    }

    /// 授权进程自行核对端口，其他实例由当前进程按 PID 读取。
    fn listeners(&self) -> std::io::Result<crate::platform::sockets::Listeners> {
        #[cfg(target_os = "linux")]
        if let Some(session) = &self.1 {
            return session.listeners();
        }
        crate::platform::sockets::listeners(self.id())
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(session) = self.1.take() {
            // 先关闭会话管道，让监管进程终止并等待自己创建的内核。
            session.close();
            drop(session);
            let _ = self.0.wait();
            return;
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// 只接受本机已保存的节点名，从原文提取相应定义，不沿用订阅中的监听器、控制器或启动命令。
fn probe_config(
    raw: &[u8],
    names: &[String],
    controller: &str,
    secret: &str,
    group: &str,
) -> Result<Value, String> {
    let source = crate::subscriptions::document(raw)?;
    let mut wanted: HashSet<_> = names.iter().map(String::as_str).collect();
    if wanted.is_empty() || wanted.len() != names.len() {
        return Err("请选择有效的节点".into());
    }
    let nodes = source["proxies"]
        .as_sequence()
        .ok_or("此订阅没有静态节点")?;
    let selected: Vec<_> = nodes
        .iter()
        .filter(|n| n["name"].as_str().is_some_and(|s| wanted.remove(s)))
        .collect();
    if !wanted.is_empty() {
        return Err("节点已变更，请重新选择".into());
    }
    let proxies = serde_json::to_value(selected).map_err(|_| "节点配置格式不正确")?;
    Ok(json!({
        "external-controller":controller,"secret":secret, "log-level":"silent",
        "allow-lan":false, "tun":{"enable":false}, "mixed-port":0,
        "profile":{"store-selected":false,"store-fake-ip":false},
        "proxies":proxies,
        "proxy-groups":[{"name":group,"type":"select","proxies":names}],
        "rules":["MATCH,DIRECT"]
    }))
}

/// 普通实例直接使用随包内核。校验和离线测速不经过系统授权。
fn spawn_local(executable: &Path, config: &Value, home: &std::path::Path) -> Result<Probe, String> {
    let mut command = Command::new(executable);
    command
        .current_dir(home)
        .arg("-d")
        .arg(home)
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("CLASH_")
        {
            command.env_remove(name);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut process = Probe(
        command.spawn().map_err(|_| "Mihomo 启动失败")?,
        #[cfg(any(windows, target_os = "linux"))]
        None,
    );
    // 作业涵盖该内核自行派生的重启进程，避免客户端或服务结束后遗留进程。
    #[cfg(windows)]
    {
        process.1 = Some(crate::platform::windows::service::guard(&process.0)?);
    }
    {
        let mut stdin = process.0.stdin.take().ok_or("内核输入不可用")?;
        serde_json::to_writer(&mut stdin, config).map_err(|_| "无法提交测速配置")?;
        stdin.flush().map_err(|_| "无法提交测速配置")?;
    }
    Ok(process)
}

/// 通过带随机口令的本地 API 等待就绪。授权交互不占用内核的启动超时。
fn wait_ready(
    mut process: Probe,
    base: &str,
    secret: &str,
    client: &Client,
) -> Result<Probe, String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if process
            .0
            .try_wait()
            .map_err(|_| "内核状态不可用")?
            .is_some()
        {
            return Err("Mihomo 未能启动，请检查本批节点配置".into());
        }
        if client
            .get(format!("{base}/version"))
            .bearer_auth(secret)
            .timeout(Duration::from_millis(300))
            .send()
            .is_ok_and(|r| r.status().is_success())
        {
            return Ok(process);
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("Mihomo 启动超时".into())
}

/// 控制地址和密钥只存在于本次应用进程。子进程先于工作目录和缓存租约释放。
struct Runtime {
    process: Probe,
    /// 保持私有可执行文件存活至内核结束，以便重启时仍能访问同一路径。
    _executable: Option<tempfile::TempPath>,
    home: Option<storage::Home>,
    controller: String,
    base: String,
    secret: String,
    client: Client,
    /// 在尝试启用前先标记，超时也要在释放进程前尝试撤销路由和网卡。
    tun_armed: bool,
    /// 仅在订阅开启持久化时等待内核写入 Fake-IP 池的分配游标。
    save_pool: bool,
    /// 仅用户的转发实例订阅日志，独立测速实例不持有采集器。
    logs: Option<crate::journal::stream::Stream>,
}

impl Runtime {
    /// 控制器会先返回 HTTP 成功，再异步执行 Shutdown。提前强杀会导致下次启动清空地址池。
    fn wait_shutdown(&mut self) {
        self.save_pool = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && matches!(self.process.0.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Unix 直接向自有子进程发送终止信号。Windows 以受控的重启入口触发 Shutdown，
    /// 派生进程继承已关闭的配置输入，并由本实例的系统作业统一回收。
    fn save_pool_state(&mut self) {
        if !self.save_pool || !matches!(self.process.0.try_wait(), Ok(None)) {
            return;
        }
        #[cfg(windows)]
        let requested = self
            .client
            .post(format!("{}/restart", self.base))
            .bearer_auth(&self.secret)
            .timeout(Duration::from_millis(1200))
            .body("{}")
            .send()
            .is_ok_and(|r| r.status().is_success());
        #[cfg(unix)]
        let requested = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(self.process.id().to_string())
            .status()
            .is_ok_and(|s| s.success());
        if requested {
            self.wait_shutdown();
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if self.tun_armed {
            let _ = proxy::switch_tun(self, false);
        }
        self.save_pool_state();
    }
}
static RUNNING: Mutex<Option<Runtime>> = Mutex::new(None);

/// 离线测速按需拉起隔离内核。启动失败只返回给本次测速，不改写转发实例的界面状态。
fn launch_probe() -> Result<Runtime, String> {
    storage::Home::probe().and_then(|home| launch(false, home))
}

/// 界面状态只描述转发实例。离线测速和配置校验拉起的临时内核不得改写侧栏、概览和连接页。
pub(super) fn core_state(view: &Value) -> &'static str {
    if let Ok(mut running) = RUNNING.try_lock() {
        check_running(&mut running);
    }
    if view["ports"].is_object() {
        return if view["syncError"].is_string() && view["runtime"].is_null() {
            "failed"
        } else {
            "running"
        };
    }
    if view["error"].is_string() {
        return "failed";
    }
    "idle"
}

/// 模拟 Windows 解包后缺失执行位，原文件保持只读且临时副本会被回收。
#[cfg(all(test, unix))]
#[test]
fn non_executable_bundle_has_a_private_runnable_copy() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("mihomo");
    fs::write(&source, b"fixture").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o444)).unwrap();
    let copy = executable_copy(&source).unwrap().unwrap();
    let path = copy.to_path_buf();
    assert_eq!(fs::read(&path).unwrap(), b"fixture");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(executable_copy(&path).unwrap().is_none());
    drop(copy);
    assert!(!path.exists());
    assert_eq!(
        fs::metadata(&source).unwrap().permissions().mode() & 0o777,
        0o444
    );
}

/// 启动空载内核，不导入任何订阅中的 TUN、系统代理或监听设置。
fn launch(debug: bool, home: storage::Home) -> Result<Runtime, String> {
    #[cfg(target_os = "linux")]
    let mut home = home;
    #[cfg(target_os = "linux")]
    let authorized = if home.pending() {
        None
    } else {
        home.authorized.take()
    };
    #[cfg(not(target_os = "linux"))]
    let authorized: Option<Probe> = None;
    let socket = TcpListener::bind("127.0.0.1:0").map_err(|_| "无法分配本地控制端口")?;
    let controller = socket
        .local_addr()
        .map_err(|_| "无法读取本地控制端口")?
        .to_string();
    let base = format!("http://{controller}");
    let secret = Uuid::new_v4().simple().to_string();

    let config = json!({"external-controller":controller,"secret":secret,"log-level":if debug {"debug"}else{"silent"},"allow-lan":false,
       "mixed-port":0,"tun":{"enable":false},"rules":["MATCH,DIRECT"]});
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(CONTROL_TIMEOUT_MS))
        .build()
        .map_err(|_| "无法创建本机控制连接")?;
    // 授权后的内核已校验并封存，避免再次读取安装目录或创建临时副本。
    let (process, copy) = match authorized {
        #[cfg(target_os = "linux")]
        Some(mut pending) => {
            drop(socket);
            pending
                .1
                .as_mut()
                .and_then(std::sync::Arc::get_mut)
                .ok_or("内核输入不可用")?
                .start(&config)?;
            (pending, None)
        }
        _ => {
            let (binary, copy) = executable()?;
            drop(socket);
            (spawn_local(&binary, &config, home.path())?, copy)
        }
    };
    let process = wait_ready(process, &base, &secret, &client)?;
    Ok(Runtime {
        process,
        _executable: copy,
        home: Some(home),
        controller,
        base,
        secret,
        client,
        tun_armed: false,
        save_pool: false,
        logs: None,
    })
}

/// 识别自然退出的进程，绝不按进程名管理用户电脑上的其他内核。
fn check_running(running: &mut Option<Runtime>) {
    if let Some(rt) = running
        && !matches!(rt.process.0.try_wait(), Ok(None))
    {
        *running = None;
    }
}

/// 查询不会触发联网或启动常驻进程。重启只操作本应用启动的子进程。
pub fn manage(action: Operation) -> Result<Value, String> {
    let mut info = information()?;
    let mut running = RUNNING.lock().map_err(|_| "内核管理暂时不可用")?;
    check_running(&mut running);
    let connected = proxy::status()["ports"].is_object();
    if matches!(action, Operation::Restart) {
        // 由实际执行的分支标识重启对象，避免界面用上次轮询结果推断。
        info["probeOnly"] = json!(!connected);
        *running = if connected {
            None
        } else {
            Some(launch_probe()?)
        };
    }
    info["running"] = json!(connected || running.is_some());
    Ok(info)
}

/// 退出应用或关闭开发桥时同步回收子进程。
pub fn shutdown() {
    proxy::arena::shutdown();
    proxy::shutdown();
    if let Ok(mut running) = RUNNING.lock() {
        *running = None;
    }
}

/// 单节点和整组复用同一内核的 URLTest，结果单位是毫秒。失败项为 null。
pub(crate) fn delay(
    raw: &[u8],
    names: &[String],
    target: &crate::config::delay::Target,
) -> Result<Value, String> {
    let mut running = RUNNING.lock().map_err(|_| "内核管理暂时不可用")?;
    check_running(&mut running);
    if running.is_none() {
        *running = Some(launch_probe()?);
    }
    let rt = running.as_ref().ok_or("内核未启动")?;
    let base = &rt.base;
    let client = &rt.client;
    let secret = &rt.secret;
    let group = format!("bee-{}", Uuid::new_v4().simple());
    let config = probe_config(raw, names, &rt.controller, secret, &group)?;
    let payload = json!({"payload":config.to_string()});
    // 仅本进程掌握的回环控制器可加载测速配置，不落盘节点凭据。
    let loaded = client
        .put(format!("{base}/configs?force=true"))
        .bearer_auth(secret)
        .header("Content-Type", "application/json")
        .body(payload.to_string())
        .send()
        .map_err(|_| "无法连接本机内核，请重启内核")?;
    if !loaded.status().is_success() {
        return Err("Mihomo 无法加载本批节点配置".into());
    }
    // 临时组只包含此次请求的目标。使用随机组名，避免节点名中的斜线等字符改变请求路径。
    let mut url =
        reqwest::Url::parse(&format!("{base}/group/{group}/delay")).map_err(|_| "测速地址无效")?;
    url.query_pairs_mut()
        .append_pair("url", &target.url)
        .append_pair("timeout", &target.timeout.to_string());
    let response = client
        .get(url)
        .timeout(Duration::from_millis(target.timeout + 2000))
        .bearer_auth(secret)
        .send()
        .map_err(|_| "内核测速请求未完成")?;
    if response.status().as_u16() == 504 {
        return Ok(json!(vec![Value::Null; names.len()]));
    }
    if !response.status().is_success() {
        return Err("内核无法执行延迟测试".into());
    }
    let body: Value = serde_json::from_reader(response).map_err(|_| "内核测速结果格式不正确")?;
    let delays = names
        .iter()
        .map(|name| body.get(name).and_then(Value::as_u64).filter(|v| *v > 0))
        .collect::<Vec<_>>();
    Ok(json!(delays))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 用户配置中的控制端口、监听器和 TUN 被隔离。任意名称不能作为 URL 传给控制器。
    #[test]
    fn only_selected_proxies_enter_probe() {
        let raw = b"mixed-port: 7890\ntun: {enable: true}\nexternal-controller: '0.0.0.0:9090'\nproxies: [{name: node, type: ss}, {name: other, type: ss}]\nlisteners: [{name: a}]";
        let value =
            probe_config(raw, &["node".into()], "127.0.0.1:12345", "test", "group").unwrap();
        assert_eq!(value["proxies"].as_array().unwrap().len(), 1);
        assert_eq!(value["external-controller"], "127.0.0.1:12345");
        assert_eq!(value["mixed-port"], 0);
        assert_eq!(value["tun"]["enable"], false);
        assert!(value.get("listeners").is_none());
        assert!(probe_config(raw, &["unknown".into()], "", "", "").is_err());
    }
}
