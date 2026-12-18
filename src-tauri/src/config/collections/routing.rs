//! 设置页只需可作为 IP 路由的集合名称。订阅中的下载地址、请求头和规则正文留在原生端。
use super::{Aliases, Result, Section, Value, related};
use serde_json::json;

const INVALID: &str = "请选择现有的 IP 网段规则集合";
const ROUTES: [&str; 2] = ["tun.route-address-set", "tun.route-exclude-address-set"];

/// 只用规则集合自己的命名空间，避免将同名的代理组或普通域名一并改名。
#[derive(Default)]
pub(crate) struct RuleSets {
    /// 按编辑器顺序提供使用 ipcidr 策略的集合。
    networks: Vec<String>,
    /// 订阅名到界面名及其逆映射。保存时以订阅名为准，运行时由集合层统一改名。
    display: Aliases,
    original: Aliases,
}

impl RuleSets {
    /// 读取当前订阅的集合元数据，忽略内联规则差量，避免打开设置时展开大规则集。
    pub(crate) fn load(data: &Value, patch: &Value) -> Result<Self> {
        let mut result = Self::default();
        let key = "rule-providers";
        let Some(changes) = patch.get(key) else {
            if let Some(map) = data[key].as_object() {
                for (name, value) in map {
                    if value["behavior"] == "ipcidr" {
                        result.networks.push(name.clone());
                    }
                }
            }
            return Ok(result);
        };
        let mut metadata = json!({});
        if let Some(map) = data[key].as_object() {
            for (name, value) in map {
                metadata[name] = json!({"behavior": value.get("behavior")});
            }
        }
        let metadata_changes: serde_json::Map<_, _> = changes
            .as_object()
            .ok_or(super::BROKEN)?
            .iter()
            .filter(|(k, _)| k.as_str() != "nested")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let section: Section =
            serde_json::from_value(Value::Object(metadata_changes)).map_err(|_| super::BROKEN)?;
        for row in section
            .entries(key, Some(&metadata))?
            .iter()
            .filter(|row| row.active())
        {
            let Some(name) = row.value["name"].as_str() else {
                continue;
            };
            if row.value["behavior"] == "ipcidr" {
                result.networks.push(name.to_owned());
            }
            if name != row.initial() {
                result
                    .display
                    .rules
                    .insert(row.initial().into(), name.into());
                result
                    .original
                    .rules
                    .insert(name.into(), row.initial().into());
            }
        }
        Ok(result)
    }

    /// 只转换内核能够识别的集合引用，域名、表达式、过滤器中的同名文字原样保留。
    fn transform(
        key: &str,
        value: &mut Value,
        mode: Option<&Value>,
        aliases: &Aliases,
    ) -> Result<()> {
        if aliases.rules.is_empty() || !Self::linked(key) {
            return Ok(());
        }
        let Some((group, field)) = key.split_once('.') else {
            return Ok(());
        };
        let mut data = json!({});
        if let Some(mode) = mode {
            data["dns"]["fake-ip-filter-mode"] = mode.clone();
        }
        data[group][field] = value.take();
        related(&mut data, aliases)?;
        *value = data[group][field].take();
        Ok(())
    }

    /// 配置项中支持集合名称的路径。其余字段不读取集合。
    pub(crate) fn linked(key: &str) -> bool {
        ROUTES.contains(&key)
            || matches!(
                key,
                "dns.nameserver-policy"
                    | "dns.proxy-server-nameserver-policy"
                    | "dns.fake-ip-filter"
                    | "sniffer.force-domain"
                    | "sniffer.skip-domain"
                    | "sniffer.skip-src-address"
                    | "sniffer.skip-dst-address"
            )
    }

    /// 给可编辑值应用别名，不改变订阅原文和是否本地接管的标记。
    pub(crate) fn present(&self, view: &mut Value) -> Result<()> {
        let mode = view["effective"].get("dns.fake-ip-filter-mode").cloned();
        if let Some(values) = view["effective"].as_object_mut() {
            for (key, value) in values {
                Self::transform(key, value, mode.as_ref(), &self.display)?;
            }
        }
        view["routeProviders"] = json!(self.networks);
        Ok(())
    }

    /// 路由清空后可以删除原有集合。若恢复云端路由会重新引用已移除的集合，先提示用户恢复集合。
    pub(crate) fn check_restore(
        data: &Value,
        changes: &Value,
        key: Option<&str>,
        overridden: impl Fn(&str) -> bool,
    ) -> Result<()> {
        if changes.get("rule-providers").is_none() {
            return Ok(());
        }
        let mut names = ROUTES
            .iter()
            .filter(|path| key.is_none_or(|k| k == **path) && overridden(path))
            .filter_map(|path| data["tun"][path.strip_prefix("tun.")?].as_array())
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| data["rule-providers"][name]["behavior"] == "ipcidr")
            .peekable();
        if names.peek().is_none() {
            return Ok(());
        }
        let current = Self::load(data, changes)?;
        for name in names {
            let display = current.display.rules.get(name).map_or(name, String::as_str);
            if !current.networks.iter().any(|entry| entry == display) {
                return Err("请先恢复云端 TUN 路由使用的 IP 网段规则集合".into());
            }
        }
        Ok(())
    }

    /// 地址集合只接受能提供 IP 网段的规则集合，防止拼写错误在开 TUN 时才暴露。
    pub(crate) fn normalize(
        &self,
        key: &str,
        value: &mut Value,
        mode: Option<&Value>,
    ) -> Result<()> {
        if ROUTES.contains(&key)
            && value.as_array().is_none_or(|entries| {
                entries
                    .iter()
                    .any(|entry| !self.networks.iter().any(|name| entry == name))
            })
        {
            return Err(INVALID.into());
        }
        Self::transform(key, value, mode, &self.original)
    }
}

/// 若原本可用的路由集合被更改为域名或经典规则，应先解除路由引用。
pub(super) fn check_behavior(
    data: &Value,
    previous: &super::Rows,
    updated: &super::Rows,
) -> Result<()> {
    let listeners = data["listeners"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["type"]
                .as_str()
                .is_some_and(|ty| ty.trim().eq_ignore_ascii_case("tun"))
        });
    let used: std::collections::HashSet<_> = std::iter::once(&data["tun"])
        .chain(listeners)
        .flat_map(|tun| [&tun["route-address-set"], &tun["route-exclude-address-set"]])
        .flat_map(|value| {
            value
                .as_array()
                .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
        })
        .filter_map(Value::as_str)
        .collect();
    if used.is_empty() {
        return Ok(());
    }
    let network = |item: &&super::Item| item.active() && item.value["behavior"] == "ipcidr";
    let prior: std::collections::HashSet<_> = previous["rule-providers"]
        .iter()
        .filter(network)
        .map(super::Item::initial)
        .collect();
    if updated["rule-providers"].iter().any(|row| {
        row.active()
            && row.value["behavior"] != "ipcidr"
            && used.contains(row.initial())
            && prior.contains(row.initial())
    }) {
        return Err("请先移除 TUN 对此规则集合的引用".into());
    }
    Ok(())
}
