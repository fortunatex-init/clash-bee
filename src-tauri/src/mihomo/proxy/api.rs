//! Mihomo 的本机控制接口。请求方法和路由模板仅由原生端指定，控制口令不经过前端或服务管道。
use super::Result;
#[cfg(windows)]
use super::Runtime;
use regex::Regex;
use reqwest::{Method, StatusCode, Url, blocking::Client};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    sync::LazyLock,
    time::{Duration, Instant},
};

const INVALID: &str = "内核接口参数无效";
const UNAVAILABLE: &str = "内核接口暂时不可用";
const REJECTED: &str = "内核拒绝了本次操作";
const TIMEOUT: &str = "内核接口请求超时";
const MALFORMED: &str = "内核返回了无效数据";
const TOO_LARGE: &str = "内核响应过大";
const STORAGE_LIMIT: &str = "存储内容不能超过 1 MB";
const DEBUG_REQUIRED: &str = "请在内核启动时启用 debug 日志";
/// 留出服务管道的 JSON 包装空间，防止一次读取耗尽内存或破坏会话。
const MAX_RESPONSE: usize = 24 * 1024 * 1024;

/// 参数只能用作已知操作的字段，不允许提交控制器、HTTP 请求头或路径模板。
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Call {
    pub op: String,
    #[serde(default)]
    pub args: Value,
}

/// 在分派前完成参数检查。发送时无需再读取任何前端参数。
struct Route {
    method: Method,
    url: Url,
    body: Option<String>,
    timeout: Duration,
}

/// 路由路径段支持带斜杠、百分号和中文的名称。单独的点路径会被 URL 解析器折叠，必须拒绝。
fn name<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| INVALID.into())
}

/// 只有前端选中的名称经过编码，固定路由和查询部分不会被名称改写。
fn segment(args: &Value, key: &str) -> Result<String> {
    let value = name(args, key)?;
    if matches!(value, "." | "..") {
        return Err(INVALID.into());
    }
    // 关闭连接的接口直接匹配原始 ID，不能把 UUID 中的连字符变成 %2D。
    const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    Ok(percent_encoding::utf8_percent_encode(value, ENCODE).to_string())
}

/// 同步桥对整次请求有超时限制，预留接收并解析结果的时间。
fn millis(v: &Value) -> Result<u64> {
    v.as_u64()
        .filter(|n| (1..=60_000).contains(n))
        .ok_or_else(|| INVALID.into())
}

/// 只允许内核支持的期望响应码列表和闭区间，例如 200/204 或 200-299。
fn valid_expected(value: &str) -> bool {
    fn status(n: &str) -> Option<u16> {
        n.parse::<u16>()
            .ok()
            .filter(|code| n.len() == 3 && (100..=599).contains(code))
    }
    value.split('/').all(|part| {
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        matches!((status(start),status(end)),(Some(a),Some(b)) if a<=b)
    })
}

/// 测速 URL 是交给内核的查询参数，不作为客户端请求的目标。
fn delay(url: &mut Url, args: &Value, op: &str) -> Result<Duration> {
    let allow_expected = op != "providerDelay";
    let target = name(args, "url")?;
    let parsed = Url::parse(target).map_err(|_| INVALID)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.has_host()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(INVALID.into());
    }
    let timeout = millis(&args["timeout"])?;
    // 随包内核的单节点和提供者接口均按 int16 解析超时，整组接口支持更大值。
    if op != "groupDelay" && timeout > i16::MAX as u64 {
        return Err("测速超时时间无效".into());
    }
    let mut query = url.query_pairs_mut();
    query
        .append_pair("url", target)
        .append_pair("timeout", &timeout.to_string());
    if let Some(expected) = args.get("expected") {
        let expected = expected.as_str().ok_or(INVALID)?;
        if !expected.is_empty() {
            if !allow_expected || !valid_expected(expected) {
                return Err(INVALID.into());
            }
            query.append_pair("expected", expected);
        }
    }
    Ok(Duration::from_millis(timeout + 2000))
}

/// 只接受规则索引到布尔值的映射，避免无效索引被内核当作第零条规则。
fn rule_changes(args: &Value) -> Result<String> {
    let changes = &args["disabled"];
    let map = changes.as_object().ok_or(INVALID)?;
    if map.is_empty()
        || map.iter().any(|(key, value)| {
            !value.is_boolean()
                || key.parse::<u32>().is_err()
                || !key.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return Err(INVALID.into());
    }
    Ok(changes.to_string())
}

/// 封闭的 API 列表。运行配置重载、增量配置和内核重启由客户端既有生命周期管理。
fn route(base: &str, call: &Call) -> Result<Route> {
    let op = call.op.as_str();
    let a = &call.args;
    if !a.is_null() && !a.is_object() {
        return Err(INVALID.into());
    }
    let node = || segment(a, "name");
    let provider = || segment(a, "provider");
    let key = || segment(a, "key");
    let mut body = None;
    let (method, path) = match op {
        "version" => (Method::GET, "version".into()),
        "traffic" => (Method::GET, "traffic".into()),
        "memory" => (Method::GET, "memory".into()),
        "logs" => (Method::GET, "logs".into()),
        "flushFakeip" => (Method::POST, "cache/fakeip/flush".into()),
        "flushDns" => (Method::POST, "cache/dns/flush".into()),
        "configs" => (Method::GET, "configs".into()),
        "configsGeo" | "upgradeGeo" => {
            // 只使用内核自己的 GEO 来源和工作目录。
            body = Some(json!({"path":"","payload":""}).to_string());
            (
                Method::POST,
                if op == "configsGeo" {
                    "configs/geo"
                } else {
                    "upgrade/geo"
                }
                .into(),
            )
        }
        "dns" => (Method::GET, "dns/query".into()),
        "getStorage" => (Method::GET, format!("storage/{}", key()?)),
        "putStorage" => {
            let value = a.get("value").ok_or(INVALID)?.to_string();
            if value.len() > 1024 * 1024 {
                return Err(STORAGE_LIMIT.into());
            }
            body = Some(value);
            (Method::PUT, format!("storage/{}", key()?))
        }
        "deleteStorage" => (Method::DELETE, format!("storage/{}", key()?)),
        "gc" => (Method::PUT, "debug/gc".into()),
        "pprof" => {
            let profile = a["profile"].as_str().ok_or(INVALID)?;
            if !matches!(
                profile,
                "" | "heap" | "goroutine" | "allocs" | "block" | "mutex" | "threadcreate"
            ) {
                return Err(INVALID.into());
            }
            (Method::GET, format!("debug/pprof/{profile}"))
        }
        "groups" => (Method::GET, "group".into()),
        "group" => (Method::GET, format!("group/{}", node()?)),
        "groupDelay" => (Method::GET, format!("group/{}/delay", node()?)),
        "proxies" => (Method::GET, "proxies".into()),
        "proxy" => (Method::GET, format!("proxies/{}", node()?)),
        "selectProxy" => {
            body = Some(json!({"name":name(a,"choice")?}).to_string());
            (Method::PUT, format!("proxies/{}", node()?))
        }
        "unfixProxy" => (Method::DELETE, format!("proxies/{}", node()?)),
        "proxyDelay" => (Method::GET, format!("proxies/{}/delay", node()?)),
        "proxyProviders" => (Method::GET, "providers/proxies".into()),
        "proxyProvider" => (Method::GET, format!("providers/proxies/{}", provider()?)),
        "updateProxyProvider" => (Method::PUT, format!("providers/proxies/{}", provider()?)),
        "healthProvider" => (
            Method::GET,
            format!("providers/proxies/{}/healthcheck", provider()?),
        ),
        "providerProxy" => (
            Method::GET,
            format!("providers/proxies/{}/{}", provider()?, node()?),
        ),
        "providerDelay" => (
            Method::GET,
            format!("providers/proxies/{}/{}/healthcheck", provider()?, node()?),
        ),
        "rules" => (Method::GET, "rules".into()),
        "disableRules" => {
            body = Some(rule_changes(a)?);
            (Method::PATCH, "rules/disable".into())
        }
        "ruleProviders" => (Method::GET, "providers/rules".into()),
        "updateRuleProvider" => (Method::PUT, format!("providers/rules/{}", provider()?)),
        "connections" => (Method::GET, "connections".into()),
        "closeConnections" => (Method::DELETE, "connections".into()),
        "closeConnection" => (Method::DELETE, format!("connections/{}", segment(a, "id")?)),
        _ => return Err(INVALID.into()),
    };

    let mut url = Url::parse(&format!("{base}/{path}")).map_err(|_| INVALID)?;
    let mut timeout = Duration::from_secs(8);
    match op {
        "logs" => {
            let level = name(a, "level")?;
            if !matches!(level, "info" | "warning" | "error" | "debug") {
                return Err(INVALID.into());
            }
            url.query_pairs_mut().append_pair("level", level);
            if a["structured"].as_bool().ok_or(INVALID)? {
                url.query_pairs_mut().append_pair("format", "structured");
            }
            timeout = Duration::from_millis(900);
        }
        "dns" => {
            let kind = name(a, "type")?.to_ascii_uppercase();
            if !kind.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                return Err(INVALID.into());
            }
            url.query_pairs_mut()
                .append_pair("name", name(a, "name")?)
                .append_pair("type", &kind);
        }
        "pprof" if a["profile"] != "" => {
            url.query_pairs_mut().append_pair("debug", "1");
        }
        "connections" if a.get("interval").is_some() => {
            let interval = millis(&a["interval"])?;
            url.query_pairs_mut()
                .append_pair("interval", &interval.to_string());
        }
        "groupDelay" | "proxyDelay" | "providerDelay" => timeout = delay(&mut url, a, op)?,
        "configsGeo"
        | "upgradeGeo"
        | "updateProxyProvider"
        | "updateRuleProvider"
        | "healthProvider" => timeout = Duration::from_secs(55),
        _ => (),
    }
    Ok(Route {
        method,
        url,
        body,
        timeout,
    })
}

/// 控制器的错误正文可能含节点地址、凭据和文件路径，只映射已知状态与固定的 DNS 错误。
fn failure(op: &str, status: StatusCode, response: impl Read) -> String {
    match status {
        StatusCode::NOT_FOUND if matches!(op, "gc" | "pprof") => DEBUG_REQUIRED,
        StatusCode::NOT_FOUND => "未找到指定的内核资源",
        StatusCode::PAYLOAD_TOO_LARGE if op == "putStorage" => STORAGE_LIMIT,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => TIMEOUT,
        StatusCode::INTERNAL_SERVER_ERROR if op == "dns" => {
            let matched = serde_json::from_reader::<_, Value>(response.take(4096))
                .is_ok_and(|v| v["message"] == "DNS section is disabled");
            if matched {
                "当前配置未启用 DNS"
            } else {
                REJECTED
            }
        }
        _ => REJECTED,
    }
    .into()
}

/// 内核首帧内存固定为零；只有这类占位帧需要继续读取第二帧。流量直接读首帧。
fn live_frame(op: &str, response: impl Read) -> Result<Value> {
    let mut lines = BufReader::new(response.take(64 * 1024)).lines();
    let mut read = || -> Result<Value> {
        let row = lines.next().ok_or(MALFORMED)?.map_err(|_| UNAVAILABLE)?;
        serde_json::from_str(&row).map_err(|_| MALFORMED.into())
    };
    let frame = read()?;
    if op == "memory" && frame["inuse"] == 0 {
        read()
    } else {
        Ok(frame)
    }
}

/// 只保留采样窗口内完整的 JSON 行，超时表示当前窗口结束，空闲时返回空数组。
fn log_window(response: impl Read, deadline: Instant) -> Result<Value> {
    let mut input = BufReader::new(response.take(MAX_RESPONSE as u64));
    let mut rows = Vec::new();
    let mut line = Vec::new();
    while Instant::now() < deadline {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) if line.last() != Some(&b'\n') => break,
            Ok(_) => rows.push(serde_json::from_slice::<Value>(&line).map_err(|_| MALFORMED)?),
            Err(error)
                if error.kind() == std::io::ErrorKind::TimedOut
                    || Instant::now() >= deadline
                    || error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<reqwest::Error>())
                        .is_some_and(reqwest::Error::is_timeout) =>
            {
                break;
            }
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    Ok(Value::Array(rows))
}

/// pprof 索引返回 HTML，其余报告通过 debug=1 返回纯文本；不把内核 HTML 注入 WebView。
fn profile_text(bytes: &[u8]) -> Result<Value> {
    let report = std::str::from_utf8(bytes).map_err(|_| MALFORMED)?;
    if !report.trim_start().starts_with('<') {
        return Ok(Value::String(report.to_owned()));
    }
    static TAGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("固定的 HTML 标签表达式"));
    let plain = TAGS.replace_all(report, " ");
    let lines = plain
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    Ok(Value::String(
        lines
            .join("\n")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    ))
}

/// 完整响应和持续推送的接口分开读取；204、零长度正文统一映射为空结果。
fn decode(op: &str, response: impl Read, deadline: Instant) -> Result<Value> {
    match op {
        "logs" => return log_window(response, deadline),
        "memory" | "traffic" => return live_frame(op, response),
        _ => (),
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > MAX_RESPONSE {
        return Err(TOO_LARGE.into());
    }
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    if op == "pprof" {
        return profile_text(&bytes);
    }
    serde_json::from_slice(&bytes).map_err(|_| MALFORMED.into())
}

/// 日志和诊断文本可能同时包含节点链接、订阅 URL 和控制器本身的认证信息。
fn redact_text(text: &mut String, controller: &str, secret: &str) {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)[a-z][a-z0-9+.-]*://[^\s"'<>]+"#).expect("固定的 URL 表达式")
    });
    static AUTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(authorization|secret|password|passwd|token|api[-_]key|private[-_]key|uuid|cookie|username|access[-_]token)["']?\s*[:=]\s*(?:bearer\s+|basic\s+)?(?:"(?:\\.|[^"\\])*"|'[^']*'|[^\s,;]+)"#).expect("固定的敏感字段表达式")
    });
    if !secret.is_empty() && text.contains(secret) {
        *text = text.replace(secret, "***");
    }
    if !controller.is_empty() && text.contains(controller) {
        *text = text.replace(controller, "***");
    }
    if text.contains("://") {
        *text = ADDRESS.replace_all(text, "***").into_owned();
    }
    if text.contains([':', '='])
        && let std::borrow::Cow::Owned(masked) = AUTH.replace_all(text, "$1=***")
    {
        *text = masked;
    }
}

/// 保留控制界面需要的原生字段。存储接口读取用户自行写入的 JSON，不把普通键名误认为订阅凭据。
pub(crate) fn sanitize(value: &mut Value, op: &str, controller: &str, secret: &str) {
    match value {
        Value::Array(values) => {
            for v in values {
                sanitize(v, op, controller, secret);
            }
        }
        Value::Object(map) => {
            // 结构化日志既可能使用字段名作键，也可能用 key/value 名值对表示敏感字段。
            if op == "logs" {
                let sensitive = |key: &str| {
                    matches!(
                        key.replace('_', "-").to_ascii_lowercase().as_str(),
                        "auth"
                            | "authentication"
                            | "authorization"
                            | "proxy-authorization"
                            | "secret"
                            | "password"
                            | "passwd"
                            | "private-key"
                            | "token"
                            | "access-token"
                            | "api-key"
                            | "username"
                            | "user"
                            | "headers"
                            | "header"
                            | "url"
                            | "subscription-url"
                            | "uuid"
                            | "cookie"
                            | "set-cookie"
                            | "key-material"
                    )
                };
                if map
                    .get("key")
                    .or_else(|| map.get("name"))
                    .and_then(Value::as_str)
                    .is_some_and(sensitive)
                {
                    map.clear();
                    return;
                }
                map.retain(|key, _| !sensitive(key));
            }
            if matches!(
                op,
                "configs"
                    | "connections"
                    | "logs"
                    | "proxyProviders"
                    | "proxyProvider"
                    | "ruleProviders"
            ) {
                map.retain(|key, _| {
                    !matches!(
                        key.to_ascii_lowercase().as_str(),
                        "authentication"
                            | "authorization"
                            | "secret"
                            | "password"
                            | "private-key"
                            | "token"
                            | "access-token"
                            | "user"
                            | "username"
                            | "headers"
                            | "header"
                            | "url"
                            | "subscription-url"
                            | "external-controller"
                            | "external-controller-tls"
                            | "external-controller-unix"
                            | "external-controller-pipe"
                            | "tuic-server"
                            | "ss-config"
                            | "vmess-config"
                            | "tcptun-config"
                            | "udptun-config"
                    )
                });
            }
            for item in map.values_mut() {
                sanitize(item, op, controller, secret);
            }
        }
        Value::String(s) if matches!(op, "logs" | "pprof") => redact_text(s, controller, secret),
        Value::String(s) => {
            if !secret.is_empty() && s.contains(secret) {
                *s = s.replace(secret, "***");
            }
            if !controller.is_empty() && s.contains(controller) {
                *s = s.replace(controller, "***");
            }
        }
        _ => (),
    }
}

/// 仅接收本应用持有的 HTTP 客户端、控制器和密钥。耗时请求期间无需持有代理管理锁。
pub(crate) fn request(client: &Client, base: &str, secret: &str, call: &Call) -> Result<Value> {
    let Route {
        method,
        url,
        body,
        timeout,
    } = route(base, call)?;
    let op = call.op.as_str();
    let deadline = Instant::now() + timeout;
    let mut request = client
        .request(method, url)
        .bearer_auth(secret)
        .timeout(timeout);
    if let Some(data) = body {
        request = request
            .header("Content-Type", "application/json")
            .body(data);
    }
    let response = match request.send() {
        Ok(response) => response,
        // 日志流在出现第一条日志前不会发响应头。
        Err(error) if error.is_timeout() && op == "logs" => return Ok(json!([])),
        Err(error) if error.is_timeout() => return Err(TIMEOUT.into()),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    let status = response.status();
    if !status.is_success() {
        return Err(failure(op, status, response));
    }
    if status == StatusCode::NO_CONTENT {
        return Ok(Value::Null);
    }
    let mut value = decode(op, response, deadline)?;
    sanitize(
        &mut value,
        op,
        base.strip_prefix("http://").unwrap_or(base),
        secret,
    );
    Ok(value)
}

/// Windows 服务在自己的进程内调用控制器，管道仅返回经过筛选的响应。
#[cfg(windows)]
pub(super) fn execute(rt: &Runtime, call: &Call) -> Result<Value> {
    request(&rt.client, &rt.base, &rt.secret, call)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: &str = "http://127.0.0.1:10241";

    /// 构造离线请求，不访问本机正在运行的控制器。
    fn make(op: &str, args: Value) -> Result<Route> {
        route(
            BASE,
            &Call {
                op: op.into(),
                args,
            },
        )
    }

    #[test]
    fn delay_ranges_match_core_routes() {
        let args =
            json!({"name":"a","provider":"P","url":"http://127.0.0.1/check","timeout":32768});
        assert!(make("proxyDelay", args.clone()).is_err());
        assert!(make("providerDelay", args.clone()).is_err());
        assert!(make("groupDelay", args).is_ok());
    }

    #[test]
    fn supported_routes_use_fixed_methods_and_same_origin() {
        let common = json!({
            "name":"demo","provider":"daily","key":"test","value":false,"id":"abc",
            "choice":"selected","url":"https://example.test/a?b=1&c=2","timeout":5000,
            "level":"warning","structured":true,"type":"a","profile":"heap","disabled":{"0":true}
        });
        for (op, verb, path) in [
            ("logs", "GET", "/logs"),
            ("traffic", "GET", "/traffic"),
            ("memory", "GET", "/memory"),
            ("version", "GET", "/version"),
            ("flushFakeip", "POST", "/cache/fakeip/flush"),
            ("flushDns", "POST", "/cache/dns/flush"),
            ("configs", "GET", "/configs"),
            ("configsGeo", "POST", "/configs/geo"),
            ("upgradeGeo", "POST", "/upgrade/geo"),
            ("groups", "GET", "/group"),
            ("group", "GET", "/group/demo"),
            ("groupDelay", "GET", "/group/demo/delay"),
            ("proxies", "GET", "/proxies"),
            ("proxy", "GET", "/proxies/demo"),
            ("proxyDelay", "GET", "/proxies/demo/delay"),
            ("selectProxy", "PUT", "/proxies/demo"),
            ("unfixProxy", "DELETE", "/proxies/demo"),
            ("proxyProviders", "GET", "/providers/proxies"),
            ("proxyProvider", "GET", "/providers/proxies/daily"),
            ("updateProxyProvider", "PUT", "/providers/proxies/daily"),
            (
                "healthProvider",
                "GET",
                "/providers/proxies/daily/healthcheck",
            ),
            ("providerProxy", "GET", "/providers/proxies/daily/demo"),
            (
                "providerDelay",
                "GET",
                "/providers/proxies/daily/demo/healthcheck",
            ),
            ("rules", "GET", "/rules"),
            ("disableRules", "PATCH", "/rules/disable"),
            ("ruleProviders", "GET", "/providers/rules"),
            ("updateRuleProvider", "PUT", "/providers/rules/daily"),
            ("connections", "GET", "/connections"),
            ("closeConnection", "DELETE", "/connections/abc"),
            ("closeConnections", "DELETE", "/connections"),
            ("dns", "GET", "/dns/query"),
            ("getStorage", "GET", "/storage/test"),
            ("putStorage", "PUT", "/storage/test"),
            ("deleteStorage", "DELETE", "/storage/test"),
            ("gc", "PUT", "/debug/gc"),
            ("pprof", "GET", "/debug/pprof/heap"),
        ] {
            let route = make(op, common.clone()).unwrap();
            assert_eq!(route.method.as_str(), verb, "{op}");
            assert_eq!(route.url.path(), path, "{op}");
            assert_eq!(route.url.origin().ascii_serialization(), BASE);
        }
        let profile = make("pprof", json!({"profile":""})).unwrap();
        assert_eq!(profile.url.path(), "/debug/pprof/");
        let mut call = common;
        call["expected"] = json!("200-204/301");
        let probe = make("proxyDelay", call).unwrap();
        assert_eq!(probe.url.query_pairs().count(), 3);
        assert_eq!(
            probe.url.query_pairs().next().unwrap().1,
            "https://example.test/a?b=1&c=2"
        );
    }

    #[test]
    fn unicode_names_remain_one_segment_and_bad_requests_fail_closed() {
        let uuid = make("closeConnection", json!({"id":"a-b-c"})).unwrap();
        assert_eq!(uuid.url.path(), "/connections/a-b-c");
        let r = make("proxy", json!({"name":"✈ / ..?a=1&b#/%2F"})).unwrap();
        assert_eq!(r.url.path_segments().unwrap().count(), 2);
        assert!(r.url.path().contains("%2F"));
        assert!(r.url.query().is_none() && r.url.fragment().is_none());
        for (op, args) in [
            ("upgrade", Value::Null),
            ("upgrade/ui", Value::Null),
            ("restart", Value::Null),
            ("proxy", json!({"name":".."})),
            ("proxy", json!({"name":"."})),
            ("closeConnection", json!({"id":""})),
            ("providerProxy", json!({"name":"ok"})),
            ("disableRules", json!({"disabled":{"-1":true}})),
            ("disableRules", json!({"disabled":{"0":"true"}})),
            ("pprof", json!({"profile":"cmdline"})),
            ("pprof", json!({"profile":"../"})),
            (
                "proxyDelay",
                json!({"name":"a","timeout":0,"url":"https://example.test"}),
            ),
            (
                "groupDelay",
                json!({"name":"a","timeout":5000,"url":"file:///x"}),
            ),
            (
                "groupDelay",
                json!({"name":"a","timeout":5000,"url":"https://example.test","expected":"300-200"}),
            ),
            ("putStorage", json!({"key":"foo"})),
        ] {
            assert!(make(op, args).is_err(), "{op}");
        }
        assert!(
            make(
                "putStorage",
                json!({"key":"big","value":"a".repeat(1024*1024)})
            )
            .is_err()
        );
        let null = make("putStorage", json!({"key":"empty","value":null})).unwrap();
        assert_eq!(null.body.as_deref(), Some("null"));
    }

    #[test]
    fn reads_complete_samples_without_exposing_credentials() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let sample = b"{\"inuse\":0}\n{\"inuse\":8234}\n";
        assert_eq!(
            decode("memory", sample.as_slice(), deadline).unwrap()["inuse"],
            8234
        );
        assert_eq!(
            decode("traffic", sample.as_slice(), deadline).unwrap()["inuse"],
            0
        );
        let events = b"{\"message\":\"ok\"}\n{\"message\":\"a\"}\n{\"partial\":";
        assert_eq!(
            decode("logs", events.as_slice(), deadline)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(decode("logs", &[][..], deadline).unwrap(), json!([]));
        assert_eq!(decode("gc", &[][..], deadline).unwrap(), Value::Null);
        let mut logs = json!([{"message":"Authorization: Bearer abc https://site.test/token?a=b 127.0.0.1:12 tok123","fields":[{"secret":"private"}]}]);
        sanitize(&mut logs, "logs", "127.0.0.1:12", "tok123");
        for secret in ["abc", "site.test", "127.0.0.1", "tok123", "private"] {
            assert!(!logs.to_string().contains(secret));
        }
        let mut config = json!({"mode":"rule","authentication":["private"],"secret":"hidden"});
        sanitize(&mut config, "configs", "127.0.0.1:12", "tok123");
        assert_eq!(config, json!({"mode":"rule"}));
        let mut storage = json!({"authentication":["test"]});
        sanitize(&mut storage, "getStorage", "127.0.0.1:12", "tok123");
        assert_eq!(storage["authentication"], json!(["test"]));
    }
}
