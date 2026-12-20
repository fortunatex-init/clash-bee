//! Mihomo v1.19.35 网络增强字段。只校验显式编辑的值，不为云端配置补写默认项。
use super::{Kind, Result};
use serde_json::Value;
use std::net::{IpAddr, Ipv6Addr};

/// 数量、时间和开关保留 0/false。列表空值 [] 表示主动清空，恢复跟随由父层删除该项增强。
pub(super) const FIELDS: &[(&str, Kind)] = &[
    ("dns.cache-algorithm", Kind::Text),
    ("dns.cache-max-size", Kind::Number), // 条数，0 使用内核默认的 4096 条。
    ("dns.ipv6-timeout", Kind::Number),   // 毫秒，0 回退到 100 毫秒。
    ("dns.fake-ip-ttl", Kind::Number),    // 秒，0 保留为配置值，内核实际应答至少 1 秒。
    ("dns.fake-ip-range6", Kind::Text),
    ("dns.fallback-lazy-query", Kind::Flag),
    ("dns.fake-ip-disable-mapping", Kind::Flag),
    ("dns.direct-nameserver-follow-policy", Kind::Flag),
    ("tun.dns-mode", Kind::Text),
    ("tun.icmp-timeout", Kind::Number), // 秒，0 使用内核默认的 10 秒。
    ("tun.disable-icmp-forwarding", Kind::Flag),
    ("tun.inet6-address", Kind::List),
    ("tun.loopback-address", Kind::List),
    // 两类路由规则集依赖 Linux 自动重定向，编辑集合时不隐式打开其他开关。
    ("tun.auto-redirect", Kind::Flag),
    ("tun.route-address-set", Kind::List),
    ("tun.route-exclude-address-set", Kind::List),
    ("tun.congestion-controller", Kind::Text),
    ("inbound-tfo", Kind::Flag),
    ("inbound-mptcp", Kind::Flag),
    ("global-ua", Kind::Text),
    ("etag-support", Kind::Flag),
];

/// 按 Go netip.ParsePrefix 解析十进制前缀，允许保留主机位。地址池容量需结合 DNS 模式判断。
fn cidr(text: &str, ipv6: bool) -> bool {
    let Some((addr, bits)) = text.split_once('/') else {
        return false;
    };
    if bits.starts_with(['+', '-']) || (bits.len() > 1 && bits.starts_with('0')) {
        return false;
    }
    let (Ok(addr), Ok(bits)) = (addr.parse::<IpAddr>(), bits.parse::<u8>()) else {
        return false;
    };
    addr.is_ipv6() == ipv6 && bits <= if ipv6 { 128 } else { 32 }
}

/// loopback-address 是目标 IP 列表，支持 IPv6 的作用域标识，不要求地址自身属于回环网段。
fn address(text: &str) -> bool {
    match text.split_once('%') {
        Some((addr, zone)) => !zone.is_empty() && addr.parse::<Ipv6Addr>().is_ok(),
        None => text.parse::<IpAddr>().is_ok(),
    }
}

/// 每个列表元素都应满足本字段的语法，空列表依然是有效的本地选择。
fn list(value: &Value, valid: impl Fn(&str) -> bool) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(|v| v.as_str().is_some_and(&valid)))
}

/// 父模块负责 JSON 类型及无符号数字检查，此处仅校验网络字段的协议约束，错误不回显输入。
pub(super) fn check(key: &str, value: &Value) -> Result<()> {
    let text = value.as_str().unwrap_or_default();
    let error = match key {
        "dns.enhanced-mode"
            if !matches!(
                text.to_ascii_lowercase().as_str(),
                "normal" | "fake-ip" | "redir-host"
            ) =>
        {
            "DNS 增强模式无效"
        }
        "dns.cache-algorithm" if !matches!(text, "" | "lru" | "arc") => "DNS 缓存算法无效",
        "dns.fake-ip-range" if !text.is_empty() && !cidr(text, false) => {
            "Fake-IP IPv4 地址池需使用 IPv4 CIDR"
        }
        "dns.fake-ip-range6" if !text.is_empty() && !cidr(text, true) => {
            "Fake-IP IPv6 地址池需使用 IPv6 CIDR"
        }
        "tun.dns-mode" if !matches!(text, "" | "disabled" | "native" | "hijack") => {
            "TUN DNS 模式无效"
        }
        "tun.inet6-address" if !list(value, |s| cidr(s, true)) => "TUN IPv6 地址需使用 IPv6 CIDR",
        "tun.loopback-address" if !list(value, address) => "TUN 回环地址需使用 IP 地址",
        "tun.route-address-set" | "tun.route-exclude-address-set"
            if !list(value, |s| !s.trim().is_empty()) =>
        {
            "路由规则集合名称不能为空"
        }
        // sing-tun 对 mips 拥塞控制算法名称先转小写，空字符串交给协议栈默认处理。
        "tun.congestion-controller"
            if !matches!(
                text.to_ascii_lowercase().as_str(),
                "" | "cubic" | "reno" | "bbr" | "bbr3"
            ) =>
        {
            "TUN 拥塞控制算法无效"
        }
        // 与 HTTP 请求头的字节限制一致，水平制表符可用，换行和其他控制字节不可用。
        "global-ua" if text.bytes().any(|b| b.is_ascii_control() && b != b'\t') => {
            "全局 User-Agent 含有无效字符"
        }
        _ => return Ok(()),
    };
    Err(error.into())
}

/// 只检查用户编辑过的地址池或增强模式。IPv4 地址池缺省时内核有默认值，显式空字符串表示清空。
pub(super) fn check_pools(data: &Value, fields: &super::Overlay) -> Result<()> {
    let dns = &data["dns"];
    let affected =
        |path: &str| fields.contains_key(path) || fields.contains_key("dns.enhanced-mode");
    if !dns["enhanced-mode"]
        .as_str()
        .is_some_and(|mode| mode.eq_ignore_ascii_case("fake-ip"))
        || !(affected("dns.fake-ip-range") || affected("dns.fake-ip-range6"))
    {
        return Ok(());
    }
    if dns["fake-ip-range"] == "" && dns["fake-ip-range6"].as_str().is_none_or(str::is_empty) {
        return Err("Fake-IP 模式至少需要一个地址池".into());
    }
    // 池预留网关和 DNS 地址。单作 TUN 地址来源时允许 /30，不能无条件套用地址池限制。
    for (path, limit) in [("dns.fake-ip-range", 29), ("dns.fake-ip-range6", 125)] {
        if affected(path)
            && let Some(prefix) = super::lookup(data, path).and_then(Value::as_str)
            && let Some((_, bits)) = prefix.split_once('/')
            && bits.parse::<u8>().is_ok_and(|n| n > limit)
        {
            return Err(if limit == 29 {
                "Fake-IP IPv4 地址池过小，前缀长度不能超过 29"
            } else {
                "Fake-IP IPv6 地址池过小，前缀长度不能超过 125"
            }
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::validate;
    use super::*;
    use serde_json::json;

    /// 通过父层的字段查找与类型检查，确认所有新增项均能区分显式空值与恢复跟随。
    #[test]
    fn explicit_zero_false_and_empty_values_survive() {
        for &(key, kind) in FIELDS {
            let value = match kind {
                Kind::Flag => json!(false),
                Kind::Number => json!(0),
                Kind::Text => json!(""),
                Kind::List => json!([]),
                _ => unreachable!(),
            };
            assert_eq!(validate(key, value.clone()).unwrap(), value);
            assert!(validate(key, Value::Null).is_err());
        }
        for key in [
            "dns.cache-max-size",
            "dns.ipv6-timeout",
            "dns.fake-ip-ttl",
            "tun.icmp-timeout",
        ] {
            assert!(validate(key, json!(-1)).is_err());
            assert!(validate(key, json!(1.5)).is_err());
        }
    }

    /// 两个地址池独立校验地址族。TUN 场景可用的主机前缀不在单字段层按池容量拒绝。
    #[test]
    fn cidrs_follow_address_family_and_preserve_host_bits() {
        for (key, valid, invalid) in [
            ("dns.fake-ip-range", json!("198.18.0.1/30"), json!("::/64")),
            (
                "dns.fake-ip-range",
                json!("192.0.2.1/32"),
                json!("192.0.2.1/33"),
            ),
            (
                "dns.fake-ip-range6",
                json!("fdfe:dcba::1/64"),
                json!("192.0.2.1/24"),
            ),
            ("dns.fake-ip-range6", json!("::/0"), json!("::/064")),
            (
                "tun.inet6-address",
                json!(["fdfe:dcba::1/126", "::1/128"]),
                json!(["::/129"]),
            ),
            (
                "tun.inet6-address",
                json!(["::/64"]),
                json!(["::/64", "::1"]),
            ),
            (
                "tun.loopback-address",
                json!(["10.0.0.1", "::1", "fe80::1%eth0"]),
                json!(["::/64"]),
            ),
        ] {
            assert_eq!(validate(key, valid.clone()).unwrap(), valid);
            assert!(validate(key, invalid).is_err());
        }
    }

    /// 只接受当前内核支持的选项，拒绝无效 HTTP 头和空引用，错误中不携带用户内容。
    #[test]
    fn modes_and_header_validation() {
        for (key, values) in [
            ("dns.cache-algorithm", &["lru", "arc"][..]),
            ("tun.dns-mode", &["disabled", "native", "hijack"][..]),
            (
                "tun.congestion-controller",
                &["cubic", "reno", "bbr", "BBR3"][..],
            ),
        ] {
            for value in values {
                assert!(validate(key, json!(value)).is_ok());
            }
            assert!(validate(key, json!("unknown")).is_err());
        }
        for key in ["tun.route-address-set", "tun.route-exclude-address-set"] {
            assert!(validate(key, json!(["规则集合 A"])).is_ok());
            assert!(validate(key, json!([" "])).is_err());
        }
        assert!(validate("global-ua", json!("clash.meta/1.0")).is_ok());
        let error = validate("global-ua", json!("private\r\nX-New: hidden")).unwrap_err();
        assert!(!error.contains("private") && !error.contains("hidden"));
    }
}
