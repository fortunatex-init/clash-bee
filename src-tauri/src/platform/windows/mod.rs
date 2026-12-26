//! Windows 使用 WinINet 的当前用户默认连接配置，不修改 WinHTTP 或其他连接。
pub(crate) mod icons;
pub(crate) mod parents;
pub(crate) mod product_names;
pub(crate) mod service;
pub(crate) mod windows_list;
use super::{Backend, Result, allow_network_change};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::GlobalFree, Globalization::lstrlenW, Networking::WinInet::*,
    UI::Shell::IsUserAnAdmin,
};

pub(crate) struct System;

/// 只修改连接模式和代理服务器。绕过列表、PAC 地址等其余项目留给系统管理。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    flags: u32,
    server: Vec<u16>,
}

/// 区分 Windows 自动检测、配置脚本和手动代理。自动配置会按目标选路，不能据此认定已接管。
pub(super) fn classify_proxy(settings: &Settings, port: Option<u16>) -> &'static str {
    let automatic = settings.flags & (PROXY_TYPE_AUTO_PROXY_URL | PROXY_TYPE_AUTO_DETECT) != 0;
    if settings.flags & PROXY_TYPE_PROXY == 0 {
        // 关闭手动代理后 Windows 仍可能保留旧地址，此时不检查该地址。
        return if settings.flags & PROXY_TYPE_AUTO_PROXY_URL != 0 {
            "pac"
        } else if automatic {
            "autoDetect"
        } else {
            "off"
        };
    }
    let Ok(server) = String::from_utf16(&settings.server) else {
        return "unknown";
    };
    let matches = |endpoint: &str| {
        endpoint
            .trim()
            .rsplit_once(':')
            .is_some_and(|(host, value)| super::proxy_matches(host, value.parse().ok(), port))
    };
    // 任一协议指向已停止的端口都要告警。只有两者均匹配且没有自动选路时才能确认接管。
    let [http, https] = if server.contains('=') {
        ["http", "https"].map(|protocol| {
            server
                .split(';')
                .filter_map(|item| item.split_once('='))
                .find(|(scheme, _)| scheme.trim().eq_ignore_ascii_case(protocol))
                .is_some_and(|(_, endpoint)| matches(endpoint))
        })
    } else {
        [matches(&server); 2]
    };
    match (automatic, http, https) {
        (true, false, false) => "automaticWithManual",
        (true, _, _) => "automaticWithLocal",
        (false, true, true) => "matched",
        (false, false, false) => "other",
        (false, _, _) => "partial",
    }
}

/// WinTun 创建设备和写入路由需要提升后的令牌，不静默请求提权。
pub(super) fn check_admin() -> Result<()> {
    // SAFETY: 只查询当前令牌，无外部指针。
    if unsafe { IsUserAnAdmin() } == 0 {
        return Err("服务需要管理员权限，请重新安装系统服务".into());
    }
    Ok(())
}

/// 将两个选项交给同一次 WinINet 调用，空连接名称指向默认局域网连接。
fn list(options: &mut [INTERNET_PER_CONN_OPTIONW; 2]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        pszConnection: null_mut(),
        dwOptionCount: options.len() as u32,
        dwOptionError: 0,
        pOptions: options.as_mut_ptr(),
    }
}

/// 连接标志使用 UI 值，避免把系统临时探测结果当作用户配置保存。
fn query(flags: u32) -> Result<Settings> {
    let mut options = [
        INTERNET_PER_CONN_OPTIONW {
            dwOption: flags,
            ..Default::default()
        },
        INTERNET_PER_CONN_OPTIONW {
            dwOption: INTERNET_PER_CONN_PROXY_SERVER,
            ..Default::default()
        },
    ];
    let mut values = list(&mut options);
    let mut len = values.dwSize;
    // SAFETY: 数组覆盖整个调用周期。WinINet 分配以 NUL 结尾的服务器字符串，复制后用 GlobalFree 释放。
    unsafe {
        let ok = InternetQueryOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            (&raw mut values).cast(),
            &mut len,
        );
        let ptr = options[1].Value.pszValue;
        let mut server = Vec::new();
        if !ptr.is_null() {
            if ok != 0 {
                server.extend_from_slice(std::slice::from_raw_parts(ptr, lstrlenW(ptr) as usize));
            }
            GlobalFree(ptr.cast());
        }
        if ok == 0 {
            return Err("无法读取当前系统代理".into());
        }
        Ok(Settings {
            flags: options[0].Value.dwValue,
            server,
        })
    }
}

impl Backend for System {
    type Settings = Settings;
    fn read(&self) -> Result<Settings> {
        query(INTERNET_PER_CONN_FLAGS_UI).or_else(|_| query(INTERNET_PER_CONN_FLAGS))
    }

    /// HTTP 和 HTTPS 均走同一已验证的本地 HTTP 或混合端口。
    fn target(&self, _: &Settings, port: u16) -> Result<Settings> {
        Ok(Settings {
            flags: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
            server: format!("127.0.0.1:{port}").encode_utf16().collect(),
        })
    }

    /// 接管残留代理后，退出时关闭系统代理，不保留指向已停止端口的设置。
    fn released(&self, _: &Settings) -> Result<Settings> {
        Ok(Settings {
            flags: PROXY_TYPE_DIRECT,
            server: Vec::new(),
        })
    }

    /// 设置连接后通知使用系统代理的应用刷新，成功与否还需在上层回读确认。
    fn write(&self, settings: &Settings) -> Result<()> {
        allow_network_change()?;
        let mut server = settings.server.clone();
        server.push(0);
        let mut options = [
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_FLAGS,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    dwValue: settings.flags,
                },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_SERVER,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: server.as_mut_ptr(),
                },
            },
        ];
        let values = list(&mut options);
        // SAFETY: 选项数组、UTF-16 缓冲区与结构体在同步调用返回前均有效，通知选项不携带数据。
        unsafe {
            if InternetSetOptionW(
                null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&raw const values).cast(),
                values.dwSize,
            ) == 0
            {
                return Err("系统代理未能生效，请检查系统网络设置".into());
            }
            InternetSetOptionW(null(), INTERNET_OPTION_SETTINGS_CHANGED, null(), 0);
            InternetSetOptionW(null(), INTERNET_OPTION_REFRESH, null(), 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 使用离线快照区分关闭、手动代理、分协议配置和自动代理，不读取注册表。
    #[test]
    fn classify_default_connection() {
        let state = |flags, server: &str| {
            classify_proxy(
                &Settings {
                    flags,
                    server: server.encode_utf16().collect(),
                },
                Some(7890),
            )
        };
        assert_eq!(state(PROXY_TYPE_DIRECT, "127.0.0.1:7890"), "off");
        assert_eq!(state(PROXY_TYPE_PROXY, "127.0.0.1:7890"), "matched");
        assert_eq!(
            state(PROXY_TYPE_PROXY, "http=127.0.0.1:7890;https=localhost:7890"),
            "matched"
        );
        assert_eq!(
            state(PROXY_TYPE_PROXY, "http=127.0.0.1:7890;https=localhost:7891"),
            "partial"
        );
        assert_eq!(state(PROXY_TYPE_AUTO_PROXY_URL, ""), "pac");
    }

    /// 模拟沙盒关闭手动代理后恢复的标志 9，以及自动配置与其他设置共存的情况。
    #[test]
    fn classify_automatic_connection() {
        let state = |flags| {
            classify_proxy(
                &Settings {
                    flags,
                    server: "127.0.0.1:7890".encode_utf16().collect(),
                },
                Some(7890),
            )
        };
        let auto = PROXY_TYPE_DIRECT | PROXY_TYPE_AUTO_DETECT;
        assert_eq!(state(auto), "autoDetect");
        assert_eq!(state(auto | PROXY_TYPE_AUTO_PROXY_URL), "pac");
        assert_eq!(state(auto | PROXY_TYPE_PROXY), "automaticWithLocal");
        assert_eq!(
            state(PROXY_TYPE_AUTO_PROXY_URL | PROXY_TYPE_PROXY),
            "automaticWithLocal"
        );
        assert_eq!(state(PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY), "matched");
    }

    /// 标志 11 是沙盒复现场景。自动配置不能掩盖手动代理，也不能把其他端口误判为残留。
    #[test]
    fn classify_manual_fallback_with_auto_proxy() {
        let state = |server: &str, port| {
            classify_proxy(
                &Settings {
                    flags: PROXY_TYPE_DIRECT | PROXY_TYPE_AUTO_DETECT | PROXY_TYPE_PROXY,
                    server: server.encode_utf16().collect(),
                },
                port,
            )
        };
        for server in [
            "127.0.0.1:18971",
            "http=localhost:18971;https=127.0.0.1:18974",
            "HTTPS=LOCALHOST:18971",
        ] {
            assert_eq!(state(server, Some(18971)), "automaticWithLocal");
            assert_eq!(state(server, None), "automaticWithManual");
        }
        for server in [
            "127.0.0.1:18974",
            "other.test:18971",
            "socks=localhost:18971",
        ] {
            assert_eq!(state(server, Some(18971)), "automaticWithManual");
        }
    }

    /// 仅验证真实 WinINet 查询、目标构造和测试保护，不写注册表。
    #[test]
    fn read_only_default_connection() {
        let actual = System.read().unwrap();
        let wanted = System.target(&actual, 18899).unwrap();
        assert_eq!(
            String::from_utf16(&wanted.server).unwrap(),
            "127.0.0.1:18899"
        );
        assert!(System.write(&wanted).is_err());
        assert!(actual == System.read().unwrap());
    }
}
