//! Windows TUN 服务只接收固定的转发操作。工作目录、控制器和内核路径均由服务端决定。
use super::*;
use serde::{Deserialize, Serialize};

const INVALID: &str = "TUN 服务拒绝了无效的配置或请求";

/// 管道不支持传递命令行、可执行路径、文件读写请求或任意控制器 API。
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
pub(crate) enum Request {
    Prepare {
        id: uuid::Uuid,
        data: Value,
        ports: Value,
        choices: Value,
        debug: bool,
    },
    Api {
        call: api::Call,
    },
    Restart,
    Activate,
    Publish,
    /// 只接受订阅 UUID，服务端自行定位受保护的目录。
    Forget {
        id: uuid::Uuid,
    },
    Choose {
        group: String,
        name: String,
    },
    Patch {
        key: String,
        value: Value,
    },
    Snapshot,
    /// 仅允许读取本会话的节点和执行受限的延迟请求。
    RuntimeNodes {
        revision: Option<String>,
    },
    NodeDelay {
        names: Vec<String>,
        group: Option<String>,
        options: crate::config::delay::Options,
    },
    /// 第 3 版协议将提交与取回分开，测速期间仍可选点和查询实际状态。
    TakeNodeDelay,
    /// 仅返回本会话已脱敏的事件，不允许通过系统服务写入文件。
    TakeLogs,
    Connections,
    Close,
}

/// 每个客户端连接单独拥有候选内核，断开管道时按 Runtime 的析构顺序释放。
#[derive(Default)]
pub(crate) struct Session {
    prepared: Option<(Plan, Runtime)>,
    active: bool,
    /// 每个会话仅保留一批未取回的结果，工作线程不持有内核进程或管道。
    delay: Option<std::thread::JoinHandle<Result<Value>>>,
}

/// 特权进程不能使用外部证书文件、系统文件描述符或跳出私有工作目录的提供器路径。
fn validate_paths(value: &Value) -> Result<()> {
    match value {
        Value::Array(list) => {
            for item in list {
                validate_paths(item)?;
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                match key.to_ascii_lowercase().as_str() {
                    "file-descriptor"
                    | "private-key-path"
                    | "certificate-path"
                    | "ca-path"
                    | "client-fingerprint-path" => return Err(INVALID.into()),
                    "path"
                        if item.as_str().is_some_and(|s| {
                            s.contains('\\') || s.contains(':') || s.split('/').any(|p| p == "..")
                        }) =>
                    {
                        return Err(INVALID.into());
                    }
                    "certificate" | "private-key" | "client-cert" | "client-key" | "ca"
                        if item.as_str().is_some_and(|s| {
                            !s.is_empty()
                                && !s.starts_with("-----BEGIN ")
                                && (s.contains('\\')
                                    || s.contains(':')
                                    || s.starts_with('/')
                                    || s.contains(".."))
                        }) =>
                    {
                        return Err(INVALID.into());
                    }
                    _ => validate_paths(item)?,
                }
            }
        }
        _ => (),
    }
    Ok(())
}

/// 还原候选端口后复用普通内核的校验。控制器地址和随机口令只在服务内部生成。
fn checked_plan(id: uuid::Uuid, mut data: Value, ports: Value, choices: Value) -> Result<Plan> {
    let root = data.as_object_mut().ok_or(INVALID)?;
    if !choices.is_object()
        || root.keys().any(|k| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "mixed-port"
                    | "port"
                    | "socks-port"
                    | "external-controller"
                    | "external-controller-pipe"
                    | "external-controller-unix"
                    | "secret"
                    | "external-ui"
                    | "external-ui-url"
                    | "external-controller-tls"
            ) || (k.chars().any(|c| c.is_ascii_uppercase()) && !k.starts_with("x-"))
        })
    {
        return Err(INVALID.into());
    }
    // 提供器的缓存路径只允许使用工作目录内的相对路径。WebSocket 的 /ws 不属于文件路径。
    for category in ["rule-providers", "proxy-providers"] {
        if let Some(providers) = root.get(category).and_then(Value::as_object) {
            for provider in providers.values() {
                if let Some(raw) = provider["path"].as_str()
                    && Path::new(raw).components().any(|part| {
                        !matches!(
                            part,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
                {
                    return Err(INVALID.into());
                }
            }
        }
    }
    for (key, value) in ports.as_object().ok_or(INVALID)? {
        if !matches!(key.as_str(), "mixed-port" | "port" | "socks-port") {
            return Err(INVALID.into());
        }
        root.insert(key.clone(), value.clone());
    }
    let tun = data["tun"].as_object_mut().ok_or(INVALID)?;
    if tun.get("enable") != Some(&Value::Bool(false)) {
        return Err(INVALID.into());
    }
    tun.insert("enable".into(), json!(true));
    validate_paths(&data)?;
    build_plan(id, data, json!({"choices":choices}), Path::new("."))
}

impl Session {
    /// 用隔离内核验证管道并发。只加载直连测试节点，不启用转发端口、TUN 或系统代理。
    #[cfg(test)]
    pub(crate) fn isolated() -> Self {
        let data = json!({
            "proxies":[{"name":"slow","type":"direct"},{"name":"next","type":"direct"}],
            "proxy-groups":[{"name":"main","type":"select","proxies":["slow","next"]}],
            "rules":["MATCH,DIRECT"]
        });
        let plan = build_plan(uuid::Uuid::new_v4(), data, json!({}), Path::new(".")).unwrap();
        let rt = crate::mihomo::launch_probe().unwrap();
        load_config(&plan, &rt, plan.data.clone()).unwrap();
        Self {
            prepared: Some((plan, rt)),
            active: true,
            delay: None,
        }
    }

    /// 内核异常退出后关闭管道，让客户端停止采集并恢复其持有的系统代理。
    pub(crate) fn alive(&mut self) -> bool {
        self.prepared
            .as_mut()
            .is_none_or(|(_, rt)| matches!(rt.process.0.try_wait(), Ok(None)))
    }

    /// 检查请求时序，校验阶段不打开代理端口、网卡或系统路由。
    pub(crate) fn handle(&mut self, req: Request) -> Result<Value> {
        match req {
            Request::Forget { id } if self.prepared.is_none() => {
                let root = crate::platform::windows::service::runtime_home()?.ok_or(INVALID)?;
                crate::mihomo::storage::forget(&root, id);
                Ok(Value::Null)
            }
            Request::Close => {
                self.delay = None;
                self.prepared = None;
                self.active = false;
                Ok(Value::Null)
            }
            Request::Prepare {
                id,
                data,
                ports,
                choices,
                debug,
            } if self.prepared.is_none() => {
                let mut plan = checked_plan(id, data, ports, choices)?;
                plan.debug = debug;
                let rt = prepare_local(&plan)?;
                self.prepared = Some((plan, rt));
                Ok(Value::Null)
            }
            Request::Activate if !self.active => {
                let (plan, rt) = self.prepared.as_mut().ok_or(INVALID)?;
                activate_local(plan, rt)?;
                self.active = true;
                Ok(Value::Null)
            }
            _ if !self.active => Err(INVALID.into()),
            Request::NodeDelay {
                names,
                group,
                options,
            } if self.delay.is_none() => {
                let (plan, rt) = self.prepared.as_ref().ok_or(INVALID)?;
                self.delay = Some(nodes::service_delay(plan, rt, names, group, options)?);
                Ok(Value::Null)
            }
            Request::TakeNodeDelay => {
                // 整批尚未完成时返回 null。已完成的批次始终为数组，即使所有节点均超时。
                if !self.delay.as_ref().ok_or(INVALID)?.is_finished() {
                    return Ok(Value::Null);
                }
                self.delay
                    .take()
                    .ok_or(INVALID)?
                    .join()
                    .map_err(|_| "内核测速请求未完成")?
            }
            Request::Publish => {
                let (_, rt) = self.prepared.as_mut().ok_or(INVALID)?;
                rt.home.as_mut().ok_or(INVALID)?.publish()?;
                Ok(Value::Null)
            }
            Request::Restart => {
                let (_, rt) = self.prepared.as_mut().ok_or(INVALID)?;
                tools::restart(rt)?;
                Ok(Value::Null)
            }
            other => {
                let (plan, rt) = self.prepared.as_ref().ok_or(INVALID)?;
                match other {
                    Request::Api { call } => api::execute(rt, &call),
                    Request::RuntimeNodes { revision } => {
                        nodes::service_load(plan, rt, revision.as_deref())
                    }
                    Request::Snapshot => read_runtime(plan.id, &rt.client, &rt.base, &rt.secret),
                    Request::TakeLogs => {
                        let queue = rt.logs.as_ref().ok_or(INVALID)?.reader();
                        serde_json::to_value(queue.take()).map_err(|_| INVALID.into())
                    }
                    Request::Connections => {
                        let request = rt
                            .client
                            .get(format!("{}/connections", rt.base))
                            .timeout(Duration::from_millis(1200));
                        traffic::reduced_connections(send(rt, request)?)
                    }
                    Request::Choose { group, name } => {
                        if group != "GLOBAL"
                            && !plan.data["proxy-groups"]
                                .as_array()
                                .is_some_and(|groups| groups.iter().any(|g| g["name"] == group))
                        {
                            return Err(INVALID.into());
                        }
                        select(rt, &group, &json!(name))?;
                        Ok(Value::Null)
                    }
                    Request::Patch { key, value } => {
                        patch_setting(rt, &key, &value)?;
                        Ok(Value::Null)
                    }
                    _ => Err(INVALID.into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_commands_and_order() {
        assert!(serde_json::from_value::<Request>(json!({"op":"Run","path":"other.exe"})).is_err());
        assert!(
            serde_json::from_value::<Request>(
                json!({"op":"Patch","key":"mode","value":"rule","url":"other"})
            )
            .is_err()
        );
        let mut session = Session::default();
        assert!(session.handle(Request::Activate).is_err());
        assert!(session.handle(Request::TakeNodeDelay).is_err());
        assert!(session.handle(Request::Snapshot).is_err());
        assert!(session.handle(Request::Close).is_ok());
    }
    #[test]
    fn service_rechecks_inbounds_and_never_arms_candidate() {
        let check = |data, ports| checked_plan(uuid::Uuid::nil(), data, ports, json!({}));
        let safe = json!({"tun":{"enable":false,"mtu":1350},"allow-lan":true,"dns":{"listen":"0.0.0.0:53"},"proxies":[{"ws-opts":{"path":"/ws"}}]});
        let p = check(safe.clone(), json!({"mixed-port":8181})).unwrap();
        assert!(p.tun);
        assert_eq!(p.data["tun"]["enable"], false);
        assert_eq!(p.data["tun"]["mtu"], 1350);
        assert_eq!(p.data["allow-lan"], false);
        assert_eq!(p.data["dns"]["listen"], "");
        assert_eq!(p.ports["mixed-port"], 8181);
        assert!(check(safe.clone(), json!({"mixed-port":65536})).is_err());
        assert!(
            check(
                safe.clone(),
                json!({"external-controller":"localhost:9999"})
            )
            .is_err()
        );
        for key in [
            "external-controller",
            "port",
            "secret",
            "listeners",
            "tunnels",
        ] {
            let mut bad = safe.clone();
            bad[key] = json!(1);
            assert!(check(bad, json!({})).is_err());
        }
        let mut bad = safe;
        bad["rule-providers"] = json!({"r":{"path":"rules/Com1.mrs"}});
        assert!(check(bad.clone(), json!({})).is_err());
        bad["rule-providers"] = json!({});
        bad["proxy-providers"] = json!({"p":{"path":"../escape"}});
        assert!(check(bad, json!({})).is_err());
    }
}
