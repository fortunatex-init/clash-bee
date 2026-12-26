//! 每个订阅只保存用户明确修改的路径。域名映射和具名监听器继续接收未编辑项的云端更新。
#[cfg(test)]
mod advanced_network_tests;
mod network;
use super::collections::RuleSets;
use super::{Entry, Result, Selection, Storage, collections, commit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

const BAD: &str = "设置项或参数格式无效";
const STALE: &str = "配置项已更新，请重新打开";

#[derive(Clone, Copy)]
enum Kind {
    Flag,
    Port,
    Number,
    Text,
    List,
    Range,
    Map,
    Entries,
}

/// 路径和类型由应用定义。用户输入的域名、策略名只在映射内部作为完整键使用。
const FIELDS: &[(&str, Kind)] = &[
    ("allow-lan", Kind::Flag),
    ("profile.store-fake-ip", Kind::Flag),
    ("profile.store-selected", Kind::Flag),
    ("dns.enable", Kind::Flag),
    ("dns.ipv6", Kind::Flag),
    ("dns.use-hosts", Kind::Flag),
    ("dns.use-system-hosts", Kind::Flag),
    ("dns.respect-rules", Kind::Flag),
    ("dns.prefer-h3", Kind::Flag),
    ("dns.fallback-filter.geoip", Kind::Flag),
    ("tun.auto-route", Kind::Flag),
    ("tun.auto-detect-interface", Kind::Flag),
    ("tun.strict-route", Kind::Flag),
    ("tun.endpoint-independent-nat", Kind::Flag),
    ("sniffer.enable", Kind::Flag),
    ("sniffer.force-dns-mapping", Kind::Flag),
    ("sniffer.parse-pure-ip", Kind::Flag),
    ("sniffer.override-destination", Kind::Flag),
    ("tcp-concurrent", Kind::Flag),
    ("unified-delay", Kind::Flag),
    ("disable-keep-alive", Kind::Flag),
    ("geodata-mode", Kind::Flag),
    ("geo-auto-update", Kind::Flag),
    ("ntp.enable", Kind::Flag),
    ("sniffer.sniff.HTTP.override-destination", Kind::Flag),
    ("sniffer.sniff.TLS.override-destination", Kind::Flag),
    ("sniffer.sniff.QUIC.override-destination", Kind::Flag),
    ("port", Kind::Port),
    ("socks-port", Kind::Port),
    ("ntp.port", Kind::Port),
    ("tun.udp-timeout", Kind::Number),
    ("keep-alive-idle", Kind::Number),
    ("keep-alive-interval", Kind::Number),
    ("geo-update-interval", Kind::Number),
    ("ntp.interval", Kind::Number),
    ("bind-address", Kind::Text),
    ("interface-name", Kind::Text),
    ("dns.listen", Kind::Text),
    ("dns.enhanced-mode", Kind::Text),
    ("dns.fake-ip-range", Kind::Text),
    ("dns.fake-ip-filter-mode", Kind::Text),
    ("dns.fallback-filter.geoip-code", Kind::Text),
    ("tun.device", Kind::Text),
    ("find-process-mode", Kind::Text),
    ("log-level", Kind::Text),
    ("geodata-loader", Kind::Text),
    ("geosite-matcher", Kind::Text),
    ("geox-url.geoip", Kind::Text),
    ("geox-url.geosite", Kind::Text),
    ("geox-url.mmdb", Kind::Text),
    ("geox-url.asn", Kind::Text),
    ("ntp.server", Kind::Text),
    ("ntp.dialer-proxy", Kind::Text),
    ("lan-allowed-ips", Kind::List),
    ("lan-disallowed-ips", Kind::List),
    ("authentication", Kind::List),
    ("skip-auth-prefixes", Kind::List),
    ("dns.fake-ip-filter", Kind::List),
    ("dns.default-nameserver", Kind::List),
    ("dns.nameserver", Kind::List),
    ("dns.fallback", Kind::List),
    ("dns.proxy-server-nameserver", Kind::List),
    ("dns.direct-nameserver", Kind::List),
    ("dns.fallback-filter.geosite", Kind::List),
    ("dns.fallback-filter.ipcidr", Kind::List),
    ("dns.fallback-filter.domain", Kind::List),
    ("tun.dns-hijack", Kind::List),
    ("tun.route-address", Kind::List),
    ("tun.route-exclude-address", Kind::List),
    ("tun.include-interface", Kind::List),
    ("tun.exclude-interface", Kind::List),
    ("sniffer.force-domain", Kind::List),
    ("sniffer.skip-domain", Kind::List),
    ("sniffer.skip-src-address", Kind::List),
    ("sniffer.skip-dst-address", Kind::List),
    ("sniffer.sniff.HTTP.ports", Kind::Range),
    ("sniffer.sniff.TLS.ports", Kind::Range),
    ("sniffer.sniff.QUIC.ports", Kind::Range),
    ("hosts", Kind::Map),
    ("dns.nameserver-policy", Kind::Map),
    ("dns.proxy-server-nameserver-policy", Kind::Map),
    ("listeners", Kind::Entries),
    ("tunnels", Kind::Entries),
];

/// 编辑、恢复、按需读取和运行时校验共用一个字段白名单。
fn fields() -> impl Iterator<Item = &'static (&'static str, Kind)> {
    FIELDS.iter().chain(network::FIELDS)
}

/// 检查标量与复合值，端口 0 表示关闭。协议端口范围由内核按字符串解析。
fn validate(key: &str, mut value: Value) -> Result<Value> {
    let (_, kind) = fields().find(|(k, _)| *k == key).ok_or(BAD)?;
    let valid = match kind {
        Kind::Flag => value.is_boolean(),
        Kind::Port => value
            .as_u64()
            .is_some_and(|p| p <= 65535 && (p > 0 || key != "ntp.port")),
        Kind::Number => value.as_u64().is_some_and(|n| n <= u32::MAX as u64),
        Kind::Text => value.is_string(),
        Kind::List => value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string)),
        Kind::Range => {
            for item in value.as_array_mut().ok_or(BAD)? {
                if item.is_u64() {
                    *item = Value::String(item.to_string());
                }
                let range = item.as_str().ok_or(BAD)?;
                let (start, end) = range.split_once('-').unwrap_or((range, range));
                if !matches!((start.parse::<u16>(),end.parse::<u16>()),(Ok(a),Ok(b)) if a>0 && a<=b)
                {
                    return Err(BAD.into());
                }
            }
            true
        }
        Kind::Map => value.as_object().is_some_and(|m| {
            m.iter().all(|(k, v)| {
                !k.trim().is_empty()
                    && (v.is_string()
                        || v.as_array().is_some_and(|s| s.iter().all(Value::is_string)))
            })
        }),
        Kind::Entries => {
            let entries = value.as_array().ok_or(BAD)?;
            let mut ids = HashSet::new();
            for entry in entries {
                let id = identity(key, entry).ok_or(BAD)?;
                if !ids.insert(id) {
                    return Err("监听器名称或隧道地址重复".into());
                }
                if key == "listeners" {
                    let ty = entry["type"].as_str().ok_or(BAD)?;
                    if ty.is_empty() || ty.eq_ignore_ascii_case("tun") {
                        return Err("请通过 TUN 模式管理虚拟网卡".into());
                    }
                } else if entry.is_object() && !entry["target"].is_string() {
                    return Err(BAD.into());
                }
            }
            true
        }
    };
    if !valid {
        return Err(BAD.into());
    }
    network::check(key, &value)?;
    Ok(value)
}

/// 监听器以名称定位，隧道按协议和监听地址定位。兼容官方的紧凑写法。
fn identity(key: &str, item: &Value) -> Option<String> {
    if key == "listeners" {
        return item["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty())
            .map(str::to_owned);
    }
    if let Some(text) = item.as_str() {
        let mut parts = text.split(',').map(str::trim);
        let (network, address, target) = (parts.next()?, parts.next()?, parts.next()?);
        if network.is_empty() || address.is_empty() || target.is_empty() {
            return None;
        }
        return Some(format!("{network}@{address}"));
    }
    let network = if let Some(arr) = item["network"].as_array() {
        arr.iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("/")
    } else {
        item["network"].as_str().unwrap_or("tcp").to_owned()
    };
    Some(format!("{network}@{}", item["address"].as_str()?))
}

/// 只对可独立识别的条目做差量合并。普通有序列表（例如上游 DNS 列表）整体代表一个配置字段。
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "value", rename_all = "camelCase")]
enum Edit {
    Set(Value),
    Remove,
    Map(BTreeMap<String, Edit>),
    Entries(Vec<(String, Edit)>),
}

type Overlay = BTreeMap<String, Edit>;

/// 将本次编辑和已有差量一同与云端比较。即使云端临时追平本地值，编辑其他键也不能取消之前的固定。
fn delta(old: Option<&Value>, new: Option<&Value>, prior: Option<&Edit>) -> Option<Edit> {
    match prior {
        Some(Edit::Set(v)) if new == Some(v) => return prior.cloned(),
        Some(Edit::Remove) if new.is_none() => return Some(Edit::Remove),
        None if old == new => return None,
        _ => {}
    }
    match (old, new) {
        (None, None) => None,
        (_, None) => Some(Edit::Remove),
        (Some(Value::Object(before)), Some(Value::Object(after))) => {
            let empty = Overlay::new();
            let previous = match prior {
                Some(Edit::Map(entries)) => entries,
                _ => &empty,
            };
            let mut map = Overlay::new();
            let names = before
                .keys()
                .chain(after.keys())
                .chain(previous.keys())
                .collect::<HashSet<_>>();
            for name in names {
                if let Some(edit) = delta(before.get(name), after.get(name), previous.get(name)) {
                    map.insert(name.clone(), edit);
                }
            }
            (!map.is_empty()).then_some(Edit::Map(map))
        }
        (_, Some(value)) => (old != new).then(|| Edit::Set(value.clone())),
    }
}

/// 具名条目的新增、删除和属性修改独立保存，重排云端列表不会把覆盖套在另一个监听器上。
fn entry_delta(key: &str, cloud: &Value, edited: &Value, prior: Option<&Edit>) -> Result<Edit> {
    let before = cloud.as_array().map(Vec::as_slice).unwrap_or_default();
    let after = edited.as_array().ok_or(BAD)?;
    let previous: BTreeMap<_, _> = match prior {
        Some(Edit::Entries(changes)) => changes
            .iter()
            .map(|(id, edit)| (id.as_str(), edit))
            .collect(),
        _ => BTreeMap::new(),
    };
    let mut changes = Vec::new();
    let mut seen = HashSet::new();
    for new in after {
        let id = identity(key, new).ok_or(BAD)?;
        let old = before
            .iter()
            .find(|v| identity(key, v).as_ref() == Some(&id));
        seen.insert(id.clone());
        if let Some(change) = delta(old, Some(new), previous.get(id.as_str()).copied()) {
            changes.push((id, change));
        }
    }
    for old in before {
        let id = identity(key, old).ok_or(BAD)?;
        if seen.insert(id.clone()) {
            changes.push((id, Edit::Remove));
        }
    }
    // 云端暂时移除了已修改或隐藏的条目。它重新出现时仍沿用之前的选择。
    for (id, edit) in previous {
        if !seen.contains(id) && !matches!(edit, Edit::Set(_)) {
            changes.push((id.to_owned(), edit.clone()));
        }
    }
    Ok(Edit::Entries(changes))
}

/// 合并时重新读取云端底稿，嵌套属性不补齐客户端默认值。
fn merge_value(key: &str, value: &mut Value, edit: &Edit) -> Result<()> {
    match edit {
        Edit::Set(v) => *value = v.clone(),
        Edit::Remove => return Err(BAD.into()),
        Edit::Map(fields) => {
            if value.is_null() {
                *value = json!({});
            }
            let map = value.as_object_mut().ok_or(BAD)?;
            for (name, change) in fields {
                if matches!(change, Edit::Remove) {
                    map.shift_remove(name);
                } else {
                    merge_value(key, map.entry(name.clone()).or_insert(Value::Null), change)?;
                }
            }
        }
        Edit::Entries(changes) => {
            if value.is_null() {
                *value = json!([]);
            }
            let list = value.as_array_mut().ok_or(BAD)?;
            for (id, change) in changes {
                if let Some(index) = list
                    .iter()
                    .position(|v| identity(key, v).as_ref() == Some(id))
                {
                    if matches!(change, Edit::Remove) {
                        list.remove(index);
                    } else {
                        merge_value(key, &mut list[index], change)?;
                    }
                } else if let Edit::Set(new) = change {
                    list.push(new.clone());
                }
            }
        }
    }
    Ok(())
}

/// 只有白名单路径可到达这里。逐段构建缺失对象，错误类型返回给界面而不是触发索引 panic。
fn leaf<'a>(root: &'a mut Value, key: &str) -> Result<&'a mut Value> {
    let mut here = root;
    for component in key.split('.') {
        if here.is_null() {
            *here = json!({});
        }
        here = here
            .as_object_mut()
            .ok_or(BAD)?
            .entry(component)
            .or_insert(Value::Null);
    }
    Ok(here)
}

/// 从 YAML 的层级结构提取单个受支持字段。
fn lookup<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(data, |v, k| v.get(k))
}

/// 解析已有增强文件。未修改过高级设置的旧版本没有该段。
fn overlay(patch: &Value) -> Result<Overlay> {
    if patch.is_null() {
        return Ok(Overlay::new());
    }
    serde_json::from_value(patch.clone()).map_err(|_| BAD.into())
}

/// 将增强应用到最新原文。磁盘损坏时禁止注入非预期的控制器或启动参数。
fn apply_fields(data: &mut Value, fields: &Overlay) -> Result<()> {
    for (key, edit) in fields {
        if !self::fields().any(|(name, _)| *name == key) {
            return Err(BAD.into());
        }
        let current = leaf(data, key)?;
        merge_value(key, current, edit)?;
        *current = validate(key, current.take())?;
    }
    Ok(())
}

/// 运行时与界面读取同一份字段和集合修改。原有 6 个基础字段继续使用原文件格式。
pub(crate) fn apply(data: &mut Value, selection: &Value) -> Result<Vec<usize>> {
    let fields = overlay(&selection["advanced"])?;
    apply_fields(data, &fields)?;
    network::check_pools(data, &fields)?;
    collections::apply(data, &selection["collections"])
}

/// 设置按需返回，只展示允许编辑的路径，不向全局快照投影原始凭据。
fn settings_view(cloud: &Value, fields: &Overlay) -> Result<Value> {
    let mut original = json!({});
    let mut effective = json!({});
    for (key, _) in self::fields() {
        if let Some(value) = lookup(cloud, key) {
            original[*key] = value.clone();
            effective[*key] = value.clone();
        }
    }
    for (key, edit) in fields {
        merge_value(key, &mut effective[key], edit)?;
    }
    Ok(
        json!({"cloud":original,"effective":effective,"overridden":fields.keys().collect::<Vec<_>>()}),
    )
}

/// 编辑列表和转发实例分别对生效的主规则按原序取摘要。保留重复项和参数，避免用内核改写后的表达式猜测归属。
pub(crate) fn rule_order<'a>(rules: impl Iterator<Item = &'a Value>) -> String {
    let mut hash = Sha256::new();
    for rule in rules {
        let text = rule.as_str().unwrap_or_default();
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    digest_hex(hash)
}

/// 高级设置中的路由集合名称来自集合编辑器，改名后旧列表草稿也应失效。
pub(super) fn revision(bytes: &[u8], patch: &Value, providers: Option<&Value>) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(bytes);
    hash.update([0]);
    hash.update(serde_json::to_vec(patch).map_err(|_| BAD)?);
    if let Some(changes) = providers {
        hash.update([0]);
        hash.update(serde_json::to_vec(changes).map_err(|_| BAD)?);
    }
    Ok(digest_hex(hash))
}

/// 规则顺序和配置版本使用相同的十六进制编码。
fn digest_hex(hash: Sha256) -> String {
    use std::fmt::Write;
    let mut revision = String::with_capacity(64);
    for byte in hash.finalize() {
        let _ = write!(revision, "{byte:02x}");
    }
    revision
}

/// 只触碰请求的字段。空列表、空映射、关闭和端口 0 都可以是显式选择。
fn change_settings(
    data: &Value,
    patch: &Value,
    change: &Value,
    selection: &mut Selection,
) -> Result<Value> {
    let mut fields = overlay(patch)?;
    let path = change.get("key").and_then(Value::as_str);
    // 先恢复引用再持久化时，防止把本地已删除或更改类型的集合重新写进有效路由。
    if change["kind"] == "restore"
        && let Some(changes) = selection.extra.get("collections")
    {
        RuleSets::check_restore(data, changes, path, |key| fields.contains_key(key))?;
    }
    match (change["kind"].as_str(), path) {
        (Some("restore"), None) if change.get("key").is_none() => {
            fields.clear();
            selection.local.clear();
            selection.delay = Default::default();
        }
        (Some("restore"), Some(key)) => {
            fields.remove(key);
        }
        (Some("set"), Some(key)) => {
            let mut value = validate(key, change["value"].clone())?;
            if RuleSets::linked(key) {
                let mode = match fields.get("dns.fake-ip-filter-mode") {
                    Some(Edit::Set(mode)) => Some(mode),
                    _ => lookup(data, "dns.fake-ip-filter-mode"),
                };
                let collections = selection.extra.get("collections").unwrap_or(&Value::Null);
                RuleSets::load(data, collections)?.normalize(key, &mut value, mode)?;
            }
            let origin = lookup(data, key).unwrap_or(&Value::Null);
            let edit = if matches!(key, "listeners" | "tunnels") {
                entry_delta(key, origin, &value, fields.get(key))?
            } else if value.is_object() {
                let empty = json!({});
                let base = if origin.is_object() { origin } else { &empty };
                delta(Some(base), Some(&value), fields.get(key))
                    .unwrap_or_else(|| Edit::Map(Overlay::new()))
            } else {
                Edit::Set(value)
            };
            if matches!(&edit,Edit::Map(m) if m.is_empty())
                || matches!(&edit,Edit::Entries(a) if a.is_empty())
            {
                fields.remove(key);
            } else {
                fields.insert(key.into(), edit);
            }
        }
        _ => return Err(BAD.into()),
    }
    serde_json::to_value(fields).map_err(|_| BAD.into())
}

/// 同一条事务内生成编辑结果、过滤后的页面数据，再持久化并应用。任何一步失败不留下半份修改。
pub(super) fn access(
    storage: &Storage,
    entry: &Entry,
    active: bool,
    area: &str,
    detail: Option<(String, String)>,
    expected: Option<String>,
    change: Option<Value>,
) -> Result<Value> {
    let group = match area {
        "settings" => "advanced",
        "collections" | "appRoutes" | "ruleIndex" => "collections",
        _ => return Err(BAD.into()),
    };
    let raw = storage.raw(entry.id)?;
    let data = super::document_json(&raw)?;
    let path = storage.selection(entry.id);
    let mut selected: Selection = storage.overrides(entry.id)?;
    let mut patch = selected.extra.get(group).cloned().unwrap_or_default();
    let version = |changes: &Value, selected: &Selection| {
        let providers = selected
            .extra
            .get("collections")
            .filter(|_| group == "advanced")
            .and_then(|c| c.get("rule-providers"));
        revision(&raw, changes, providers)
    };
    if let Some(action) = change.as_ref() {
        if area == "ruleIndex"
            && (!matches!(
                action["section"].as_str(),
                Some("rules" | "rule-providers" | "sub-rules")
            ) || action["kind"] == "routeApp"
                || detail.is_some())
        {
            return Err(BAD.into());
        }
        if area == "appRoutes" && (action["section"] != "rules" || action["kind"] != "routeApp") {
            return Err(BAD.into());
        }
        if !active || expected.as_deref() != Some(&version(&patch, &selected)?) {
            return Err(STALE.into());
        }
        patch = if group == "advanced" {
            change_settings(&data, &patch, action, &mut selected)?
        } else {
            // 引用校验使用当前生效的 DNS 和 TUN 字段，兼容用户已添加或已移除的规则集引用。
            let mut effective;
            let context = if let Some(fields) = selected.extra.get("advanced") {
                effective = data.clone();
                apply_fields(&mut effective, &overlay(fields)?)?;
                &effective
            } else {
                &data
            };
            let next = collections::change(context, &patch, action)?;
            if matches!(action["section"].as_str(), Some("proxies" | "proxy-groups")) {
                collections::sync_preferences(&data, &patch, &next, &mut selected)?;
            }
            next
        };
        if patch.as_object().is_none_or(|m| m.is_empty()) {
            selected.extra.remove(group);
            patch = Value::Null;
        } else {
            selected.extra.insert(group.into(), patch.clone());
        }
    }
    let mut view = if group == "advanced" {
        let mut settings = settings_view(&data, &overlay(&patch)?)?;
        let collections = selected.extra.get("collections").unwrap_or(&Value::Null);
        RuleSets::load(&data, collections)?.present(&mut settings)?;
        settings
    } else if area == "appRoutes" {
        collections::route_view(&data, &patch)?
    } else if area == "ruleIndex" {
        collections::rule_index(&data, &patch, detail)?
    } else {
        collections::view(&data, &patch)?
    };
    view["revision"] = json!(version(&patch, &selected)?);
    let mut result = json!({"view":view});
    if change.is_some() {
        let selection = json!(selected);
        let profile = super::profile_view(entry, &raw, &selection)?;
        // 断开时同样检查三类代理端口；此处构造方案不会创建内核、占用端口或连接服务。
        crate::mihomo::proxy::plan(entry.id, &raw, selection, &storage.local)?;
        commit(storage, active, &[&path], || {
            storage.save_selection(entry.id, &selected)
        })?;
        result["profile"] = profile;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistence_flags_and_test_prefs_follow_independently() {
        let cloud = json!({"profile":{"store-selected":true,"store-fake-ip":true}});
        let mut selected = Selection::default();
        selected.delay.change("batchSize", Some(json!(16))).unwrap();
        selected.choices.insert("G".into(), "QA".into());
        let patch = change_settings(
            &cloud,
            &Value::Null,
            &json!({"kind":"set","key":"profile.store-fake-ip","value":false}),
            &mut selected,
        )
        .unwrap();
        let mut effective = cloud.clone();
        apply_fields(&mut effective, &overlay(&patch).unwrap()).unwrap();
        assert_eq!(effective["profile"]["store-selected"], true);
        assert_eq!(effective["profile"]["store-fake-ip"], false);
        assert_eq!(json!(selected)["delay"], json!({"batchSize":16}));
        change_settings(&cloud, &patch, &json!({"kind":"restore"}), &mut selected).unwrap();
        assert!(json!(selected).get("delay").is_none());
        assert_eq!(selected.choices["G"], "QA");
    }

    #[test]
    fn defaults_omit_fields_and_nested_edits_ignore_new_cloud_siblings() {
        let mut data = json!({"dns":{"enable":true,"nameserver":["a"],"nameserver-policy":{"one.test":"old","two.test":"old"}},"tun":{"enable":false,"mtu":1280}});
        let mut selection = Selection::default();
        let mut patch = Value::Null;
        for (key, value) in [
            ("dns.enable", json!(false)),
            ("port", json!(0)),
            ("dns.nameserver", json!([])),
            (
                "dns.nameserver-policy",
                json!({"one.test":"local","two.test":"old"}),
            ),
            ("sniffer.sniff.HTTP.ports", json!([80, "8000-8100"])),
        ] {
            patch = change_settings(
                &data,
                &patch,
                &json!({"kind":"set","key":key,"value":value}),
                &mut selection,
            )
            .unwrap();
        }
        data["dns"]["nameserver-policy"] =
            json!({"one.test":"new","two.test":"new","third.test":"also new"});
        data["tun"]["mtu"] = json!(1450);
        let mut result = data.clone();
        apply_fields(&mut result, &overlay(&patch).unwrap()).unwrap();
        assert_eq!(
            result["dns"]["nameserver-policy"],
            json!({"one.test":"local","two.test":"new","third.test":"also new"})
        );
        assert_eq!(result["dns"]["enable"], false);
        assert_eq!(result["dns"]["nameserver"], json!([]));
        assert_eq!(result["port"], 0);
        assert_eq!(
            result["sniffer"]["sniff"]["HTTP"]["ports"],
            json!(["80", "8000-8100"])
        );
        assert_eq!(result["tun"], data["tun"]);
        assert!(result.get("mixed-port").is_none());
        let next = change_settings(
            &data,
            &patch,
            &json!({"kind":"restore","key":"dns.enable"}),
            &mut selection,
        )
        .unwrap();
        let view = settings_view(&data, &overlay(&next).unwrap()).unwrap();
        assert_eq!(view["effective"]["dns.enable"], true);
        assert_eq!(view["effective"]["port"], 0);
        assert_eq!(view["overridden"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn listener_edit_keeps_cloud_changes_and_does_not_store_unchanged_credentials() {
        let source =
            json!([{"name":"web","type":"http","port":8000,"users":[{"password":"original"}]}]);
        let mut input = source.clone();
        input[0]["port"] = json!(9000);
        let delta = entry_delta("listeners", &source, &input, None).unwrap();
        assert!(!json!(delta).to_string().contains("original"));
        let mut updated = json!([{"name":"new","type":"socks","port":8010},{"name":"web","port":7000,"users":[{"password":"rotated"}]}]);
        merge_value("listeners", &mut updated, &delta).unwrap();
        assert_eq!(updated[1]["users"][0]["password"], "rotated");
        assert_eq!(updated[1]["port"], 9000);
        assert_eq!(updated[0]["port"], 8010);
    }

    /// 云端更新恰好等于本地值时，继续编辑其他域名或监听器属性，之后仍需保留用户修改。
    #[test]
    fn sibling_edits_do_not_unpin_a_coincident_cloud_value() {
        let mut data = json!({"hosts":{"one":"a","remove":"hidden"},"listeners":[{"name":"web","type":"http","port":8000,"udp":false}]});
        let mut selection = Selection::default();
        let mut patch = Value::Null;
        for update in [false, true] {
            let mut hosts = json!({"one":"mine"});
            let mut listeners = json!([{"name":"web","type":"http","port":8111,"udp":false}]);
            if update {
                data["hosts"] = hosts.clone();
                data["listeners"] = listeners.clone();
                hosts["two"] = json!("local");
                listeners[0]["udp"] = json!(true);
            }
            for (key, value) in [("hosts", hosts), ("listeners", listeners)] {
                patch = change_settings(
                    &data,
                    &patch,
                    &json!({"kind":"set","key":key,"value":value}),
                    &mut selection,
                )
                .unwrap();
            }
        }
        data["hosts"] = json!({"one":"latest","remove":"back","another":"fresh"});
        data["listeners"][0]["port"] = json!(8888);
        data["listeners"][0]["listen"] = json!("127.0.0.1");
        apply_fields(&mut data, &overlay(&patch).unwrap()).unwrap();
        assert_eq!(
            data["hosts"],
            json!({"one":"mine","two":"local","another":"fresh"})
        );
        assert_eq!(
            data["listeners"][0],
            json!({"name":"web","type":"http","port":8111,"udp":true,"listen":"127.0.0.1"})
        );
    }

    #[test]
    fn field_guard_rejects_bad_types_and_reserved_paths() {
        for (key, val) in [
            ("external-controller", json!("bad")),
            ("dns.enable", json!("false")),
            ("port", json!(65536)),
            ("listeners", json!([{"name":"other","type":"tun"}])),
            ("sniffer.sniff.HTTP.ports", json!(["xyz"])),
        ] {
            assert!(validate(key, val).is_err());
        }
        let mut v = json!({"dns":"bad"});
        assert!(leaf(&mut v, "dns.enable").is_err());
        let keys = fields().map(|(key, _)| *key).collect::<HashSet<_>>();
        assert_eq!(keys.len(), fields().count());
    }
}
