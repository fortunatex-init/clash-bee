//! Windows 服务独立运行，客户端仅对固定的维护操作请求 UAC。
mod host;
mod identity;
mod manager;
mod pipe;
pub(crate) use host::guard;

/// 服务端的内核工作目录只允许管理员和 SYSTEM 访问。
pub(crate) fn runtime_home() -> Result<Option<PathBuf>> {
    if OWNER.get().is_none() {
        return Ok(None);
    }
    Ok(Some(directory()?.join("runtime")))
}

use super::super::{Result, allow_network_change};
pub(crate) use pipe::Channel;
use serde_json::{Value, json};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::Read,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Globalization::lstrlenW,
    Security::{Authorization::*, *},
    System::{Services::*, Threading::*},
    UI::Shell::*,
};

const NAME: &str = "ClashBeeTun";
const DISPLAY: &str = "Clash Bee TUN Service";
const ACCESS: &str = "无法访问 Clash Bee 系统服务";
const FAILED: &str = "系统服务操作失败，请检查权限或安全软件";
const UNAVAILABLE: &str = "TUN 系统服务连接已断开";
const CONFLICT: &str = "系统服务路径或所属账户不匹配";
const NEED: &str = "TUN 系统服务尚未就绪";
static OWNER: OnceLock<String> = OnceLock::new();

/// 只允许内置的命令，不能从界面传服务名称、可执行路径或自定义参数。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Install,
    Restart,
    Uninstall,
}

impl Action {
    fn arg(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Restart => "restart",
            Self::Uninstall => "uninstall",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        [Self::Install, Self::Restart, Self::Uninstall]
            .into_iter()
            .find(|action| action.arg() == s)
    }
}

/// 统一转换 Win32 API 使用的 NUL 结尾字符串。
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// 每次安装只绑定发起安装的用户，不能在命令参数中注入额外 ACL 项。
fn valid_sid(value: &str) -> bool {
    value.starts_with("S-1-")
        && value.len() <= 184
        && value[4..]
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// 获取实际交互用户的 SID，避免 UAC 改用其他管理员凭据后把管道授给错误用户。
fn sid() -> Result<String> {
    // SAFETY: TokenUser 先查询缓冲长度，再以指针对齐的内存接收。句柄和分配的字符串均显式释放。
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(ACCESS.into());
        }
        let mut len = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
        CloseHandle(token);
        if ok == 0 || (len as usize) < size_of::<TOKEN_USER>() {
            return Err(ACCESS.into());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut raw = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut raw) == 0 {
            return Err(ACCESS.into());
        }
        let value =
            String::from_utf16_lossy(std::slice::from_raw_parts(raw, lstrlenW(raw) as usize));
        LocalFree(raw.cast());
        if !valid_sid(&value) {
            return Err(ACCESS.into());
        }
        Ok(value)
    }
}

/// 服务端及内核只从系统的 Program Files 目录运行，不能引用可由普通用户替换的安装目录。
fn directory() -> Result<PathBuf> {
    // SAFETY: 系统返回的目录使用 CoTaskMemFree 释放。
    unsafe {
        let mut raw = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut raw) < 0 {
            return Err(ACCESS.into());
        }
        let path = OsString::from_wide(std::slice::from_raw_parts(raw, lstrlenW(raw) as usize));
        windows_sys::Win32::System::Com::CoTaskMemFree(raw.cast());
        Ok(PathBuf::from(path).join("Clash Bee Service"))
    }
}

/// 流式计算可执行文件摘要，不把整个内核或客户端读入内存。
fn digest(path: &Path) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path).map_err(|_| ACCESS)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|_| ACCESS)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().into())
}

/// SCM 只能启动独立服务。保留原服务命令行和用户绑定，支持从旧版原位升级。
pub(crate) fn run_host() -> i32 {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("--bee-service"))
        || allow_network_change().is_err()
    {
        return 1;
    }
    let Some(owner) = args.next().and_then(|v| v.into_string().ok()) else {
        return 1;
    };
    if !valid_sid(&owner) || args.next().is_some() || OWNER.set(owner).is_err() {
        return 1;
    }
    i32::from(host::dispatch().is_err())
}

/// 桌面端只能安装、重启或卸载服务，不能作为服务宿主运行。
pub(crate) fn maintenance_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    match args.next()?.to_str() {
        Some("--bee-service-admin") => {}
        Some("--bee-service") => return Some(1),
        _ => return None,
    }
    if allow_network_change().is_err() {
        return Some(1);
    }
    let action = args.next().and_then(|a| a.to_str().and_then(Action::parse));
    let owner = args.next().and_then(|a| a.into_string().ok());
    match (action, owner) {
        (Some(action), Some(owner)) if valid_sid(&owner) && args.next().is_none() => {
            Some(i32::from(manager::admin(action, &owner).is_err()))
        }
        _ => Some(1),
    }
}

/// 客户端预检只查询状态，不启动服务，更不会直接授权。
pub(crate) fn require_ready() -> Result<()> {
    allow_network_change().map_err(|_| NEED)?;
    if manager::ready()? {
        Ok(())
    } else {
        Err(NEED.into())
    }
}

/// 仅用于本机核对端口监听，不改变服务管道协议，也不向前端传递进程号。
pub(crate) fn core_pid() -> Option<u32> {
    allow_network_change().ok()?;
    super::parents::service_core(manager::pid().ok()??)
}

/// 隔离进程始终返回未安装，避免读取或影响用户的真实服务。
pub(crate) fn status() -> Result<Value> {
    if allow_network_change().is_err() {
        return Ok(json!({"supported":true,"installed":false,"running":false,"update":false}));
    }
    manager::status()
}

/// 维护命令仅由用户确认触发，提权子进程只接收固定的动作和当前用户 SID。
pub(crate) fn manage(action: Action) -> Result<Value> {
    allow_network_change()?;
    if action == Action::Install {
        manager::check_package()?;
    }
    let owner = sid()?;
    let path = wide(std::env::current_exe().map_err(|_| ACCESS)?);
    let args = wide(format!("--bee-service-admin {} {owner}", action.arg()));
    let verb = wide("runas");
    let mut req = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: path.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: 0,
        ..Default::default()
    };
    // SAFETY: 命令参数在调用期间保持有效。提权确认由系统显示，等待的句柄由本方法关闭。
    unsafe {
        if ShellExecuteExW(&mut req) == 0 {
            return Err(if GetLastError() == ERROR_CANCELLED {
                "已取消系统授权"
            } else {
                FAILED
            }
            .into());
        }
        let process = req.hProcess;
        if process.is_null() {
            return Err(FAILED.into());
        }
        let mut code = 1;
        let done = WaitForSingleObject(process, 90_000) == WAIT_OBJECT_0
            && GetExitCodeProcess(process, &mut code) != 0;
        CloseHandle(process);
        if !done || code != 0 {
            return Err(FAILED.into());
        }
    }
    status()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maintenance_is_fixed_and_blocked_in_tests() {
        assert!(valid_sid("S-1-5-21-303-1001"));
        assert!(!valid_sid("S-1-5-21)(A;;GA;;;WD)"));
        assert!(!valid_sid("S-1-"));
        assert!(Action::parse("other").is_none());
        assert!(manage(Action::Install).is_err());
        assert!(manage(Action::Uninstall).is_err());
        assert!(require_ready().is_err());
        assert_eq!(status().unwrap()["installed"], false);
    }
}
