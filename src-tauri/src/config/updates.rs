//! 启动和手动检查共用发布渠道，仅打开受校验的 GitHub 发布页，不执行下载文件。
use super::*;
use semver::Version;
use std::{io::Read, time::Duration};

const INVALID: &str = "未找到有效的客户端版本";
const NETWORK: &str = "无法检查客户端更新，请检查网络或稍后重试";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

const OFFICIAL: &str = "fortunatex-init/clash-bee";

/// 测试渠道同时接收正式版，比较时只看版本号，不因发布顺序降级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    Stable,
    #[default]
    Preview,
}

/// 本地检查偏好与版本信息，设置中不接收也不保存仓库地址。
pub(super) fn settings(automatic: Option<bool>, channel: Option<Channel>) -> Result<Value> {
    let _guard = begin_change()?;
    let store = Storage::open()?;
    let mut s = store.read_settings()?;
    if automatic.is_some() || channel.is_some() {
        store.set_setting(&mut s, GlobalChange::UpdateSettings(automatic, channel))?;
    }
    Ok(json!({
        "automatic": s.auto_check_updates.unwrap_or(true),
        "channel": s.update_channel,
        "current": CURRENT,
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH
    }))
}

/// 只允许完整的语义版本作为标签，拒绝路径、查询参数和任意外部链接。
fn parse_tag(tag: &str) -> Result<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| INVALID.into())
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

/// 同时识别 GitHub 的预发行标记和 SemVer 后缀，跳过草稿及无效标签。
fn describe(data: &Value, channel: Channel) -> Result<Value> {
    let releases = data.as_array().ok_or(INVALID)?;
    let (data, tag, next, preview) = releases
        .iter()
        .filter_map(|item| {
            if item["draft"] != false {
                return None;
            }
            let tag = item["tag_name"].as_str()?;
            let version = parse_tag(tag).ok()?;
            let preview = item["prerelease"].as_bool()? || !version.pre.is_empty();
            if channel == Channel::Stable && preview {
                return None;
            }
            Some((item, tag, version, preview))
        })
        .max_by(|a, b| a.2.cmp_precedence(&b.2).then_with(|| b.3.cmp(&a.3)))
        .ok_or(match channel {
            Channel::Stable => "暂未发布稳定版",
            Channel::Preview => INVALID,
        })?;
    let now = Version::parse(CURRENT).map_err(|_| INVALID)?;
    let asset = data["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .find(|name| matches_package(name, std::env::consts::OS, std::env::consts::ARCH));
    Ok(
        json!({"repository":OFFICIAL,"tag":tag,"prerelease":preview,"available":next.cmp_precedence(&now).is_gt(),"asset":asset}),
    )
}

/// 网络请求不持有配置锁，启动期间网络不可用也不会阻塞代理连接。
pub(super) fn check() -> Result<Value> {
    let channel = {
        let _guard = begin_change()?;
        Storage::open()?.read_settings()?.update_channel
    };
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("Clash-Bee/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| NETWORK)?;
    let endpoint = format!("https://api.github.com/repos/{OFFICIAL}/releases?per_page=100");
    fetch(client.get(endpoint), channel)
}

/// 生产请求固定发往 GitHub，单元测试可将相同的响应处理逻辑连接到临时回环服务。
fn fetch(request: reqwest::blocking::RequestBuilder, channel: Channel) -> Result<Value> {
    let response = request
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|_| NETWORK)?;
    match response.status().as_u16() {
        200 => {}
        404 => return Err("仓库不存在或未公开".into()),
        403 | 429 => return Err("GitHub 暂时限制了请求，请稍后重试".into()),
        _ => return Err(NETWORK.into()),
    }
    let mut body = Vec::new();
    response
        .take(4 * 1024 * 1024)
        .read_to_end(&mut body)
        .map_err(|_| NETWORK)?;
    describe(
        &serde_json::from_slice(&body).map_err(|_| INVALID)?,
        channel,
    )
}

/// 打开入口只接受版本标签。下载目标始终由原生端固定，不能被旧配置或响应覆盖。
pub(super) fn open(tag: String) -> Result<Value> {
    parse_tag(&tag)?;
    let url = format!("https://github.com/{OFFICIAL}/releases/tag/{tag}");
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
            "http://{}/repos/demo/repo/releases?per_page=100",
            server.local_addr().unwrap()
        );
        let worker = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let headers: Vec<_> = std::io::BufReader::new(&client)
                .lines()
                .map_while(std::result::Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            assert!(headers[0].starts_with("GET /repos/demo/repo/releases?per_page=100 "));
            assert!(
                headers
                    .iter()
                    .any(|line| line.eq_ignore_ascii_case("Accept: application/vnd.github+json"))
            );
            let body = json!([{"tag_name":"v42.5.0","prerelease":false,"draft":false,"assets":[]}])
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
        let view = fetch(client.get(endpoint), Channel::Stable).unwrap();
        worker.join().unwrap();
        assert_eq!(view["tag"], "v42.5.0");
        assert_eq!(view["available"], true);
    }

    /// 拒绝路径穿越和外部链接，忽略服务端提供的任意跳转地址。
    #[test]
    fn restrict_release_tag() {
        for bad in ["v2.0.0/beta.1", "latest", "2.0.0?a", "v1.0.0/.."] {
            assert!(parse_tag(bad).is_err());
        }
        let mut data = json!({"tag_name":"v99.0.1","draft":false,"prerelease":false,"assets":[],"html_url":"file:///tmp/x"});
        let view = describe(&json!([data]), Channel::Stable).unwrap();
        assert_eq!(view["available"], true);
        assert!(view.get("html_url").is_none());
        assert_eq!(view["repository"], OFFICIAL);
        data["tag_name"] = json!(CURRENT);
        assert_eq!(
            describe(&json!([data]), Channel::Preview).unwrap()["available"],
            false
        );
        data["prerelease"] = json!(true);
        assert!(describe(&json!([data]), Channel::Stable).is_err());
    }
    /// 稳定渠道同时排除 GitHub 标记的预发行版和带有预发行后缀的版本。
    #[test]
    fn channels_ignore_drafts_and_compare_versions() {
        let data = json!([
            {"tag_name":"v999.0.0","draft":true,"prerelease":false},
            {"tag_name":"latest","draft":false,"prerelease":false},
            {"tag_name":"v3.0.0-beta.1","draft":false,"prerelease":false},
            {"tag_name":"v4.0.0","draft":false,"prerelease":true},
            {"tag_name":"v2.10.0","draft":false,"prerelease":false},
            {"tag_name":"v2.9.0","draft":false,"prerelease":false}
        ]);
        assert_eq!(describe(&data, Channel::Stable).unwrap()["tag"], "v2.10.0");
        let preview = describe(&data, Channel::Preview).unwrap();
        assert_eq!(preview["tag"], "v4.0.0");
        assert_eq!(preview["prerelease"], true);
        assert!(describe(&json!([]), Channel::Stable).is_err());
        let older = json!([{"tag_name":"v0.0.0","draft":false,"prerelease":true}]);
        assert_eq!(
            describe(&older, Channel::Preview).unwrap()["available"],
            false
        );
    }

    /// 发布候选版按数字排序，同一版本去掉候选后缀后可以正常升级到正式版。
    #[test]
    fn release_candidates_precede_the_final_version() {
        let mut releases = vec![
            json!({"tag_name":"v0.0.1-rc.2","draft":false,"prerelease":true}),
            json!({"tag_name":"v0.0.1-rc.10","draft":false,"prerelease":true}),
        ];
        assert!(describe(&json!(releases), Channel::Stable).is_err());
        assert_eq!(
            describe(&json!(releases), Channel::Preview).unwrap()["tag"],
            "v0.0.1-rc.10"
        );
        releases.push(json!({"tag_name":"v0.0.1","draft":false,"prerelease":false}));
        for channel in [Channel::Stable, Channel::Preview] {
            assert_eq!(
                describe(&json!(releases), channel).unwrap()["tag"],
                "v0.0.1"
            );
        }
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
