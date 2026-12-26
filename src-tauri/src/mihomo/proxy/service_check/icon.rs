//! 只读取站点图标和必要的首页片段。页面内容不进入 WebView、日志或检测结果。
use super::{Result, Site, checked_url, port, proxy_client};
use base64::{Engine, engine::general_purpose::STANDARD};
use dom_query::Document;
use reqwest::{Url, blocking::Response, header::LOCATION};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Read;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// 对解压后的数据限长，图标超限丢弃，首页只解析开头的图标声明。
const ICON_LIMIT: u64 = 512 * 1024;
const HEAD_LIMIT: u64 = 128 * 1024;

/// 去掉检测用的路径和查询，例如 robots.txt、generate_204 和用户自定义参数。
fn site_root(raw: &str) -> Result<Url> {
    let mut url = checked_url(raw)?;
    url.set_path("/");
    url.set_query(None);
    Ok(url)
}

/// 只使用当前实例的回环代理，所有候选共用一次超时预算，切换实例后停止派发。
pub(crate) fn fetch_icon(instance: Uuid, site: Site) -> Result<Value> {
    crate::platform::allow_network_change()?;
    let root = site_root(&site.url)?;
    let entry = port(instance)?;
    let client = proxy_client(entry)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let image = discover(&root, |url| {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if port(instance).ok()? != entry {
            return None;
        }
        client.get(url.clone()).timeout(remaining).send().ok()
    });
    port(instance)?;
    Ok(json!({ "origin": root.origin().ascii_serialization(), "image": image }))
}

/// 同源链接沿用已保存的端口。站外图标仅允许常规 HTTPS 域名，拒绝凭据、本机地址和降级。
fn resolve(root: &Url, base: &Url, link: &str) -> Option<Url> {
    let mut url = base.join(link.trim()).ok()?;
    url.set_fragment(None);
    let url = checked_url(url.as_str()).ok()?;
    if base.scheme() == "https" && url.scheme() != "https" {
        return None;
    }
    if url.origin() != root.origin() {
        let domain = url.domain()?.trim_end_matches('.');
        if url.scheme() != "https"
            || url.port().is_some()
            || !domain.contains('.')
            || domain.ends_with(".localhost")
            || domain.ends_with(".local")
        {
            return None;
        }
    }
    Some(url)
}

/// 图标可由站点重定向至静态资源域名。逐跳校验，保留首页最终地址用于相对路径解析。
fn get(
    root: &Url,
    mut url: Url,
    send: &mut impl FnMut(&Url) -> Option<Response>,
) -> Option<(Url, Response)> {
    let mut visited = HashSet::new();
    for _ in 0..3 {
        // 循环跳转立即停止，避免同一次发现反复等待相同响应。
        if !visited.insert(url.clone()) {
            return None;
        }
        let response = send(&url)?;
        if response.status().is_success() {
            return Some((url, response));
        }
        if !response.status().is_redirection() {
            return None;
        }
        url = resolve(root, &url, response.headers().get(LOCATION)?.to_str().ok()?)?;
    }
    None
}

/// 识别图像内容而非信任扩展名，避免把登录页、拦截页或空响应当作图标。
fn image(response: Response) -> Option<String> {
    let mut data = Vec::new();
    response.take(ICON_LIMIT + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > ICON_LIMIT {
        return None;
    }
    let mime = match data.as_slice() {
        [0, 0, 1, 0, ..] => "x-icon",
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => "png",
        [255, 216, 255, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        _ if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") => "webp",
        _ => {
            let text = std::str::from_utf8(&data)
                .ok()?
                .trim_start_matches('\u{feff}')
                .trim_start();
            if !(text.starts_with("<svg") || text.starts_with("<?xml") && text.contains("<svg")) {
                return None;
            }
            "svg+xml"
        }
    };
    Some(format!(
        "data:image/{mime};base64,{}",
        STANDARD.encode(data)
    ))
}

/// 解析网站声明的图标，支持相对地址、shortcut icon、Apple 触屏图标和静态资源域名。
fn links(root: &Url, page: &Url, html: &str) -> Vec<Url> {
    let doc = Document::from(html);
    let base = doc
        .select("base[href]")
        .attr("href")
        .and_then(|href| resolve(root, page, &href));
    let mut icons = Vec::new();
    let standard = root.join("/favicon.ico").ok();
    for link in doc.select("link[rel][href]").nodes() {
        let Some(rel) = link.attr("rel") else {
            continue;
        };
        if !rel.split_ascii_whitespace().any(|token| {
            token.eq_ignore_ascii_case("icon") || token.eq_ignore_ascii_case("apple-touch-icon")
        }) {
            continue;
        }
        let Some(href) = link.attr("href") else {
            continue;
        };
        if let Some(url) = resolve(root, base.as_ref().unwrap_or(page), &href)
            && url != *root
            && Some(&url) != standard.as_ref()
            && !icons.contains(&url)
        {
            icons.push(url);
            if icons.len() == 3 {
                break;
            }
        }
    }
    icons
}

/// 优先尝试标准路径，缺失时再读取首页，绝不访问用户配置的检测子路径。
fn discover(root: &Url, mut send: impl FnMut(&Url) -> Option<Response>) -> Option<String> {
    let favicon = root.join("/favicon.ico").ok()?;
    if let Some((_, response)) = get(root, favicon, &mut send)
        && let Some(data) = image(response)
    {
        return Some(data);
    }
    let (page, response) = get(root, root.clone(), &mut send)?;
    let mut head = Vec::new();
    response.take(HEAD_LIMIT).read_to_end(&mut head).ok()?;
    links(root, &page, &String::from_utf8_lossy(&head))
        .into_iter()
        .find_map(|url| image(get(root, url, &mut send)?.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    /// 模拟回环代理返回的真实 HTTP 响应，逐条核对出站路径，测试不解析外部域名。
    fn response(url: &Url, status: &str, body: &[u8]) -> Response {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = proxy_client(listener.local_addr().unwrap().port()).unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                let (mut socket, _) = listener.accept().unwrap();
                let mut first = String::new();
                BufReader::new(&socket).read_line(&mut first).unwrap();
                assert!(first.starts_with(&format!("GET {url} ")));
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(body).unwrap();
            });
            client.get(url.clone()).send().unwrap()
        })
    }

    /// 同源的多条检测配置共享图标，不请求具体检测地址，不暴露查询参数。
    #[test]
    fn favicon_uses_only_origin() {
        let root = site_root("http://demo.test:8080/probe?key=private").unwrap();
        assert_eq!(root, site_root("http://demo.test:8080/other").unwrap());
        let mut calls = 0;
        let data = discover(&root, |url| {
            calls += 1;
            assert_eq!(url.as_str(), "http://demo.test:8080/favicon.ico");
            Some(response(
                url,
                "200 OK",
                include_bytes!("../../../../icons/icon.png"),
            ))
        });
        assert_eq!(calls, 1);
        assert!(data.unwrap().starts_with("data:image/png;base64,"));
    }

    /// 标准路径返回 HTML 时，从重定向后的首页解析相对地址并跳过坏候选。
    #[test]
    fn html_fallback_follows_validated_links() {
        let root = site_root("http://demo.test/robots.txt").unwrap();
        let mut seen = Vec::new();
        let data = discover(&root, |url| {
            seen.push(url.path().to_owned());
            Some(match url.path() {
                "/favicon.ico" => response(url, "200 OK", b"<html>not an icon</html>"),
                "/" => response(url, "302 Found\r\nLocation: /home/", b""),
                "/home/" => response(
                    url,
                    "200 OK",
                    br#"
                    <link rel="stylesheet" href="style.css">
                    <link rel="shortcut ICON" href="/favicon.ico">
                    <link rel="icon" href="missing.png">
                    <link href="icon.svg" rel="apple-touch-icon">
                "#,
                ),
                "/home/missing.png" => response(url, "404 Not Found", b""),
                "/home/icon.svg" => {
                    response(url, "200 OK", b"<svg xmlns='http://www.w3.org/2000/svg'/>")
                }
                _ => panic!("unexpected path"),
            })
        });
        assert!(data.unwrap().starts_with("data:image/svg+xml;base64,"));
        assert_eq!(
            seen,
            [
                "/favicon.ico",
                "/",
                "/home/",
                "/home/missing.png",
                "/home/icon.svg"
            ]
        );
    }

    /// 仅解析允许的链接，拒绝明文降级、外部 IP、私有协议及带凭据的地址。
    #[test]
    fn icon_links_are_resolved_and_filtered() {
        let root = site_root("https://demo.test/").unwrap();
        let html = r#"<base href="/static/">
            <link rel=icon href="file:///secret">
            <link rel=icon href="http://demo.test/icon">
            <link rel=icon href="https://127.0.0.1/a">
            <link rel=icon href="https://user:pass@demo.test/a">
            <link rel=icon href="https://localhost/a">
            <link rel=icon href="app.png?v=1&amp;size=32">
            <link rel=icon href="//cdn.example.org/app.ico">
            <link rel=icon href="//cdn.example.org/app.ico">"#;
        let result = links(&root, &root, html);
        assert_eq!(result.len(), 2);
        assert_eq!(
            result[0].as_str(),
            "https://demo.test/static/app.png?v=1&size=32"
        );
        assert_eq!(result[1].as_str(), "https://cdn.example.org/app.ico");
    }

    /// 过大响应、跳转循环及隔离环境都不触发外部访问或返回伪图标。
    #[test]
    fn failures_are_bounded() {
        let root = site_root("http://demo.test/").unwrap();
        let mut oversized = vec![0; ICON_LIMIT as usize + 1];
        oversized[2] = 1;
        assert!(image(response(&root, "200 OK", &oversized)).is_none());
        let mut count = 0;
        assert!(
            discover(&root, |url| {
                count += 1;
                Some(response(url, "302 Found\r\nLocation: /loop", b""))
            })
            .is_none()
        );
        assert_eq!(count, 4);
        assert!(fetch_icon(Uuid::new_v4(), super::super::defaults().remove(0)).is_err());
    }
}
