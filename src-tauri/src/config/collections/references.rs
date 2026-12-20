//! 各集合中同名项可以属于不同命名空间。投影、反向编辑和引用检查共用同一组字段解析逻辑。
use super::{Aliases, DUPLICATE, INVALID, REFERENCED, Result, Rows};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const DUPLICATE_SET: &str = "集合或子规则名称已存在";
const CYCLE: &str = "子规则存在循环引用";
const DUPLICATE_DNS: &str = "规则集合更名后 DNS 策略键重复";

/// 节点和策略组共用策略名，其他三类集合分别解析，禁止按文本做全局替换。
#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Kind {
    Policy,
    ProxySet,
    RuleSet,
    Sub,
}
use Kind::{Policy, ProxySet, RuleSet, Sub};

impl Kind {
    /// 区分删除已引用项和新增悬空引用，便于用户定位应当修改的配置。
    fn removed(self) -> &'static str {
        match self {
            Policy => REFERENCED,
            ProxySet => "请先修改引用此代理集合的配置",
            RuleSet => "请先修改引用此规则集合的配置",
            Sub => "请先修改引用此子规则的配置",
        }
    }

    /// 内置策略和运行时提供者的节点名不能只凭静态配置判定缺失。
    fn missing(self) -> &'static str {
        match self {
            Policy => REFERENCED,
            ProxySet => "引用的代理集合不存在",
            RuleSet => "引用的规则集合不存在",
            Sub => "引用的子规则不存在",
        }
    }
}

/// 访问者只接收一个真实引用名称。返回 None 表示保留当前文字。
type Visit<'a> = dyn FnMut(Kind, &str) -> Result<Option<String>> + 'a;

/// 按来源命名空间仅替换一次，连续改名不重复套用新名称。
fn translate(changes: &Aliases, kind: Kind, target: &str) -> Result<Option<String>> {
    let names = match kind {
        Policy => &changes.policies,
        ProxySet => &changes.proxies,
        RuleSet => &changes.rules,
        Sub => &changes.subs,
    };
    match names.get(target) {
        Some(next) if next.is_empty() => Err(kind.removed().into()),
        Some(next) if next != target => Ok(Some(next.clone())),
        _ => Ok(None),
    }
}

/// 仅改动原始文本中的字段切片，保留其上下文、空格、大小写及附加参数。
fn replace<'a>(
    text: &'a str,
    parts: impl IntoIterator<Item = (Kind, &'a str)>,
    visit: &mut Visit<'_>,
) -> Result<Option<String>> {
    let mut edits = Vec::new();
    for (kind, field) in parts {
        let field = field.trim();
        if field.is_empty() {
            continue;
        }
        if let Some(next) = visit(kind, field)? {
            // field 一律来自 text 的 split/trim 切片，不在任意用户字符串中搜索同名子串。
            let start = field.as_ptr().addr() - text.as_ptr().addr();
            edits.push((start..start + field.len(), next));
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut result = text.to_owned();
    for (range, next) in edits {
        result.replace_range(range, &next);
    }
    Ok(Some(result))
}

/// 逻辑规则的条件由括号分隔，只有真正的 RULE-SET 子条件引用集合。
/// 使用显式栈，避免递归处理深层条件，正则内部的括号和逗号不作为规则再次展开。
fn conditions<'a>(text: &'a str, fields: &mut Vec<(Kind, &'a str)>) {
    let mut pending = vec![text];
    while let Some(expr) = pending.pop() {
        let expr = expr.trim();
        if expr.starts_with('(') {
            let mut depth = 0usize;
            let mut start = 0;
            for (i, c) in expr.char_indices() {
                if c == '(' {
                    if depth == 0 {
                        start = i + 1;
                    }
                    depth += 1;
                } else if c == ')' && depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        pending.push(&expr[start..i]);
                    }
                }
            }
        } else if let Some((kind, rest)) = expr.split_once(',') {
            match kind.trim().to_ascii_uppercase().as_str() {
                "RULE-SET" => fields.push((RuleSet, first(rest))),
                "AND" | "OR" | "NOT" => pending.push(rest),
                _ => (),
            }
        }
    }
}

/// 读取逗号分隔字段，不把 no-resolve、src 等参数当作策略名。
fn first(text: &str) -> &str {
    text.split_once(',').map_or(text, |(head, _)| head)
}

/// 解析目标时跳过尾部参数。逻辑条件里的集合引用单独处理。
/// fake-ip-filter 中的 real-ip / fake-ip 是处理动作，不属于代理名称。
fn rule(text: &str, has_policy: bool, visit: &mut Visit<'_>) -> Result<Option<String>> {
    let Some((kind, rest)) = text.split_once(',') else {
        return Ok(None);
    };
    let mut fields = Vec::new();
    let kind = kind.trim().to_ascii_uppercase();
    match kind.as_str() {
        "MATCH" => {
            if has_policy {
                fields.push((Policy, first(rest)));
            }
        }
        "AND" | "OR" | "NOT" | "SUB-RULE" | "DOMAIN-REGEX" | "PROCESS-NAME-REGEX"
        | "PROCESS-PATH-REGEX" => {
            if let Some((payload, target)) = crate::subscriptions::rule_target(&kind, rest) {
                if has_policy {
                    fields.push((if kind == "SUB-RULE" { Sub } else { Policy }, target));
                }
                if matches!(kind.as_str(), "AND" | "OR" | "NOT" | "SUB-RULE") {
                    conditions(payload, &mut fields);
                }
            }
        }
        _ => {
            if kind == "RULE-SET" {
                fields.push((RuleSet, first(rest)));
            }
            if has_policy && let Some((_, tail)) = rest.split_once(',') {
                fields.push((Policy, first(tail)));
            }
        }
    }
    replace(text, fields, visit)
}

/// 仅访问字符串；云端扩展字段和其他类型均保持原样。
fn string(value: &mut Value, edit: impl FnOnce(&str) -> Result<Option<String>>) -> Result<()> {
    if let Value::String(s) = value
        && let Some(next) = edit(s)?
    {
        *s = next;
    }
    Ok(())
}

/// 部分 YAML 字段既支持单值也支持数组，不改变原来的容器形状。
fn each(value: Option<&mut Value>, mut edit: impl FnMut(&mut Value) -> Result<()>) -> Result<()> {
    match value {
        Some(Value::Array(entries)) => {
            for row in entries {
                edit(row)?;
            }
        }
        Some(item) => edit(item)?,
        None => (),
    }
    Ok(())
}

/// 名称字段只进行精确匹配，过滤器、URL、证书等相邻字段保持不动。
fn field(value: &mut Value, key: &str, kind: Kind, visit: &mut Visit<'_>) -> Result<()> {
    each(value.get_mut(key), |item| string(item, |s| visit(kind, s)))
}

/// 三种行集合和三种具名集合共用的引用路径，检查和投影使用同一份定义。
fn row(key: &str, value: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    match key {
        "proxies" => field(value, "dialer-proxy", Policy, visit)?,
        "proxy-groups" => {
            for k in ["proxies", "empty-fallback", "dialer-proxy"] {
                field(value, k, Policy, visit)?;
            }
            field(value, "use", ProxySet, visit)?;
        }
        "rules" => string(value, |s| rule(s, true, visit))?,
        "sub-rules" => each(value.get_mut("rules"), |item| {
            string(item, |s| rule(s, true, visit))
        })?,
        "proxy-providers" | "rule-providers" => {
            field(value, "proxy", Policy, visit)?;
            if key == "proxy-providers" {
                field(value, "dialer-proxy", Policy, visit)?;
                for k in ["override", "payload"] {
                    each(value.get_mut(k), |item| {
                        field(item, "dialer-proxy", Policy, visit)
                    })?;
                }
            }
        }
        _ => (),
    }
    Ok(())
}

/// 修改投影使用正向名称，保存表单时用反向名称还原云端引用。
pub(super) fn rewrite(key: &str, value: &mut Value, changes: &Aliases) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    row(key, value, &mut |kind, target| {
        translate(changes, kind, target)
    })
}

/// sniffer 和 DNS 使用 rule-set:a,b 这样的集合引用，域名及表达式内容不应被替换。
fn set_list(text: &str, visit: &mut Visit<'_>) -> Result<Option<String>> {
    if let Some((prefix, rest)) = text.split_once(':')
        && prefix.trim().eq_ignore_ascii_case("rule-set")
    {
        return replace(text, rest.split(',').map(|s| (RuleSet, s)), visit);
    }
    Ok(None)
}

/// DNS 地址的片段可指定出站代理，ecs 等带等号的参数不属于代理名。
fn nameserver(value: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    string(value, |text| {
        let (url, params) = text.split_once('#').unwrap_or((text, ""));
        let mut fields = Vec::new();
        if let Some((scheme, host)) = url.split_once("://")
            && matches!(scheme, "ts" | "tailscale" | "et" | "easytier")
        {
            fields.push((Policy, host.split(['/', '?']).next().unwrap_or_default()));
        }
        // Mihomo 采用最后一个无等号参数。只对代理名解码，保留其余查询参数与片段字面量。
        if let Some(param) = params.rsplit('&').find(|s| !s.contains('='))
            && param != "RULES"
        {
            fields.push((Policy, param));
        }
        replace(text, fields, &mut |kind, raw| {
            let Ok(std::borrow::Cow::Owned(decoded)) =
                percent_encoding::percent_decode_str(raw).decode_utf8()
            else {
                return visit(kind, raw);
            };
            Ok(visit(kind, &decoded)?.map(|next| {
                percent_encoding::utf8_percent_encode(&next, percent_encoding::NON_ALPHANUMERIC)
                    .to_string()
            }))
        })
    })
}

/// DNS 策略的集合名位于键中，重建映射保留原顺序，并阻止重名覆盖另一条策略。
fn dns_links(dns: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    for key in [
        "nameserver",
        "fallback",
        "default-nameserver",
        "proxy-server-nameserver",
        "direct-nameserver",
    ] {
        each(dns.get_mut(key), |v| nameserver(v, visit))?;
    }
    for key in ["nameserver-policy", "proxy-server-nameserver-policy"] {
        if let Some(Value::Object(map)) = dns.get_mut(key) {
            let mut next = serde_json::Map::new();
            for (name, mut servers) in std::mem::take(map) {
                let name = set_list(&name, visit)?.unwrap_or(name);
                each(Some(&mut servers), |v| nameserver(v, visit))?;
                if next.insert(name, servers).is_some() {
                    return Err(DUPLICATE_DNS.into());
                }
            }
            *map = next;
        }
    }
    let rules = dns.get("fake-ip-filter-mode").and_then(Value::as_str) == Some("rule");
    each(dns.get_mut("fake-ip-filter"), |item| {
        string(item, |s| {
            if rules {
                rule(s, false, visit)
            } else {
                set_list(s, visit)
            }
        })
    })
}

/// 全局 TUN 与独立 TUN 监听器使用同一对路由集合字段。
fn tun_links(value: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    for key in ["route-address-set", "route-exclude-address-set"] {
        field(value, key, RuleSet, visit)?;
    }
    Ok(())
}

/// 仅处理六个已投影集合之外的配置，不会再次套用别名。
pub(super) fn related(data: &mut Value, changes: &Aliases) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let visit = &mut |kind, target: &str| translate(changes, kind, target);
    if let Some(dns) = data.get_mut("dns") {
        dns_links(dns, visit)?;
    }
    if let Some(tun) = data.get_mut("tun") {
        tun_links(tun, visit)?;
    }
    if let Some(sniffer) = data.get_mut("sniffer") {
        for key in [
            "force-domain",
            "skip-domain",
            "skip-src-address",
            "skip-dst-address",
        ] {
            each(sniffer.get_mut(key), |v| string(v, |s| set_list(s, visit)))?;
        }
    }
    if let Some(ntp) = data.get_mut("ntp") {
        field(ntp, "dialer-proxy", Policy, visit)?;
    }
    each(data.get_mut("listeners"), |v| {
        field(v, "proxy", Policy, visit)?;
        field(v, "rule", Sub, visit)?;
        if v.get("type").and_then(Value::as_str) == Some("tun") {
            tun_links(v, visit)?;
        }
        Ok(())
    })?;
    each(data.get_mut("tunnels"), |v| {
        field(v, "proxy", Policy, visit)?;
        string(v, |s| {
            let mut parts = s.split(',');
            if let Some(policy) = parts.nth(3)
                && parts.next().is_none()
            {
                return replace(s, [(Policy, policy)], visit);
            }
            Ok(None)
        })
    })
}

/// 值中可能含有本地别名，跨集合相互引用则始终以原名保存，两者都需要独立判重。
fn identities(rows: &Rows, check: bool) -> Result<HashSet<(Kind, &str)>> {
    let mut now = HashSet::new();
    let mut origins = HashSet::new();
    for (key, kind) in [
        ("proxies", Policy),
        ("proxy-groups", Policy),
        ("proxy-providers", ProxySet),
        ("rule-providers", RuleSet),
        ("sub-rules", Sub),
    ] {
        for item in rows[key].iter().filter(|v| v.active()) {
            let unique = origins.insert((kind, item.initial()));
            if check {
                let name = item.value["name"].as_str().ok_or(INVALID)?;
                if !unique || !now.insert((kind, name)) {
                    return Err(if kind == Policy {
                        DUPLICATE
                    } else {
                        DUPLICATE_SET
                    }
                    .into());
                }
            }
        }
    }
    Ok(origins)
}

/// 只记录缺失引用与子规则之间的有向边，不保存完整行或凭据。
#[derive(Default)]
struct Graph {
    /// 原配置不认识的扩展引用按来源行区分，已有问题不阻止编辑其他项。
    missing: HashSet<(&'static str, String, Kind, String)>,
    /// 边两端均用原始名，重命名不会被误判成新增依赖。
    edges: HashSet<(String, String)>,
}

impl Graph {
    /// 逐行检查实际引用，删除目标后仍被使用时返回具体对象类型。
    fn read(rows: &Rows, known: &HashSet<(Kind, &str)>, removed: &Aliases) -> Result<Self> {
        let mut graph = Self::default();
        for (&key, items) in rows {
            // 这些行仅引用策略。未删除策略时不必复制节点凭据或整份内联集合。
            if removed.policies.is_empty()
                && matches!(key, "proxies" | "proxy-providers" | "rule-providers")
            {
                continue;
            }
            for item in items.iter().filter(|v| v.active()) {
                let mut inspect = |kind, target: &str| {
                    translate(removed, kind, target)?;
                    if kind == Sub && key == "sub-rules" {
                        graph.edges.insert((item.initial().into(), target.into()));
                    }
                    if kind != Policy && !known.contains(&(kind, target)) {
                        graph
                            .missing
                            .insert((key, item.id.clone(), kind, target.into()));
                    }
                    Ok(None)
                };
                if key == "rules" {
                    if let Some(text) = item.value.as_str() {
                        rule(text, true, &mut inspect)?;
                    }
                } else {
                    row(key, &mut item.value.clone(), &mut inspect)?;
                }
            }
        }
        Ok(graph)
    }

    /// 仅检查新增的边能否沿当前引用链回到自身，兼容未修改的旧配置。
    fn check(&self, previous: &Self) -> Result<()> {
        if let Some((_, _, kind, _)) = self.missing.difference(&previous.missing).next() {
            return Err(kind.missing().into());
        }
        let mut targets: HashMap<&str, Vec<&str>> = HashMap::new();
        for (src, dst) in &self.edges {
            targets.entry(src).or_default().push(dst);
        }
        for (src, dst) in self.edges.difference(&previous.edges) {
            let mut seen = HashSet::new();
            let mut pending = vec![dst.as_str()];
            while let Some(node) = pending.pop() {
                if node == src {
                    return Err(CYCLE.into());
                }
                if seen.insert(node)
                    && let Some(children) = targets.get(node)
                {
                    pending.extend(children.iter().copied());
                }
            }
        }
        Ok(())
    }
}

/// 统一校验删除、重命名、编辑和恢复操作。只检查修改引入的问题，避免冻结当前云端内容。
pub(super) fn verify(data: &Value, previous: &Rows, updated: &Rows) -> Result<()> {
    super::routing::check_behavior(data, previous, updated)?;
    let prior = identities(previous, false)?;
    let known = identities(updated, true)?;
    let mut removed = Aliases::default();
    for &(kind, name) in prior.difference(&known) {
        let map = match kind {
            Policy => &mut removed.policies,
            ProxySet => &mut removed.proxies,
            RuleSet => &mut removed.rules,
            Sub => &mut removed.subs,
        };
        map.insert(name.into(), String::new());
    }
    let after = Graph::read(updated, &known, &removed)?;
    if !after.edges.is_empty() || !after.missing.is_empty() {
        after.check(&Graph::read(previous, &prior, &Aliases::default())?)?;
    }
    let names = super::aliases(updated, false);
    if !removed.is_empty() || !names.rules.is_empty() {
        let mut links = json!({});
        for key in ["dns", "sniffer", "tun", "ntp", "listeners", "tunnels"] {
            if let Some(value) = data.get(key) {
                links[key] = value.clone();
            }
        }
        related(&mut links, &removed)?;
        related(&mut links, &names)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Patch, apply, change, materialize, view};
    use super::*;

    /// 从编辑视图经反向改名保存，再按最新云端内容投影，恢复后不残留引用副本。
    #[test]
    fn provider_and_subrule_renames_round_trip() {
        let mut data = json!({
            "proxy-providers":{"p":{"type":"http","url":"https://example.test/secret"}},
            "rule-providers":{"r":{"type":"inline","behavior":"domain","payload":["old.test"]}},
            "proxy-groups":[{"name":"G","type":"select","use":["p"]}],
            "sub-rules":{"s":["RULE-SET,r,G"]},"rules":["SUB-RULE,(RULE-SET,r),s"]
        });
        let mut patch = Value::Null;
        for (key, next) in [
            ("proxy-providers", "P2"),
            ("rule-providers", "R2"),
            ("sub-rules", "S2"),
        ] {
            let current = view(&data, &patch).unwrap();
            let item = &current[key][0];
            let mut value = item["value"].clone();
            value["name"] = json!(next);
            patch = change(
                &data,
                &patch,
                &json!({"section":key,"kind":"edit","id":item["id"],"value":value}),
            )
            .unwrap();
        }
        assert!(!patch.to_string().contains("secret"));
        data["rule-providers"]["r"]["payload"] = json!(["new.test"]);
        data["sub-rules"]["s"] = json!(["RULE-SET,r,G", "MATCH,DIRECT"]);
        let mut live = data.clone();
        apply(&mut live, &patch).unwrap();
        assert_eq!(live["proxy-groups"][0]["use"], json!(["P2"]));
        assert_eq!(live["rules"][0], "SUB-RULE,(RULE-SET,R2),S2");
        assert_eq!(live["rule-providers"]["R2"]["payload"], json!(["new.test"]));
        assert_eq!(
            live["sub-rules"]["S2"],
            json!(["RULE-SET,R2,G", "MATCH,DIRECT"])
        );
        for key in ["proxy-providers", "rule-providers", "sub-rules"] {
            patch = change(&data, &patch, &json!({"section":key,"kind":"reset"})).unwrap();
        }
        assert_eq!(patch, json!({}));
    }

    /// 参数不参与改名，嵌套条件中的规则集合和子规则目标仍需各自替换。
    #[test]
    fn rule_options_follow_the_actual_target() {
        let mut aliases = Aliases::default();
        for name in ["A", "no-resolve", "src"] {
            aliases.policies.insert(name.into(), "B".into());
        }
        aliases.subs.insert("A".into(), "S".into());
        aliases.rules.insert("r".into(), "R".into());
        for kind in ["AND", "OR", "NOT", "SUB-RULE"] {
            for flags in ["no-resolve", "src", "src,no-resolve", "no-resolve,src"] {
                let mut value = json!(format!("{kind},((RULE-SET,r),(NETWORK,UDP)), A ,{flags}"));
                rewrite("rules", &mut value, &aliases).unwrap();
                let target = if kind == "SUB-RULE" { "S" } else { "B" };
                assert_eq!(
                    value,
                    format!("{kind},((RULE-SET,R),(NETWORK,UDP)), {target} ,{flags}")
                );
            }
        }
    }

    /// 独立 TUN 监听器引用的集合也不能改成域名或经典规则。
    #[test]
    fn tun_listener_requires_ip_routes() {
        for field in ["route-address-set", "route-exclude-address-set"] {
            let data = json!({"rule-providers":{"net":{"behavior":"ipcidr"}},
                "listeners":[{"type":"tun",(field):["net"]}]});
            let old = materialize(&data, &Patch::new()).unwrap();
            let mut rows = materialize(&data, &Patch::new()).unwrap();
            for behavior in ["domain", "classical"] {
                rows.get_mut("rule-providers").unwrap()[0].value["behavior"] = json!(behavior);
                assert!(super::super::routing::check_behavior(&data, &old, &rows).is_err());
            }
        }
    }

    /// 同名策略、两类集合、子规则分别改名，不能误改域名、表达式、参数或出站名。
    #[test]
    fn separate_namespaces_in_nested_rules() {
        let mut aliases = Aliases::default();
        aliases.policies.insert("A".into(), "出站".into());
        aliases.rules.insert("A".into(), "规则集".into());
        aliases.proxies.insert("A".into(), "节点集".into());
        aliases.subs.insert("A".into(), "子规则".into());
        let mut group = json!({"name":"G","proxies":["A","DIRECT"],"use":["A"],"filter":"A"});
        rewrite("proxy-groups", &mut group, &aliases).unwrap();
        assert_eq!(
            group,
            json!({"name":"G","proxies":["出站","DIRECT"],"use":["节点集"],"filter":"A"})
        );
        let mut sub = json!({"name":"test","rules":[
            "SUB-RULE,(AND,((RULE-SET,A),(OR,((DOMAIN,A),(RULE-SET,A,no-resolve))))),A",
            "RULE-SET, A , A ,no-resolve","DOMAIN-REGEX,(RULE-SET,A),A","MATCH,A"
        ]});
        rewrite("sub-rules", &mut sub, &aliases).unwrap();
        assert_eq!(
            sub["rules"],
            json!([
                "SUB-RULE,(AND,((RULE-SET,规则集),(OR,((DOMAIN,A),(RULE-SET,规则集,no-resolve))))),子规则",
                "RULE-SET, 规则集 , 出站 ,no-resolve",
                "DOMAIN-REGEX,(RULE-SET,A),出站",
                "MATCH,出站"
            ])
        );
        let mut provider = json!({"proxy":"A","payload":[{"dialer-proxy":"A","server":"A"}],"override":{"dialer-proxy":"A"}});
        rewrite("proxy-providers", &mut provider, &aliases).unwrap();
        assert_eq!(
            provider,
            json!({"proxy":"出站","payload":[{"dialer-proxy":"出站","server":"A"}],"override":{"dialer-proxy":"出站"}})
        );
    }

    /// 检查行外集合引用，包括 DNS 策略键、TUN、嗅探器和监听器，不改变域名或重复套用别名。
    #[test]
    fn links_follow_renames_and_detect_conflicts() {
        let mut aliases = Aliases::default();
        aliases.rules.insert("A".into(), "B".into());
        aliases.policies.insert("A".into(), "P".into());
        aliases.policies.insert("X Y".into(), "X Z".into());
        let mut server = json!({"dns":{"nameserver":["https://A#X%20Y&ecs=A"]}});
        related(&mut server, &aliases).unwrap();
        assert_eq!(server["dns"]["nameserver"][0], "https://A#X%20Z&ecs=A");
        aliases.subs.insert("A".into(), "R".into());
        let mut data = json!({
            "dns":{"nameserver-policy":{"rule-set:A,C":["https://A/dns-query#A&ecs=A"],"A":"A"},
                "fake-ip-filter-mode":"rule","fake-ip-filter":["RULE-SET,A,real-ip","DOMAIN,A,fake-ip"]},
            "tun":{"route-exclude-address-set":["A"]},
            "sniffer":{"skip-domain":["rule-set:A","A"]},
            "listeners":[{"type":"tun","route-address-set":["A"],"rule":"A"}],
            "tunnels":["tcp,127.0.0.1:20,localhost:21,A"],"rules":["MATCH,A"]
        });
        related(&mut data, &aliases).unwrap();
        assert_eq!(
            data["dns"]["nameserver-policy"],
            json!({"rule-set:B,C":["https://A/dns-query#P&ecs=A"],"A":"A"})
        );
        assert_eq!(
            data["dns"]["fake-ip-filter"],
            json!(["RULE-SET,B,real-ip", "DOMAIN,A,fake-ip"])
        );
        assert_eq!(data["tun"]["route-exclude-address-set"], json!(["B"]));
        assert_eq!(data["sniffer"]["skip-domain"], json!(["rule-set:B", "A"]));
        assert_eq!(
            data["listeners"][0],
            json!({"type":"tun","route-address-set":["B"],"rule":"R"})
        );
        assert_eq!(data["tunnels"][0], "tcp,127.0.0.1:20,localhost:21,P");
        assert_eq!(data["rules"][0], "MATCH,A");
        let mut conflict = json!({"dns":{"nameserver-policy":{"rule-set:A":"x","rule-set:B":"y"}}});
        assert_eq!(related(&mut conflict, &aliases).unwrap_err(), DUPLICATE_DNS);
    }

    /// 检查删除仍被使用的三类集合，包括仅由 TUN 引用的规则集合。
    #[test]
    fn referenced_sets_cannot_disappear() {
        let data = json!({
            "proxy-providers":{"p":{"proxy":"DIRECT"}},"rule-providers":{"r":{}},
            "proxy-groups":[{"name":"G","use":["p"]}],
            "sub-rules":{"s":["MATCH,DIRECT"]},"rules":["SUB-RULE,(NETWORK,TCP),s,no-resolve,src"],
            "tun":{"route-address-set":["r"]}
        });
        let old = materialize(&data, &Patch::new()).unwrap();
        for (key, kind) in [
            ("proxy-providers", ProxySet),
            ("rule-providers", RuleSet),
            ("sub-rules", Sub),
        ] {
            let mut rows = materialize(&data, &Patch::new()).unwrap();
            rows.get_mut(key).unwrap().clear();
            assert_eq!(verify(&data, &old, &rows).unwrap_err(), kind.removed());
        }
    }

    /// 既有的未知引用不阻止编辑其他项，新建缺失引用、自环和间接循环都应拒绝。
    #[test]
    fn subrule_graph_rejects_new_errors_only() {
        let data = json!({"rules":["RULE-SET,old,DIRECT"],
            "sub-rules":{"a":["SUB-RULE,(NETWORK,TCP),b"],"b":["MATCH,DIRECT"]}});
        let old = materialize(&data, &Patch::new()).unwrap();
        let mut rows = materialize(&data, &Patch::new()).unwrap();
        verify(&data, &old, &rows).unwrap();
        for (line, error) in [
            ("SUB-RULE,(NETWORK,TCP),a", CYCLE),
            ("SUB-RULE,(NETWORK,TCP),b", CYCLE),
            ("SUB-RULE,(NETWORK,TCP),c", Sub.missing()),
            ("RULE-SET,new,DIRECT", RuleSet.missing()),
        ] {
            let entry = rows
                .get_mut("sub-rules")
                .unwrap()
                .iter_mut()
                .find(|r| r.initial() == "b")
                .unwrap();
            entry.value["rules"] = json!([line]);
            assert_eq!(verify(&data, &old, &rows).unwrap_err(), error);
        }
    }
}
