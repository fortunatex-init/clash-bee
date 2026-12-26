//! macOS 只接管启动时主网络服务的 Proxies 字典，切换网络后仍按原服务 ID 还原。
pub(crate) mod icons;
use super::{Backend, Result, allow_network_change};
use core_foundation::{
    base::{CFType, TCFType},
    data::CFData,
    propertylist::{
        create_data, create_with_data, kCFPropertyListBinaryFormat_v1_0, kCFPropertyListImmutable,
    },
    string::CFString,
};
use plist::{Dictionary, Value};
use std::{ffi::c_void, io::Cursor, ptr::null};

pub(crate) struct System;
const ERROR: &str = "无法接管当前桌面的代理设置";
type Ref = *const c_void;

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCDynamicStoreCopyValue(store: Ref, key: Ref) -> Ref;
    fn SCPreferencesCreate(allocator: Ref, name: Ref, id: Ref) -> Ref;
    fn SCPreferencesPathGetValue(prefs: Ref, path: Ref) -> Ref;
    fn SCPreferencesPathSetValue(prefs: Ref, path: Ref, value: Ref) -> u8;
    fn SCPreferencesCommitChanges(prefs: Ref) -> u8;
    fn SCPreferencesApplyChanges(prefs: Ref) -> u8;
}

#[derive(Clone, PartialEq)]
pub(crate) struct Settings {
    path: String,
    values: Dictionary,
}

/// 主服务的自动代理无法仅靠静态配置判定。关闭的协议即使保留了原地址也不算启用。
pub(super) fn classify_proxy(settings: &Settings, port: Option<u16>) -> &'static str {
    let values = &settings.values;
    let enabled = |key: &str| {
        values.get(key).is_some_and(|flag| {
            flag.as_signed_integer() == Some(1) || flag.as_boolean() == Some(true)
        })
    };
    if enabled("ProxyAutoConfigEnable") || enabled("ProxyAutoDiscoveryEnable") {
        return "unknown";
    }
    if !enabled("HTTPEnable") && !enabled("HTTPSEnable") && !enabled("SOCKSEnable") {
        return "off";
    }
    let matched = ["HTTP", "HTTPS"].iter().all(|protocol| {
        let host = values
            .get(&format!("{protocol}Proxy"))
            .and_then(Value::as_string);
        let actual = values
            .get(&format!("{protocol}Port"))
            .and_then(Value::as_signed_integer)
            .and_then(|n| u16::try_from(n).ok());
        enabled(&format!("{protocol}Enable"))
            && host.is_some_and(|host| super::proxy_matches(host, actual, port))
    });
    if matched { "matched" } else { "other" }
}

/// 通过 CoreFoundation 序列化字典，不在会话锁之外保留原生指针。
fn dictionary(value: &CFType) -> Result<Dictionary> {
    let data =
        create_data(value.as_CFTypeRef(), kCFPropertyListBinaryFormat_v1_0).map_err(|_| ERROR)?;
    Value::from_reader(Cursor::new(data.bytes()))
        .map_err(|_| ERROR)?
        .into_dictionary()
        .ok_or_else(|| ERROR.into())
}

/// 创建自动释放的本机配置会话。权限不足时由系统拒绝，不发起静默提权。
fn preferences() -> Result<CFType> {
    let app = CFString::new("Clash Bee");
    // SAFETY: 名称在调用期间有效，Create 返回的持有引用由 CFType 析构。
    unsafe {
        let prefs = SCPreferencesCreate(null(), app.as_CFTypeRef(), null());
        if prefs.is_null() {
            return Err(ERROR.into());
        }
        Ok(CFType::wrap_under_create_rule(prefs))
    }
}

/// 仅读取实际已存在的网络服务，不创建或删除服务。
fn read_service(path: &str) -> Result<Settings> {
    let prefs = preferences()?;
    let key = CFString::new(path);
    // SAFETY: Get 借用的值在释放 prefs 前增加引用计数。
    let object = unsafe {
        let raw = SCPreferencesPathGetValue(prefs.as_CFTypeRef(), key.as_CFTypeRef());
        if raw.is_null() {
            return Err(ERROR.into());
        }
        CFType::wrap_under_get_rule(raw)
    };
    Ok(Settings {
        path: path.to_owned(),
        values: dictionary(&object)?,
    })
}

impl Backend for System {
    type Settings = Settings;
    fn read(&self) -> Result<Settings> {
        for family in ["IPv4", "IPv6"] {
            let key = CFString::new(&format!("State:/Network/Global/{family}"));
            // SAFETY: 空句柄使用临时动态存储会话，Copy 结果由 CFType 接管。
            let global = unsafe {
                let ptr = SCDynamicStoreCopyValue(null(), key.as_CFTypeRef());
                if ptr.is_null() {
                    continue;
                }
                CFType::wrap_under_create_rule(ptr)
            };
            let info = dictionary(&global)?;
            if let Some(id) = info.get("PrimaryService").and_then(Value::as_string)
                && !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            {
                return read_service(&format!("/NetworkServices/{id}/Proxies"));
            }
        }
        Err(ERROR.into())
    }

    fn read_for(&self, previous: &Settings) -> Result<Settings> {
        read_service(&previous.path)
    }

    /// 禁用自动代理探测时保留原始 URL、例外和其他协议配置。
    fn target(&self, before: &Settings, port: u16) -> Result<Settings> {
        let mut target = before.clone();
        for protocol in ["HTTP", "HTTPS"] {
            target
                .values
                .insert(format!("{protocol}Enable"), Value::from(1i64));
            target
                .values
                .insert(format!("{protocol}Proxy"), Value::from("127.0.0.1"));
            target
                .values
                .insert(format!("{protocol}Port"), Value::from(i64::from(port)));
        }
        for key in ["ProxyAutoConfigEnable", "ProxyAutoDiscoveryEnable"] {
            if target.values.contains_key(key) {
                target.values.insert(key.into(), Value::from(0i64));
            }
        }
        Ok(target)
    }

    /// 接管残留代理后关闭 HTTP 和 HTTPS 代理，其他协议和例外保持原样。
    fn released(&self, current: &Settings) -> Result<Settings> {
        let mut values = current.clone();
        for protocol in ["HTTP", "HTTPS"] {
            values
                .values
                .insert(format!("{protocol}Enable"), Value::from(0i64));
        }
        Ok(values)
    }

    /// 提交和激活均成功后，统一由上层回读确认。
    fn write(&self, value: &Settings) -> Result<()> {
        allow_network_change()?;
        let prefs = preferences()?;
        let key = CFString::new(&value.path);
        let mut bytes = Vec::new();
        Value::Dictionary(value.values.clone())
            .to_writer_binary(&mut bytes)
            .map_err(|_| ERROR)?;
        let (raw, _) = create_with_data(CFData::from_buffer(&bytes), kCFPropertyListImmutable)
            .map_err(|_| ERROR)?;
        // SAFETY: 二进制属性表只来自上面的字典，所有传入的引用均覆盖整个提交周期。
        unsafe {
            let data = CFType::wrap_under_create_rule(raw);
            let session = prefs.as_CFTypeRef();
            if SCPreferencesPathSetValue(session, key.as_CFTypeRef(), data.as_CFTypeRef()) == 0
                || SCPreferencesCommitChanges(session) == 0
                || SCPreferencesApplyChanges(session) == 0
            {
                return Err(ERROR.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用内存中的网络服务字典验证接管、释放和 PAC，不读写真实网络服务。
    #[test]
    fn classify_service_proxy() {
        let original = Settings {
            path: String::new(),
            values: Dictionary::new(),
        };
        let mut target = System.target(&original, 7890).unwrap();
        assert_eq!(classify_proxy(&target, Some(7890)), "matched");
        assert_eq!(classify_proxy(&target, Some(7891)), "other");
        assert_eq!(
            classify_proxy(&System.released(&target).unwrap(), Some(7890)),
            "off"
        );
        target
            .values
            .insert("ProxyAutoConfigEnable".into(), Value::from(1i64));
        assert_eq!(classify_proxy(&target, Some(7890)), "unknown");
    }
}
