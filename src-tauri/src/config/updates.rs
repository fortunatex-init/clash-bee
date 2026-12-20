//! 启动和手动检查共用发布渠道，仅安装指定仓库中版本和签名均匹配的更新。
use super::*;
use semver::Version;
use std::{io::Read, time::Duration};
use tauri_plugin_updater::UpdaterExt;

const INVALID: &str = "未找到有效的客户端版本";
const NETWORK: &str = "无法检查客户端更新，请检查网络或稍后重试";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

const OFFICIAL: &str = "fortunatex-init/clash-bee";

/// 测试渠道同时接收正式版，比较时只看版本号，不因发布顺序降级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    #[default]
    Stable,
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
        "portable": portable_dir().is_some(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH
    }))
}

/// 只允许完整的语义版本作为标签，拒绝路径、查询参数和任意外部链接。
fn parse_tag(tag: &str) -> Result<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| INVALID.into())
}

/// 文件名与发布流程保持一致。macOS 更新使用应用归档，不能直接安装 DMG。
fn package(tag: &str, os: &str, arch: &str, portable: bool) -> Option<String> {
    let cpu = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let suffix = match (os, portable) {
        ("windows", true) => "-portable.zip",
        ("windows", false) => ".exe",
        ("macos", false) => ".app.tar.gz",
        ("linux", false) => ".AppImage",
        _ => return None,
    };
    Some(format!(
        "Clash-Bee-{}-{os}-{cpu}{suffix}",
        tag.strip_prefix('v')?
    ))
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
            Channel::Stable => "暂未发布正式版",
            Channel::Preview => INVALID,
        })?;
    let now = Version::parse(CURRENT).map_err(|_| INVALID)?;
    let has_file = |name: &str| {
        data["assets"].as_array().is_some_and(|files| {
            files
                .iter()
                .any(|a| a["name"] == name && a["state"] == "uploaded")
        })
    };
    let asset = package(
        tag,
        std::env::consts::OS,
        std::env::consts::ARCH,
        portable_dir().is_some(),
    )
    .filter(|name| has_file(name) && has_file("latest.json"));
    Ok(
        json!({"tag":tag,"prerelease":preview,"available":next.cmp_precedence(&now).is_gt(),"asset":asset}),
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

const CHANGED: &str = "可用版本已变化，请重新检查更新";
const VERIFY: &str = "更新包签名或版本校验失败，已停止安装";
const DOWNLOAD: &str = "更新下载失败，请检查网络后重试";
const INSTALL: &str = "无法安装更新，请检查安装目录权限和磁盘空间";

/// 校验点击时的版本仍属于当前渠道，不信任前端提供的版本、路径或重新发布的旧包。
fn target(view: &Value, tag: &str) -> Result<String> {
    if view["tag"] != tag || view["available"] != true {
        return Err(CHANGED.into());
    }
    let asset = view["asset"].as_str().ok_or(CHANGED)?;
    Ok(format!(
        "https://github.com/{OFFICIAL}/releases/download/{tag}/{asset}"
    ))
}

/// 便携 ZIP 只允许另存为，不能把下载内容写到正在使用的配置目录或当作安装器启动。
fn save_portable(output: &Path, root: &Path, bytes: &[u8]) -> Result<()> {
    if output.starts_with(root)
        || !output
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
    {
        return Err("请选择数据目录以外的 ZIP 文件".into());
    }
    replace(output, bytes).map_err(|_| "无法保存便携版更新包".into())
}

/// 仅本地主窗口可调用，启动检查本身不会下载或执行安装包。每次只允许一次安装。
#[tauri::command]
pub(crate) async fn install_update(
    app: tauri::AppHandle,
    tag: String,
    progress: tauri::ipc::Channel<u8>,
) -> Result<&'static str> {
    static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = INSTALLING.try_lock().map_err(|_| "正在更新客户端")?;
    if !crate::desktop::accepted(&app) {
        return Err("请先确认使用声明".into());
    }
    let view = tauri::async_runtime::spawn_blocking(check)
        .await
        .map_err(|_| NETWORK)??;
    let expected = target(&view, &tag)?;
    let endpoint = format!("https://github.com/{OFFICIAL}/releases/download/{tag}/latest.json");
    let handle = app.clone();
    let mut builder = app
        .updater_builder()
        .endpoints(vec![endpoint.parse().map_err(|_| INVALID)?])
        .map_err(|_| INVALID)?
        .timeout(Duration::from_secs(30))
        .configure_client(|builder| {
            builder
                .https_only(true)
                .read_timeout(Duration::from_secs(45))
        })
        .on_before_exit(move || {
            crate::shutdown_desktop();
            handle.cleanup_before_exit();
        });
    if portable_dir().is_some() {
        builder = builder.target(format!("windows-{}-portable", std::env::consts::ARCH));
    }
    let updater = builder.build().map_err(|_| INSTALL)?;
    let update = updater
        .check()
        .await
        .map_err(|_| DOWNLOAD)?
        .ok_or(CHANGED)?;
    if update.download_url.as_str() != expected || format!("v{}", update.version) != tag {
        return Err(VERIFY.into());
    }

    // 选择路径后才下载。取消不退出客户端，也不改动磁盘上已有的 ZIP。
    let portable_output = if let Some(root) = portable_dir() {
        let name = view["asset"].as_str().ok_or(CHANGED)?.to_owned();
        let path = tauri::async_runtime::spawn_blocking(move || {
            rfd::FileDialog::new()
                .add_filter("ZIP", &["zip"])
                .set_file_name(name)
                .save_file()
        })
        .await
        .map_err(|_| DOWNLOAD)?;
        let Some(path) = path else {
            return Ok("cancelled");
        };
        Some((root, path))
    } else {
        None
    };

    // 每个百分比最多通知一次。100 表示已下载，签名验证完成后才允许进入安装阶段。
    let mut received = 0u64;
    let mut last = 0;
    let bytes = update
        .download(
            |size, total| {
                received += size as u64;
                if let Some(total) = total.filter(|n| *n > 0) {
                    let percent = (received.saturating_mul(100) / total).min(99) as u8;
                    if percent > last {
                        last = percent;
                        let _ = progress.send(percent);
                    }
                }
            },
            || {
                let _ = progress.send(100);
            },
        )
        .await
        .map_err(|e| match e {
            tauri_plugin_updater::Error::Reqwest(_) | tauri_plugin_updater::Error::Network(_) => {
                DOWNLOAD
            }
            _ => VERIFY,
        })?;
    let _ = progress.send(101);
    if let Some((root, path)) = portable_output {
        tauri::async_runtime::spawn_blocking(move || save_portable(&path, root, &bytes))
            .await
            .map_err(|_| DOWNLOAD)??;
        return Ok("saved");
    }
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|_| INSTALL)?
        .map_err(|_| INSTALL)?;
    // Windows 交给 NSIS 向导确认覆盖并选择是否启动，其他平台通过正常退出事件保存用户状态。
    #[cfg(not(windows))]
    app.request_restart();
    Ok("installing")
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
        assert!(view["asset"].is_null());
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

    /// 只有同一发布下同时包含更新清单和当前平台文件，才可启动更新。
    #[test]
    fn selects_desktop_packages() {
        let tag = "v99.0.0-rc.3";
        for (os, arch, suffix) in [
            ("windows", "x86_64", "windows-x64.exe"),
            ("windows", "aarch64", "windows-arm64.exe"),
            ("macos", "aarch64", "macos-arm64.app.tar.gz"),
            ("macos", "x86_64", "macos-x64.app.tar.gz"),
            ("linux", "x86_64", "linux-x64.AppImage"),
            ("linux", "aarch64", "linux-arm64.AppImage"),
        ] {
            assert_eq!(
                package(tag, os, arch, false).unwrap(),
                format!("Clash-Bee-99.0.0-rc.3-{suffix}")
            );
        }
        assert!(package(tag, "windows", "x86", false).is_none());
        assert!(package(tag, "macos", "x86_64", true).is_none());
        for (arch, cpu) in [("aarch64", "arm64"), ("x86_64", "x64")] {
            assert_eq!(
                package(tag, "windows", arch, true).unwrap(),
                format!("Clash-Bee-99.0.0-rc.3-windows-{cpu}-portable.zip")
            );
        }
        let Some(file) = package(
            tag,
            std::env::consts::OS,
            std::env::consts::ARCH,
            portable_dir().is_some(),
        ) else {
            return;
        };
        let mut data = json!([{"tag_name":tag,"draft":false,"prerelease":true,"assets":[
            {"name":file,"state":"uploaded","browser_download_url":"https://example.org"},
            {"name":"latest.json","state":"new"}
        ]}]);
        assert!(target(&describe(&data, Channel::Preview).unwrap(), tag).is_err());
        data[0]["assets"][1]["state"] = json!("uploaded");
        let view = describe(&data, Channel::Preview).unwrap();
        assert_eq!(
            target(&view, tag).unwrap(),
            format!("https://github.com/{OFFICIAL}/releases/download/{tag}/{file}")
        );
        assert!(target(&view, "v0.0.0").is_err());
        assert!(target(&json!({"tag":tag,"asset":file,"available":false}), tag).is_err());
    }

    /// 不启动安装器，保存到用户选择的位置时保留同目录下已有的配置。
    #[test]
    fn portable_download_only_writes_a_zip_outside_data() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("settings.yml"), "keep").unwrap();
        assert!(save_portable(&root.join("data.zip"), &root, b"zip").is_err());
        assert!(save_portable(&dir.path().join("client.exe"), &root, b"zip").is_err());
        let zip = dir.path().join("portable.zip");
        save_portable(&zip, &root, b"archive").unwrap();
        assert_eq!(fs::read(zip).unwrap(), b"archive");
        assert_eq!(fs::read(root.join("settings.yml")).unwrap(), b"keep");
    }
}
