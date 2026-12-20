//! 通过当前 Mihomo 的 HTTP 入口检测固定服务，不读取账户、不跟随跳转、不改变分流。
use super::{Result, STATE, check};
use reqwest::{Proxy, blocking::Client, redirect::Policy};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// 仅允许界面指定服务标识，不接受 URL、端口、请求头或凭据。
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Site {
    Bilibili,
    BilibiliHmt,
    Bahamut,
    Chatgpt,
    Claude,
    Disney,
    Gemini,
    Muse,
    Netflix,
    Prime,
    Spotify,
    Tiktok,
    Youtube,
    Google,
    Github,
    Telegram,
    Discord,
    X,
}

impl Site {
    /// 哔哩哔哩分别请求主站和港澳台番剧页，仅测页面响应，不发起播放。
    fn url(self) -> &'static str {
        match self {
            Self::Bilibili => "https://www.bilibili.com/",
            Self::BilibiliHmt => "https://www.bilibili.com/bangumi/play/ss26959",
            // 首页可能拒绝非浏览器请求。使用同域公开资源检测 HTTPS 连通性，不判断登录权限。
            Self::Bahamut => "https://ani.gamer.com.tw/robots.txt",
            Self::Claude => "https://claude.ai/robots.txt",
            Self::Chatgpt => "https://chatgpt.com/",
            Self::Disney => "https://www.disneyplus.com/",
            Self::Gemini => "https://gemini.google.com/",
            Self::Muse => "https://muse.ai/",
            Self::Netflix => "https://www.netflix.com/",
            Self::Prime => "https://www.primevideo.com/",
            Self::Spotify => "https://open.spotify.com/",
            Self::Tiktok => "https://www.tiktok.com/",
            Self::Youtube => "https://www.youtube.com/premium",
            Self::Google => "https://www.google.com/generate_204",
            Self::Github => "https://github.com/",
            Self::Telegram => "https://web.telegram.org/",
            Self::Discord => "https://discord.com/",
            Self::X => "https://x.com/",
        }
    }
}

/// 连接切换后旧请求不再有效。仅读取本机回环入口，不依赖系统代理开关。
fn port(instance: Uuid) -> Result<u16> {
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    let active = state.active.as_ref().ok_or("内核未启动")?;
    if active.identity != instance {
        return Err("内核实例已切换，请重试".into());
    }
    active.plan.bindings.local_port(&active.plan.ports)
}

/// 只计时到收到首个 HTTP 响应头。明确显示拒绝和错误状态，不把限流误判为无法连接。
fn measure(request: reqwest::blocking::RequestBuilder) -> Value {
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
    if cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some() {
        return Err("隔离测试仅允许回环地址".into());
    }
    let client = proxy_client(port(instance)?)?;
    let result = measure(client.get(site.url()));
    port(instance)?;
    Ok(result)
}

/// 不继承宿主代理和绕过名单，端口仅取自当前内核。
fn proxy_client(port: u16) -> Result<Client> {
    let proxy = Proxy::https(format!("http://127.0.0.1:{port}")).map_err(|_| "无法创建检测请求")?;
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

    /// 仅允许内置站点。检测地址不由外部传入。
    #[test]
    fn only_known_services_are_allowed() {
        for name in [
            "bilibili",
            "bilibiliHmt",
            "bahamut",
            "chatgpt",
            "claude",
            "disney",
            "gemini",
            "muse",
            "netflix",
            "prime",
            "spotify",
            "tiktok",
            "youtube",
            "google",
            "github",
            "telegram",
            "discord",
            "x",
        ] {
            let site: Site = serde_json::from_value(json!(name)).unwrap();
            assert!(site.url().starts_with("https://"));
        }
        assert!(serde_json::from_value::<Site>(json!("http://localhost")).is_err());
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
