//! GNOME 手动模式同时作用于四种协议。接管时停用遗留 FTP、SOCKS，退出时原样恢复。
pub(crate) mod icons;
use super::{Backend, Result, allow_network_change};
use std::process::Command;

pub(crate) struct System;
const ERROR: &str = "无法接管当前桌面的代理设置";
/// 按此顺序提交，最后再启用手动模式。GVariant 文本按原样还原。
const KEYS: [(&str, &str); 9] = [
    ("org.gnome.system.proxy.http", "host"),
    ("org.gnome.system.proxy.http", "port"),
    ("org.gnome.system.proxy.https", "host"),
    ("org.gnome.system.proxy.https", "port"),
    ("org.gnome.system.proxy.ftp", "host"),
    ("org.gnome.system.proxy.ftp", "port"),
    ("org.gnome.system.proxy.socks", "host"),
    ("org.gnome.system.proxy.socks", "port"),
    ("org.gnome.system.proxy", "mode"),
];

/// 使用固定命令和独立参数，值永不交给 shell。
fn setting(args: &[&str]) -> Result<String> {
    let output = Command::new("/usr/bin/gsettings")
        .args(args)
        .output()
        .map_err(|_| ERROR)?;
    if !output.status.success() {
        return Err(ERROR.into());
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|_| ERROR)?
        .trim()
        .to_owned())
}

impl Backend for System {
    type Settings = [String; KEYS.len()];
    fn read(&self) -> Result<Self::Settings> {
        let mut values = Self::Settings::default();
        for (index, (schema, key)) in KEYS.iter().enumerate() {
            values[index] = setting(&["get", schema, key])?;
        }
        Ok(values)
    }
    fn target(&self, _: &Self::Settings, port: u16) -> Result<Self::Settings> {
        if setting(&["get", "org.gnome.system.proxy.http", "use-authentication"])? == "true" {
            return Err("当前系统代理已启用认证，请先检查代理设置".into());
        }
        Ok([
            "'127.0.0.1'".into(),
            port.to_string(),
            "'127.0.0.1'".into(),
            port.to_string(),
            "''".into(),
            "0".into(),
            "''".into(),
            "0".into(),
            "'manual'".into(),
        ])
    }

    /// 接管残留代理后关闭手动模式，其余键保持当前值，避免退出后继续指向本机端口。
    fn released(&self, current: &Self::Settings) -> Result<Self::Settings> {
        let mut values = current.clone();
        values[KEYS.len() - 1] = "'none'".into();
        Ok(values)
    }

    /// 检查每一项写权限，任一失败时只撤回仍属于本次操作的键。
    fn write(&self, values: &Self::Settings) -> Result<()> {
        allow_network_change()?;
        let original = self.read()?;
        for (schema, key) in KEYS {
            if setting(&["writable", schema, key])? != "true" {
                return Err(ERROR.into());
            }
        }
        for (i, (schema, key)) in KEYS.iter().enumerate() {
            if original[i] == values[i] {
                continue;
            }
            if setting(&["set", schema, key, &values[i]]).is_err() {
                for j in (0..i).rev() {
                    let (schema, key) = KEYS[j];
                    if original[j] != values[j]
                        && setting(&["get", schema, key]).as_ref() == Ok(&values[j])
                    {
                        let _ = setting(&["set", schema, key, &original[j]]);
                    }
                }
                return Err(ERROR.into());
            }
        }
        Ok(())
    }
}
