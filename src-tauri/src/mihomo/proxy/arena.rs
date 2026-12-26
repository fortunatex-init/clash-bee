//! 竞技场只用一次性内核。即使在线也不调用转发实例的测速、选择、重载或断连接口。
use super::{
    Result, Runtime,
    bindings::confirm_ports,
    send,
    service_check::{self, Site},
};
use crate::mihomo::{launch_probe, storage::RuleCache};
use serde_json::{Value, json};
use std::{collections::HashSet, net::TcpListener, path::Path, sync::Mutex, thread};
use uuid::Uuid;

const STALE: &str = "节点已变更，请重新选择";
const UNAVAILABLE: &str = "无法在隔离内核中加载此节点";
const STOPPED: &str = "已停止测试";
/// 与转发实例和普通测速完全分开，停止时只回收该任务自己的临时内核。
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// 只在回环端口校验成功后接管进程，允许停止命令立即中断等待中的 HTTP 请求。
struct Active {
    run: Uuid,
    core: Option<Runtime>,
}

/// 一次请求负责一个节点。切换订阅、取消和新测试都会令旧任务失效。
pub(crate) struct Job {
    run: Uuid,
    /// 仅来自系统路由表，不接受前端或订阅指定的出口。
    interface: String,
}

/// 迟到的停止命令不得影响下一轮。
pub(crate) fn stop(run: Uuid) {
    if let Ok(mut active) = ACTIVE.lock() {
        let stopped = active.take_if(|job| job.run == run);
        drop(active);
        drop(stopped);
    }
}

/// 应用退出时同步回收仍在测量的进程，不等待网络请求自然超时。
pub(crate) fn shutdown() {
    let active = ACTIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    drop(active);
}

impl Drop for Job {
    fn drop(&mut self) {
        stop(self.run);
    }
}

impl Job {
    /// 仅用户主动开始时注册，禁止隔离测试环境访问用户配置的任意目标。
    pub(crate) fn begin(run: Uuid) -> Result<Self> {
        if crate::platform::allow_network_change().is_err() {
            return Err("隔离测试仅允许回环地址".into());
        }
        Self::register(run, crate::platform::interface::physical())
    }

    /// 替换任务时在锁外释放旧进程，防止阻塞其他任务的取消检查。
    fn register(run: Uuid, interface: Option<String>) -> Result<Self> {
        let interface = interface
            .filter(|name| !name.trim().is_empty())
            .ok_or("未找到可用的物理出口网卡，已跳过测试")?;
        let previous = ACTIVE
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .replace(Active { run, core: None });
        drop(previous);
        Ok(Self { run, interface })
    }

    /// 每个请求派发前都检查，停止后不再派发下一轮。
    fn check(&self) -> Result<()> {
        if ACTIVE
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .as_ref()
            .is_some_and(|job| job.run == self.run)
        {
            Ok(())
        } else {
            Err(STOPPED.into())
        }
    }

    /// 加载本地增强后的定义。临时内核随任务释放，不占用转发锁或写入测速历史。
    pub(crate) fn test(
        &self,
        local: &Path,
        id: Uuid,
        data: &Value,
        node: (&str, Option<&str>),
        sites: &[String],
        saved: &[Site],
    ) -> Result<Value> {
        let urls = targets(sites, saved)?;
        self.check()?;
        let rt = launch_probe()?;
        let home = rt.home.as_ref().ok_or(UNAVAILABLE)?.path();
        let mut config = isolated(data, node, home, || RuleCache::open(local, id, data))?;
        bind_egress(&mut config, &self.interface)?;
        let (port, password) = prepare(&rt, config, node.0)?;
        {
            // 如果初始化期间已被取消，直接释放临时内核，绝不覆盖刚开始的新任务。
            let mut active = ACTIVE.lock().map_err(|_| UNAVAILABLE)?;
            let current = active
                .as_mut()
                .filter(|job| job.run == self.run)
                .ok_or(STOPPED)?;
            current.core = Some(rt);
        }
        self.measure(&urls, port, &password)
    }

    /// 每个站点独立连接三次，复用首页的首次响应、超时和 HTTP 状态语义。
    fn measure(&self, urls: &[reqwest::Url], port: u16, password: &str) -> Result<Value> {
        let mut results = Vec::with_capacity(urls.len());
        // 与首页一样同时最多测三个站点，按界面提交的顺序返回。
        for chunk in urls.chunks(3) {
            self.check()?;
            thread::scope(|scope| -> Result<()> {
                let jobs = chunk
                    .iter()
                    .map(|url| {
                        scope.spawn(move || -> Result<Value> {
                            let mut rounds = Vec::with_capacity(3);
                            for _ in 0..3 {
                                self.check()?;
                                let client = service_check::build_client(port, Some(password))?;
                                rounds.push(service_check::measure(client.get(url.clone())));
                            }
                            Ok(Value::Array(rounds))
                        })
                    })
                    .collect::<Vec<_>>();
                for job in jobs {
                    results.push(job.join().map_err(|_| UNAVAILABLE)??);
                }
                Ok(())
            })?;
        }
        self.check()?;
        Ok(Value::Array(results))
    }
}

/// 不接受前端指定 URL，删除的服务或重复 ID 令整批失效。
fn targets(sites: &[String], saved: &[Site]) -> Result<Vec<reqwest::Url>> {
    if sites.is_empty()
        || sites.len() > saved.len()
        || sites.iter().collect::<HashSet<_>>().len() != sites.len()
    {
        return Err("检测服务不存在".into());
    }
    sites
        .iter()
        .map(|id| {
            let site = saved
                .iter()
                .find(|row| row.id == *id)
                .ok_or("检测服务不存在")?;
            service_check::checked_url(&site.url)
        })
        .collect()
}

/// 从空配置构建单出口。集合只使用已验证来源的本机副本，不重新下载或启动健康检查。
fn isolated(
    data: &Value,
    (name, provider): (&str, Option<&str>),
    home: &Path,
    cache: impl FnOnce() -> Option<RuleCache>,
) -> Result<Value> {
    if name.is_empty()
        || matches!(
            name,
            "GLOBAL" | "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "PASS-RULE" | "COMPATIBLE"
        )
    {
        return Err(STALE.into());
    }
    let group = format!("bee-{}", Uuid::new_v4().simple());
    let mut config = json!({
        "allow-lan":false,"bind-address":"127.0.0.1","log-level":"silent",
        "tun":{"enable":false},"profile":{"store-selected":false,"store-fake-ip":false},
        "mode":"rule","rules":[format!("MATCH,{group}")],
        "proxy-groups":[{"name":group,"type":"select"}]
    });
    if let Some(key) = provider {
        let source = &data["proxy-providers"][key];
        let mut copy = json!({});
        for field in [
            "filter",
            "exclude-filter",
            "exclude-type",
            "override",
            "dialer-proxy",
        ] {
            if let Some(value) = source.get(field) {
                copy[field] = value.clone();
            }
        }
        if source["type"] == "inline" {
            copy["type"] = json!("inline");
            copy["payload"] = source["payload"].clone();
        } else {
            let content = cache()
                .and_then(|c| c.read(source))
                .ok_or("无法读取代理集合缓存")?;
            std::fs::write(home.join("arena.yaml"), content).map_err(|_| UNAVAILABLE)?;
            copy["type"] = json!("file");
            copy["path"] = json!("./arena.yaml");
        }
        config["proxy-providers"] = json!({"selected":copy});
        config["proxy-groups"][0]["use"] = json!(["selected"]);
        config["proxy-groups"][0]["filter"] = json!(format!("^{}$", regex::escape(name)));
    } else {
        // 静态链式节点只补入它显式引用的前置节点，无法解析时不退回直连。
        let proxies = data["proxies"].as_array().ok_or(STALE)?;
        let mut definitions = Vec::new();
        let mut seen = HashSet::new();
        let mut next = name;
        loop {
            let entry = proxies.iter().find(|p| p["name"] == next).ok_or(STALE)?;
            if !seen.insert(next) {
                return Err(UNAVAILABLE.into());
            }
            definitions.push(entry);
            match entry["dialer-proxy"].as_str() {
                Some(other) if !other.is_empty() && other != "DIRECT" => next = other,
                _ => break,
            }
        }
        config["proxies"] = json!(definitions);
        config["proxy-groups"][0]["proxies"] = json!([name]);
    }
    Ok(config)
}

/// 只改临时内核的出站。节点局部设置优先于全局值，链式代理每一跳及集合的覆盖项须同步绑定。
fn bind_egress(config: &mut Value, interface: &str) -> Result<()> {
    config["interface-name"] = json!(interface);
    if let Some(nodes) = config.get_mut("proxies").and_then(Value::as_array_mut) {
        for node in nodes {
            node["interface-name"] = json!(interface);
        }
    }
    if let Some(providers) = config.get_mut("proxy-providers") {
        let overrides = &mut providers["selected"]["override"];
        if !overrides.is_null() && !overrides.is_object() {
            return Err(UNAVAILABLE.into());
        }
        overrides["interface-name"] = json!(interface);
    }
    Ok(())
}

/// 只向本次创建的回环控制器装载配置，校验唯一成员、实际出口及端口所属进程后才允许发出请求。
fn prepare(rt: &Runtime, mut config: Value, name: &str) -> Result<(u16, String)> {
    let socket = TcpListener::bind("127.0.0.1:0").map_err(|_| UNAVAILABLE)?;
    let address = socket.local_addr().map_err(|_| UNAVAILABLE)?;
    let password = Uuid::new_v4().simple().to_string();
    config["authentication"] = json!([format!("bee:{password}")]);
    config["external-controller"] = json!(rt.controller);
    config["secret"] = json!(rt.secret);
    let group = config["proxy-groups"][0]["name"]
        .as_str()
        .ok_or(UNAVAILABLE)?;
    let request = rt
        .client
        .put(format!("{}/configs?force=true", rt.base))
        .body(json!({"payload":config.to_string()}).to_string());
    send(rt, request)?;
    // 在打开代理入口之前确认临时内核接受了指定出口，不能静默使用系统路由。
    let loaded: Value =
        serde_json::from_reader(send(rt, rt.client.get(format!("{}/configs", rt.base)))?)
            .map_err(|_| UNAVAILABLE)?;
    if loaded["interface-name"] != config["interface-name"] {
        return Err("临时内核未确认物理出口网卡，已跳过测试".into());
    }
    let response = send(rt, rt.client.get(format!("{}/proxies/{group}", rt.base)))?;
    let actual: Value = serde_json::from_reader(response).map_err(|_| UNAVAILABLE)?;
    if actual["now"] != name || actual["all"] != json!([name]) {
        return Err(STALE.into());
    }
    // 路径确认后才为临时内核开启端口，端口申请期间始终保留本机套接字。
    let activate = rt
        .client
        .patch(format!("{}/configs", rt.base))
        .body(json!({"port":address.port()}).to_string());
    drop(socket);
    send(rt, activate)?;
    let mut expected = crate::platform::sockets::Listeners::default();
    expected.tcp.insert(address);
    confirm_ports(&expected, || rt.process.listeners())?;
    Ok((address.port(), password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        time::Duration,
    };

    /// 不继承任何监听、控制器、授权或自动更新设置，也不能借节点名称指定内置动作。
    #[test]
    fn isolates_config_and_saved_sites() {
        let home = tempfile::tempdir().unwrap();
        let raw = json!({"proxies":[{"name":"A","dialer-proxy":"B"},{"name":"B"},{"name":"C"}],
            "mixed-port":7890,"tun":{"enable":true},"listeners":[{}],"external-controller":"*:9999",
            "secret":"old","rules":["MATCH,DIRECT"],"proxy-providers":{"p":{"type":"http"}}});
        let config = isolated(&raw, ("A", None), home.path(), || None).unwrap();
        assert_eq!(config["proxies"].as_array().unwrap().len(), 2);
        assert_eq!(config["tun"]["enable"], false);
        for field in [
            "listeners",
            "external-controller",
            "mixed-port",
            "secret",
            "proxy-providers",
        ] {
            assert!(config.get(field).is_none());
        }
        assert!(isolated(&raw, ("DIRECT", None), home.path(), || None).is_err());
        assert!(isolated(&raw, ("A", Some("p")), home.path(), || None).is_err());
        let sites = service_check::defaults();
        assert!(targets(&["https://example.test/".into()], &sites).is_err());
        assert!(targets(&["github".into(), "github".into()], &sites).is_err());
        assert_eq!(
            targets(&["github".into()], &sites).unwrap()[0].host_str(),
            Some("github.com")
        );
    }

    /// 不允许缺少出口时启动，静态链路和集合均覆盖订阅中原有的接口，保持原始配置不变。
    #[test]
    fn egress_is_required_and_only_affects_the_test_config() {
        assert!(Job::register(Uuid::new_v4(), None).is_err());
        assert!(Job::register(Uuid::new_v4(), Some("  ".into())).is_err());
        let home = tempfile::tempdir().unwrap();
        let raw = json!({"interface-name":"old",
            "proxies":[{"name":"a","dialer-proxy":"b","interface-name":"old"},{"name":"b"}],
            "proxy-providers":{"p":{"type":"inline","override":{"interface-name":"old","udp":true},
            "payload":[{"name":"c"}]}}});
        let mut chain = isolated(&raw, ("a", None), home.path(), || None).unwrap();
        bind_egress(&mut chain, "本地网络 2").unwrap();
        assert_eq!(chain["interface-name"], "本地网络 2");
        assert!(
            chain["proxies"]
                .as_array()
                .unwrap()
                .iter()
                .all(|node| node["interface-name"] == "本地网络 2")
        );
        let mut provider = isolated(&raw, ("c", Some("p")), home.path(), || None).unwrap();
        bind_egress(&mut provider, "en0").unwrap();
        assert_eq!(
            provider["proxy-providers"]["selected"]["override"],
            json!({"interface-name":"en0","udp":true})
        );
        assert_eq!(raw["proxies"][0]["interface-name"], "old");
        assert_eq!(
            raw["proxy-providers"]["p"]["override"]["interface-name"],
            "old"
        );
    }

    /// 使用真实随包内核和本机 HTTP 代理，目标端口不接收直连。验证三轮、集合筛选和旧取消命令。
    #[test]
    fn routes_only_through_the_temporary_proxy() {
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let name = "HK + [1]";
        let node = json!({"name":name,"type":"http","server":"127.0.0.1","port":proxy.local_addr().unwrap().port()});
        let site = Site {
            id: "local".into(),
            name: "local".into(),
            url: format!("http://{}/probe", target.local_addr().unwrap()),
        };
        let home = tempfile::tempdir().unwrap();
        let stalled = proxy.try_clone().unwrap();
        let worker = thread::spawn(move || {
            for _ in 0..9 {
                let (mut socket, _) = proxy.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                // Mihomo 的 HTTP 出站先建立 CONNECT 隧道，随后才发送服务检测的 GET。
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).unwrap();
                    head.push(byte[0]);
                }
                assert!(head.starts_with(b"CONNECT 127.0.0.1:"));
                socket
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .unwrap();
                head.clear();
                while !head.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).unwrap();
                    head.push(byte[0]);
                }
                assert!(head.starts_with(b"GET /probe "));
                socket
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .unwrap();
            }
        });
        // HTTP 集合只读取已发布的缓存，测试地址没有提供下载服务。
        let data = json!({"proxies":[node],"proxy-providers":{
            "p":{"type":"inline","payload":[{"name":"other","type":"direct"},node]},
            "cached":{"type":"http","url":site.url,"path":"./cached.yaml"}
        }});
        let cache = crate::mihomo::storage::test_rule_cache(home.path(), Uuid::nil(), &data);
        std::fs::write(
            cache.join("cached.yaml"),
            json!({"proxies":[node]}).to_string(),
        )
        .unwrap();
        for provider in [None, Some("p"), Some("cached")] {
            let job = Job::register(Uuid::new_v4(), Some(crate::platform::interface::loopback()))
                .unwrap();
            stop(Uuid::new_v4());
            let result = job
                .test(
                    home.path(),
                    Uuid::nil(),
                    &data,
                    (name, provider),
                    &["local".into()],
                    std::slice::from_ref(&site),
                )
                .unwrap();
            let rounds = result[0].as_array().unwrap();
            assert_eq!(rounds.len(), 3);
            assert!(rounds.iter().all(|sample| sample["status"] == 204));
        }
        worker.join().unwrap();
        // 第十个请求故意不回复。在 CONNECT 等待期间取消，应立即关闭连接并跳过后两轮。
        let run = Uuid::new_v4();
        let job = Job::register(run, Some(crate::platform::interface::loopback())).unwrap();
        let cancel = thread::spawn(move || {
            let (mut socket, _) = stalled.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stop(run);
            match socket.read(&mut byte) {
                Ok(0) => (),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
                other => panic!("取消后临时代理仍保持连接：{other:?}"),
            }
        });
        let result = job.test(
            home.path(),
            Uuid::nil(),
            &data,
            (name, None),
            &["local".into()],
            &[site],
        );
        assert_eq!(result.unwrap_err(), STOPPED);
        cancel.join().unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
