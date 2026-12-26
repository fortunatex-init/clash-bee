//! Windows 独立处理版本资源、商店安装布局、内置运行时和宿主图标。
use super::*;
use crate::platform::windows::{parents, product_names};

/// Windows 端的版本、进程及图标来源策略。
pub(super) struct Windows;

/// Windows 版本资源，不将发布商当作唯一归属依据。
#[derive(Clone, Default)]
pub(crate) struct Version {
    pub name: String,
    pub company: String,
}

/// 仅把常见辅助程序后缀作为查询线索，不凭后缀合并两个产品。
fn helper(key: &str) -> bool {
    [
        "helper",
        "renderer",
        "utility",
        "webview",
        "crashpad_handler",
        "subprocess",
        "webengineprocess",
    ]
    .iter()
    .any(|suffix| key.ends_with(suffix))
}
impl Probe<'_> {
    /// 限制端口查询范围，独立应用无需枚举进程。
    pub fn needs_parent(&self) -> bool {
        let key = stem(file(self.process, self.path)).to_lowercase();
        runtime(&key)
            || helper(&key)
            || embedded(&key)
            || brand(&key).is_some_and(|(id, _)| !brands::main_executable(id, &key))
    }
}

/// 这些进程可以被多个宿主复用，单独出现时不能仅凭可执行文件名判定所属产品。
fn embedded(key: &str) -> bool {
    matches!(
        key,
        "cef_server" | "jcef_helper" | "fusion-win-x64" | "fusion-win-arm64"
    )
}

/// JetBrains 的插件目录按产品和版本分开，内置浏览器位于安装根下的 jbr 目录。
/// 只接受已知子目录和完整产品名称，避免项目名、用户目录或第三方同名程序误命中。
fn jetbrains(path: &str) -> Option<(&'static str, &'static str)> {
    let normalized = path.to_lowercase().replace('\\', "/");
    let (root, _) = normalized
        .rsplit_once("/jbr/bin/")
        .or_else(|| normalized.rsplit_once("/plugins/"))?;
    let (base, product) = root.rsplit_once('/')?;
    if !base.ends_with("/jetbrains") {
        return None;
    }
    for (prefix, id) in [
        ("intellij idea", "idea64"),
        ("intellijidea", "idea64"),
        ("webstorm", "webstorm64"),
    ] {
        if let Some(version) = product.strip_prefix(prefix)
            && version
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '-'))
        {
            return brand(id);
        }
    }
    None
}

/// 识别安装根，跳过内置运行时、版本和资源层。公共目录、用户目录和磁盘根不能作为应用名。
fn installation(path: &str) -> Option<(&str, &str)> {
    let (mut dir, _) = path.rsplit_once(['\\', '/'])?;
    loop {
        let (base, name) = dir.rsplit_once(['\\', '/'])?;
        let key = name.to_lowercase();
        if key.is_empty()
            || matches!(
                key.as_str(),
                "users"
                    | "home"
                    | "program files"
                    | "program files (x86)"
                    | "windows"
                    | "windowsapps"
                    | "system32"
                    | "syswow64"
                    | "apps"
                    | "programs"
                    | "programdata"
                    | "appdata"
                    | "local"
                    | "roaming"
                    | "temp"
                    | "desktop"
                    | "downloads"
                    | "documents"
                    | "soft"
                    | "tools"
                    | "opt"
                    | "usr"
                    | "applications"
                    | "node_modules"
                    | "npm"
                    | "microsoft"
                    | "google"
                    | "tencent"
                    | "jetbrains"
                    | "common files"
            )
            || matches!(
                file("", base).to_ascii_lowercase().as_str(),
                "users" | "home"
            )
        {
            return None;
        }
        let version = key.trim_start_matches("app-").trim_start_matches('v');
        if matches!(
            key.as_str(),
            "bin"
                | "lib"
                | "libexec"
                | "resources"
                | "app"
                | "app.asar.unpacked"
                | "plugins"
                | "helpers"
                | "helper"
                | "cef"
                | "x64"
                | "x86"
                | "win32"
                | "win64"
                | "jbr"
                | "jre"
                | "runtime"
                | "node"
                | "frameworks"
                | "support"
        ) || (!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.'))
        {
            dir = base;
            continue;
        }
        return Some((dir, name));
    }
}

/// 识别安装包和嵌套资源中的品牌，严格以路径组件为界。游戏与扩展不继承商店归属。
fn packaged(path: &str) -> Option<(&'static str, &'static str)> {
    let mut parts = path.rsplit(['\\', '/']).skip(1).peekable();
    while let Some(component) = parts.next() {
        if parts
            .peek()
            .is_some_and(|p| p.eq_ignore_ascii_case("users") || p.eq_ignore_ascii_case("home"))
        {
            break;
        }
        let key = component.to_lowercase();
        if matches!(
            key.as_str(),
            "steamapps" | "extensions" | "node_modules" | "users" | "home"
        ) {
            break;
        }
        if key.starts_with("openai.chatgpt_")
            || key.starts_with("openai.codex_")
            || key.starts_with("openai.codexprimaryruntime.")
            || key == "chatgpt"
        {
            return brand("chatgpt");
        }
        if matches!(
            key.as_str(),
            "wechat"
                | "weixin"
                | "wxwork"
                | "wecom"
                | "wechatwork"
                | "企业微信"
                | "steam"
                | "cursor"
                | "microsoft vs code"
                | "discord"
        ) {
            return brand(if key == "microsoft vs code" {
                "code"
            } else {
                &key
            });
        }
    }
    None
}

/// 主程序按已知品牌、独立安装根或发行方与产品组合确定身份，不依赖连接列表排序。
fn primary(exe: &str, path: &str, version: &Version) -> Owner {
    let key = stem(exe).to_lowercase();
    let product = version.name.trim();
    let name = if product.is_empty() {
        stem(exe)
    } else {
        product
    };
    if let Some(b) = brand(&key)
        .or_else(|| brand(&product.to_lowercase()))
        .or_else(|| brands::standalone(&key, product))
    {
        return branded(b);
    }
    if let Some((root, dir)) = installation(path) {
        let dir_key = dir.to_lowercase();
        if dir_key == key
            || dir_key == product.to_lowercase()
            || (helper(&key) && key.starts_with(&dir_key))
        {
            return opaque("install", root, dir);
        }
    }
    if !product.is_empty() && !version.company.is_empty() && !runtime(&key) {
        return opaque(
            "product",
            &format!("{}\0{}", version.company, product),
            name,
        );
    }
    if !path.is_empty() {
        return opaque("exe", path, name);
    }
    if exe.is_empty() && name.is_empty() {
        return Owner::default();
    }
    opaque("process", exe, name)
}

/// 共享解释器优先看内置安装位置和已核实的直接宿主。终端和系统启动器不能代表应用。
fn classify(exe: &str, path: &str, version: &Version, parent: Option<(&str, &Version)>) -> Owner {
    let key = stem(exe).to_lowercase();
    if runtime(&key) || helper(&key) || embedded(&key) {
        if let Some(b) = jetbrains(path).or_else(|| packaged(path)) {
            return branded(b);
        }
        if let Some((host, info)) = parent {
            let parent_exe = file("", host);
            let host_key = stem(parent_exe).to_lowercase();
            let launcher = matches!(
                host_key.as_str(),
                "explorer"
                    | "cmd"
                    | "conhost"
                    | "windowsterminal"
                    | "powershell"
                    | "pwsh"
                    | "bash"
                    | "wsl"
                    | "services"
                    | "svchost"
                    | "taskhostw"
                    | "rundll32"
                    | "wscript"
                    | "msiexec"
                    | "wininit"
                    | "winlogon"
                    | "launchd"
                    | "systemd"
            );
            let same_root = installation(path)
                .zip(installation(host))
                .is_some_and(|(a, b)| a.0.eq_ignore_ascii_case(b.0));
            let same_company =
                !version.company.is_empty() && version.company.eq_ignore_ascii_case(&info.company);
            if !launcher
                && !runtime(&host_key)
                && (runtime(&key)
                    || same_root
                    || same_company
                    || (embedded(&key) && matches!(host_key.as_str(), "webstorm64" | "idea64")))
            {
                return primary(parent_exe, host, info);
            }
        }
        if runtime(&key)
            && let Some((root, dir)) = installation(path)
        {
            let folder = dir.to_ascii_lowercase();
            let shared = [
                "nvm",
                "application",
                "jdk",
                "jre",
                "python",
                "nodejs",
                "node-v",
                "microsoft.net",
                "edgewebview",
            ]
            .iter()
            .any(|p| folder.starts_with(p));
            let app_container = root.rsplit_once(['\\', '/']).is_some_and(|(base, _)| {
                matches!(
                    file("", base).to_ascii_lowercase().as_str(),
                    "apps" | "programs" | "program files" | "program files (x86)" | "applications"
                )
            });
            if !runtime(&folder)
                && !shared
                && (app_container || root.len() + 1 + exe.len() < path.len())
                && !dir.contains(['@', '?', '#', ':'])
            {
                return opaque("install", root, dir);
            }
        }
    }
    primary(exe, path, version)
}

/// 只选择与最终归属相符的主程序和宿主。共享运行时或内置助手的图标不能覆盖整个应用。
fn icon_paths(
    owner: &Owner,
    path: &str,
    version: &Version,
    parent: Option<(&str, &Version)>,
) -> (Option<String>, Option<String>) {
    let exe = file("", path);
    let key = stem(exe).to_lowercase();
    let main = !helper(&key)
        && !embedded(&key)
        && owner
            .key
            .strip_prefix("brand:")
            .is_none_or(|id| brands::main_executable(id, &key))
        && primary(exe, path, version).key == owner.key;
    let direct = (!path.is_empty() && main).then(|| path.to_owned());
    let host = parent.and_then(|(p, info)| {
        let name = file("", p);
        let key = stem(name).to_lowercase();
        (!runtime(&key)
            && !helper(&key)
            && !embedded(&key)
            && owner
                .key
                .strip_prefix("brand:")
                .is_none_or(|id| brands::main_executable(id, &key))
            && primary(name, p, info).key == owner.key)
            .then(|| p.to_owned())
    });
    (direct, host)
}

/// 窗口通过 PID 核实宿主，和连接采样使用相同的分类与图标策略，不污染采样缓存。
pub(crate) fn window_owner(path: &str, host: Option<&str>) -> Owner {
    let version = product_names::read_product_name(path).unwrap_or_default();
    let info = host
        .and_then(product_names::read_product_name)
        .unwrap_or_default();
    let parent = host.map(|path| (path, &info));
    let owner = classify(file("", path), path, &version, parent);
    let (direct, host) = icon_paths(&owner, path, &version, parent);
    icons::observe(&owner, direct, host);
    owner
}

impl Resolver for Windows {
    /// 按子进程和宿主路径去重，同一个运行时可同时属于不同应用。
    fn resolve(&self, rows: &[Probe<'_>]) -> Vec<Owner> {
        let parents = parents::lookup(rows);
        let versions = product_names::lookup(
            rows.iter()
                .map(|r| r.path)
                .chain(parents.values().map(String::as_str)),
        );
        let empty = Version::default();
        let mut groups = HashMap::new();
        rows.iter()
            .map(|r| {
                let host = parents.get(r.id).map(String::as_str);
                let exe = file(r.process, r.path);
                let owner = groups.entry((exe, r.path, host)).or_insert_with(|| {
                    let parent = host.map(|p| (p, versions.get(p).unwrap_or(&empty)));
                    let info = versions.get(r.path).unwrap_or(&empty);
                    let owner = classify(exe, r.path, info, parent);
                    if !owner.key.is_empty() {
                        let (direct, host) = icon_paths(&owner, r.path, info, parent);
                        icons::observe(&owner, direct, host);
                    }
                    owner
                });
                owner.clone()
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
