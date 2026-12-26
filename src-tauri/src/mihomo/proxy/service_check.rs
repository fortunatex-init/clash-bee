//! 从用户已保存的列表检测服务。图标和测速共用代理入口，只有图标单独解析跳转。
mod icon;
use super::{Result, STATE, check};
pub(crate) use icon::fetch_icon;
use reqwest::{Proxy, Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// 每项仅包含显示信息和检测地址，不能配置请求头、认证或代理。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// 内置标识保持兼容，自定义项使用 UUID，名称或地址修改后仍能定位。
    pub id: String,
    pub name: String,
    /// 仅主动检测时请求完整地址，图标只使用站点来源，不带检测路径或参数。
    pub url: String,
}

/// 首次使用和恢复默认共用此列表。部分首页会拒绝匿名请求，使用同域公开资源检测连通性。
pub(crate) fn defaults() -> Vec<Site> {
    [
        ("bilibili", "哔哩哔哩大陆", "https://www.bilibili.com/"),
        (
            "bilibiliHmt",
            "哔哩哔哩港澳台",
            "https://www.bilibili.com/bangumi/play/ss26959",
        ),
        (
            "bahamut",
            "Bahamut Anime",
            "https://ani.gamer.com.tw/robots.txt",
        ),
        ("chatgpt", "ChatGPT Web", "https://chatgpt.com/"),
        ("claude", "Claude", "https://claude.ai/robots.txt"),
        ("disney", "Disney+", "https://www.disneyplus.com/"),
        ("gemini", "Gemini", "https://gemini.google.com/"),
        ("muse", "Muse AI", "https://muse.ai/"),
        ("netflix", "Netflix", "https://www.netflix.com/"),
        (
            "prime",
            "Prime Video",
            "https://www.primevideo.com/robots.txt",
        ),
        ("spotify", "Spotify", "https://open.spotify.com/"),
        ("tiktok", "TikTok", "https://www.tiktok.com/"),
        (
            "youtube",
            "YouTube Premium",
            "https://www.youtube.com/premium",
        ),
        (
            "google",
            "Google 搜索",
            "https://www.google.com/generate_204",
        ),
        ("github", "GitHub", "https://github.com/"),
        ("telegram", "Telegram Web", "https://web.telegram.org/"),
        ("discord", "Discord", "https://discord.com/"),
        ("x", "X", "https://x.com/"),
    ]
    .into_iter()
    .map(|(id, name, url)| Site {
        id: id.into(),
        name: name.into(),
        url: url.into(),
    })
    .collect()
}

/// 同时检查原始地址与解析结果，拒绝解析器会自动剔除的空凭据、控制字符和异常分隔符。
pub(super) fn checked_url(raw: &str) -> Result<Url> {
    const INVALID: &str = "服务检测地址无效，请填写不含凭据和片段的 HTTP 或 HTTPS 地址";
    let (scheme, rest) = raw.split_once("://").ok_or(INVALID)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || authority.is_empty()
        || authority.contains('@')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(INVALID.into());
    }
    let url = Url::parse(raw).map_err(|_| INVALID)?;
    if !url.has_host()
        || url.port() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID.into());
    }
    Ok(url)
}

/// 校验整份列表再保存，允许编辑内置项、移除全部项目和为同一域名配置不同路径。
pub(crate) fn validate(sites: &[Site]) -> Result<()> {
    const INVALID_ID: &str = "服务检测标识无效或重复";
    let builtins = defaults();
    let mut ids = HashSet::new();
    for site in sites {
        let id = if builtins.iter().any(|s| s.id == site.id) {
            site.id.clone()
        } else {
            Uuid::parse_str(&site.id)
                .map_err(|_| INVALID_ID)?
                .to_string()
        };
        if !ids.insert(id) {
            return Err(INVALID_ID.into());
        }
        if site.name.trim().is_empty() || site.name.chars().any(char::is_control) {
            return Err("服务名称不能为空或包含控制字符".into());
        }
        checked_url(&site.url)?;
    }
    Ok(())
}

/// 连接切换后旧请求不再有效。仅读取本机回环入口，不依赖系统代理开关。
fn port(instance: Uuid) -> Result<u16> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    let active = state.active.as_ref().ok_or("内核未启动")?;
    if active.identity != instance {
        return Err("内核实例已切换，请重试".into());
    }
    // 服务检测直连本机内核入口，不能把缺少端口误报为系统代理设置问题。
    active
        .plan
        .bindings
        .local_port(&active.plan.ports)
        .map_err(|_| "服务检测需要可用的本机 HTTP 或混合端口".into())
}

/// 只计时到收到首个 HTTP 响应头。明确显示拒绝和错误状态，不把限流误判为无法连接。
pub(super) fn measure(request: reqwest::blocking::RequestBuilder) -> Value {
    let start = Instant::now();
    match request.send() {
        Ok(response) => json!({
            "status": response.status().as_u16(),
            "ms": start.elapsed().as_millis(),
        }),
        Err(error) if error.is_timeout() => json!({"error":"timeout"}),
        Err(_) => json!({"error":"unreachable"}),
    }
}

/// 新建独立连接，始终显式代理。没有活动入口时不回退到本机网络。
pub(crate) fn run(instance: Uuid, site: Site) -> Result<Value> {
    if crate::platform::allow_network_change().is_err() {
        return Err("隔离测试仅允许回环地址".into());
    }
    let url = checked_url(&site.url)?;
    let client = proxy_client(port(instance)?)?;
    let result = measure(client.get(url));
    port(instance)?;
    Ok(result)
}

/// 不继承宿主代理和绕过名单，端口仅取自当前内核。
fn proxy_client(port: u16) -> Result<Client> {
    build_client(port, None)
}

/// 竞技场使用带临时认证的独立回环入口，与首页共用请求策略和超时。
pub(super) fn build_client(port: u16, password: Option<&str>) -> Result<Client> {
    let proxy = Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|_| "无法创建检测请求")?;
    let proxy = match password {
        Some(secret) => proxy.basic_auth("bee", secret),
        None => proxy,
    };
    Client::builder()
        .no_proxy()
        .proxy(proxy)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(8))
        .user_agent(concat!("Clash-Bee/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "无法创建检测请求".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    /// 默认列表可全量恢复，内置地址可以手动调整，自定义 UUID 不与其他项目复用。
    #[test]
    fn editable_services_keep_unique_ids() {
        let mut sites = defaults();
        assert_eq!(sites.len(), 18);
        assert_eq!(
            sites.iter().find(|s| s.id == "prime").unwrap().url,
            "https://www.primevideo.com/robots.txt"
        );
        validate(&sites).unwrap();
        validate(&[]).unwrap();
        sites[0].url = "http://example.test:8080/a?q=b".into();
        sites.push(Site {
            id: Uuid::new_v4().to_string(),
            name: "自定义".into(),
            url: "https://example.test/other".into(),
        });
        validate(&sites).unwrap();
        sites.push(sites.last().unwrap().clone());
        assert!(validate(&sites).is_err());
        sites.last_mut().unwrap().id = "external".into();
        assert!(validate(&sites).is_err());
        sites.last_mut().unwrap().id = Uuid::new_v4().to_string();
        for bad in ["", "  ", "name\nextra"] {
            sites.last_mut().unwrap().name = bad.into();
            assert!(validate(&sites).is_err());
        }
    }

    /// 错误信息不得回显地址或凭据，非法站点不能进入请求流程。
    #[test]
    fn invalid_urls_are_rejected_without_echoing_input() {
        for raw in [
            "",
            "example.test",
            "file:///etc/hosts",
            "ftp://example.test",
            "http:///example.test",
            "https:example.test/://other",
            "https://",
            "https://@example.test",
            "https://user:secret@example.test/",
            "http://example.test#fragment",
            "http://example.test:0",
            "http://x\\example.test",
            "http://host/\nextra",
            "http://host/with space",
        ] {
            let error = checked_url(raw).unwrap_err();
            assert!(!error.contains("secret"));
        }
    }

    /// 自定义 HTTP 网站也必须经由显式代理，拒绝响应原样显示，不直接请求目标。
    #[test]
    fn plain_http_also_uses_proxy() {
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let url = format!("http://{}/test", target.local_addr().unwrap());
        let client = proxy_client(proxy.local_addr().unwrap().port()).unwrap();
        let request = client.get(checked_url(&url).unwrap());
        let worker = thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (mut socket, _) = proxy.accept().unwrap();
            let mut first = String::new();
            BufReader::new(&socket).read_line(&mut first).unwrap();
            assert!(first.starts_with(&format!("GET {url} ")));
            write!(
                socket,
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });
        let result = measure(request);
        assert_eq!(result["status"], 403);
        worker.join().unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    /// 临时代理拒绝连接时，不能绕过代理向目标地址重试。
    #[test]
    fn proxy_failure_never_falls_back_to_direct() {
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let address = target.local_addr().unwrap();
        let client = proxy_client(proxy.local_addr().unwrap().port()).unwrap();
        let worker = thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (mut socket, _) = proxy.accept().unwrap();
            let mut first = String::new();
            BufReader::new(&socket).read_line(&mut first).unwrap();
            assert!(first.starts_with(&format!("CONNECT {address} ")));
            write!(
                socket,
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });
        let result = measure(client.get(format!("https://{address}/")));
        worker.join().unwrap();
        assert_eq!(result["error"], "unreachable");
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    /// 回环服务模拟成功、拒绝及重定向，确保及时返回且不追随跳转。
    #[test]
    fn first_response_preserves_status_and_latency() {
        for code in [200, 204, 302, 403, 503] {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", server.local_addr().unwrap());
            let worker = thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                let mut buf = [0; 1024];
                assert!(socket.read(&mut buf).unwrap() > 0);
                write!(
                    socket,
                    "HTTP/1.1 {code} Test\r\nLocation: /other\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap();
            });
            let client = Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap();
            let data = measure(client.get(url));
            worker.join().unwrap();
            assert_eq!(data["status"], code);
            assert!(data["ms"].is_u64());
        }
    }
}
