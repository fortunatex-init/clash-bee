//! 只对已合并的规则做离线判断。首条缺少上下文的规则会阻止后续规则被误报为命中。
use crate::subscriptions::{rule, rule_target};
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
fn evaluate(raw: &str, process: &str, target: &Target) -> Decision {
    let (kind, rest) = raw.split_once(',').ok_or("runtime")?;
    let kind = kind.trim().to_ascii_uppercase();
    let (pattern, policy) = rule_target(&kind, rest).ok_or("runtime")?;
    let pattern = pattern.trim();
    if policy.trim().is_empty() || pattern.is_empty() {
        return Err("runtime");
    }
    if kind == "MATCH" {
        return Ok(true);
    }
    if kind.starts_with("PROCESS-") {
        return process_matches(&kind, pattern, process);
    }
    if kind == "DOMAIN" || kind.starts_with("DOMAIN-") || kind == "GEOSITE" {
        let domain = match target {
            Target::Absent => return Err("target"),
            Target::Ip(_) => return Ok(false),
            Target::Domain(name) => name,
        };
        return match kind.as_str() {
            "DOMAIN" | "DOMAIN-REGEX" | "DOMAIN-WILDCARD" => compare(&kind, domain, pattern),
            "DOMAIN-SUFFIX" => Ok(domain
                .strip_suffix(&pattern.to_ascii_lowercase())
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))),
            "DOMAIN-KEYWORD" => Ok(domain.contains(&pattern.to_ascii_lowercase())),
            _ => Err("runtime"),
        };
    }
    if matches!(kind.as_str(), "IP-CIDR" | "IP-CIDR6" | "GEOIP" | "IP-ASN") {
        let flag = |name| {
            rest.split(',')
                .skip(2)
                .any(|s| s.trim().eq_ignore_ascii_case(name))
        };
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

/// 查找同样满足条件的后续域名规则，只解释进程规则的优先级，不改变结果。
fn later_domain(rows: &[Value], start: usize, target: &Target) -> Option<usize> {
    rows.iter()
        .enumerate()
        .skip(start)
        .find_map(|(index, row)| {
            let raw = row.as_str()?;
            let (kind, _) = raw.split_once(',')?;
            (kind.trim().to_ascii_uppercase().starts_with("DOMAIN")
                && evaluate(raw, "", target) == Ok(true))
            .then_some(index + 1)
        })
}

/// 返回原表中的一条规则和从 1 开始的位置。输入本身不回显、不记录。
pub(super) fn simulate(rules: &Value, local: &[usize], process: &str, input: &str) -> Value {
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
        let reason = match evaluate(raw, process, &target) {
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
