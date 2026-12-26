//! 只对已合并的规则做离线判断。首条缺少上下文的规则会阻止后续规则被误报为命中。
pub(super) mod sandbox;
use crate::{
    mihomo::storage::RuleCache,
    subscriptions::{rule, rule_target, unsupported_classical},
};
use serde_json::{Value, json};
use std::net::IpAddr;

/// 未提供目标与提供了 IP 的语义不同，后者可以排除域名规则。
enum Target {
    Absent,
    Domain(String),
    Ip(IpAddr),
}

/// 仅接受单个主机名或 IP，不把带协议、端口的地址误当成可落入 MATCH 的域名。
fn target(input: &str) -> Option<Target> {
    let text = input.trim();
    if text.is_empty() {
        return Some(Target::Absent);
    }
    if let Ok(ip) = text.parse() {
        return Some(Target::Ip(ip));
    }
    let name = text.strip_suffix('.').unwrap_or(text);
    if name.chars().all(|c| c.is_ascii_digit() || c == '.')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    let host = reqwest::Url::parse(&format!("https://{name}")).ok()?;
    let domain = host.domain()?;
    (domain.len() <= 253
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-')
        }))
    .then(|| Target::Domain(domain.to_owned()))
}

/// 未知条件通过错误码返回给界面，不能按不匹配处理。
type Decision = Result<bool, &'static str>;

/// 模拟与冲突检查共用完整匹配的通配符，只有星号和问号有特殊含义。
pub(super) fn wildcard(pattern: &str) -> String {
    let escaped = regex::escape(pattern)
        .replace(r"\*", ".*")
        .replace(r"\?", ".");
    format!(r"\A{escaped}\z")
}

/// 原生正则无法解析的表达式留给内核判定。
fn compare(kind: &str, value: &str, pattern: &str) -> Decision {
    if kind.ends_with("-WILDCARD") {
        return compare("-REGEX", value, &wildcard(pattern));
    }
    if kind.ends_with("-REGEX") {
        return regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .map(|regex| regex.is_match(value))
            .map_err(|_| "runtime");
    }
    Ok(value.eq_ignore_ascii_case(pattern))
}

/// 只使用用户提供的进程信息，不探测磁盘。文件名足以排除部分路径规则。
fn process_matches(kind: &str, pattern: &str, process: &str) -> Decision {
    if process.is_empty() {
        return Ok(false);
    }
    let name = process.rsplit(['/', '\\']).next().unwrap_or_default();
    match kind {
        "PROCESS-NAME" | "PROCESS-NAME-WILDCARD" | "PROCESS-NAME-REGEX" => {
            compare(kind, name, pattern)
        }
        "PROCESS-PATH" | "PROCESS-PATH-WILDCARD" | "PROCESS-PATH-REGEX" => {
            if process == name {
                if kind != "PROCESS-PATH-REGEX" {
                    let file = pattern.rsplit(['/', '\\']).next().unwrap_or_default();
                    if !compare(kind, name, file)? {
                        return Ok(false);
                    }
                }
                return Err("path");
            }
            compare(kind, process, pattern)
        }
        _ => Err("runtime"),
    }
}

/// 比较同族地址的公共前缀，包含 /0 和精确主机地址。
fn contains(cidr: &str, ip: IpAddr) -> Decision {
    let (network, bits) = cidr.split_once('/').ok_or("runtime")?;
    let bits = bits.parse::<u32>().map_err(|_| "runtime")?;
    let network = network.parse::<IpAddr>().map_err(|_| "runtime")?;
    let width = if network.is_ipv4() { 32 } else { 128 };
    if bits > width {
        return Err("runtime");
    }
    Ok(match (ip, network) {
        (IpAddr::V4(a), IpAddr::V4(b)) => (u32::from(a) ^ u32::from(b)).leading_zeros() >= bits,
        (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(a) ^ u128::from(b)).leading_zeros() >= bits,
        _ => false,
    })
}

/// 与规则页共用解析逻辑，额外保留 IP 规则的 src 和 no-resolve 参数。
fn evaluate(raw: &str, process: Option<&str>, target: &Target) -> Decision {
    let (kind, rest) = raw.split_once(',').ok_or("runtime")?;
    let kind = kind.trim().to_ascii_uppercase();
    let (pattern, policy) = rule_target(&kind, rest).ok_or("runtime")?;
    let pattern = pattern.trim();
    if policy.trim().is_empty() || pattern.is_empty() {
        return Err("runtime");
    }
    condition(&kind, pattern, rest.split(',').skip(2), process, target)
}

/// 主表有策略列，classical 集合没有。分别解析参数后共用相同的条件判断。
fn condition<'a>(
    kind: &str,
    pattern: &str,
    flags: impl Iterator<Item = &'a str> + Clone,
    process: Option<&str>,
    target: &Target,
) -> Decision {
    if kind == "MATCH" {
        return Ok(true);
    }
    if kind.starts_with("PROCESS-") {
        // 单条模拟未填写进程时主动跳过。历史推演缺失进程时不能排除优先规则。
        return process_matches(kind, pattern, process.ok_or("process")?);
    }
    if kind == "DOMAIN" || kind.starts_with("DOMAIN-") || kind == "GEOSITE" {
        let domain = match target {
            Target::Absent => return Err("target"),
            Target::Ip(_) => return Ok(false),
            Target::Domain(name) => name,
        };
        return match kind {
            "DOMAIN" | "DOMAIN-REGEX" | "DOMAIN-WILDCARD" => compare(kind, domain, pattern),
            "DOMAIN-SUFFIX" => Ok(domain
                .strip_suffix(&pattern.to_ascii_lowercase())
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))),
            "DOMAIN-KEYWORD" => Ok(domain.contains(&pattern.to_ascii_lowercase())),
            _ => Err("runtime"),
        };
    }
    if matches!(kind, "IP-CIDR" | "IP-CIDR6" | "GEOIP" | "IP-ASN") {
        let flag = |name| flags.clone().any(|s| s.trim().eq_ignore_ascii_case(name));
        if flag("src") {
            return Err("runtime");
        }
        return match target {
            Target::Absent => Err("target"),
            Target::Domain(_) if flag("no-resolve") => Ok(false),
            Target::Domain(_) => Err("dns"),
            Target::Ip(ip) if kind.starts_with("IP-CIDR") => contains(pattern, *ip),
            Target::Ip(_) => Err("runtime"),
        };
    }
    Err("runtime")
}

/// 一个集合内的各条件共用策略，任一命中即可确定结果。只有全都未命中时才继续主表。
fn classical<'a>(
    rows: impl Iterator<Item = &'a str>,
    process: Option<&str>,
    target: &Target,
    no_resolve: bool,
) -> Decision {
    let mut result = Ok(false);
    for raw in rows {
        let row = raw.trim().trim_start_matches('\u{feff}');
        if row.is_empty()
            || row.starts_with(['#', ';'])
            || row.starts_with("//")
            || unsupported_classical(row)
        {
            continue;
        }
        let Some((kind, rest)) = row.split_once(',') else {
            result = Err("runtime");
            continue;
        };
        let kind = kind.trim().to_ascii_uppercase();
        let mut fields = rest.split(',');
        let pattern = if kind.ends_with("-REGEX") {
            // 正则量词中也可能有逗号，不能把后半段当作额外参数。
            rest.trim()
        } else {
            fields.next().unwrap_or_default().trim()
        };
        if pattern.is_empty() || kind == "MATCH" {
            result = Err("runtime");
            continue;
        }
        let flags = fields.chain(no_resolve.then_some("no-resolve"));
        match condition(&kind, pattern, flags, process, target) {
            Ok(true) => return Ok(true),
            Err(reason) => result = Err(reason),
            Ok(false) => (),
        }
    }
    result
}

/// 只用当前订阅已有的集合内容。缺少文件、未知格式或来源地址匹配都不能跳过。
fn rule_set(
    rest: &str,
    providers: &Value,
    load: impl FnOnce(&str, &Value) -> Option<std::sync::Arc<str>>,
    process: Option<&str>,
    target: &Target,
) -> Decision {
    let mut fields = rest.split(',').map(str::trim);
    let name = fields.next().ok_or("runtime")?;
    if fields.next().is_none_or(str::is_empty) || name.is_empty() {
        return Err("runtime");
    }
    let mut no_resolve = false;
    for flag in fields {
        if !flag.eq_ignore_ascii_case("no-resolve") {
            return Err("runtime");
        }
        no_resolve = true;
    }
    let provider = &providers[name];
    if provider["behavior"] != "classical" {
        return Err("runtime");
    }
    if provider["type"] == "inline" {
        let rows = provider["payload"].as_array().ok_or("runtime")?;
        if !rows.iter().all(Value::is_string) {
            return Err("runtime");
        }
        return classical(
            rows.iter().filter_map(Value::as_str),
            process,
            target,
            no_resolve,
        );
    }
    if provider["format"] != "text" {
        return Err("runtime");
    }
    let text = load(name, provider).ok_or("cache")?;
    if text.trim().is_empty() {
        return Err("cache");
    }
    classical(text.lines(), process, target, no_resolve)
}

/// 查找同样满足条件的后续域名规则，只解释进程规则的优先级，不改变结果。
fn later_domain(rows: &[Value], start: usize, target: &Target) -> Option<usize> {
    rows.iter()
        .enumerate()
        .skip(start)
        .find_map(|(index, row)| {
            let raw = row.as_str()?;
            let (kind, _) = raw.split_once(',')?;
            (kind.trim().to_ascii_uppercase().starts_with("DOMAIN")
                && evaluate(raw, Some(""), target) == Ok(true))
            .then_some(index + 1)
        })
}

/// 模拟时只解析主表实际访问的集合，不拉取远程内容。
pub(super) fn simulate_profile(
    data: &Value,
    root: &std::path::Path,
    id: uuid::Uuid,
    local: &[usize],
    process: &str,
    input: &str,
) -> Value {
    let cache = RuleCache::open(root, id, data);
    run(
        &data["rules"],
        &data["rule-providers"],
        cache.as_ref(),
        local,
        process,
        input,
    )
}

/// 返回原表中的一条规则和从 1 开始的位置。输入本身不回显、不记录。
fn run(
    rules: &Value,
    providers: &Value,
    cache: Option<&RuleCache>,
    local: &[usize],
    process: &str,
    input: &str,
) -> Value {
    let process = process.trim().trim_matches('"').trim();
    let Some(target) = target(input) else {
        return json!({"status":"invalid","reason":"invalidTarget"});
    };
    if process.is_empty() && matches!(target, Target::Absent) {
        return json!({"status":"invalid","reason":"empty"});
    }
    let rows = rules.as_array().map(Vec::as_slice).unwrap_or_default();
    for (index, row) in rows.iter().enumerate() {
        let Some(raw) = row.as_str() else {
            return json!({"status":"unknown","reason":"runtime"});
        };
        let decision = match raw.split_once(',') {
            Some((kind, rest)) if kind.trim().eq_ignore_ascii_case("RULE-SET") => rule_set(
                rest,
                providers,
                |_, provider| cache?.read(provider).map(Into::into),
                Some(process),
                &target,
            ),
            _ => evaluate(raw, Some(process), &target),
        };
        let reason = match decision {
            Ok(false) => continue,
            Ok(true) => None,
            Err(reason) => Some(reason),
        };
        let projected = rule(raw);
        let later = if reason.is_none()
            && matches!(target, Target::Domain(_))
            && projected["type"]
                .as_str()
                .is_some_and(|s| s.to_ascii_uppercase().starts_with("PROCESS-"))
        {
            later_domain(rows, index + 1, &target)
        } else {
            None
        };
        return json!({
            "status": if reason.is_some() {"unknown"} else {"match"},
            "reason":reason, "rule":projected, "position":index+1, "local":local.contains(&index), "later":later
        });
    }
    json!({"status":"none"})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 不需要集合的用例沿用纯内存规则表。
    fn simulate(rules: &Value, local: &[usize], process: &str, input: &str) -> Value {
        run(rules, &Value::Null, None, local, process, input)
    }

    /// 按云端复测的规则顺序创建独立缓存，既不联网也不读取用户订阅。
    #[test]
    fn cached_classical_sets_preserve_order_and_origin() {
        use crate::mihomo::storage::test_rule_cache;
        let dir = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        let mut data = json!({"rules":["PROCESS-NAME,a,DIRECT","PROCESS-NAME,b,DIRECT"]});
        for i in 3..=29 {
            data["rules"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("RULE-SET,r{i},group{i}")));
            data["rule-providers"][format!("r{i}")] = json!({"type":"http","behavior":"classical","format":"text",
                "path":format!("./rules/r{i}.list"),"url":format!("https://example.test/{i}")});
        }
        let lookup =
            |data: &Value, target| simulate_profile(data, dir.path(), id, &[28], "", target);
        assert_eq!(lookup(&data, "github.com")["reason"], "cache");
        let rules = test_rule_cache(dir.path(), id, &data).join("rules");
        std::fs::create_dir(&rules).unwrap();
        for i in 3..=29 {
            let list = match i {
                3 => {
                    "# LAN\nDOMAIN-SUFFIX,lan\nIP-CIDR,192.168.0.0/16,no-resolve\nIP-CIDR6,fc00::/7,no-resolve"
                }
                27 | 28 => "URL-REGEX,^https://github.com/\nPROCESS-NAME,x\nDOMAIN,example.test",
                29 => "DOMAIN-KEYWORD,github\nDOMAIN-SUFFIX,github.com",
                _ => "DOMAIN-SUFFIX,example.org",
            };
            std::fs::write(rules.join(format!("r{i}.list")), list).unwrap();
        }
        let result = lookup(&data, "github.com");
        assert_eq!(result["status"], "match");
        assert_eq!(result["position"], 29);
        assert_eq!(result["rule"]["policy"], "group29");
        assert_eq!(result["local"], true);
        assert_eq!(lookup(&data, "192.168.0.1")["position"], 3);
        assert_eq!(lookup(&data, "www.example.org")["position"], 4);
        std::fs::write(rules.join("r3.list"), "IP-CIDR,192.168.0.0/16").unwrap();
        assert_eq!(lookup(&data, "github.com")["reason"], "dns");
        data["rule-providers"]["r3"]["url"] = json!("https://example.test/replaced");
        assert_eq!(lookup(&data, "github.com")["reason"], "cache");
        data["rule-providers"]["r3"]["path"] = json!("../rules/r3.list");
        assert_eq!(lookup(&data, "github.com")["reason"], "cache");
    }

    /// 集合内未知条件不阻止同一策略的确定命中，但不允许跳过一个未决集合。
    #[test]
    fn inline_classical_decisions() {
        let providers = json!({"set":{"type":"inline","behavior":"classical","payload":["IP-CIDR,10.0.0.0/8","DOMAIN,github.com"]}});
        let lookup = |rule: &str, host: &str| {
            run(
                &json!([rule, "MATCH,DIRECT"]),
                &providers,
                None,
                &[],
                "",
                host,
            )
        };
        assert_eq!(
            lookup("RULE-SET,set,group", "github.com")["status"],
            "match"
        );
        assert_eq!(lookup("RULE-SET,set,group", "example.org")["reason"], "dns");
        assert_eq!(
            lookup("RULE-SET,set,group,no-resolve", "example.org")["position"],
            2
        );
        assert_eq!(
            lookup("RULE-SET,set,group,src", "github.com")["status"],
            "unknown"
        );
    }

    /// 不指定应用时跳过进程条件，后缀按标签边界匹配。
    #[test]
    fn target_alone() {
        let rules = json!([
            "PROCESS-PATH-REGEX,.*,REJECT",
            "PROCESS-NAME,web.exe,DIRECT",
            "DOMAIN-SUFFIX,Example.org,group",
            "MATCH,DIRECT"
        ]);
        assert_eq!(simulate(&rules, &[], "", "WWW.example.org.")["position"], 3);
        assert_eq!(simulate(&rules, &[], "", "badexample.org")["position"], 4);
        for bad in ["", "http://example.org", "999.1.1.1", "a..b", "host:80"] {
            assert_eq!(simulate(&rules, &[], "", bad)["status"], "invalid");
        }
    }

    /// 已确认的进程优先，不能用文件名猜测路径，也不跳过可能优先的目标规则。
    #[test]
    fn process_and_priority() {
        let rules = json!([
            r"PROCESS-PATH-WILDCARD,*\Work\wx?.exe,DIRECT",
            r"PROCESS-NAME-REGEX,^web[0-9]{1,3}\.exe$,group",
            "DOMAIN,test.org,DIRECT",
            "MATCH,REJECT"
        ]);
        assert_eq!(
            simulate(&rules, &[], "wx1.exe", "test.org")["reason"],
            "path"
        );
        assert_eq!(
            simulate(&rules, &[], r"C:\Work\wx1.exe", "test.org")["later"],
            3
        );
        assert_eq!(simulate(&rules, &[1], "/app/Web12.exe", "")["local"], true);
        assert_eq!(simulate(&rules, &[], "other", "")["reason"], "target");
    }

    /// 域名通配符、正则和关键字遵循原始顺序，不支持的表达式不偷跳到兜底规则。
    #[test]
    fn domain_patterns() {
        let rules = json!([
            "DOMAIN-WILDCARD,*.site?.org,one",
            r"DOMAIN-REGEX,^test[0-9]{2,3}\.org$,two",
            "DOMAIN-KEYWORD,example,three",
            "DOMAIN-REGEX,(?=foo),four",
            "MATCH,DIRECT"
        ]);
        for (domain, position) in [
            ("web.site1.org", 1),
            ("test12.org", 2),
            ("www.example.org", 3),
        ] {
            let result = simulate(&rules, &[], "", domain);
            assert_eq!(result["status"], "match");
            assert_eq!(result["position"], position);
        }
        assert_eq!(simulate(&rules, &[], "", "site1.org")["reason"], "runtime");
    }

    /// 不做 DNS 查询，地址前缀和 no-resolve 必须区分。
    #[test]
    fn ip_and_unknowns() {
        let rules = json!([
            "IP-CIDR,192.0.2.0/25,DIRECT,no-resolve",
            "IP-CIDR6,2001:db8::/32,DIRECT",
            "RULE-SET,custom,group",
            "MATCH,DIRECT"
        ]);
        assert_eq!(simulate(&rules, &[], "", "192.0.2.127")["position"], 1);
        assert_eq!(
            simulate(&rules, &[], "", "192.0.2.128")["reason"],
            "runtime"
        );
        assert_eq!(simulate(&rules, &[], "", "2001:db8::1")["position"], 2);
        let host = simulate(&rules, &[], "", "example.org");
        assert_eq!(host["reason"], "dns");
        assert_eq!(host["position"], 2);
        assert_eq!(
            simulate(&json!(["DOMAIN,example.org,DIRECT"]), &[], "", "other.org")["status"],
            "none"
        );
    }
}
