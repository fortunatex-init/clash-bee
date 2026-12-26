//! 按照订阅和本地字段合成的入站设置。候选内核不占用真实监听端口，切换成功后再启用。
use super::*;
use platform::sockets::Listeners;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};

const BAD: &str = "监听地址、类型或端口无效";

/// 将会开启套接字的配置暂存到控制器校验阶段之外。所有权不包括外部控制器或系统时钟。
#[derive(Clone, PartialEq, Default)]
pub(super) struct Bindings {
    lan: bool,
    address: Option<String>,
    dns: Option<String>,
    listeners: Vec<Value>,
    tunnels: Vec<Value>,
}

/// DNS 和隧道支持省略主机名。诊断不触发外部解析，仍保留端口供定位。
fn listen_address(raw: &str, resolve: bool) -> Result<(Option<IpAddr>, u16)> {
    let (host, port) = raw.rsplit_once(':').ok_or(BAD)?;
    let port: u16 = port.parse().map_err(|_| BAD)?;
    Ok((listen_host(host, resolve)?, port))
}

/// 仅实际启动时解析命名地址，优先使用 IPv4。诊断时未知地址不能替换为回环地址。
fn listen_host(host: &str, resolve: bool) -> Result<Option<IpAddr>> {
    let host = host.trim_matches(['[', ']']);
    match host {
        "*" | "" => Ok(Some(Ipv4Addr::UNSPECIFIED.into())),
        "localhost" => Ok(Some(Ipv4Addr::LOCALHOST.into())),
        _ if !resolve => Ok(host.parse().ok()),
        _ => (host, 0)
            .to_socket_addrs()
            .map_err(|_| BAD)?
            .min_by_key(SocketAddr::is_ipv6)
            .map(|a| Some(a.ip()))
            .ok_or_else(|| BAD.into()),
    }
}

/// 只尝试本机绑定后立即释放，TCP 不调用 listen，UDP 不收发数据。
/// 权限不足、网卡不存在等情况不能直接归因为端口冲突。
fn available(addr: SocketAddr, stream: bool, datagram: bool) -> std::io::Result<()> {
    use tokio::net::TcpSocket;
    if stream {
        let socket = if addr.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        socket.bind(addr)?;
    }
    if datagram {
        UdpSocket::bind(addr)?;
    }
    Ok(())
}

/// 兼容隧道简写 tcp/udp 和完整的协议列表，监听器和顶层隧道按同一规则验证。
fn tunnel_protocols(network: &Value) -> (bool, bool) {
    let uses = |protocol: &str| {
        let entries = network
            .as_array()
            .map_or_else(|| std::slice::from_ref(network), Vec::as_slice);
        entries.iter().filter_map(Value::as_str).any(|value| {
            value
                .split('/')
                .any(|p| p.trim().eq_ignore_ascii_case(protocol))
        })
    };
    (network.is_null() || uses("tcp"), uses("udp"))
}

/// 提交配置后等待本次进程真正持有全部预期端点。端口被别的程序抢占时不能继续接管代理。
pub(super) fn confirm_ports(
    expected: &Listeners,
    read: impl Fn() -> std::io::Result<Listeners>,
) -> Result<()> {
    if expected.tcp.is_empty() && expected.udp.is_empty() {
        return Ok(());
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(actual) = read()
            && expected.tcp.iter().all(|addr| actual.owns(*addr, true))
            && expected.udp.iter().all(|addr| actual.owns(*addr, false))
        {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err("内核未能开启本机代理端口".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Bindings {
    /// 普通转发与服务端均重新校验。禁止额外的 tun 入站绕过服务和 TUN 开关。
    pub(super) fn read(data: &Value) -> Result<Self> {
        let entries = |field: &str| -> Result<Vec<Value>> {
            match &data[field] {
                Value::Null => Ok(vec![]),
                Value::Array(values) => Ok(values.clone()),
                _ => Err(BAD.into()),
            }
        };
        let listeners = entries("listeners")?;
        if listeners.iter().any(|entry| {
            entry["type"]
                .as_str()
                .is_some_and(|ty| ty.trim().eq_ignore_ascii_case("tun"))
        }) {
            return Err("请通过 TUN 模式管理虚拟网卡".into());
        }
        let lan = data["allow-lan"].as_bool().unwrap_or(false);
        let bindings = Self {
            lan,
            address: data["bind-address"].as_str().map(str::to_owned),
            dns: data["dns"]["listen"]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            listeners,
            tunnels: entries("tunnels")?,
        };
        if bindings.lan {
            bindings.host()?;
        }
        Ok(bindings)
    }

    /// 将原始接入参数加回已隔离的文档，避免预检时的保护值覆盖实际使用的配置。
    pub(super) fn restore(&self, mut data: Value) -> Value {
        data["allow-lan"] = json!(self.lan);
        if let Some(address) = &self.address {
            data["bind-address"] = json!(address);
        } else if let Some(root) = data.as_object_mut() {
            root.shift_remove("bind-address");
        }
        if let Some(listen) = &self.dns {
            data["dns"]["listen"] = json!(listen);
        }
        if !self.listeners.is_empty() {
            data["listeners"] = json!(self.listeners);
        }
        if !self.tunnels.is_empty() {
            data["tunnels"] = json!(self.tunnels);
        }
        data
    }

    /// 自定义入口可独立提供代理服务，不强制再开混合端口。
    pub(super) fn custom(&self) -> bool {
        !self.listeners.is_empty() || !self.tunnels.is_empty()
    }

    /// 单独声明地址但未启用局域网时，Mihomo 使用回环地址。
    fn host(&self) -> Result<IpAddr> {
        if !self.lan {
            return Ok(Ipv4Addr::LOCALHOST.into());
        }
        match self.address.as_deref().unwrap_or("*") {
            "*" | "" => Ok(Ipv4Addr::UNSPECIFIED.into()),
            "localhost" => Ok(Ipv4Addr::LOCALHOST.into()),
            raw => raw
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse()
                .map_err(|_| BAD.into()),
        }
    }

    /// 系统代理只使用 127.0.0.1，不能指向只在其他网卡上监听的地址。
    pub(super) fn local_port(&self, ports: &Value) -> Result<u16> {
        let ip = self.host()?;
        if !ip.is_unspecified() && ip != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            return Err("系统代理需要监听本机回环地址".into());
        }
        super::system_port(ports)
    }

    /// 隔离进程中所有监听地址、隧道目标均须显式指向回环。验收时不会创建任何真实网卡或外部监听。
    fn loopback_only(&self) -> bool {
        let local = |v: &str| v.parse::<SocketAddr>().is_ok_and(|a| a.ip().is_loopback());
        self.host().is_ok_and(|ip| ip.is_loopback())
            && self.dns.as_deref().is_none_or(local)
            && self.listeners.iter().all(|l| {
                l["listen"]
                    .as_str()
                    .and_then(|v| v.parse::<IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback())
            })
            && self.tunnels.iter().all(|t| {
                if let Some(value) = t.as_str() {
                    let mut parts = value.split(',').skip(1);
                    parts.next().is_some_and(local) && parts.next().is_some_and(local)
                } else {
                    t["address"].as_str().is_some_and(local)
                        && t["target"].as_str().is_some_and(local)
                }
            })
    }

    /// 仅在隔离测试时强制回环。NTP 不允许订阅改写操作系统时间。
    pub(super) fn check(&self) -> Result<()> {
        if !self.loopback_only() {
            platform::allow_network_change()?;
        }
        Ok(())
    }

    /// 预占与激活后回读共用同一批地址，避免只检查主 TCP 端口而遗漏 UDP、DNS 或其他入站。
    pub(super) fn check_ports(&self, ports: &Value, dns_enabled: bool) -> Result<Listeners> {
        self.check()?;
        let mut expected = Listeners::default();
        let mut tcp = Vec::new();
        let mut udp = Vec::new();
        self.visit_ports(ports, dns_enabled, true, |_, ip, n, stream, datagram| {
            let addr = SocketAddr::new(ip.ok_or(BAD)?, n);
            let busy = || format!("端口 {n} 已被占用，请在设置中更换端口");
            if stream {
                tcp.push(TcpListener::bind(addr).map_err(|_| busy())?);
                expected.tcp.insert(addr);
            }
            if datagram {
                udp.push(UdpSocket::bind(addr).map_err(|_| busy())?);
                expected.udp.insert(addr);
            }
            Ok(())
        })?;
        Ok(expected)
    }

    /// 离线逐项检查冲突。运行中只核对实际内核进程的监听表，不能把本程序占用误判为冲突。
    #[cfg(test)]
    fn diagnose(&self, ports: &Value, dns_enabled: bool, running: bool, pid: Option<u32>) -> Value {
        let actual = pid
            .filter(|_| running)
            .and_then(|id| platform::sockets::listeners(id).ok());
        self.diagnose_snapshot(ports, dns_enabled, running, actual)
    }

    /// 仅使用本次实例或其监管进程提供的监听快照，不把未知归属视为正常。
    pub(super) fn diagnose_snapshot(
        &self,
        ports: &Value,
        dns_enabled: bool,
        running: bool,
        actual: Option<Listeners>,
    ) -> Value {
        let mut rows = Vec::new();
        let mut seen = Listeners::default();
        let checked = self.visit_ports(ports, dns_enabled, false, |kind, ip, port, tcp, udp| {
            let state = match ip.map(|host| SocketAddr::new(host, port)) {
                None => "unknown",
                Some(addr) if running => match &actual {
                    Some(s) if (!tcp || s.owns(addr, true)) && (!udp || s.owns(addr, false)) => {
                        "ready"
                    }
                    Some(_) => "missing",
                    None => "unknown",
                },
                Some(addr)
                    if !addr.ip().is_loopback() && platform::allow_network_change().is_err() =>
                {
                    "unknown"
                }
                Some(addr) => {
                    let duplicate_tcp = tcp && !seen.tcp.insert(addr);
                    let duplicate_udp = udp && !seen.udp.insert(addr);
                    if duplicate_tcp || duplicate_udp {
                        "occupied"
                    } else {
                        match available(addr, tcp, udp) {
                            Ok(()) => "ready",
                            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => "occupied",
                            Err(_) => "unknown",
                        }
                    }
                }
            };
            rows.push(json!({"kind":kind,"port":port,"state":state}));
            Ok(())
        });
        if checked.is_err() {
            rows.push(json!({"kind":"listeners","port":0,"state":"unknown"}));
        }
        Value::Array(rows)
    }

    /// 启动预检和只读诊断使用相同的端口、协议与范围展开规则，禁用的端口不参与检查。
    fn visit_ports(
        &self,
        ports: &Value,
        dns_enabled: bool,
        resolve: bool,
        mut visit: impl FnMut(&str, Option<IpAddr>, u16, bool, bool) -> Result<()>,
    ) -> Result<()> {
        let mut reserve = |kind: &str, (ip, port): (Option<IpAddr>, u16), tcp: bool, udp: bool| {
            if !tcp && !udp {
                return Err(BAD.into());
            }
            if port == 0 {
                return Ok(());
            }
            visit(kind, ip, port, tcp, udp)
        };
        for key in ["mixed-port", "port", "socks-port"] {
            if let Some(port) = ports[key].as_u64() {
                reserve(key, (Some(self.host()?), port as u16), true, key != "port")?;
            }
        }
        if dns_enabled && let Some(addr) = &self.dns {
            reserve("dns", listen_address(addr, resolve)?, true, true)?;
        }
        for item in &self.listeners {
            let host = listen_host(item["listen"].as_str().unwrap_or(""), resolve)?;
            let ty = item["type"].as_str().unwrap_or("");
            let (stream, datagram) = match ty {
                "tuic" | "hysteria2" | "hysteria" => (false, true),
                "mieru"
                    if item["transport"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("udp")) =>
                {
                    (false, true)
                }
                "socks" | "mixed" | "shadowsocks" | "tproxy" | "redir" => {
                    (true, item["udp"] != false)
                }
                "tunnel" => tunnel_protocols(&item["network"]),
                _ => (true, false),
            };
            // 端口可为单个数字或逗号分隔的范围。逐个登记，任意一项失败均不能发布。
            let value = &item["port"];
            let ports = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            for range in ports.split(',').map(str::trim) {
                let (start, end) = range.split_once('-').unwrap_or((range, range));
                let start: u16 = start.trim().parse().map_err(|_| BAD)?;
                let end: u16 = end.trim().parse().map_err(|_| BAD)?;
                if start > end {
                    return Err(BAD.into());
                }
                for port in start..=end {
                    reserve("listeners", (host, port), stream, datagram)?;
                }
            }
        }
        for item in &self.tunnels {
            let (address, (tcp, udp)) = if let Some(text) = item.as_str() {
                let mut parts = text.split(',').map(str::trim);
                let protocols = tunnel_protocols(&json!(parts.next()));
                (parts.next(), protocols)
            } else {
                (item["address"].as_str(), tunnel_protocols(&item["network"]))
            };
            reserve(
                "tunnels",
                listen_address(address.ok_or(BAD)?, resolve)?,
                tcp,
                udp,
            )?;
        }
        Ok(())
    }

    /// 有额外入站或 DNS 监听时，要等旧实例退出后再一次性加载完整配置。
    pub(super) fn needs_reload(&self) -> bool {
        self.custom() || self.dns.is_some() || self.lan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows 的 TCP 与 UDP 排除范围可能不同。避开默认动态端口段，
    /// 按进程错开起点，跨段取样，避免连续命中同一段保留端口。
    #[cfg(windows)]
    fn bind_mixed_loopback() -> std::io::Result<(TcpListener, UdpSocket)> {
        use std::io::ErrorKind::{AddrInUse, PermissionDenied};

        let mut port = 16384 + (std::process::id() % 256) as u16;
        loop {
            let addr = (Ipv4Addr::LOCALHOST, port);
            // 两种协议都绑定成功才交给断言，失败时先释放已取得的 TCP 监听器。
            let pair =
                TcpListener::bind(addr).and_then(|tcp| UdpSocket::bind(addr).map(|udp| (tcp, udp)));
            match pair {
                Err(ref err)
                    if port < 49152 - 256 && matches!(err.kind(), AddrInUse | PermissionDenied) =>
                {
                    port += 256;
                }
                _ => return pair,
            }
        }
    }

    /// 混合端口必须由同一内核同时监听 TCP 和 UDP，不能只凭端口号或 TCP 判定正常。
    #[cfg(windows)]
    #[test]
    fn mixed_port_requires_both_protocols_for_the_core_pid() {
        let (tcp, udp) = bind_mixed_loopback().unwrap();
        let addr = tcp.local_addr().unwrap();
        let ports = json!({"mixed-port":addr.port()});
        let bindings = Bindings::default();
        let check = |pid| bindings.diagnose(&ports, false, true, pid);
        let pid = Some(std::process::id());
        assert_eq!(check(pid)[0]["state"], "ready");
        assert_eq!(check(Some(u32::MAX))[0]["state"], "missing");
        assert_eq!(check(None)[0]["state"], "unknown");
        drop(udp);
        assert_eq!(check(pid)[0]["state"], "missing");
    }

    /// 同一端口在未启动时是冲突，进程持有时是正常；服务未提供 PID 时不猜测状态。
    #[test]
    fn diagnosis_checks_ownership_instead_of_rebinding_live_ports() {
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        let ports = json!({"port":port, "mixed-port":0});
        let bindings = Bindings::default();
        let pid = Some(std::process::id());
        assert_eq!(
            bindings.diagnose(&ports, false, false, None),
            json!([{"kind":"port","port":port,"state":"occupied"}])
        );
        assert_eq!(
            bindings.diagnose(&ports, false, true, pid)[0]["state"],
            "ready"
        );
        assert_eq!(
            bindings.diagnose(&ports, false, true, None)[0]["state"],
            "unknown"
        );
        drop(tcp);
        assert_eq!(
            bindings.diagnose(&ports, false, true, pid)[0]["state"],
            "missing"
        );
        assert_eq!(
            bindings.diagnose(&ports, false, false, None)[0]["state"],
            "ready"
        );
    }

    /// 禁用 DNS 不诊断其监听端口，命名地址不作外部查询，隧道只返回本地端口。
    #[test]
    fn diagnosis_is_local_and_hides_addresses() {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let bindings = Bindings::read(&json!({
            "dns":{"listen":addr.to_string()},
            "listeners":[{"type":"http","listen":"private.invalid","port":"6010-6011"}],
            "tunnels":[format!("udp,{addr},127.0.0.1:8090")]
        }))
        .unwrap();
        let rows = bindings.diagnose(&json!({}), false, false, None);
        assert_eq!(
            rows,
            json!([
                {"kind":"listeners","port":6010,"state":"unknown"},
                {"kind":"listeners","port":6011,"state":"unknown"},
                {"kind":"tunnels","port":addr.port(),"state":"occupied"}
            ])
        );
        assert_eq!(
            bindings.diagnose(&json!({}), true, false, None)[0],
            json!({"kind":"dns","port":addr.port(),"state":"occupied"})
        );
    }

    #[test]
    fn cloud_exposure_only_after_validation() {
        let mut data = json!({"allow-lan":true,"bind-address":"0.0.0.0","ntp":{"write-to-system":true},"dns":{"listen":"0.0.0.0:53"},"listeners":[{"name":"web","type":"http","port":8000}],"tunnels":["tcp,127.0.0.1:8001,127.0.0.1:9001"]});
        let bindings = Bindings::read(&data).unwrap();
        isolate(&mut data).unwrap();
        assert_eq!(data["dns"]["listen"], "");
        assert_eq!(data["allow-lan"], false);
        assert!(data.get("listeners").is_none());
        assert!(bindings.check().is_err());
        let restored = bindings.restore(data);
        assert_eq!(restored["ntp"]["write-to-system"], false);
        assert_eq!(restored["dns"]["listen"], "0.0.0.0:53");
        assert_eq!(restored["listeners"][0]["port"], 8000);
        assert_eq!(restored["allow-lan"], true);
        assert_eq!(restored["tunnels"].as_array().unwrap().len(), 1);
    }
    /// 仅在系统分配的回环端口模拟冲突，不尝试连接已运行的其他应用。
    #[test]
    fn preflight_checks_dns_custom_listener_and_tunnel_conflicts() {
        let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let socket = held.local_addr().unwrap();
        let port = socket.port();
        for data in [
            json!({"dns":{"listen":socket.to_string()}}),
            json!({"listeners":[{"type":"http","listen":"127.0.0.1","port":port}]}),
            json!({"tunnels":[format!("tcp,{socket},127.0.0.1:8080")]}),
            json!({"tunnels":[{"network":["tcp"],"address":socket.to_string(),"target":"127.0.0.1:8080"}]}),
        ] {
            let bindings = Bindings::read(&data).unwrap();
            assert!(
                bindings
                    .check_ports(&json!({}), true)
                    .unwrap_err()
                    .contains(&port.to_string())
            );
        }
        assert!(held.local_addr().is_ok());
    }
    /// 预占释放后，其他进程可以抢到监听。即便 TCP 可连接，也必须拒绝错误 PID 和缺失 UDP。
    #[test]
    fn rechecks_ownership_after_bind_and_rejects_missing_udp() {
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = tcp.local_addr().unwrap();
        let mut expected = Listeners::default();
        expected.tcp.insert(addr);
        let pid = std::process::id();
        confirm_ports(&expected, || platform::sockets::listeners(pid)).unwrap();
        assert!(confirm_ports(&expected, || platform::sockets::listeners(u32::MAX)).is_err());
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        expected.udp.insert(udp.local_addr().unwrap());
        confirm_ports(&expected, || platform::sockets::listeners(pid)).unwrap();
        drop(udp);
        assert!(confirm_ports(&expected, || platform::sockets::listeners(pid)).is_err());
    }

    #[test]
    fn tests_and_other_inbounds_cannot_bypass_guards() {
        assert!(Bindings::read(&json!({"listeners":[{"type":"tun"}]})).is_err());
        assert!(
            Bindings::read(
                &json!({"listeners":[{"type":"socks","listen":"127.0.0.1","port":8555}]})
            )
            .unwrap()
            .check()
            .is_ok()
        );
        assert!(
            Bindings::read(&json!({"tunnels":["tcp,127.0.0.1:8556,example.com:443"]}))
                .unwrap()
                .check()
                .is_err()
        );
        assert!(
            Bindings::read(&json!({"allow-lan":true,"bind-address":"192.0.2.1"}))
                .unwrap()
                .local_port(&json!({"port":8033}))
                .is_err()
        );
    }
}
