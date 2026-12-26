//! 只解析界面需要的字段，磁盘上保留完整订阅原文，不向前端传递节点凭据。
pub mod secret;
use reqwest::{Url, blocking::Client};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// 解析订阅流量响应头。未提供的总量、已用量或到期时间保持为空。
fn usage(header: &str) -> Value {
    let number = |name: &str| {
        header
            .split(';')
            .filter_map(|s| s.trim().split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
    };
    let used = number("upload")
        .zip(number("download"))
        .map(|(up, down)| up.saturating_add(down));
    json!({"used":used,"total":number("total").filter(|v| *v>0),"expire":number("expire").filter(|v| *v>0)})
}

/// 下载和修改地址共用校验。解析时不联网，保存时仍使用原字符串，避免改写签名参数。
pub(crate) fn parse_address(address: &str) -> Result<Url, String> {
    let address = address.trim();
    if address.chars().any(char::is_whitespace)
        || !address
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.is_empty() && !rest.starts_with(['/', '?', '#', '\\']))
    {
        return Err("订阅地址格式不正确".into());
    }
    let url = Url::parse(address).map_err(|_| "订阅地址格式不正确")?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return Err("请提供 HTTP 或 HTTPS 订阅地址".into());
    }
    Ok(url)
}

/// 每份在线订阅独立选择下载方式。缺省值和旧索引、备份中的「跟随系统」均按直连处理。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateRoute {
    #[default]
    #[serde(alias = "system")]
    Direct,
    Bee,
}

/// 两种方式都忽略系统代理，只有选择 Bee 时才读取当前内核的回环端口。
fn download_client(
    route: UpdateRoute,
    port: impl FnOnce() -> Result<u16, String>,
) -> Result<Client, String> {
    let builder = Client::builder()
        .no_proxy()
        .user_agent("clash.meta")
        .timeout(Duration::from_secs(30));
    let builder = match route {
        UpdateRoute::Direct => builder,
        UpdateRoute::Bee => {
            let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{}", port()?))
                .map_err(|_| "无法初始化订阅下载")?;
            builder.proxy(proxy)
        }
    };
    builder.build().map_err(|_| "无法初始化订阅下载".into())
}

/// 导入和刷新共用同一请求路径，只请求一次，代理失败时不会改用直连。
pub fn download(
    address: &str,
    route: UpdateRoute,
) -> Result<(Vec<u8>, Value, String, Option<u32>), String> {
    let url = parse_address(address)?;
    let hostname = url.host_str().unwrap_or_default().to_owned();
    let client = download_client(route, crate::mihomo::proxy::subscription_port)?;
    let response = client.get(url).send().map_err(|e| {
        if e.is_timeout() {
            "订阅下载超时，请重试"
        } else {
            "无法连接订阅服务，请检查地址和网络"
        }
    })?;
    if !response.status().is_success() {
        return Err(format!("订阅服务返回 HTTP {}", response.status().as_u16()));
    }
    let quota = usage(
        response
            .headers()
            .get("subscription-userinfo")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default(),
    );
    // Profile-Update-Interval 的单位是小时，和集合配置的 interval（秒）不同。
    let minutes = interval_minutes(
        response
            .headers()
            .get("profile-update-interval")
            .and_then(|v| v.to_str().ok()),
    );
    let title = response
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .and_then(subscription_title)
        .unwrap_or(hostname);
    let bytes = response.bytes().map_err(|_| "订阅内容下载不完整")?.to_vec();
    parse(&bytes)?;
    Ok((bytes, quota, title, minutes))
}

/// 服务端未给出有效周期时维持未指定状态，不设置客户端默认轮询。
fn interval_minutes(header: Option<&str>) -> Option<u32> {
    header?
        .trim()
        .parse::<u32>()
        .ok()?
        .checked_mul(60)
        .filter(|m| *m > 0)
}

/// 文件名仅作展示，不作为路径。兼容 UTF-8 的 filename* 与普通 filename。
fn subscription_title(header: &str) -> Option<String> {
    let part = |key: &str| {
        header
            .split(';')
            .filter_map(|s| s.trim().split_once('='))
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().trim_matches('"'))
    };
    let name = part("filename*")
        .and_then(|s| s.split_once("''").map(|(_, v)| v))
        .or_else(|| part("filename"))?;
    let decoded = percent_encoding::percent_decode_str(name)
        .decode_utf8()
        .ok()?;
    let title = decoded
        .strip_suffix(".yaml")
        .or_else(|| decoded.strip_suffix(".yml"))
        .unwrap_or(&decoded)
        .trim();
    if title.is_empty() || title.contains(['/', '\\', '?', '#']) {
        None
    } else {
        Some(title.to_owned())
    }
}

/// 跳过服务器、密钥等字段，确保序列化结果中只有节点名称和协议。
#[derive(Deserialize)]
struct Node {
    name: String,
    #[serde(rename = "type")]
    protocol: String,
}

/// 读取分组声明、静态成员及自动引入规则，原始 YAML 保持不变。
#[derive(Deserialize, serde::Serialize)]
struct Group {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    /// 仅透传组图标字符串，解析订阅时不下载图片，也不更改组名或成员引用。
    #[serde(
        default,
        deserialize_with = "group_icon",
        skip_serializing_if = "Option::is_none"
    )]
    icon: Option<String>,
    #[serde(default)]
    proxies: Vec<String>,
    #[serde(default, rename = "use")]
    providers: Vec<String>,
    #[serde(default, rename = "include-all", skip_serializing)]
    include_all: bool,
    #[serde(default, rename = "include-all-proxies", skip_serializing)]
    include_proxies: bool,
    #[serde(default, skip_serializing)]
    filter: String,
    #[serde(default, rename = "exclude-filter", skip_serializing)]
    exclude_filter: String,
    #[serde(default, rename = "exclude-type", skip_serializing)]
    exclude_type: String,
}

impl Group {
    /// 显式组成员排在前面，按订阅顺序补入可用节点。排除协议和名称后按原名去重。
    fn resolve(&mut self, nodes: &[Node]) -> Result<(), String> {
        let filters = |raw: &str| {
            raw.split('`')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    regex::Regex::new(s)
                        .map_err(|_| "代理组包含当前客户端无法解析的筛选表达式".to_string())
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let mut seen = std::collections::HashSet::new();
        let excludes = filters(&self.exclude_filter)?;
        let types: Vec<_> = self
            .exclude_type
            .split(['|', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let excluded: std::collections::HashSet<_> = nodes
            .iter()
            .filter(|n| types.iter().any(|ty| ty.eq_ignore_ascii_case(&n.protocol)))
            .map(|n| n.name.as_str())
            .collect();
        if self.include_all || self.include_proxies {
            let include = filters(&self.filter)?;
            self.proxies.extend(
                nodes
                    .iter()
                    .filter(|node| {
                        include.is_empty()
                            || include.iter().any(|pattern| pattern.is_match(&node.name))
                    })
                    .map(|node| node.name.clone()),
            );
        }
        self.proxies.retain(|name| {
            !excluded.contains(name.as_str())
                && !excludes.iter().any(|pattern| pattern.is_match(name))
                && seen.insert(name.clone())
        });
        Ok(())
    }
}

/// 保留内嵌图标与表情，远程地址仅保留在原文，不交给界面加载。
fn group_icon<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    let value = serde_yaml_ng::Value::deserialize(input)?;
    Ok(value
        .as_str()
        .map(str::trim)
        .filter(|s| {
            s.get(..11)
                .is_some_and(|p| p.eq_ignore_ascii_case("data:image/"))
                || (!s.is_empty() && !s.contains("://") && !s.starts_with("//"))
        })
        .map(str::to_owned))
}

/// 配置结构只覆盖当前界面读取的字段，原文由文件层完整保存。
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Profile {
    proxies: Vec<Node>,
    proxy_groups: Vec<Group>,
    proxy_providers: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
    rules: Vec<String>,
    mode: Option<String>,
    mixed_port: Option<u16>,
    ipv6: Option<bool>,
    tun: Option<Tun>,
}

/// 未显式声明的设置保留缺省状态，不生成本地增强。
#[derive(Default, Deserialize)]
#[serde(default)]
struct Tun {
    enable: Option<bool>,
    mtu: Option<u32>,
    stack: Option<String>,
}

/// 随包 Mihomo 会跳过 classical 集合里的 URL-REGEX。仅识别独立类型，不能误删条件中含该词的规则。
pub(crate) fn unsupported_classical(raw: &str) -> bool {
    raw.split_once(',')
        .is_some_and(|(kind, _)| kind.trim().eq_ignore_ascii_case("URL-REGEX"))
}

/// 展示与引用编辑共用原文切片。条件和正则内允许逗号，尾部参数可以任意顺序组合。
pub(crate) fn rule_target<'a>(kind: &str, rest: &'a str) -> Option<(&'a str, &'a str)> {
    let first = |text: &'a str| text.split(',').next().unwrap_or_default();
    if kind == "MATCH" {
        return Some(("其余流量", first(rest)));
    }
    if matches!(kind, "AND" | "OR" | "NOT" | "SUB-RULE") {
        // 只认条件表达式外的第一个分隔符。即使目标名是 src，或包含括号，也不会误删。
        let mut depth = 0usize;
        let mut escaped = false;
        for (i, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return Some((&rest[..i], first(&rest[i + 1..]))),
                _ => {}
            }
        }
        return None;
    }
    if matches!(
        kind,
        "DOMAIN-REGEX" | "PROCESS-NAME-REGEX" | "PROCESS-PATH-REGEX"
    ) {
        // 正则自身可以包含逗号，依旧从右侧解析。
        let mut fields = rest;
        loop {
            let (pattern, target) = fields.rsplit_once(',')?;
            let flag = target.trim();
            if !pattern.contains(',')
                || !(flag.eq_ignore_ascii_case("no-resolve") || flag.eq_ignore_ascii_case("src"))
            {
                return Some((pattern, target));
            }
            fields = pattern;
        }
    }
    let (pattern, tail) = rest.split_once(',')?;
    Some((pattern, first(tail)))
}

/// 规则分页只展示条件和目标，附加参数及原始订阅保持不变。
pub(crate) fn rule(raw: &str) -> Value {
    let (kind, rest) = raw.split_once(',').unwrap_or((raw, ""));
    let (pattern, policy) =
        rule_target(&kind.trim().to_ascii_uppercase(), rest).unwrap_or(("其余流量", rest));
    json!({"type":kind.trim(),"pattern":pattern.trim(),"policy":policy.trim()})
}

/// 为展示、转发和测速解析同一份原文。只在内存展开 YAML 锚点及合并键，保留磁盘上的注释与格式。
pub fn document(bytes: &[u8]) -> Result<serde_yaml_ng::Value, String> {
    let mut yaml: serde_yaml_ng::Value = serde_yaml_ng::from_slice(bytes).map_err(|error| {
        // 只返回出错位置，不转发可能包含节点凭据的 YAML 错误片段。
        if let Some(at) = error.location() {
            format!(
                "无法解析配置，请检查第 {} 行第 {} 列附近的 YAML 内容",
                at.line(),
                at.column()
            )
        } else {
            "无法解析订阅，请确认是 Clash YAML 配置".to_owned()
        }
    })?;
    yaml.apply_merge().map_err(|_| "无法解析 YAML 合并字段")?;
    Ok(yaml)
}

/// 只投影界面可见字段。代理协议的额外参数由原始文档直接传给内核。
pub fn parse(bytes: &[u8]) -> Result<Value, String> {
    let config: Profile = serde_yaml_ng::from_value(document(bytes)?)
        .map_err(|_| "无法解析订阅，请确认是 Clash YAML 配置")?;
    project(config, true)
}

/// 已导入订阅可临时删空节点，此时仍须保留恢复和新增的编辑入口。
pub(crate) fn parse_edited(data: Value) -> Result<Value, String> {
    let config: Profile = serde_json::from_value(data).map_err(|_| "集合编辑内容无效")?;
    project(config, false)
}

/// 将订阅和本地编辑结果通过同一份无凭据投影展示。
fn project(mut config: Profile, require_nodes: bool) -> Result<Value, String> {
    if require_nodes && config.proxies.is_empty() && config.proxy_providers.is_empty() {
        return Err("订阅中没有可用节点或代理集合".into());
    }
    for group in &mut config.proxy_groups {
        // Mihomo 支持的部分正则语法超出了 Rust regex 的能力。此时保留显式成员，运行后使用内核实际成员。
        let _ = group.resolve(&config.proxies);
    }
    let nodes: Vec<_> = config
        .proxies
        .iter()
        .map(|n| json!({"id":n.name,"name":n.name,"protocol":n.protocol}))
        .collect();
    let rules: Vec<_> = config.rules.iter().map(|s| rule(s)).collect();
    let tun = config.tun.unwrap_or_default();
    let mode = config
        .mode
        .as_deref()
        .map(|m| match m.to_ascii_lowercase().as_str() {
            "global" => "全局",
            "direct" => "直连",
            "rule" => "规则",
            _ => m,
        });
    let stack = tun
        .stack
        .as_deref()
        .map(|s| match s.to_ascii_lowercase().as_str() {
            "mixed" => "Mixed",
            "system" => "System",
            "gvisor" => "gVisor",
            "mips" => "Mips",
            _ => s,
        });
    Ok(
        json!({"hasProviders":!config.proxy_providers.is_empty(),"nodes":nodes, "rules":rules, "groups":config.proxy_groups,
        "settings":{"mode":mode,"port":config.mixed_port,"ipv6":config.ipv6,
        "tun":tun.enable,"mtu":tun.mtu,"stack":stack}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 使用回环假代理和目标服务，验证实际请求路径及代理不可用时绝不直连。
    #[test]
    fn download_routes_use_only_the_chosen_connection() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            time::Duration,
        };
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sample", target.local_addr().unwrap());
        let port = proxy.local_addr().unwrap().port();
        assert!(download_client(UpdateRoute::Bee, || Err("offline".into())).is_err());
        let via = download_client(UpdateRoute::Bee, || Ok(port)).unwrap();
        // 仅在本次请求期间提供服务，避免失败的断言留下等待连接的线程。
        let request = |client: Client, listener: &TcpListener| {
            let req = client.get(&url).timeout(Duration::from_secs(3));
            let handle = std::thread::spawn(move || req.send());
            listener.set_nonblocking(true).unwrap();
            let (mut socket, _) = loop {
                match listener.accept() {
                    Ok(pair) => break pair,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock && !handle.is_finished() =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("未收到预期连接: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut first = String::new();
            BufReader::new(&socket).read_line(&mut first).unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            assert!(handle.join().unwrap().unwrap().status().is_success());
            first
        };
        assert!(request(via, &proxy).starts_with(&format!("GET {url} ")));
        drop(proxy);
        let unavailable = download_client(UpdateRoute::Bee, || Ok(port)).unwrap();
        assert!(
            unavailable
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .is_err()
        );
        target.set_nonblocking(true).unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let direct = download_client(UpdateRoute::default(), || panic!("直连不读取内核")).unwrap();
        assert!(request(direct, &target).starts_with("GET /sample "));
    }

    /// 同一模板中的名称、类型和 TUN 字段对界面与内核可见，密钥不进入快照。
    #[test]
    fn anchors_are_resolved_without_exposing_credentials() {
        let view=parse(b"base: &base {type: ss, password: private}\nproxies: [{<<: *base, name: node}]\ntun: {<<: &defaults {mtu: 1399}, enable: false}").unwrap();
        assert_eq!(view["nodes"][0]["protocol"], "ss");
        assert_eq!(view["settings"]["mtu"], 1399);
        assert!(!view.to_string().contains("private"));
    }

    #[test]
    fn keeps_secrets_out_of_view() {
        let data=parse(b"proxies: [{name: node, type: ss, password: hidden}]\nipv6: false\nrules: [\"MATCH,DIRECT\"]").unwrap();
        assert!(!data.to_string().contains("hidden"));
        assert_eq!(data["settings"]["ipv6"], false);
        assert!(data["settings"]["mtu"].is_null());
        assert_eq!(data["rules"][0]["policy"], "DIRECT");
    }
    #[test]
    fn preserves_group_order_and_nested_references() {
        let data=parse(b"proxies: [{name: node, type: ss}]\nproxy-groups: [{name: main, type: select, proxies: [auto, DIRECT, node]}, {name: auto, type: url-test, proxies: [node]}]").unwrap();
        assert_eq!(
            data["groups"][0]["proxies"],
            serde_json::json!(["auto", "DIRECT", "node"])
        );
        assert_eq!(data["groups"][1]["type"], "url-test");
    }
    /// 覆盖外链、内嵌图像以及缺失、空白和格式错误的图标，并确保组引用仍是原名。
    #[test]
    fn group_icons_are_optional_and_keep_original_names() {
        let text = r#"
proxies: [{name: node, type: ss}]
proxy-groups:
  - {name: "🚀 手选", type: select, icon: 'https://example.org/a.svg', proxies: ["♻️ 自动"]}
  - {name: "♻️ 自动", type: url-test, icon: 'data:image/svg+xml,%3Csvg%2F%3E', proxies: [node]}
  - {name: blank, type: select, icon: '  ', proxies: [node]}
  - {name: invalid, type: select, icon: {url: error}, proxies: [node]}
  - {name: missing, type: select, proxies: [node]}
"#;
        let parsed = parse(text.as_bytes()).unwrap();
        let groups = parsed["groups"].as_array().unwrap();
        assert_eq!(groups[0]["name"], "🚀 手选");
        assert_eq!(groups[0]["proxies"][0], groups[1]["name"]);
        assert!(groups[0].get("icon").is_none());
        assert_eq!(groups[1]["icon"], "data:image/svg+xml,%3Csvg%2F%3E");
        assert!(groups[2..].iter().all(|group| group.get("icon").is_none()));
    }

    /// include-all 在没有显式成员时也要列出节点，并且保留显式组引用。
    #[test]
    fn expands_dynamic_members_from_local_nodes() {
        let raw = r#"
proxies: [{name: skip, type: direct}, {name: HK-2, type: ss}, {name: HK-1, type: ss}, {name: SG, type: vmess}]
proxy-groups:
  - {name: default, type: select, include-all: true, exclude-type: direct}
  - {name: AI, type: select, proxies: [default], include-all: true, exclude-type: direct}
  - {name: HK, type: select, include-all-proxies: true, filter: '(?i)hk', exclude-filter: '2'}
"#;
        let view = parse(raw.as_bytes()).unwrap();
        assert_eq!(view["groups"][0]["proxies"], json!(["HK-2", "HK-1", "SG"]));
        assert_eq!(
            view["groups"][1]["proxies"],
            json!(["default", "HK-2", "HK-1", "SG"])
        );
        assert_eq!(view["groups"][2]["proxies"], json!(["HK-1"]));
    }

    #[test]
    fn usage_and_complex_rules() {
        for flags in ["no-resolve,src", "src,no-resolve", " no-resolve , src "] {
            let item = rule(&format!("IP-CIDR,10.0.0.0/8,DIRECT,{flags}"));
            assert_eq!(item["policy"], "DIRECT");
            assert_eq!(item["pattern"], "10.0.0.0/8");
        }
        assert_eq!(super::interval_minutes(Some("24")), Some(1440));
        assert_eq!(super::interval_minutes(None), None);
        assert_eq!(super::interval_minutes(Some("0")), None);
        assert_eq!(
            super::subscription_title("attachment; filename*=UTF-8''My%20Profile.yml").as_deref(),
            Some("My Profile")
        );
        assert_eq!(usage("upload=2; download=4; total=100")["used"], 6);
        assert!(usage("")["used"].is_null());
        assert_eq!(
            rule("AND,((NETWORK,TCP),(DST-PORT,443)),Proxy,no-resolve")["policy"],
            "Proxy"
        );
        assert!(parse(b"<html>not a subscription</html>").is_err());
    }
}
