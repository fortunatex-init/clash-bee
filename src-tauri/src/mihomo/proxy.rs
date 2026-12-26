//! 电源键控制的转发实例和测速实例隔离，避免批量测速重载配置时中断正在使用的连接。
pub(crate) mod api;
pub(crate) mod arena;
mod bindings;
mod capture;
pub(crate) use capture::{begin_recording, close_recording, poll_recording};
pub(crate) mod diagnostics;
pub(crate) mod nodes;
pub(crate) mod preview;
pub(crate) mod service_check;
use bindings::Bindings;
#[cfg(windows)]
pub(crate) mod service_session;
pub(crate) mod tools;
use super::{Runtime, launch, storage::Home, traffic};
use crate::platform::{self, SystemProxy};
use serde_json::{Value, json};
#[cfg(windows)]
use service_session::Request;
use std::{
    net::{TcpListener, UdpSocket},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
/// 转发方案保存订阅标识，用来拒绝把旧进程状态展示在新订阅上。
#[derive(Clone, PartialEq)]
pub struct Plan {
    id: uuid::Uuid,
    /// 仅客户端持有与本次内核对应的规则索引，不写入服务请求。
    hits: std::sync::Arc<super::rule_hits::Index>,
    data: Value,
    /// 候选阶段移除、实际启用时才允许使用的端口及 LAN 设置。
    bindings: Bindings,
    ports: Value,
    choices: Value,
    local: PathBuf,
    /// 云端及本地合并后的请求值。候选内核通过校验后才允许创建 TUN。
    tun: bool,
    /// 仅首次连接时使用，切换订阅不会抢回被其他程序接管的系统代理。
    pub(crate) system_proxy: bool,
    /// 仅用户主动开启诊断才在进程启动时挂载调试接口。
    debug: bool,
}

/// 订阅是唯一基底。逐项检查用户是否保存过该字段，显式的 false 和 0 也有意义。
fn merge(raw: &[u8], selection: &Value) -> Result<Value> {
    merge_with_sources(raw, selection).map(|(data, _)| data)
}

/// 规则来源与生效配置必须来自同一次合并，不在采样时重新读取磁盘。
fn merge_with_sources(raw: &[u8], selection: &Value) -> Result<(Value, Vec<usize>)> {
    let mut data = serde_json::to_value(crate::subscriptions::document(raw)?)
        .map_err(|_| "无法加载代理配置")?;
    if !data.is_object() {
        return Err("无法加载代理配置".into());
    }
    let local_rules = crate::config::enhancements::apply(&mut data, selection)?;
    let overrides = &selection["local"];
    if let Some(mode) = overrides.get("mode") {
        data["mode"] = json!(match mode.as_str() {
            Some("全局") => "global",
            Some("直连") => "direct",
            Some("规则") => "rule",
            _ => return Err("代理模式无效".into()),
        });
    }
    for (field, key) in [("port", "mixed-port"), ("ipv6", "ipv6")] {
        if let Some(value) = overrides.get(field) {
            data[key] = value.clone()
        }
    }
    for (field, key) in [("tun", "enable"), ("mtu", "mtu"), ("stack", "stack")] {
        if let Some(value) = overrides.get(field) {
            if !data["tun"].is_null() && !data["tun"].is_object() {
                return Err("无法加载代理配置".into());
            }
            data["tun"][key] = value.clone();
        }
    }
    Ok((data, local_rules))
}

/// 隔离候选进程。客户端独占控制器，订阅不能改写系统时间。额外监听推迟到激活阶段。
fn isolate(data: &mut Value) -> Result<()> {
    let root = data.as_object_mut().ok_or("无法加载代理配置")?;
    root.retain(|key, _| {
        !key.starts_with("external-")
            && !matches!(
                key.as_str(),
                "secret"
                    | "listeners"
                    | "tunnels"
                    | "redir-port"
                    | "tproxy-port"
                    | "iptables"
                    | "ss-config"
                    | "vmess-config"
                    | "tcptun-config"
                    | "udptun-config"
                    | "tuic-server"
            )
    });
    // 只清理内核本就忽略的 classical 条目，保留原始订阅、增强和主规则序号。
    if let Some(providers) = root
        .get_mut("rule-providers")
        .and_then(Value::as_object_mut)
    {
        for provider in providers.values_mut() {
            if provider["type"] == "inline"
                && provider["behavior"] == "classical"
                && let Some(entries) = provider.get_mut("payload").and_then(Value::as_array_mut)
            {
                entries.retain(|entry| {
                    !entry
                        .as_str()
                        .is_some_and(crate::subscriptions::unsupported_classical)
                });
            }
        }
    }
    // 仅在云端没有指定进程识别方式时沿用原先的应用排行默认值。
    root.entry("find-process-mode").or_insert(json!("always"));
    data["allow-lan"] = json!(false);
    data["bind-address"] = json!("127.0.0.1");
    if !data["tun"].is_null() && !data["tun"].is_object() {
        return Err("无法加载代理配置".into());
    }
    // 候选实例绝不接管网络。用户实际启用时只向该实例提交 enable，不重写其他 TUN 参数。
    data["tun"]["enable"] = json!(false);
    if !cfg!(target_os = "macos") && data["tun"]["device"].as_str().is_none_or(str::is_empty) {
        data["tun"]["device"] = json!("ClashBee");
    }
    if data["dns"].get("listen").is_some() {
        data["dns"]["listen"] = json!("");
    }
    if data["ntp"].get("write-to-system").is_some() {
        data["ntp"]["write-to-system"] = json!(false);
    }
    Ok(())
}

/// 三种端口独立跟随订阅。仅将端口从校验阶段移到最后一次 PATCH，避免验证过程中开启监听。
pub fn plan(id: uuid::Uuid, raw: &[u8], selection: Value, local: &Path) -> Result<Plan> {
    let (data, local_rules) = merge_with_sources(raw, &selection)?;
    let mut plan = build_plan(id, data, selection, local)?;
    plan.hits = super::rule_hits::Index::new(id, &plan.data, &local_rules).into();
    Ok(plan)
}

/// 两侧都独立校验端口与控制面，服务不直接信任客户端的转发方案。
fn build_plan(id: uuid::Uuid, mut data: Value, selection: Value, local: &Path) -> Result<Plan> {
    let tun = data["tun"]["enable"].as_bool().unwrap_or(false);
    // 云端配置和服务请求可绕过编辑器，路径中的 Windows 设备名也必须在交给内核前拦截。
    #[cfg(windows)]
    for key in ["proxy-providers", "rule-providers"] {
        if data[key].as_object().is_some_and(|providers| {
            providers
                .values()
                .filter_map(|row| row["path"].as_str())
                .any(|path| path.split(['/', '\\']).any(platform::device_name))
        }) {
            return Err("提供者路径无效".into());
        }
    }
    let bindings = Bindings::read(&data)?;
    isolate(&mut data)?;
    let mut ports = json!({});
    let mut used = std::collections::HashSet::new();
    let root = data.as_object_mut().ok_or("无法加载代理配置")?;
    for key in ["mixed-port", "port", "socks-port"] {
        let Some(value) = root.shift_remove(key) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        let n = value
            .as_u64()
            .filter(|n| *n <= 65535)
            .ok_or("代理端口无效或重复")?;
        if n == 0 {
            continue;
        }
        // 相同端口的 HTTP 或 SOCKS 已由混合端口提供，无需重复绑定。
        if key != "mixed-port" && ports["mixed-port"] == n {
            continue;
        }
        if !used.insert(n) {
            return Err("代理端口无效或重复".into());
        }
        ports[key] = value;
    }

    let mut choices = selection["choices"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(global) = choices.shift_remove("\0global") {
        choices.insert("GLOBAL".into(), global);
    }
    Ok(Plan {
        id,
        hits: Default::default(),
        bindings,
        data,
        ports,
        choices: Value::Object(choices),
        local: local.to_owned(),
        tun,
        system_proxy: false,
        debug: false,
    })
}

impl Plan {
    /// 导入预判与实际启动共用合并后的入口，不能只检查订阅原文中的混合端口。
    pub(crate) fn has_inbound(&self) -> bool {
        self.tun || self.has_non_tun_inbound()
    }

    /// 自定义监听器和隧道也能接收流量。首页警告与关闭最后一个入口时的停机判断共用此条件。
    fn has_non_tun_inbound(&self) -> bool {
        self.bindings.custom() || port_values(&self.ports).next().is_some()
    }
}

/// 端口 0 表示关闭，不参与冲突检查。
fn port_values(ports: &Value) -> impl Iterator<Item = u64> + '_ {
    ["mixed-port", "port", "socks-port"]
        .into_iter()
        .filter_map(|k| ports[k].as_u64())
        .filter(|p| *p > 0)
}

/// 删除成功后按 UUID 回收本地数据。已就绪的服务只接受同一用户的固定清理操作。
pub(crate) fn forget(local: &Path, id: uuid::Uuid) {
    super::storage::forget(local, id);
    #[cfg(windows)]
    if platform::windows::service::require_ready().is_ok()
        && let Ok(ch) = platform::windows::service::Channel::connect()
    {
        let _ = ch.call(&Request::Forget { id });
        let _ = ch.call(&Request::Close);
    }
}

/// 先停止采集并刷盘，再结束该会话拥有的子进程。
struct Active {
    /// 按字段声明顺序先收完最后一批日志，再让采样线程合并并提交尾批。
    logs: crate::journal::stream::Recorder,
    monitor: traffic::Monitor,
    /// 临时日志级别和恢复责任跟随实例，替换内核时不转移到新实例。
    recording: Option<capture::Recording>,
    core: Engine,
    plan: Plan,
    /// 重启后丢弃上一实例迟到的查询结果。
    identity: uuid::Uuid,
}

impl Active {
    /// 订阅下载只能走当前实例可用的 HTTP 入口，不能使用用户传入的端口。
    fn subscription_port(&self) -> Result<u16> {
        self.plan
            .bindings
            .local_port(&self.plan.ports)
            .map_err(|_| "请为 Bee 代理启用本机混合端口或 HTTP 端口".into())
    }

    /// 端口、网卡和系统代理都已成功接管，才让下一次启动使用本次数据。
    fn publish(mut self) -> Result<Self> {
        match &mut self.core {
            Engine::Local(rt) => rt.home.as_mut().ok_or("无法保存内核缓存")?.publish()?,
            #[cfg(windows)]
            Engine::Service(ch) => {
                ch.call(&Request::Publish)?;
            }
        }
        Ok(self)
    }
}

/// 标准转发进程在用户会话运行。仅在 Windows TUN 模式下委托服务。
enum Engine {
    Local(Box<Runtime>),
    #[cfg(windows)]
    Service(std::sync::Arc<platform::windows::service::Channel>),
}

#[cfg(windows)]
impl Drop for Engine {
    fn drop(&mut self) {
        if let Self::Service(ch) = self {
            // 先等对端完成停机，再复用相同的监听端口。
            let _ = ch.call(&Request::Close);
        }
    }
}

#[cfg(windows)]
pub(crate) fn using_tun() -> bool {
    STATE
        .lock()
        .is_ok_and(|s| s.active.as_ref().is_some_and(|a| a.plan.tun))
}
struct State {
    active: Option<Active>,
    system: SystemProxy,
    error: Option<String>,
}
static STATE: Mutex<State> = Mutex::new(State {
    system: SystemProxy::desktop(),
    active: None,
    error: None,
});

/// 只复制当前实例的读句柄，探针汇总不占用启停锁，也不另调控制器。
pub(crate) fn probe_source() -> Result<Option<(uuid::Uuid, uuid::Uuid, traffic::probe::Shared)>> {
    let state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    Ok(state
        .active
        .as_ref()
        .map(|a| (a.identity, a.plan.id, a.monitor.recent.clone())))
}

/// 探针草稿只接收当前生效配置中可直接写入规则的名称，不返回节点配置或凭据。
pub(crate) fn probe_policies(instance: uuid::Uuid) -> Result<Vec<String>> {
    let state = STATE.lock().map_err(|_| "unavailable")?;
    let active = state
        .active
        .as_ref()
        .filter(|a| a.identity == instance)
        .ok_or("changed")?;
    Ok(["proxy-groups", "proxies"]
        .into_iter()
        .flat_map(|key| active.plan.data[key].as_array().into_iter().flatten())
        .filter_map(|row| row["name"].as_str())
        .filter(|s| !s.is_empty() && s.trim() == *s && !s.contains([',', '\r', '\n', '\0']))
        .map(str::to_owned)
        .collect())
}

/// 全部 API 请求均发送给本次启动的随机本机控制器。
fn send(
    rt: &Runtime,
    req: reqwest::blocking::RequestBuilder,
) -> Result<reqwest::blocking::Response> {
    req.bearer_auth(&rt.secret)
        .header("Content-Type", "application/json")
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "内核未能应用代理配置".into())
}

/// 先在无端口的候选实例上核对路由并恢复订阅内保存的手选节点，再接受本地流量。
fn prepare(plan: &Plan) -> Result<Engine> {
    #[cfg(windows)]
    if plan.tun {
        let ch = platform::windows::service::Channel::connect()?;
        ch.call(&Request::Prepare {
            id: plan.id,
            data: plan.bindings.restore(plan.data.clone()),
            ports: plan.ports.clone(),
            choices: plan.choices.clone(),
            debug: plan.debug,
        })?;
        return Ok(Engine::Service(std::sync::Arc::new(ch)));
    }
    prepare_local(plan).map(Box::new).map(Engine::Local)
}

/// 无论由哪个进程启动，都先在独立工作目录中验证配置。
fn prepare_local(plan: &Plan) -> Result<Runtime> {
    let home = Home::prepare(&plan.local, plan.id, &plan.data)?;
    #[cfg(target_os = "linux")]
    let mut home = home;
    #[cfg(target_os = "linux")]
    if plan.tun {
        home.authorized = platform::tun::authorize(&super::binary_path()?, home.path())?
            .map(|(child, session)| super::Probe(child, Some(std::sync::Arc::new(session))));
    }
    prepare_home(plan, home)
}

/// 预检和最终接管使用相同的配置加载路径，不把控制器或订阅原文写入目录。
fn prepare_home(plan: &Plan, home: Home) -> Result<Runtime> {
    let mut rt = launch(plan.debug, home)?;
    let level = if plan.debug {
        "debug"
    } else {
        plan.data["log-level"].as_str().unwrap_or("info")
    };
    rt.logs = Some(crate::journal::stream::Stream::open(
        rt.base.clone(),
        rt.controller.clone(),
        rt.secret.clone(),
        level,
    ));
    load_config(plan, &rt, plan.data.clone())?;
    Ok(rt)
}

/// 有自定义入站时需分两次提交，第二次才打开监听。两次都恢复已保存的手选节点。
fn load_config(plan: &Plan, rt: &Runtime, mut data: Value) -> Result<()> {
    if plan.debug {
        data["log-level"] = json!("debug");
    }
    data["external-controller"] = json!(rt.controller);
    data["secret"] = json!(rt.secret);
    let req = rt
        .client
        .put(format!("{}/configs?force=true", rt.base))
        .timeout(Duration::from_secs(30))
        .body(json!({"payload":data.to_string()}).to_string());
    send(rt, req)?;
    if let Some(choices) = plan.choices.as_object().filter(|v| !v.is_empty()) {
        let response = send(rt, rt.client.get(format!("{}/proxies", rt.base)))?;
        let current: Value = serde_json::from_reader(response).map_err(|_| "无法读取代理组")?;
        for (group, choice) in choices {
            let target = &current["proxies"][group];
            if target["type"] != "Selector"
                || !target["all"]
                    .as_array()
                    .is_some_and(|options| options.contains(choice))
            {
                continue;
            }
            select(rt, group, choice)?;
        }
    }
    Ok(())
}

/// 下载前重新检查实例，返回端口后立即释放锁，不能阻塞用户断开代理。
pub(crate) fn subscription_port() -> Result<u16> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    state
        .active
        .as_ref()
        .ok_or("请先在运行概览中启动内核，再通过 Bee 代理下载订阅")?
        .subscription_port()
}

/// HTTP 系统代理优先使用混合端口，不能把纯 SOCKS 端口当作 HTTP 使用。
fn system_port(ports: &Value) -> Result<u16> {
    ["mixed-port", "port"]
        .into_iter()
        .filter_map(|k| ports[k].as_u64())
        .find_map(|p| u16::try_from(p).ok().filter(|v| *v > 0))
        .ok_or_else(|| "系统代理需要可用的混合端口或 HTTP 端口".into())
}

/// 保存的偏好只适用于有 HTTP 入口的方案。手动开启仍由 local_port 明确报告不兼容。
fn automatic_port(plan: &Plan, enabled: bool) -> Result<Option<u16>> {
    if !enabled || system_port(&plan.ports).is_err() {
        return Ok(None);
    }
    plan.bindings.local_port(&plan.ports).map(Some)
}

/// HTTP 成功只表示控制器收到请求，必须再检查真实 TUN 状态。
pub(super) fn switch_tun(rt: &mut Runtime, enabled: bool) -> Result<()> {
    if enabled {
        platform::check_tun()?;
        rt.tun_armed = true;
    }
    let request = rt
        .client
        .patch(format!("{}/configs", rt.base))
        .timeout(Duration::from_secs(if enabled { 20 } else { 5 }))
        .body(json!({"tun":{"enable":enabled}}).to_string());
    // 仅在启用确实失败后查询 Mihomo 权限，避免阻止已有网卡或已授权的内核。
    let failure = || {
        if enabled {
            platform::interface::tun_start_failure(rt.process.id())
        } else {
            "TUN 未能关闭，请检查内核状态"
        }
    };
    send(rt, request).map_err(|_| failure())?;
    let config: Value = serde_json::from_reader(send(
        rt,
        rt.client
            .get(format!("{}/configs", rt.base))
            .timeout(Duration::from_secs(2)),
    )?)
    .map_err(|_| "无法同步内核状态")?;
    confirm_tun(&config, enabled, failure)?;
    rt.tun_armed = enabled;
    Ok(())
}

/// 不接受缺失值或内核回报与目标不一致的结果，防止误报已接管。
fn confirm_tun(
    config: &Value,
    enabled: bool,
    failure: impl FnOnce() -> &'static str,
) -> Result<()> {
    if config["tun"]["enable"].as_bool() != Some(enabled) {
        return Err(failure().into());
    }
    Ok(())
}

/// 用真实套接字检查占用；内核有可能在绑定失败时仍然返回 HTTP 成功。
fn activate_local(plan: &Plan, rt: &mut Runtime) -> Result<()> {
    // 同一订阅的旧实例已退出。结束占位的校验进程，再复制最新数据库并装入最终进程。
    if rt.home.as_ref().is_some_and(Home::pending) {
        let mut home = rt.home.take().ok_or("无法读取内核缓存")?;
        let _ = rt.process.0.kill();
        rt.process.0.wait().map_err(|_| "无法读取内核缓存")?;
        home.resume()?;
        *rt = prepare_home(plan, home)?;
    }
    let expected = plan
        .bindings
        .check_ports(&plan.ports, plan.data["dns"]["enable"] == true)?;
    if plan.bindings.needs_reload() {
        load_config(plan, rt, plan.bindings.restore(plan.data.clone()))?;
    }
    let req = rt
        .client
        .patch(format!("{}/configs", rt.base))
        .body(plan.ports.to_string());
    send(rt, req)?;
    bindings::confirm_ports(&expected, || rt.process.listeners())?;
    if plan.tun {
        switch_tun(rt, true)?;
    }
    rt.save_pool =
        plan.data["profile"]["store-fake-ip"] == true && plan.data["dns"]["enable"] == true;
    Ok(())
}

/// 候选进程通过验证后才开启监听。采集线程和系统代理始终归用户进程管理。
fn start(plan: Plan, mut core: Engine) -> Result<Active> {
    let monitor = match &mut core {
        Engine::Local(rt) => {
            activate_local(&plan, rt)?;
            traffic::Monitor::start(
                plan.local.clone(),
                plan.hits.clone(),
                rt.client.clone(),
                rt.base.clone(),
                rt.secret.clone(),
            )
        }
        #[cfg(windows)]
        Engine::Service(ch) => {
            ch.call(&Request::Activate)?;
            traffic::Monitor::remote(plan.local.clone(), plan.hits.clone(), ch.clone())
        }
    };
    // 服务和本地内核共用已脱敏的单消费者日志流，录制期间也不重复拉取。
    let recent = monitor.recent.clone();
    let observe = move |through, batch| {
        if let Ok(mut recent) = recent.lock() {
            recent.observe_logs(through, batch);
        }
    };
    let logs = match &core {
        Engine::Local(rt) => {
            let reader = rt.logs.as_ref().map(|stream| stream.reader());
            crate::journal::stream::Recorder::start(
                move || reader.as_ref().map(|r| r.take()),
                observe,
            )
        }
        #[cfg(windows)]
        Engine::Service(ch) => {
            let channel = ch.clone();
            crate::journal::stream::Recorder::start(
                move || serde_json::from_value(channel.call(&Request::TakeLogs).ok()?).ok(),
                observe,
            )
        }
    };
    Ok(Active {
        monitor,
        logs,
        recording: None,
        core,
        plan,
        identity: uuid::Uuid::new_v4(),
    })
}

/// 只读取控制器确认的模式、端口、IPv6 和组成员，禁止把原始控制器响应（含认证信息）透传。
fn projection(id: uuid::Uuid, config: &Value, proxies: &Value) -> Result<Value> {
    let mode = match config["mode"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "global" => "全局",
        "rule" => "规则",
        "direct" => "直连",
        _ => return Err("无法同步内核状态".into()),
    };
    let mut groups = json!({});
    for (name, item) in proxies["proxies"].as_object().ok_or("无法读取代理组")? {
        let Some(list) = item["all"].as_array() else {
            continue;
        };
        let all: Vec<_> = list.iter().filter_map(Value::as_str).collect();
        let now = item["now"].as_str().filter(|n| !n.is_empty());
        groups[name] = json!({"now":now,"all":all});
        // 自动组的实际出口可能与固定项不同。空字符串表示已恢复自动选择。
        if let Some(fixed) = item["fixed"].as_str().filter(|n| !n.is_empty()) {
            groups[name]["fixed"] = json!(fixed);
        }
    }
    let mut ports = json!({});
    for key in ["mixed-port", "port", "socks-port"] {
        if let Some(port) = config[key].as_u64().filter(|p| *p > 0) {
            ports[key] = json!(port);
        }
    }
    Ok(
        json!({"id":id,"mode":mode,"ports":ports,"ipv6":config["ipv6"].as_bool(),
       "tun":config["tun"]["enable"].as_bool(),"groups":groups}),
    )
}

/// 只返回界面所需的状态，控制器口令留在所属进程内。
fn read_runtime(
    id: uuid::Uuid,
    client: &reqwest::blocking::Client,
    base: &str,
    secret: &str,
) -> Result<Value> {
    let get = |path: &str| -> Result<Value> {
        let res = client
            .get(format!("{base}/{path}"))
            .bearer_auth(secret)
            .timeout(Duration::from_secs(2))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| "无法同步内核状态")?;
        serde_json::from_reader(res).map_err(|_| "无法同步内核状态".into())
    };
    projection(id, &get("configs")?, &get("proxies")?)
}

/// 从当前转发实例查询。请求期间不阻塞停机和切换，原实例已经被替换则丢弃迟到的结果。
pub fn snapshot() -> Value {
    let (identity, query): (_, Box<dyn FnOnce() -> Result<Value>>) = {
        let Ok(mut state) = STATE.lock() else {
            return json!({"error":"内核管理暂时不可用"});
        };
        check(&mut state);
        let Some(a) = &state.active else {
            return json!({"ports":null,"connectionCount":0,"error":state.error});
        };
        let id = a.plan.id;
        let query: Box<dyn FnOnce() -> Result<Value>> = match &a.core {
            Engine::Local(rt) => {
                let (client, base, secret) =
                    (rt.client.clone(), rt.base.clone(), rt.secret.clone());
                Box::new(move || read_runtime(id, &client, &base, &secret))
            }
            #[cfg(windows)]
            Engine::Service(ch) => {
                let ch = ch.clone();
                Box::new(move || ch.call(&Request::Snapshot))
            }
        };
        (a.identity, query)
    };
    let result = query();
    let Ok(mut state) = STATE.lock() else {
        return Value::Null;
    };
    check(&mut state);
    let mut view = json!({"ports":state.active.as_ref().map(|a|&a.plan.ports),"error":state.error});
    match state.system.active() {
        Ok(enabled) => {
            view["systemProxy"] = json!(enabled);
            if !enabled && state.system.changed_externally() {
                view["systemProxyChanged"] = json!(true);
            }
        }
        Err(message) => view["syncError"] = json!(message),
    }
    if let Some(active) = state.active.as_ref().filter(|a| a.identity == identity) {
        view["subscriptionProxyReady"] = json!(active.subscription_port().is_ok());
        view["tunOnly"] = json!(active.plan.tun && !active.plan.has_non_tun_inbound());
        view["connectionCount"] = json!(active.monitor.connection_count());
        match result {
            Ok(mut runtime) => {
                runtime["instance"] = json!(identity);
                view["ports"] = runtime["ports"].clone();
                view["runtime"] = runtime;
            }
            Err(message) => view["syncError"] = json!(message),
        }
    }
    view
}

/// 对单个选择使用精确的 API 路径，避免空格、斜线或中文破坏路由。
fn select(rt: &Runtime, group: &str, choice: &Value) -> Result<()> {
    let name = percent_encoding::utf8_percent_encode(group, percent_encoding::NON_ALPHANUMERIC);
    let req = rt
        .client
        .put(format!("{}/proxies/{name}", rt.base))
        .body(json!({"name":choice}).to_string());
    send(rt, req)?;
    Ok(())
}

/// 允许直接应用且不会更改监听端口或系统路由的标量配置。
fn hot_value(key: &str, value: &Value) -> bool {
    match key {
        "mode" => matches!(value.as_str(), Some("rule" | "direct" | "global")),
        // 全局 IPv6 影响 DNS 解析器、Fake-IP 池和 TUN 地址。仅 PATCH 会遗漏这些依赖。
        "tcp-concurrent" | "sniffing" => value.is_boolean(),
        "log-level" => matches!(
            value.as_str(),
            Some("debug" | "info" | "warning" | "error" | "silent")
        ),
        "find-process-mode" => matches!(value.as_str(), Some("strict" | "always" | "off")),
        _ => false,
    }
}

/// 服务端单独检查允许的增量字段，避免更改控制器或监听地址。
fn patch_setting(rt: &Runtime, key: &str, value: &Value) -> Result<()> {
    if !hot_value(key, value) {
        return Err("无法加载代理配置".into());
    }
    let req = rt
        .client
        .patch(format!("{}/configs", rt.base))
        .body(json!({(key):value}).to_string());
    send(rt, req)?;
    if key == "log-level"
        && let Some(stream) = &rt.logs
        && let Some(level) = value.as_str()
    {
        stream.set_level(level);
    }
    // 没有加载嗅探器时内核可能返回成功但忽略开启请求，避免把它记进运行方案。
    if key == "sniffing" && value == true {
        let config: Value =
            serde_json::from_reader(send(rt, rt.client.get(format!("{}/configs", rt.base)))?)
                .map_err(|_| "无法同步内核状态")?;
        if config["sniffing"] != true {
            return Err("内核未启用嗅探，请检查订阅中的 sniffer.sniff 配置".into());
        }
    }
    Ok(())
}

/// 只变更可热更新的单个字段时保留当前进程、策略组决策和现有连接。
fn update_single(active: &mut Active, next: &Plan) -> Result<bool> {
    let old = &active.plan;
    if old.id != next.id
        || old.ports != next.ports
        || old.bindings != next.bindings
        || old.debug != next.debug
    {
        return Ok(false);
    }
    if old.tun != next.tun {
        // Windows 服务与 Linux 临时能力都与实例绑定，关闭时也要回到普通进程。
        #[cfg(any(windows, target_os = "linux"))]
        {
            return Ok(false);
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let Engine::Local(rt) = &mut active.core;
            if old.data != next.data || old.choices != next.choices {
                return Ok(false);
            }
            if let Err(message) = switch_tun(rt, next.tun) {
                // 网络请求可能超时，主动恢复原状态，不把失败写成成功。
                if rt.tun_armed {
                    let _ = switch_tun(rt, old.tun);
                }
                return Err(message);
            }
            return Ok(true);
        }
    }
    if old.choices != next.choices {
        if old.data != next.data {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (old.choices.as_object(), next.choices.as_object()) else {
            return Ok(false);
        };
        if a.keys().any(|key| !b.contains_key(key)) {
            return Ok(false);
        }
        let mut diff = b.iter().filter(|(k, v)| a.get(*k) != Some(*v));
        let Some((group, choice)) = diff.next() else {
            return Ok(false);
        };
        if diff.next().is_some() {
            return Ok(false);
        }
        // 没有策略组的规则订阅不能通过 GLOBAL 选点影响原规则。
        if group != "GLOBAL"
            && !next.data["proxy-groups"]
                .as_array()
                .is_some_and(|list| list.iter().any(|g| g["name"] == group.as_str()))
        {
            return Ok(false);
        }
        match &active.core {
            Engine::Local(rt) => select(rt, group, choice)?,
            #[cfg(windows)]
            Engine::Service(ch) => {
                ch.call(&Request::Choose {
                    group: group.clone(),
                    name: choice.as_str().ok_or("无法读取代理组")?.to_owned(),
                })?;
            }
        }
        return Ok(true);
    }
    for key in [
        "mode",
        "log-level",
        "tcp-concurrent",
        "find-process-mode",
        "sniffing",
    ] {
        let mut changed = old.data.clone();
        let value = if key == "sniffing" {
            let v = &next.data["sniffer"]["enable"];
            if !v.is_boolean()
                || changed["sniffer"]["enable"] == *v
                || (!changed["sniffer"].is_null() && !changed["sniffer"].is_object())
            {
                continue;
            }
            changed["sniffer"]["enable"] = v.clone();
            v
        } else {
            let v = &next.data[key];
            if changed[key] == *v || !hot_value(key, v) {
                continue;
            }
            changed[key] = v.clone();
            v
        };
        if changed != next.data {
            return Ok(false);
        }
        active.core.patch(key, value)?;
        if key == "log-level" {
            // 用户的显式修改优先，停止录制时不能再覆盖这次选择。
            active.release_override();
        }
        return Ok(true);
    }
    Ok(false)
}

/// 内核异常退出后恢复此前代理。采集线程不能在自己的线程内销毁 Monitor。
fn exited(state: &mut State) -> bool {
    if !state.active.as_mut().is_some_and(|a| match &mut a.core {
        Engine::Local(rt) => matches!(rt.process.0.try_wait(), Ok(Some(_))),
        #[cfg(windows)]
        Engine::Service(ch) => ch.closed(),
    }) {
        return false;
    }
    state.error = Some(
        state
            .system
            .restore()
            .err()
            .unwrap_or_else(|| "代理内核已退出".into()),
    );
    true
}

/// 采集线程不等待管理锁，防止停机等待采集退出时相互阻塞。
pub(super) fn check_background(missing: bool) {
    if let Ok(mut state) = STATE.try_lock() {
        if missing && exited(&mut state) {
            return;
        }
        // 复用采样线程检查浮窗失联和上次恢复失败，不为每次录制另起常驻线程。
        if let Some(active) = &mut state.active {
            active.expire_recording();
        }
    }
}

/// 管理线程负责最终释放采集线程和本次内核。
fn check(state: &mut State) {
    if exited(state) {
        state.active = None;
        crate::journal::client(
            "error",
            "代理内核意外退出",
            "The proxy core exited unexpectedly",
        );
    }
}

/// 单独切换系统代理无需重启内核。未连接时由设置文件保存下次启动偏好。
pub fn system_proxy(enabled: bool, adopt: bool) -> Result<()> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    if enabled {
        let Some(active) = &state.active else {
            return Ok(());
        };
        let port = active.plan.bindings.local_port(&active.plan.ports)?;
        platform::allow_network_change()?;
        state.system.enable(port, true, adopt)?;
    } else {
        state.system.restore()?;
    }
    if let Some(active) = &mut state.active {
        active.plan.system_proxy = enabled;
    }
    state.error = None;
    Ok(())
}

/// 按顺序校验候选配置、开启本地端口与 TUN、最后切换系统代理。失败恢复原转发实例和偏好。
pub fn set(new: Result<Plan>, force: bool) -> Result<()> {
    replace(new, force, false, false)
}

/// 用户确认自动处理后，允许认领已经指向本端口的系统代理。
pub fn set_adopt(new: Result<Plan>, force: bool, adopt: bool) -> Result<()> {
    replace(new, force, false, adopt)
}

/// 使用内核重启 API 时也要复用验证、端口接管和失败回退流程。
pub(super) fn replace(new: Result<Plan>, force: bool, restart: bool, adopt: bool) -> Result<()> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    let result =
        (|| {
            let plan = new?;
            let initial = state.active.is_none();
            plan.bindings.check()?;
            if !plan.has_inbound() {
                // 纯 TUN 配置没有其他入口。关闭最后一个入口时同步断开，不能让用户卡在开启状态。
                if state.active.as_ref().is_some_and(|a| {
                    a.plan.id == plan.id && a.plan.tun && a.plan.ports == plan.ports
                }) {
                    state.system.restore()?;
                    state.active = None;
                    return Ok(());
                }
                return Err("请先在设置中选择混合端口".into());
            }
            if plan.tun {
                #[cfg(windows)]
                platform::windows::service::require_ready()?;
                #[cfg(not(windows))]
                platform::check_tun()?;
            }
            if !force && let Some(active) = state.active.as_mut() {
                if active.plan == plan {
                    return Ok(());
                }
                if update_single(active, &plan)? {
                    active.plan = plan;
                    return Ok(());
                }
            }
            let owned = state.system.active()?;
            let port = automatic_port(&plan, (initial && plan.system_proxy) || owned)?;
            if port.is_some() || owned {
                platform::allow_network_change()?;
            }
            let staged = prepare(&plan)?;
            if restart {
                let active = state.active.as_mut().ok_or("内核未启动")?;
                match &mut active.core {
                    Engine::Local(rt) => tools::restart(rt)?,
                    #[cfg(windows)]
                    Engine::Service(ch) => {
                        ch.call(&Request::Restart)?;
                    }
                }
            }
            let old = state.active.take().map(|active| active.plan);
            let activated = start(plan, staged).and_then(|active| {
                state
                    .system
                    .publish(port, initial, adopt, || active.publish())
            });
            match activated {
                Ok(active) => state.active = Some(active),
                Err(error) => {
                    if let Some(old) = old {
                        state.active = prepare(&old)
                            .and_then(|rt| start(old, rt))
                            .and_then(Active::publish)
                            .ok();
                    }
                    if state.active.is_none() {
                        state.system.restore()?;
                    }
                    return Err(error);
                }
            }
            Ok(())
        })();
    // 等待用户决定是否安装服务时，原转发实例仍可继续使用。
    state.error = result
        .as_ref()
        .err()
        .filter(|e| e.as_str() != "TUN 系统服务尚未就绪")
        .cloned();
    result
}

/// 返回实际监听状态，与持久化偏好分离，不因旧版保存过的电源值而自动接管网络。
pub fn status() -> Value {
    let Ok(mut state) = STATE.lock() else {
        return Value::Null;
    };
    check(&mut state);
    json!({"ports":state.active.as_ref().map(|a|&a.plan.ports),"error":state.error})
}
/// 持有会话锁直到清除完成，避免重启或停机与采样基线切换交错。
pub fn clear_traffic(local: &Path) -> Result<()> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    match state.active.as_ref() {
        Some(active) => active.monitor.clear(),
        None => traffic::clear(local),
    }
}

/// 系统代理恢复完成再释放监听。退出和断开复用相同逻辑，TUN 在释放进程前关闭。
pub fn stop() -> Result<()> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    state.system.restore()?;
    state.active = None;
    state.error = None;
    Ok(())
}

/// 窗口退出时即使系统设置恢复失败，也不能留下占用端口或路由的子进程。
pub(super) fn shutdown() {
    if stop().is_err() {
        let mut state = STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = state.system.restore();
        state.active = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tun_confirmation_requires_exact_core_response() {
        let yes = json!({"tun":{"enable":true}});
        let no = json!({"tun":{"enable":false}});
        assert!(confirm_tun(&yes, true, || unreachable!()).is_ok());
        assert!(confirm_tun(&no, false, || unreachable!()).is_ok());
        assert_eq!(confirm_tun(&no, true, || "denied").unwrap_err(), "denied");
        assert!(confirm_tun(&yes, false, || "fail").is_err());
        assert!(confirm_tun(&json!({}), false, || "fail").is_err());
    }

    #[test]
    fn only_usable_http_ports_for_system_proxy() {
        assert_eq!(
            system_port(&json!({"mixed-port":8123,"port":8124})).unwrap(),
            8123
        );
        assert_eq!(system_port(&json!({"port":8124})).unwrap(), 8124);
        assert!(system_port(&json!({"socks-port":8125})).is_err());
    }

    /// 自动连接偏好不应拦住纯 TUN、纯 SOCKS、独立监听器或隧道，也不能凭空添加入站。
    #[test]
    fn automatic_proxy_skips_non_http_inbounds() {
        for data in [
            json!({"tun":{"enable":true}}),
            json!({"socks-port":8182}),
            json!({"listeners":[{"type":"http","listen":"127.0.0.1","port":8183}]}),
            json!({"tunnels":["tcp,127.0.0.1:8184,127.0.0.1:8185"]}),
        ] {
            let plan = build_plan(uuid::Uuid::nil(), data, Value::Null, Path::new(".")).unwrap();
            assert_eq!(automatic_port(&plan, true).unwrap(), None);
            assert!(plan.bindings.local_port(&plan.ports).is_err());
        }
    }

    /// 单独的 SOCKS 端口、监听器或隧道同样能在 TUN 关闭后维持转发。
    #[test]
    fn tun_stop_hint_accounts_for_every_remaining_inbound() {
        for mut data in [
            json!({"port":8181}),
            json!({"mixed-port":8182}),
            json!({"socks-port":8183}),
            json!({"listeners":[{"type":"http","listen":"127.0.0.1","port":8184}]}),
            json!({"tunnels":["tcp,127.0.0.1:8185,127.0.0.1:8186"]}),
        ] {
            data["tun"] = json!({"enable":true});
            let plan = build_plan(uuid::Uuid::nil(), data, Value::Null, Path::new(".")).unwrap();
            assert!(plan.has_non_tun_inbound());
        }
    }

    /// 纯 TUN 允许不配置 HTTP 端口，候选配置保留路由设置但不接管网络。
    #[test]
    fn tun_only_is_staged_disabled_and_local_setting_wins() {
        let raw = b"tun: {enable: true, auto-route: false, mtu: 1470, stack: mixed}";
        let p = plan(uuid::Uuid::nil(), raw, Value::Null, Path::new(".")).unwrap();
        assert!(p.tun);
        assert!(!p.has_non_tun_inbound());
        assert_eq!(p.ports, json!({}));
        assert_eq!(p.data["tun"]["enable"], false);
        assert_eq!(p.data["tun"]["auto-route"], false);
        assert_eq!(p.data["tun"]["mtu"], 1470);
        let off = plan(
            uuid::Uuid::nil(),
            raw,
            json!({"local":{"tun":false,"port":8130}}),
            Path::new("."),
        )
        .unwrap();
        assert!(!off.tun);
    }

    #[test]
    fn loopback_only_and_no_tun() {
        let src=b"port: 7890\nsocks-port: 7891\ntun: {enable: true}\nallow-lan: true\nlisteners: [{}]\nexternal-controller: '0.0.0.0:9000'\ndns: {listen: '0.0.0.0:53'}\n";
        let p = plan(
            uuid::Uuid::nil(),
            src,
            json!({"local":{"mode":"直连","port":19880}}),
            Path::new("."),
        )
        .unwrap();
        assert_eq!(p.data["mode"], "direct");
        assert_eq!(p.data["tun"]["enable"], false);
        assert_eq!(p.data["dns"]["listen"], "");
        assert_eq!(p.data["allow-lan"], false);
        assert!(p.data.get("external-controller").is_none());
        assert!(p.data.get("listeners").is_none());
        assert_eq!(
            p.ports,
            json!({"mixed-port":19880,"port":7890,"socks-port":7891})
        );
        assert_eq!(
            plan(uuid::Uuid::nil(), src, Value::Null, Path::new("."))
                .unwrap()
                .ports,
            json!({"port":7890,"socks-port":7891})
        );
        assert!(
            plan(
                uuid::Uuid::nil(),
                b"mixed-port: 65536",
                Value::Null,
                Path::new(".")
            )
            .is_err()
        );
    }

    /// 按路径覆盖一个叶子字段。订阅刷新、同值锁定、显式关闭和恢复跟随分别验证。
    #[test]
    fn only_explicit_fields_override_cloud() {
        let src=b"port: 8000\nmixed-port: 0\nmode: rule\nipv6: true\nkeep-alive-idle: 17\nfind-process-mode: off\ntun: {enable: true, mtu: 1500, stack: system, auto-route: true}\ndns: {nameserver: [1.1.1.1], fallback: [9.9.9.9]}\nprofile: {store-selected: true}\nx-extension: {preserve: yes}\nrules: ['DOMAIN,one,DIRECT', 'MATCH,REJECT']";
        let cloud = merge(src, &Value::Null).unwrap();
        let same = merge(
            src,
            &json!({"sorts":{"group":"name"},"choices":{"全部节点":"node"}}),
        )
        .unwrap();
        assert_eq!(cloud, same);
        let mut expected = cloud.clone();
        expected["tun"]["mtu"] = json!(1400);
        let local = json!({"local":{"mtu":1400}});
        assert_eq!(merge(src, &local).unwrap(), expected);
        let new = b"mode: direct\ntun: {enable: false, mtu: 1470, stack: mixed, auto-route: false}";
        let refreshed = merge(new, &local).unwrap();
        assert_eq!(
            refreshed["tun"],
            json!({"enable":false,"mtu":1400,"stack":"mixed","auto-route":false})
        );
        assert_eq!(refreshed["mode"], "direct");
        assert_eq!(merge(new, &Value::Null).unwrap()["tun"]["mtu"], 1470);
        let values = merge(
            src,
            &json!({"local":{"ipv6":false,"tun":false,"port":0,"stack":"gVisor"}}),
        )
        .unwrap();
        assert_eq!(values["ipv6"], false);
        assert_eq!(values["mixed-port"], 0);
        assert_eq!(values["tun"]["enable"], false);
        assert_eq!(values["tun"]["stack"], "gVisor");
        let p = plan(uuid::Uuid::nil(), src, local, Path::new(".")).unwrap();
        for key in [
            "rules",
            "profile",
            "x-extension",
            "find-process-mode",
            "dns",
            "keep-alive-idle",
            "mode",
            "ipv6",
        ] {
            assert_eq!(p.data[key], cloud[key], "{key}");
        }
        assert_eq!(p.data["tun"]["stack"], "system");
        assert_eq!(p.data["tun"]["mtu"], 1400);
        assert_eq!(p.data["tun"]["enable"], false);
    }

    /// 控制器中的自动选择只读返回，端口和认证以外的网络信息不传入 WebView。
    #[test]
    fn snapshots_project_actual_selections_only() {
        let config = json!({"mode":"Global","ipv6":false,"mixed-port":18555,"port":0,"authentication":["private"]});
        let proxies = json!({"proxies":{
            "auto":{"type":"URLTest","all":["X","Y"],"now":"Y","fixed":"X","history":[123]},
            "backup":{"type":"Fallback","all":["X","Y"],"now":"Y","fixed":""},
            "X":{"server":"private"}
        }});
        let live = projection(uuid::Uuid::nil(), &config, &proxies).unwrap();
        assert_eq!(live["mode"], "全局");
        assert_eq!(live["ports"], json!({"mixed-port":18555}));
        assert_eq!(live["groups"]["auto"]["now"], "Y");
        assert_eq!(live["groups"]["auto"]["fixed"], "X");
        assert!(live["groups"]["backup"].get("fixed").is_none());
        assert!(live["groups"]["auto"].get("history").is_none());
        assert!(live["groups"].get("X").is_none());
        assert!(!live.to_string().contains("private"));
    }
}
