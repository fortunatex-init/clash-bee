//! 支持通过 GSettings 和 XFCE 上的 dconf 访问同一组桌面代理键。
pub(crate) mod dialog;
pub(crate) mod icons;
pub(crate) mod tun;
use super::{Backend, Result, allow_network_change};
use std::{path::Path, process::Command};

pub(crate) struct System;
const ERROR: &str = "无法接管当前桌面的代理设置";
const GSETTINGS: &str = "/usr/bin/gsettings";
const DCONF: &str = "/usr/bin/dconf";

/// 同一份快照必须始终使用同一工具，dconf 的未设置状态与 GSettings 默认值不同。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    GSettings,
    Dconf,
}

/// dconf 未设置的键返回空输出，显式空字符串的 GVariant 文本则是两个引号。
#[derive(Clone, PartialEq)]
pub(crate) struct Settings {
    tool: Tool,
    values: [String; KEYS.len()],
}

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

/// 未写过的 dconf 模式默认为关闭。已保存的旧地址不能单独判定为启用。
pub(super) fn classify_proxy(snapshot: &Settings, port: Option<u16>) -> &'static str {
    let settings = &snapshot.values;
    match settings[8].as_str() {
        "" if snapshot.tool == Tool::Dconf => "off",
        "'none'" => "off",
        "'manual'" => {
            let matched = [0, 2].into_iter().all(|i| {
                super::proxy_matches(
                    settings[i].trim_matches('\''),
                    settings[i + 1].parse().ok(),
                    port,
                )
            });
            // dconf 可独立读写。缺少桌面代理解析器时即使键值正确，应用也可能直连。
            match (matched, snapshot.tool) {
                (false, _) => "other",
                (true, Tool::Dconf) => "dconfMatched",
                (true, Tool::GSettings) => "matched",
            }
        }
        _ => "unknown",
    }
}

/// 只在缺少 gsettings 时改用 dconf，不能绕过已存在的后端报告的权限错误。
fn detect(exists: impl Fn(&str) -> bool) -> Result<Tool> {
    if exists(GSETTINGS) {
        Ok(Tool::GSettings)
    } else if exists(DCONF) {
        Ok(Tool::Dconf)
    } else {
        Err("未找到 gsettings 或 dconf，无法读取桌面代理设置".into())
    }
}

/// 只转换内置的 org.gnome.system.proxy 及其子模式，不接受外部传入的路径。
fn dconf_path(schema: &str, key: &str) -> String {
    format!(
        "/{}/{key}",
        schema.trim_start_matches("org.gnome.").replace('.', "/")
    )
}

impl Tool {
    /// 两种工具均使用 GVariant 文本，无需解码后再转义。
    fn get(self, (schema, key): (&str, &str)) -> Command {
        let mut cmd = Command::new(self.program());
        match self {
            Self::GSettings => cmd.args(["get", schema, key]),
            Self::Dconf => cmd.args(["read", &dconf_path(schema, key)]),
        };
        cmd
    }

    /// 恢复不存在的键时仅重置该键，保留用户的例外地址、认证等其他设置。
    fn set(self, (schema, key): (&str, &str), value: &str) -> Command {
        let mut cmd = Command::new(self.program());
        match self {
            Self::GSettings => cmd.args(["set", schema, key, value]),
            Self::Dconf if value.is_empty() => cmd.args(["reset", &dconf_path(schema, key)]),
            Self::Dconf => cmd.args(["write", &dconf_path(schema, key), value]),
        };
        cmd
    }

    /// 固定系统路径，避免在应用目录或 PATH 中执行同名程序。
    fn program(self) -> &'static str {
        match self {
            Self::GSettings => GSETTINGS,
            Self::Dconf => DCONF,
        }
    }

    /// 获取当前工具下的完整快照，任一读取失败均中止接管。
    fn read(self) -> Result<Settings> {
        let mut values: [String; KEYS.len()] = Default::default();
        for (index, key) in KEYS.into_iter().enumerate() {
            values[index] = setting(self.get(key))?;
        }
        Ok(Settings { tool: self, values })
    }
}

/// 系统工具继承当前用户的桌面总线，命令参数和原始输出不写入日志。
fn setting(mut command: Command) -> Result<String> {
    let output = command.output().map_err(|_| ERROR)?;
    if !output.status.success() {
        return Err(ERROR.into());
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|_| ERROR)?
        .trim()
        .to_owned())
}

impl Backend for System {
    type Settings = Settings;
    /// 每次新接管时按当前系统已安装的工具选择。
    fn read(&self) -> Result<Self::Settings> {
        detect(|path| Path::new(path).is_file())?.read()
    }

    /// 即使会话中途安装了 gsettings，也按原快照格式核对所有权。
    fn read_for(&self, original: &Settings) -> Result<Settings> {
        original.tool.read()
    }

    /// 不接管已配置认证的 HTTP 代理。
    fn target(&self, before: &Settings, port: u16) -> Result<Settings> {
        if setting(
            before
                .tool
                .get(("org.gnome.system.proxy.http", "use-authentication")),
        )? == "true"
        {
            return Err("当前系统代理已启用认证，请先检查代理设置".into());
        }
        Ok(before.manual(port))
    }

    /// 接管残留代理后关闭手动模式，其余键保持当前值，避免退出后继续指向本机端口。
    fn released(&self, current: &Self::Settings) -> Result<Self::Settings> {
        let mut released = current.clone();
        released.values[KEYS.len() - 1] = "'none'".into();
        Ok(released)
    }

    /// GSettings 可以预查权限，dconf 在实际写入时检查锁定状态。
    fn write(&self, settings: &Settings) -> Result<()> {
        allow_network_change()?;
        let original = self.read_for(settings)?;
        if settings.tool == Tool::GSettings {
            for (schema, key) in KEYS {
                let mut cmd = Command::new(GSETTINGS);
                cmd.args(["writable", schema, key]);
                if setting(cmd)? != "true" {
                    return Err(ERROR.into());
                }
            }
        }
        settings.apply(&original.values, setting)
    }
}

impl Settings {
    /// 清空残留的 FTP、SOCKS 代理，未配置的键保持未设置，避免误认领残留代理。
    fn manual(&self, port: u16) -> Self {
        let mut target = self.clone();
        for i in [0, 2] {
            target.values[i] = "'127.0.0.1'".into();
            target.values[i + 1] = port.to_string();
        }
        for (value, disabled) in target.values[4..8].iter_mut().zip(["''", "0", "''", "0"]) {
            if !value.is_empty() {
                *value = disabled.into();
            }
        }
        target.values[8] = "'manual'".into();
        target
    }

    /// 最后写入模式。中途失败时仅回滚本次修改且尚未被其他程序更改的键。
    fn apply(
        &self,
        original: &[String; KEYS.len()],
        mut run: impl FnMut(Command) -> Result<String>,
    ) -> Result<()> {
        let values = &self.values;
        for (i, key) in KEYS.into_iter().enumerate() {
            if original[i] == values[i] {
                continue;
            }
            if run(self.tool.set(key, &values[i])).is_err() {
                for j in (0..i).rev() {
                    if original[j] != values[j]
                        && run(self.tool.get(KEYS[j])).as_ref() == Ok(&values[j])
                    {
                        let _ = run(self.tool.set(KEYS[j], &original[j]));
                    }
                }
                return Err(ERROR.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 模拟 Debian XFCE 只安装 dconf，验证未设置、显式空值和已有代理的还原。
    #[test]
    fn dconf_round_trip() {
        assert_eq!(detect(|_| true).unwrap(), Tool::GSettings);
        assert!(detect(|_| false).is_err());
        let mut before = Settings {
            tool: detect(|p| p == DCONF).unwrap(),
            values: Default::default(),
        };
        assert_eq!(classify_proxy(&before, None), "off");
        before.values[0] = "''".into();
        before.values[6] = "'old'".into();
        before.values[7] = "1080".into();
        let target = before.manual(7890);
        assert_eq!(classify_proxy(&target, Some(7890)), "dconfMatched");
        assert_eq!(classify_proxy(&target, Some(7891)), "other");
        assert!(target == target.manual(7890));
        let mut commands = Vec::new();
        let mut run = |cmd: Command| {
            assert_eq!(cmd.get_program(), DCONF);
            commands.push(
                cmd.get_args()
                    .map(|arg| arg.to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            Ok(String::new())
        };
        target.apply(&before.values, &mut run).unwrap();
        before.apply(&target.values, run).unwrap();
        assert_eq!(
            commands,
            [
                "write /system/proxy/http/host '127.0.0.1'",
                "write /system/proxy/http/port 7890",
                "write /system/proxy/https/host '127.0.0.1'",
                "write /system/proxy/https/port 7890",
                "write /system/proxy/socks/host ''",
                "write /system/proxy/socks/port 0",
                "write /system/proxy/mode 'manual'",
                "write /system/proxy/http/host ''",
                "reset /system/proxy/http/port",
                "reset /system/proxy/https/host",
                "reset /system/proxy/https/port",
                "write /system/proxy/socks/host 'old'",
                "write /system/proxy/socks/port 1080",
                "reset /system/proxy/mode",
            ]
        );
    }

    /// 端口写入被拒绝后，不得覆盖已被其他应用修改的地址。
    #[test]
    fn dconf_rollback_checks_ownership() {
        let before = Settings {
            tool: Tool::Dconf,
            values: Default::default(),
        };
        let mut resets = Vec::new();
        let result = before.manual(7890).apply(&before.values, |cmd| {
            let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
            match args.as_slice() {
                ["write", "/system/proxy/https/host", _] => Err(ERROR.into()),
                ["read", "/system/proxy/http/host"] => Ok("'other'".into()),
                ["read", "/system/proxy/http/port"] => Ok("7890".into()),
                ["reset", key] => {
                    resets.push(key.to_string());
                    Ok(String::new())
                }
                ["write", _, _] => Ok(String::new()),
                _ => panic!("unexpected command"),
            }
        });
        assert!(result.is_err());
        assert_eq!(resets, ["/system/proxy/http/port"]);
    }

    /// 离线验证 GNOME 模式和协议是否同步，不调用 gsettings。
    #[test]
    fn classify_desktop_proxy() {
        let mut settings = Settings {
            tool: Tool::GSettings,
            values: Default::default(),
        }
        .manual(7890);
        settings.values[8] = "'none'".into();
        assert_eq!(classify_proxy(&settings, Some(7890)), "off");
        settings.values[8] = "'manual'".into();
        assert_eq!(classify_proxy(&settings, Some(7890)), "matched");
        settings.values[3] = "1080".into();
        assert_eq!(classify_proxy(&settings, Some(7890)), "other");
        settings.values[8] = "'auto'".into();
        assert_eq!(classify_proxy(&settings, Some(7890)), "unknown");
    }
}
