//! 面向应用设置的运行时控制。不会将临时值写回订阅或本地增强。
use super::*;

const INVALID: &str = "内核接口参数无效";

/// 断开连接必须指定会话。运行详情传入实例标识时，避免在新会话操作同名集合或旧规则索引。
fn verify_instance(call: &api::Call, identity: uuid::Uuid) -> Result<()> {
    let supplied = call.args.get("instance");
    if (matches!(call.op.as_str(), "closeConnection" | "closeConnections")
        || (matches!(
            call.op.as_str(),
            "connections"
                | "proxy"
                | "proxies"
                | "group"
                | "groups"
                | "selectProxy"
                | "unfixProxy"
                | "proxyDelay"
                | "groupDelay"
                | "proxyProviders"
                | "proxyProvider"
                | "providerProxy"
                | "providerDelay"
                | "healthProvider"
                | "updateProxyProvider"
                | "rules"
                | "disableRules"
                | "ruleProviders"
                | "updateRuleProvider"
                | "dns"
                | "configs"
                | "version"
        ) && supplied.is_some()))
        && supplied.and_then(Value::as_str) != Some(identity.to_string().as_str())
    {
        return Err("内核实例已切换，请重试".into());
    }
    Ok(())
}

/// 查询或执行受限操作。复制当前实例的访问句柄，耗时操作不持有全局锁。
pub(crate) fn request(call: api::Call) -> Result<Value> {
    query(call, true)
}

/// 选点前只取连接 ID，跳过应用识别和规则标注。
fn query(call: api::Call, annotate: bool) -> Result<Value> {
    let config = call.op == "configs";
    let rules = call.op == "rules";
    // 归属解析只在交互用户的客户端运行，服务端不访问应用文件。
    let connections = annotate && call.op == "connections" && call.args.get("instance").is_some();
    let (identity, debug, hits, run) = {
        let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
        check(&mut state);
        let a = state.active.as_ref().ok_or("内核未启动")?;
        verify_instance(&call, a.identity)?;
        let run: Box<dyn FnOnce() -> Result<Value>> = match &a.core {
            Engine::Local(rt) => {
                let (client, base, secret) =
                    (rt.client.clone(), rt.base.clone(), rt.secret.clone());
                Box::new(move || api::request(&client, &base, &secret, &call))
            }
            #[cfg(windows)]
            Engine::Service(ch) => {
                let ch = ch.clone();
                Box::new(move || ch.call(&Request::Api { call }))
            }
        };
        (a.identity, a.plan.debug, a.plan.hits.clone(), run)
    };
    let mut result = run()?;
    if STATE
        .lock()
        .map_err(|_| "内核管理暂时不可用")?
        .active
        .as_ref()
        .is_none_or(|a| a.identity != identity)
    {
        return Err("内核实例已切换，请重试".into());
    }
    if config && result.is_object() {
        result["beeDebug"] = json!(debug);
    }
    // 仅回传同一实例的顺序摘要，页面核对后才能将内核索引绑定到编辑行。
    if rules && result.is_object() {
        result["ruleOrder"] = json!(hits.order);
    }
    if connections {
        crate::mihomo::applications::attach(&mut result);
        hits.annotate(&mut result);
    }
    Ok(result)
}

/// 只保留切换前的 ID。所有出口（含直连）一视同仁，绝不在切换后调用全断接口。
fn connection_ids(snapshot: &Value) -> Vec<String> {
    snapshot["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            row["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

/// 清理失败不能回滚已经成功的选点，也不能重试为全断。日志不包含节点或连接信息。
fn warn_disconnect() {
    crate::journal::client(
        "warn",
        "未能完整断开切换前的连接",
        "Could not close all previous connections",
    );
}

/// 在配置写锁内核对切换前后的实际选择。离线、重复选择和失败操作均保留原连接。
pub(crate) fn on_switch<T>(
    target: Option<(String, String)>,
    apply: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let Some((group, choice)) = target else {
        return apply();
    };
    let instance = STATE
        .lock()
        .ok()
        .and_then(|state| state.active.as_ref().map(|a| a.identity));
    let Some(instance) = instance else {
        return apply();
    };
    let current = || {
        request(api::Call {
            op: "proxy".into(),
            args: json!({"instance": instance, "name": group}),
        })
        .and_then(|v| {
            v["now"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| INVALID.into())
        })
    };
    let before = current().and_then(|old| {
        if old == choice {
            return Ok(Vec::new());
        }
        query(
            api::Call {
                op: "connections".into(),
                args: json!({"instance": instance}),
            },
            false,
        )
        .map(|v| connection_ids(&v))
    });
    let result = apply()?;
    let ids = match before {
        Ok(ids) if ids.is_empty() => return Ok(result),
        Ok(ids) if current().is_ok_and(|now| now == choice) => ids,
        _ => {
            warn_disconnect();
            return Ok(result);
        }
    };
    // 每次关闭都校验实例，复用普通内核与 Windows 服务已有接口，不阻塞下一次操作。
    if std::thread::Builder::new()
        .name("close-old-connections".into())
        .spawn(move || {
            let mut failed = false;
            for id in ids {
                if let Err(error) = request(api::Call {
                    op: "closeConnection".into(),
                    args: json!({"instance": instance, "id": id}),
                }) {
                    if matches!(error.as_str(), "内核实例已切换，请重试" | "内核未启动")
                    {
                        return;
                    }
                    failed = true;
                }
            }
            if failed {
                warn_disconnect();
            }
        })
        .is_err()
    {
        warn_disconnect();
    }
    Ok(result)
}

/// 重启请求只发给当前进程。Windows 下继承旧 stdin 的派生进程由同一作业回收，
/// 接下来由客户端把已验证的新实例接上端口，继续使用独立的控制器和采样基线。
pub(super) fn restart(rt: &mut Runtime) -> Result<()> {
    let armed = rt.tun_armed;
    if armed {
        switch_tun(rt, false)?;
    }
    let req = rt.client.post(format!("{}/restart", rt.base)).body("{}");
    if let Err(e) = send(rt, req) {
        if armed {
            let _ = switch_tun(rt, true);
        }
        return Err(e);
    }
    rt.wait_shutdown();
    Ok(())
}

/// 受限增量配置只作用于当前会话。端口或 TUN 发生替换时仍须走服务检查和失败回退。
fn patched(old: &Plan, changes: &Value) -> Result<Plan> {
    let changes = changes
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or(INVALID)?;
    let mut data = old.bindings.restore(old.data.clone());
    data["tun"]["enable"] = json!(old.tun);
    for (key, value) in old.ports.as_object().ok_or(INVALID)? {
        data[key] = value.clone();
    }
    for (key, value) in changes {
        let valid = match key.as_str() {
            key if hot_value(key, value) => true,
            "ipv6" | "unified-delay" => value.is_boolean(),
            "mixed-port" => value.as_u64().is_some_and(|p| p <= 65535),
            "tun" => {
                let tun = value.as_object().filter(|v| !v.is_empty()).ok_or(INVALID)?;
                for (field, v) in tun {
                    match field.as_str() {
                        "enable" if v.is_boolean() => (),
                        "stack"
                            if matches!(
                                v.as_str(),
                                Some("mixed" | "system" | "gvisor" | "mips")
                            ) => {}
                        "mtu" if v.as_u64().is_some_and(|n| (1..=65535).contains(&n)) => (),
                        _ => return Err(INVALID.into()),
                    }
                    data["tun"][field] = v.clone();
                }
                continue;
            }
            _ => false,
        };
        if !valid {
            return Err(INVALID.into());
        }
        if key == "sniffing" {
            if !data["sniffer"].is_null() && !data["sniffer"].is_object() {
                return Err(INVALID.into());
            }
            data["sniffer"]["enable"] = value.clone();
        } else {
            data[key] = value.clone();
        }
    }
    let mut plan = build_plan(old.id, data, json!({"choices":old.choices}), &old.local)?;
    plan.system_proxy = old.system_proxy;
    plan.hits = old.hits.clone();
    plan.debug = old.debug;
    Ok(plan)
}

/// 调用者持有配置写锁。重载重新读取磁盘，重启保留本次临时参数。
pub(crate) fn configure(call: &api::Call, load: impl FnOnce() -> Result<Plan>) -> Result<Value> {
    let current = {
        let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
        check(&mut state);
        state.active.as_ref().ok_or("内核未启动")?.plan.clone()
    };
    match call.op.as_str() {
        "reloadConfigs" => set(load(), true)?,
        "restart" => replace(Ok(current), true, true, false)?,
        "debugMode" => {
            let mut next = current;
            next.debug = call.args["enabled"].as_bool().ok_or(INVALID)?;
            set(Ok(next), true)?;
        }
        "patchConfigs" => {
            let changes = &call.args["changes"];
            let next = patched(&current, changes)?;
            // 临时 info 不写入 Plan。用户主动选回原级别时，即便方案相同也要立即结束接管。
            if changes.get("log-level").is_some() && current == next {
                let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
                let active = state
                    .active
                    .as_mut()
                    .filter(|a| a.plan == current)
                    .ok_or(INVALID)?;
                active.restore_logs()?;
            } else {
                set(Ok(next), false)?;
            }
        }
        _ => return Err(INVALID.into()),
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 不按组名或出口裁剪，切换后才出现的 ID 无法进入清理清单。
    #[test]
    fn snapshot_includes_all_previous_routes() {
        let mut snapshot = json!({"connections":[
            {"id":"a","chains":["DIRECT"]},
            {"id":"b","chains":["node","other"]},
            {"id":"c"}, {"id":""}, {}
        ]});
        let ids = connection_ids(&snapshot);
        snapshot["connections"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"new"}));
        assert_eq!(ids, ["a", "b", "c"]);
    }

    /// 旧实例的运行详情和断开确认不能影响新实例，保留未指定实例的内部查询。
    #[test]
    fn require_identity_before_disconnect() {
        let id = uuid::Uuid::new_v4();
        for op in [
            "connections",
            "proxy",
            "proxies",
            "group",
            "groups",
            "selectProxy",
            "unfixProxy",
            "proxyDelay",
            "groupDelay",
            "proxyProviders",
            "proxyProvider",
            "providerProxy",
            "providerDelay",
            "healthProvider",
            "updateProxyProvider",
            "rules",
            "disableRules",
            "ruleProviders",
            "updateRuleProvider",
            "closeConnection",
            "closeConnections",
        ] {
            let mut call = api::Call {
                op: op.into(),
                args: json!({}),
            };
            assert_eq!(
                verify_instance(&call, id).is_ok(),
                !matches!(op, "closeConnection" | "closeConnections")
            );
            call.args["instance"] = json!(id);
            assert!(verify_instance(&call, id).is_ok());
            assert!(verify_instance(&call, uuid::Uuid::new_v4()).is_err());
        }
    }

    #[test]
    fn routing_origin_survives_temporary_changes() {
        let old = plan(
            uuid::Uuid::nil(),
            b"mixed-port: 8031\nrules: ['DOMAIN-SUFFIX,example.test,DIRECT']",
            json!({"collections":{"rules":{
              "added":{"l:1":"PROCESS-NAME,wx.exe,DIRECT"},
              "positions":[{"id":"l:1","before":"first"}]
            }}}),
            Path::new("."),
        )
        .unwrap();
        let updated = patched(&old, &json!({"ipv6":false})).unwrap();
        let mut snapshot = json!({"connections":[
            {"rule":"ProcessName","rulePayload":"wx.exe","chains":["DIRECT"]},
            {"rule":"DomainSuffix","rulePayload":"example.test","chains":["DIRECT"]}
        ]});
        updated.hits.annotate(&mut snapshot);
        assert_eq!(
            snapshot["connections"][0]["ruleHit"],
            json!({"local":true,"position":1})
        );
        assert_eq!(
            snapshot["connections"][1]["ruleHit"],
            json!({"local":false,"position":2})
        );
    }

    #[test]
    fn temporary_changes_keep_unrelated_values_and_do_not_bypass_isolation() {
        let old = plan(
            uuid::Uuid::nil(),
            b"mode: global\nmixed-port: 8031\ntun: {enable: false, mtu: 1470, stack: system}",
            json!({}),
            Path::new("."),
        )
        .unwrap();
        let p = patched(&old, &json!({"tun":{"enable":true},"ipv6":false})).unwrap();
        assert!(p.tun);
        assert_eq!(p.data["tun"]["enable"], false);
        assert_eq!(p.data["tun"]["mtu"], 1470);
        assert_eq!(p.data["mode"], "global");
        assert_eq!(p.ports, old.ports);
        assert!(!old.tun);
        for bad in [
            json!({"tun":{"file-descriptor":5}}),
            json!({"external-controller":"other"}),
            json!({"allow-lan":true}),
            json!({"mixed-port":70001}),
            json!({"mode":"unknown"}),
        ] {
            assert!(patched(&old, &bad).is_err());
        }
    }
}
