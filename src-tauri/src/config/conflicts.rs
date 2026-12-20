//! 对合并后的主规则按顺序做静态检查。每条被覆盖的规则只报告最早的确定原因。
use crate::subscriptions::{rule, rule_target};
use serde_json::{Value, json};
use std::{collections::HashMap, net::IpAddr};

/// 保留源地址和 DNS 行为的差异，以免相似的 IP 或规则集条件被当成相同。
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Flags {
    source: bool,
    no_resolve: bool,
}

/// 规则下标按原表计数。域名按标签查找父后缀，IP 按前缀查找大网段。
#[derive(Default)]
struct Seen<'a> {
    exact: HashMap<(&'a str, Flags), HashMap<String, usize>>,
    networks: HashMap<(Flags, IpAddr, u8), usize>,
    patterns: HashMap<&'a str, (regex::RegexSet, Vec<usize>)>,
    fallback: Option<usize>,
}

/// 忽略 CIDR 的主机位，避免同一网段不同写法造成漏报。
fn network(ip: IpAddr, bits: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v) => {
            IpAddr::V4((u32::from(v) & !u32::MAX.checked_shr(bits.into()).unwrap_or(0)).into())
        }
        IpAddr::V6(v) => {
            IpAddr::V6((u128::from(v) & !u128::MAX.checked_shr(bits.into()).unwrap_or(0)).into())
        }
    }
}

/// 仅记录可以离线比较的条件，精确比较保留正则、策略、规则集名称的大小写。
impl<'a> Seen<'a> {
    /// 一次编译关键词和通配符集合，避免为每个域名逐条重建匹配器。
    /// 仅比较模式覆盖具体值，不猜测两条通配符或正则之间的包含关系。
    fn new(rows: &'a [Value]) -> Self {
        let mut groups = HashMap::<_, Vec<_>>::new();
        for (i, row) in rows.iter().enumerate() {
            let Some((kind, pattern, _, flags)) = row.as_str().and_then(parse) else {
                continue;
            };
            if flags != Flags::default() {
                continue;
            }
            let expression = match kind {
                "DOMAIN-KEYWORD" => regex::escape(pattern),
                "DOMAIN-WILDCARD" | "PROCESS-NAME-WILDCARD" | "PROCESS-PATH-WILDCARD" => {
                    super::simulation::wildcard(pattern)
                }
                _ => continue,
            };
            groups.entry(kind).or_default().push((expression, i));
        }
        let mut seen = Self::default();
        for (kind, items) in groups {
            let (expressions, positions): (Vec<_>, Vec<_>) = items.into_iter().unzip();
            if let Ok(set) = regex::RegexSetBuilder::new(expressions)
                .case_insensitive(true)
                .build()
            {
                seen.patterns.insert(kind, (set, positions));
            }
        }
        seen
    }

    /// 集合按原顺序构造，只取比待检查规则更早的匹配项。
    fn matching(&self, kind: &str, value: &str, index: usize) -> Option<usize> {
        let (set, positions) = self.patterns.get(kind)?;
        let i = positions[set.matches(value).iter().next()?];
        (i < index).then_some(i)
    }

    /// 精确条件查找只使用同一组选项。
    fn lookup(&self, kind: &str, value: &str) -> Option<usize> {
        self.exact
            .get(&(kind, Flags::default()))?
            .get(value)
            .copied()
    }

    /// 检查确定的包含关系。反向排列及仅部分重叠时，后面的规则仍有机会生效。
    fn broader(&self, kind: &str, value: &str, index: usize) -> Option<usize> {
        match kind {
            "DOMAIN" | "DOMAIN-SUFFIX" | "DOMAIN-KEYWORD" => {
                let mut first = self.matching("DOMAIN-KEYWORD", value, index);
                if kind == "DOMAIN" {
                    first = first
                        .into_iter()
                        .chain(self.matching("DOMAIN-WILDCARD", value, index))
                        .min();
                }
                if kind != "DOMAIN-KEYWORD" {
                    let mut label = value;
                    loop {
                        if let Some(i) = self.lookup("DOMAIN-SUFFIX", label) {
                            first = Some(first.map_or(i, |old: usize| old.min(i)));
                        }
                        let Some((_, rest)) = label.split_once('.') else {
                            break;
                        };
                        label = rest;
                    }
                }
                first
            }
            "PROCESS-NAME" => self.matching("PROCESS-NAME-WILDCARD", value, index),
            "PROCESS-PATH" => {
                let file = value.rsplit(['/', '\\']).next()?;
                self.lookup("PROCESS-NAME", file)
                    .into_iter()
                    .chain(self.matching("PROCESS-NAME-WILDCARD", file, index))
                    .chain(self.matching("PROCESS-PATH-WILDCARD", value, index))
                    .min()
            }
            _ => None,
        }
    }

    /// 返回最先覆盖的下标和条件是否等价。未知选项及需要子规则执行结果的情况不推断。
    fn visit(
        &mut self,
        kind: &'a str,
        pattern: &str,
        flags: Flags,
        index: usize,
    ) -> Option<(usize, bool)> {
        if let Some(old) = self.fallback {
            return Some((old, kind == "MATCH"));
        }
        if kind == "MATCH" {
            self.fallback = Some(index);
            return None;
        }
        if matches!(kind, "IP-CIDR" | "IP-CIDR6" | "SRC-IP-CIDR") {
            let (addr, bits) = pattern.split_once('/')?;
            let ip = addr.parse::<IpAddr>().ok()?;
            let bits = bits.parse::<u8>().ok()?;
            if bits > (if ip.is_ipv4() { 32 } else { 128 }) {
                return None;
            }
            // 更具体的子网可能更早出现，取实际排在最前的一条。
            let first = (0..=bits)
                .filter_map(|n| {
                    self.networks
                        .get(&(flags, network(ip, n), n))
                        .map(|&j| (j, n == bits))
                })
                .min_by_key(|pair| pair.0);
            if first.is_some() {
                return first;
            }
            self.networks
                .insert((flags, network(ip, bits), bits), index);
            return None;
        }
        let value = match kind {
            "DOMAIN"
            | "DOMAIN-SUFFIX"
            | "DOMAIN-KEYWORD"
            | "PROCESS-NAME"
            | "PROCESS-PATH"
            | "DOMAIN-WILDCARD"
            | "PROCESS-NAME-WILDCARD"
            | "PROCESS-PATH-WILDCARD" => pattern.to_ascii_lowercase(),
            _ => pattern.to_owned(),
        };
        let same = self
            .exact
            .get(&(kind, flags))
            .and_then(|seen| seen.get(&value))
            .copied();
        let broader = if flags == Flags::default() {
            self.broader(kind, &value, index)
        } else {
            None
        };
        let hit = same.into_iter().chain(broader).min();
        if let Some(old) = hit {
            return Some((old, Some(old) == same));
        }
        self.exact
            .entry((kind, flags))
            .or_default()
            .insert(value, index);
        None
    }
}

/// 条件原文可能包含逗号，尾部标志从已解析的策略后开始截取。
fn parse(raw: &str) -> Option<(&str, &str, &str, Flags)> {
    let (kind, rest) = raw.split_once(',')?;
    let kind = kind.trim();
    let (pattern, policy) = rule_target(kind, rest)?;
    let offset = if kind == "MATCH" {
        0
    } else {
        pattern.len() + 1
    };
    let tail = rest.get(offset + policy.len()..)?;
    let mut flags = Flags {
        source: kind.starts_with("SRC-"),
        ..Default::default()
    };
    for flag in tail.split(',').skip(1).map(str::trim) {
        match flag {
            "src" => flags.source = true,
            "no-resolve" => flags.no_resolve = true,
            _ => return None,
        }
    }
    let policy = policy.trim();
    if pattern.trim().is_empty() || policy.is_empty() || policy == "PASS" || kind == "SUB-RULE" {
        return None;
    }
    Some((kind, pattern.trim(), policy, flags))
}

/// 只返回有问题的行供前端核对旧快照，避免重复发送被多条规则引用的同一进程路径。
pub(super) fn check(rules: &Value, local: &[usize]) -> Value {
    let rows = rules.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut seen = Seen::new(rows);
    let mut issues = Vec::new();
    let mut references = serde_json::Map::new();
    for (index, row) in rows.iter().enumerate() {
        let Some((kind, pattern, policy, flags)) = row.as_str().and_then(parse) else {
            continue;
        };
        let Some((old, equal)) = seen.visit(kind, pattern, flags, index) else {
            continue;
        };
        for n in [old, index] {
            references.entry((n + 1).to_string()).or_insert_with(|| {
                let mut data = rule(rows[n].as_str().unwrap_or_default());
                data["local"] = json!(local.binary_search(&n).is_ok());
                data
            });
        }
        let issue = if !equal {
            "shadow"
        } else if references[&(old + 1).to_string()]["policy"] == policy {
            "duplicate"
        } else {
            "conflict"
        };
        issues.push(json!({"kind":issue,"first":old+1,"last":index+1}));
    }
    json!({"total":rows.len(),"issues":issues,"rules":references})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 首条生效规则决定类别，重复项不再与后面的规则两两报错。
    #[test]
    fn checks_order_and_sources() {
        let rules = json!([
            "PROCESS-NAME,wx.exe,DIRECT",
            "PROCESS-NAME,WX.exe,Group",
            "PROCESS-NAME,wx.exe,DIRECT",
            r"PROCESS-PATH,C:\app\wx.exe,DIRECT",
            "DOMAIN-SUFFIX,github.com,Group",
            "DOMAIN,api.github.com,DIRECT",
            "DOMAIN,notgithub.com,DIRECT",
            "DOMAIN-SUFFIX,api.github.com,DIRECT"
        ]);
        let report = check(&rules, &[0]);
        assert_eq!(report["rules"]["1"]["local"], true);
        assert_eq!(report["rules"]["2"]["local"], false);
        assert_eq!(
            report["issues"],
            json!([
                {"kind":"conflict","first":1,"last":2},{"kind":"duplicate","first":1,"last":3},
                {"kind":"shadow","first":1,"last":4},{"kind":"shadow","first":5,"last":6},
                {"kind":"shadow","first":5,"last":8}
            ])
        );
    }

    /// 宽条件在后、不同 DNS 选项、不同来源和不同规则集都不能误报。
    #[test]
    fn respects_modifiers_and_boundaries() {
        let rules = json!([
            "DOMAIN,api.test.org,A",
            "DOMAIN-SUFFIX,test.org,B",
            "IP-CIDR,10.1.0.0/16,A",
            "IP-CIDR,10.0.0.0/8,B",
            "IP-CIDR,10.0.0.0/8,A,no-resolve",
            "IP-CIDR,10.0.0.0/8,A,src",
            "RULE-SET,Cloud,A",
            "RULE-SET,cloud,A",
            "DOMAIN,x,PASS",
            "DOMAIN,x,A",
            "SUB-RULE,(DOMAIN,x),A",
            "SUB-RULE,(DOMAIN,x),B"
        ]);
        assert_eq!(check(&rules, &[])["issues"], json!([]));
    }

    /// 通配符在具体值之后不构成遮挡，路径按完整文字比较。
    #[test]
    fn wildcard_order_and_paths() {
        let report = check(
            &json!([
                "DOMAIN,first.test,A",
                "DOMAIN-WILDCARD,*.test,B",
                "DOMAIN,second.test,C",
                "PROCESS-NAME-WILDCARD,wx*.exe,A",
                r"PROCESS-PATH,C:\app\WXWork.exe,B",
                r"PROCESS-PATH-WILDCARD,*\app\*.exe,A",
                r"PROCESS-PATH,C:\app\node.exe,C"
            ]),
            &[],
        );
        assert_eq!(
            report["issues"],
            json!([
                {"kind":"shadow","first":2,"last":3},{"kind":"shadow","first":4,"last":5},
                {"kind":"shadow","first":6,"last":7}
            ])
        );
    }

    /// IPv6、逗号正则、关键词和提前出现的兜底规则。
    #[test]
    fn checks_networks_and_fallback() {
        let rules = json!([
            "IP-CIDR6,2001:db8::/32,A",
            "IP-CIDR,2001:db8:1::/48,B",
            "IP-CIDR,10.0.0.1/8,A",
            "IP-CIDR,10.0.0.0/8,A",
            "DOMAIN-REGEX,^test[0-9]{2,3},A",
            "DOMAIN-REGEX,^test[0-9]{2,3},B",
            "DOMAIN-KEYWORD,example,A",
            "DOMAIN,example.org,A",
            "MATCH,DIRECT",
            "DOMAIN,x,A"
        ]);
        let report = check(&rules, &[]);
        assert_eq!(
            report["issues"],
            json!([
                {"kind":"shadow","first":1,"last":2},{"kind":"duplicate","first":3,"last":4},
                {"kind":"conflict","first":5,"last":6},{"kind":"shadow","first":7,"last":8},
                {"kind":"shadow","first":9,"last":10}
            ])
        );
    }
}
