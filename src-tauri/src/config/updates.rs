//! 仅由用户手动检查客户端正式发布。内核仍与客户端一起发布，不执行下载的程序。
use super::*;
use semver::Version;
use std::{io::Read, time::Duration};

const REPO: &str = "请填写有效的 GitHub 仓库，例如 owner/repo";
const INVALID: &str = "未找到有效的客户端正式版本";
const NETWORK: &str = "无法检查客户端更新，请检查网络或稍后重试";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// 只接受 GitHub 的所有者和仓库，禁止把自定义请求地址、查询串和凭据交给底层客户端。
pub(super) fn repository(raw: &str) -> Result<String> {
    let source = raw.trim().trim_end_matches('/');
    let source = source.strip_prefix("https://github.com/").unwrap_or(source);
    let source = source.strip_suffix(".git").unwrap_or(source);
    let (owner, repo) = source.split_once('/').ok_or(REPO)?;
    if owner.is_empty()
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        || repo.trim_matches('.').is_empty()
        || !repo
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err(REPO.into());
    }
    Ok(source.into())
}

/// 读取发布源与当前版本无需联网。清空来源后不再请求任何发布仓库。
pub(super) fn settings(change: Option<String>) -> Result<Value> {
    let _guard = begin_change()?;
    let store = Storage::open()?;
    let mut s = store.read_settings()?;
    if let Some(raw) = change {
        store.set_setting(&mut s, GlobalChange::UpdateRepository(raw))?;
    }
    Ok(
        json!({"repository":s.update_repository,"current":CURRENT,"platform":std::env::consts::OS,"arch":std::env::consts::ARCH}),
    )
}

/// 版本名只能是稳定的 SemVer 标签，不把外部元数据中的任意地址带到系统浏览器。
fn stable(tag: &str) -> Result<Version> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| INVALID)?;
    if !version.pre.is_empty() {
        return Err(INVALID.into());
    }
    Ok(version)
}

/// 只识别与当前系统和 CPU 匹配的安装包，其余格式可在版本页手动选择。
fn matches_package(name: &str, os: &str, arch: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ext = match os {
        "windows" => name.ends_with(".exe") || name.ends_with(".msi"),
        "macos" => name.ends_with(".dmg") || name.ends_with(".app.tar.gz"),
        "linux" => name.ends_with(".appimage") || name.ends_with(".deb") || name.ends_with(".rpm"),
        _ => false,
    };
    let n = name.replace("x86_64", "amd64");
    ext && n
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| match arch {
            "x86_64" => matches!(part, "amd64" | "x64") || (os == "macos" && part == "universal"),
            "aarch64" => {
                matches!(part, "arm64" | "aarch64") || (os == "macos" && part == "universal")
            }
            _ => false,
        })
}

/// 比较版本优先级时忽略构建元数据，避免相同版本反复提示更新。
fn describe(data: &Value, repo: &str) -> Result<Value> {
    if data["prerelease"] != false || data["draft"] != false {
        return Err(INVALID.into());
    }
    let tag = data["tag_name"].as_str().ok_or(INVALID)?;
    let next = stable(tag)?;
    let now = Version::parse(CURRENT).map_err(|_| INVALID)?;
    let asset = data["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .find(|name| matches_package(name, std::env::consts::OS, std::env::consts::ARCH));
    Ok(
        json!({"repository":repo,"tag":tag,"available":next.cmp_precedence(&now).is_gt(),"asset":asset}),
    )
}

/// 只读取稳定版元数据。请求离开配置锁后执行，不保存或展示服务器原始错误。
pub(super) fn check() -> Result<Value> {
    let info = settings(None)?;
    let repo = repository(info["repository"].as_str().unwrap_or_default())?;
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("Clash-Bee/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| NETWORK)?;
    let endpoint = format!("https://api.github.com/repos/{repo}/releases/latest");
    fetch(client.get(endpoint), &repo)
}

/// 生产请求固定发往 GitHub，单元测试可将相同的响应处理逻辑连接到临时回环服务。
fn fetch(request: reqwest::blocking::RequestBuilder, repo: &str) -> Result<Value> {
    let response = request
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|_| NETWORK)?;
    match response.status().as_u16() {
        200 => {}
        404 => return Err("仓库不存在、未公开或尚未发布正式版".into()),
        403 | 429 => return Err("GitHub 暂时限制了请求，请稍后重试".into()),
        _ => return Err(NETWORK.into()),
    }
    let mut body = Vec::new();
    response
        .take(4 * 1024 * 1024)
        .read_to_end(&mut body)
        .map_err(|_| NETWORK)?;
    describe(&serde_json::from_slice(&body).map_err(|_| INVALID)?, repo)
}

/// 由本机保存的发布源重新构造公开版本页，仓库切换后旧的结果不可复用。
pub(super) fn open(repo: String, tag: String) -> Result<Value> {
    let info = settings(None)?;
    if info["repository"] != repo {
        return Err("发布仓库已修改，请重新检查".into());
    }
    let source = repository(&repo)?;
    stable(&tag)?;
    let url = format!("https://github.com/{source}/releases/tag/{tag}");
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|_| "无法打开发布页面")?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 验证完整 HTTP 协议和版本判定，不调用实际发布仓库，也不依赖系统代理。
    #[test]
    fn isolated_release_check() {
        use std::{io::BufRead, net::TcpListener};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/repos/demo/repo/releases/latest",
            server.local_addr().unwrap()
        );
        let worker = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let headers: Vec<_> = std::io::BufReader::new(&client)
                .lines()
                .map_while(std::result::Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            assert!(headers[0].starts_with("GET /repos/demo/repo/releases/latest "));
            assert!(
                headers
                    .iter()
                    .any(|line| line.eq_ignore_ascii_case("Accept: application/vnd.github+json"))
            );
            let body = json!({"tag_name":"v42.5.0","prerelease":false,"draft":false,"assets":[]})
                .to_string();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let view = fetch(client.get(endpoint), "demo/repo").unwrap();
        worker.join().unwrap();
        assert_eq!(view["tag"], "v42.5.0");
        assert_eq!(view["available"], true);
    }

    /// 非 GitHub 地址、路径穿越、预览版和带查询参数的标签不能进入打开链接的路径。
    #[test]
    fn restrict_source_and_stable_version() {
        assert_eq!(
            repository(" https://github.com/demo/Clash-Bee.git/ ").unwrap(),
            "demo/Clash-Bee"
        );
        for bad in [
            "",
            "../repo",
            "demo/..",
            "demo/a?b",
            "demo//c",
            "https://github.com.other/demo/repo",
            "file:///tmp/x",
        ] {
            assert!(repository(bad).is_err());
        }
        for bad in ["v2.0.0-beta.1", "latest", "2.0.0?a", "v1.0.0/.."] {
            assert!(stable(bad).is_err());
        }
        let mut data = json!({"tag_name":"v99.0.1","draft":false,"prerelease":false,"assets":[],"html_url":"file:///tmp/x"});
        let view = describe(&data, "demo/repo").unwrap();
        assert_eq!(view["available"], true);
        assert!(view.get("html_url").is_none());
        data["tag_name"] = json!(CURRENT);
        assert_eq!(describe(&data, "demo/repo").unwrap()["available"], false);
        data["prerelease"] = json!(true);
        assert!(describe(&data, "demo/repo").is_err());
    }
    /// 跨端匹配覆盖三种安装包与不同架构，拒绝签名文件和其他系统的安装包。
    #[test]
    fn selects_desktop_packages() {
        for (os, arch, asset) in [
            ("windows", "x86_64", "Clash Bee_1.2.3_x64-setup.exe"),
            ("windows", "aarch64", "Clash Bee_1.2.3_arm64.msi"),
            ("macos", "aarch64", "Clash Bee_1.2.3_aarch64.dmg"),
            ("macos", "x86_64", "Clash Bee_1.2.3_universal.dmg"),
            ("linux", "aarch64", "clash-bee_1.2.3_arm64.deb"),
            ("linux", "x86_64", "clash-bee_1.2.3_x86_64.AppImage"),
        ] {
            assert!(matches_package(asset, os, arch));
            assert!(!matches_package(&format!("{asset}.sig"), os, arch));
        }
        assert!(!matches_package("Clash.Bee_arm64.dmg", "macos", "x86_64"));
        assert!(!matches_package("Clash.Bee_x64.exe", "linux", "x86_64"));
    }
}
