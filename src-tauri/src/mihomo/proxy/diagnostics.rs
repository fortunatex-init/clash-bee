//! 首页网络诊断只读当前实例。离线只解析生效配置，不创建内核、接管代理或安装服务。
use super::{Engine, Plan, Result, STATE, api, platform, tools};
use serde_json::{Value, json};
use uuid::Uuid;

/// 前端只指定检查项目，查询地址、方法与目标端口全部由原生端确定。
#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Item {
    Dns,
    Ports,
    System,
    Tun,
    Service,
}

/// 只复制入站参数，释放管理锁后再查询系统和内核，避免诊断阻塞用户切换。
struct Context {
    instance: Option<Uuid>,
    pid: Option<u32>,
    /// Linux 临时授权进程有权读取自己的子进程套接字，普通桌面进程可能无权读取。
    #[cfg(target_os = "linux")]
    guarded: Option<std::sync::Arc<platform::tun::Session>>,
    bindings: super::Bindings,
    ports: Value,
    dns: bool,
    tun: bool,
}

impl Context {
    /// 不复制订阅中的节点、规则或凭据。
    fn from_plan(plan: &Plan, instance: Option<Uuid>, pid: Option<u32>) -> Self {
        Self {
            instance,
            pid,
            #[cfg(target_os = "linux")]
            guarded: None,
            bindings: plan.bindings.clone(),
            ports: plan.ports.clone(),
            dns: plan.data["dns"]["enable"] == true,
            tun: plan.tun,
        }
    }

    /// 同一套本机监听参数用于检查端口及系统代理指向。
    fn listeners(&self, item: Item) -> Value {
        let running = self.instance.is_some();
        if item == Item::System {
            let port = self.bindings.local_port(&self.ports).ok();
            return json!({"state":platform::proxy_state(port), "port":port, "running":running});
        }
        let pid = self.pid;
        #[cfg(windows)]
        let pid = if running && pid.is_none() {
            platform::windows::service::core_pid()
        } else {
            pid
        };
        let read = || pid.and_then(|pid| platform::sockets::listeners(pid).ok());
        #[cfg(target_os = "linux")]
        let actual = self
            .guarded
            .as_ref()
            .map_or_else(read, |session| session.listeners().ok());
        #[cfg(not(target_os = "linux"))]
        let actual = read();
        let ports = self
            .bindings
            .diagnose_snapshot(&self.ports, self.dns, running, actual);
        json!({"state":"ports","running":running,"ports":ports})
    }
}

/// 只要求存在有效的 A 记录，允许内核按 Fake-IP 规则生成虚拟地址。
fn resolved(reply: &Value) -> bool {
    reply["Status"] == 0
        && reply["Answer"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                (row["type"] == 1 || row["type"] == "A")
                    && row["data"]
                        .as_str()
                        .is_some_and(|s| s.trim().parse::<std::net::Ipv4Addr>().is_ok())
            })
        })
}

/// 用户发起时仅通过当前内核查固定示例域名，不把域名和解析结果交给第三方诊断系统。
fn dns(instance: Uuid) -> Result<Value> {
    if platform::allow_network_change().is_err() {
        return Ok(json!({"state":"unknown"}));
    }
    let start = std::time::Instant::now();
    let reply = tools::request(api::Call {
        op: "dns".into(),
        args: json!({"instance":instance, "name":"example.com", "type":"A"}),
    })?;
    Ok(
        json!({"state":if resolved(&reply) {"resolved"} else {"noAnswer"},
        "ms":start.elapsed().as_millis(), "code":reply["Status"].as_u64()}),
    )
}

/// 以实际内核开关和网卡状态分别判断。缺少接口名或权限时不宣称网卡正常。
fn tun(instance: Uuid, expected: bool) -> Result<Value> {
    let configs = tools::request(api::Call {
        op: "configs".into(),
        args: json!({"instance":instance}),
    })?;
    let tun = &configs["tun"];
    let state = match tun["enable"].as_bool() {
        Some(enabled) if enabled != expected => "mismatch",
        Some(false) => "off",
        Some(true) => match tun["device"].as_str().and_then(platform::interface::up) {
            Some(true) => "up",
            Some(false) => "down",
            None => "unverified",
        },
        None => "unknown",
    };
    Ok(json!({"state":state}))
}

/// Windows 查看独立服务，其他桌面平台只验证当前进程的控制器是否响应。
#[cfg(windows)]
fn service(_instance: Option<Uuid>) -> Result<Value> {
    let status = platform::windows::service::status()?;
    let state = if status["installed"] == false {
        "absent"
    } else if status["update"] == true {
        "update"
    } else if status["running"] == true {
        "running"
    } else {
        "stopped"
    };
    Ok(json!({"state":state}))
}

/// macOS 与 Linux 无需 Windows TUN 服务，离线诊断不拉起探测进程。
#[cfg(unix)]
fn service(instance: Option<Uuid>) -> Result<Value> {
    let Some(instance) = instance else {
        return Ok(json!({"state":"idleCore"}));
    };
    let version = tools::request(api::Call {
        op: "version".into(),
        args: json!({"instance":instance}),
    })?;
    Ok(json!({"state":if version["version"].is_string() { "responsive" } else { "unknown" }}))
}

/// 请求绑定订阅和实例。未连接时只在确实需要端口信息的项目中加载磁盘配置。
pub(crate) fn run(
    item: Item,
    profile: Option<Uuid>,
    instance: Option<Uuid>,
    offline: impl FnOnce() -> Result<Plan>,
) -> Result<Value> {
    const STALE: &str = "内核实例已切换，请重试";
    let context = {
        let state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
        if let Some(active) = &state.active {
            if profile != Some(active.plan.id) || instance.is_some_and(|id| id != active.identity) {
                return Err(STALE.into());
            }
            let pid = match &active.core {
                Engine::Local(rt) => Some(rt.process.id()),
                #[cfg(windows)]
                Engine::Service(_) => None,
            };
            let context = Context::from_plan(&active.plan, Some(active.identity), pid);
            #[cfg(target_os = "linux")]
            let context = {
                let Engine::Local(rt) = &active.core;
                Context {
                    guarded: rt.process.1.clone(),
                    ..context
                }
            };
            Some(context)
        } else if instance.is_some() {
            return Err(STALE.into());
        } else {
            None
        }
    };
    let original = context.as_ref().and_then(|c| c.instance);
    let result = match (item, original) {
        (Item::Service, _) => service(original)?,
        (Item::Dns | Item::Tun, None) => json!({"state":"offline"}),
        (Item::Dns, Some(_)) if context.as_ref().is_some_and(|c| !c.dns) => {
            json!({"state":"disabled"})
        }
        (Item::Dns, Some(id)) => dns(id)?,
        (Item::Tun, Some(id)) => tun(id, context.as_ref().is_some_and(|c| c.tun))?,
        (Item::Ports | Item::System, _) => match context {
            Some(ctx) => ctx.listeners(item),
            None if profile.is_none() => json!({"state":"noProfile"}),
            None => match offline() {
                Ok(plan) if Some(plan.id) == profile => {
                    Context::from_plan(&plan, None, None).listeners(item)
                }
                Ok(_) => return Err(STALE.into()),
                Err(_) => json!({"state":"invalid"}),
            },
        },
    };
    if STATE
        .lock()
        .map_err(|_| STALE)?
        .active
        .as_ref()
        .map(|a| a.identity)
        != original
    {
        return Err(STALE.into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 仅 CNAME、空结果、错误码和格式错误的地址都不能当作 A 记录成功。
    #[test]
    fn dns_accepts_fake_ip_but_not_empty_or_error_answers() {
        let mut reply = json!({"Status":0,"Answer":[{"type":5,"data":"alias."},{"type":1,"data":"198.18.0.2"}]});
        assert!(resolved(&reply));
        reply["Status"] = json!(3);
        assert!(!resolved(&reply));
        reply["Status"] = json!(0);
        reply["Answer"][1]["data"] = json!("invalid");
        assert!(!resolved(&reply));
        assert!(!resolved(&json!({"Status":0,"Answer":[]})));
    }

    /// 离线时不得启动内核，不接受前端传入任意地址或旧实例。
    #[test]
    fn offline_diagnosis_is_scoped() {
        assert!(serde_json::from_value::<Item>(json!("https://example.com")).is_err());
        for item in [Item::Dns, Item::Tun] {
            assert_eq!(
                run(item, None, None, || unreachable!()).unwrap()["state"],
                "offline"
            );
        }
        assert!(run(Item::Ports, None, Some(Uuid::new_v4()), || unreachable!()).is_err());
        assert_eq!(
            run(Item::Ports, None, None, || unreachable!()).unwrap()["state"],
            "noProfile"
        );
    }
}
