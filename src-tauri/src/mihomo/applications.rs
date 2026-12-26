//! 连接归属只在采集端判断。实时快照与历史记录共用同一算法，展示名和分组键彼此独立。
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
mod brands;
use super::traffic::icons;
use brands::brand;
pub(crate) use brands::icon_names;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{Version, window_owner};
#[cfg(any(test, target_os = "linux"))]
pub(crate) mod linux;
#[cfg(any(test, target_os = "macos"))]
mod macos;
#[cfg(any(test, unix))]
mod unix;

/// 内核提供的连接证据。只有本机端点用于查找进程，不按请求域名猜测应用。
pub(crate) struct Probe<'a> {
    pub id: &'a str,
    pub process: &'a str,
    pub path: &'a str,
    pub network: &'a str,
    pub source: &'a str,
    pub port: &'a Value,
    pub start: &'a str,
}

/// 标识不含明文路径，产品名用于页面展示和搜索。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Owner {
    pub key: String,
    pub name: String,
}

/// 只取进程文件名，即使内核在 process 中返回完整路径也不将其作为展示名。
pub(crate) fn file<'a>(process: &'a str, path: &'a str) -> &'a str {
    let source = if process.is_empty() { path } else { process };
    source.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// 内核自有 DNS 的稳定标识。展示名由界面翻译，不能只保存中文产品名。
pub(crate) const CORE_DNS: &str = "core:dns";

/// 内核端口可能是数字或字符串。缺失和 0 都表示没有客户端源端口。
pub(super) fn source_port(port: &Value) -> Option<u16> {
    match port {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => s.parse().ok(),
        n => u16::try_from(n.as_u64()?).ok(),
    }
}

/// 内核自己发起的 DNS 没有本机进程，也没有客户端源地址。有源地址的空进程连接仍保持未知。
pub(crate) fn core_dns(process: &str, path: &str, source: &str, port: &Value) -> bool {
    file(process, path).is_empty()
        && source.is_empty()
        && matches!(source_port(port), None | Some(0))
}

/// 归属键固定，产品名只作为中文界面和搜索的默认文案。
pub(crate) fn core_dns_owner() -> Owner {
    Owner {
        key: CORE_DNS.into(),
        name: "内核 DNS".into(),
    }
}

/// 只剥离 Windows 可执行文件后缀，保留名称内部的点号。
fn stem(name: &str) -> &str {
    name.get(name.len().saturating_sub(4)..)
        .filter(|ext| ext.eq_ignore_ascii_case(".exe"))
        .map_or(name, |_| &name[..name.len() - 4])
}

/// 普通程序不继承启动器的归属。只为共享运行时和辅助程序尝试寻找宿主。
fn runtime(key: &str) -> bool {
    matches!(
        key,
        "node"
            | "nodejs"
            | "java"
            | "javaw"
            | "electron"
            | "msedgewebview2"
            | "python"
            | "pythonw"
            | "python3"
            | "dotnet"
    )
}

/// 日志没有路径和父进程，只有独立应用的明确别名可直接判定。共享运行时不能猜测宿主。
pub(super) fn log_owner(process: &str) -> Option<String> {
    let key = stem(process).to_lowercase();
    if key.is_empty() || runtime(&key) || process.contains(['/', '\\']) {
        return None;
    }
    Some(
        brand(&key)
            .map(branded)
            .unwrap_or_else(|| opaque("process", process, process))
            .key,
    )
}
impl Probe<'_> {
    /// 内核的端口有数字和字符串两种格式。
    pub fn endpoint(&self) -> Option<(bool, std::net::SocketAddr)> {
        let tcp = match self.network.to_ascii_lowercase().as_str() {
            "tcp" => true,
            "udp" => false,
            _ => return None,
        };
        let port = match self.port {
            Value::String(s) => s.parse().ok()?,
            n => u16::try_from(n.as_u64()?).ok()?,
        };
        (port != 0).then_some((
            tcp,
            std::net::SocketAddr::new(self.source.parse().ok()?, port),
        ))
    }
}

/// 品牌键不随本地化展示名称变化。
fn branded((key, name): (&str, &str)) -> Owner {
    Owner {
        key: format!("brand:{key}"),
        name: name.into(),
    }
}

/// 本机目录只参与生成不透明的分组标识。Unix 绝对路径与桌面项 ID 保留大小写。
fn opaque(kind: &str, value: &str, name: &str) -> Owner {
    let digest = if kind == "desktop" || value.starts_with('/') {
        Sha256::digest(value.as_bytes())
    } else {
        Sha256::digest(value.to_lowercase().as_bytes())
    };
    Owner {
        key: format!("{kind}:{}", URL_SAFE_NO_PAD.encode(&digest[..16])),
        name: name.to_owned(),
    }
}

/// 每个平台独立处理整批连接，返回值与输入顺序一一对应。
trait Resolver: Sync {
    /// 按输入顺序返回身份，匹配成功后异步通知图标线程。
    fn resolve(&self, rows: &[Probe<'_>]) -> Vec<Owner>;
}

/// 首次使用时按运行系统选择策略，原生 API 只链接到对应平台的发行包。
fn strategy(os: &str) -> &'static dyn Resolver {
    match os {
        #[cfg(windows)]
        "windows" => &windows::Windows,
        #[cfg(any(test, target_os = "macos"))]
        "macos" => &macos::MacOs,
        #[cfg(any(test, target_os = "linux"))]
        "linux" => &linux::Linux,
        _ => unreachable!("不支持的桌面系统 {os}"),
    }
}

/// 实时快照与后台采样复用同一策略，页面不接触系统分支。
pub(crate) fn resolve(rows: &[Probe<'_>]) -> Vec<Owner> {
    static ACTIVE: std::sync::LazyLock<&dyn Resolver> =
        std::sync::LazyLock::new(|| strategy(std::env::consts::OS));
    if rows.is_empty() {
        Vec::new()
    } else {
        let mut owners = ACTIVE.resolve(rows);
        // 平台策略只识别本机进程。内核 DNS 没有进程证据，在共用出口单独标记。
        for (row, owner) in rows.iter().zip(&mut owners) {
            if owner.key.is_empty() && core_dns(row.process, row.path, row.source, row.port) {
                *owner = core_dns_owner();
            }
        }
        owners
    }
}

/// 实时连接保留原始进程信息，附加与历史表完全相同的两个归属字段。
pub(crate) fn attach(snapshot: &mut Value) {
    let Some(rows) = snapshot
        .get_mut("connections")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let probes: Vec<_> = rows
        .iter()
        .map(|row| {
            let m = &row["metadata"];
            Probe {
                id: row["id"].as_str().unwrap_or_default(),
                process: m["process"].as_str().unwrap_or_default(),
                path: m["processPath"].as_str().unwrap_or_default(),
                network: m["network"].as_str().unwrap_or_default(),
                source: m["sourceIP"].as_str().unwrap_or_default(),
                port: &m["sourcePort"],
                start: row["start"].as_str().unwrap_or_default(),
            }
        })
        .collect();
    let owners = resolve(&probes);
    for (row, owner) in rows.iter_mut().zip(owners) {
        if row.is_object() && !owner.key.is_empty() {
            row["appId"] = owner.key.into();
            row["product"] = owner.name.into();
        }
    }
}

/// 对相同输入显式分发到不同实现，检查结果顺序、品牌标识和空输入兜底。
#[test]
fn runtime_dispatch_keeps_common_application_ids() {
    let port = Value::from(1);
    let rows = ["codex", "ChatGPT", "WXWorkWeb", "WeChat", "", "node"].map(|process| Probe {
        process,
        path: "",
        id: "",
        network: "",
        source: "127.0.0.1",
        port: &port,
        start: "",
    });
    for os in ["linux", "macos", std::env::consts::OS] {
        let owners = strategy(os).resolve(&rows);
        let keys: Vec<_> = owners.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "brand:chatgpt",
                "brand:chatgpt",
                "brand:wecom",
                "brand:wechat",
                "",
                "brand:node"
            ]
        );
    }
}

/// 内核 DNS 与带源地址的未知进程必须分开。平台分发之后才补上稳定标识。
#[test]
fn core_dns_is_labeled_apart_from_unknown_sources() {
    let empty = Value::Null;
    let zero = Value::from(0);
    let client = Value::from(5353);
    let rows = [
        Probe {
            process: "",
            path: "",
            id: "dns",
            network: "udp",
            source: "",
            port: &zero,
            start: "",
        },
        Probe {
            process: "",
            path: "",
            id: "dns-null",
            network: "tcp",
            source: "",
            port: &empty,
            start: "",
        },
        Probe {
            process: "",
            path: "",
            id: "unknown",
            network: "tcp",
            source: "127.0.0.1",
            port: &client,
            start: "",
        },
        Probe {
            process: "chrome.exe",
            path: "",
            id: "app",
            network: "tcp",
            source: "",
            port: &zero,
            start: "",
        },
    ];
    let owners = resolve(&rows);
    assert_eq!(owners[0], core_dns_owner());
    assert_eq!(owners[1].key, CORE_DNS);
    assert!(owners[2].key.is_empty());
    assert_ne!(owners[3].key, CORE_DNS);
    assert!(core_dns("", "", "", &Value::String("0".into())));
    assert!(!core_dns("", "", "198.18.0.1", &Value::String("0".into())));
}
