//! 按内核实际返回的网卡名读取系统接口状态，不启停网卡或请求提权。

mod egress;
#[cfg(test)]
pub(crate) use egress::loopback;
pub(crate) use egress::physical;

/// 只在内核启用 TUN 失败后核对实际子进程，客户端与内核的能力可能不同。
pub(crate) fn tun_start_failure(_pid: u32) -> &'static str {
    #[cfg(target_os = "linux")]
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{_pid}/status"))
        && has_net_admin(&status) == Some(false)
    {
        return "TUN 未能启用，Mihomo 缺少创建虚拟网卡所需的 CAP_NET_ADMIN 权限";
    }
    "TUN 未能启用，请检查网卡权限及其他 VPN 的路由冲突"
}

/// Linux 的 CAP_NET_ADMIN 是第 12 位。只看有效能力，不能用边界集合推断权限。
#[cfg(any(target_os = "linux", test))]
pub(crate) fn has_net_admin(status: &str) -> Option<bool> {
    let value = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))?;
    let mask = u64::from_str_radix(value.trim(), 16).ok()?;
    Some(mask & (1 << 12) != 0)
}

/// 覆盖 XFCE 故障机的边界集合允许、有效集合为空，以及无法确定权限的情况。
#[test]
fn effective_net_admin_capability() {
    assert_eq!(
        has_net_admin("CapBnd:\t00001000\nCapEff:\t00000000\n"),
        Some(false)
    );
    assert_eq!(has_net_admin("CapEff:\t0000000000001001"), Some(true));
    assert_eq!(has_net_admin("CapPrm:\t1000"), None);
    assert_eq!(has_net_admin("CapEff: invalid"), None);
}

/// 未拿到实际接口名时不能把其他软件创建的虚拟网卡当作当前 TUN。
pub(crate) fn up(name: &str) -> Option<bool> {
    if name.is_empty() || name.contains('\0') || super::allow_network_change().is_err() {
        return None;
    }
    lookup(name)
}

/// Windows 使用系统接口别名查找 LUID，再查询网卡的实际运行状态。
#[cfg(windows)]
fn lookup(name: &str) -> Option<bool> {
    use windows_sys::Win32::NetworkManagement::{
        IpHelper::{ConvertInterfaceAliasToLuid, GetIfEntry2, MIB_IF_ROW2},
        Ndis::{IfOperStatusUnknown, IfOperStatusUp},
    };
    let alias: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut row = MIB_IF_ROW2::default();
    // SAFETY: 别名以 NUL 结尾，row 已清零并在两次同步调用中保持有效。
    unsafe {
        if ConvertInterfaceAliasToLuid(alias.as_ptr(), &mut row.InterfaceLuid) != 0
            || GetIfEntry2(&mut row) != 0
        {
            return None;
        }
    }
    (row.OperStatus != IfOperStatusUnknown).then_some(row.OperStatus == IfOperStatusUp)
}

/// macOS 和 Linux 都按接口原名核对 IFF_UP，不依赖外部命令或固定的 utun 编号。
#[cfg(unix)]
fn lookup(name: &str) -> Option<bool> {
    let mut head = std::ptr::null_mut();
    // SAFETY: getifaddrs 成功后逐项读取同一链表，离开前只释放一次链表头。
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return None;
        }
        let mut current = head;
        let mut result = None;
        while let Some(entry) = current.as_ref() {
            if !entry.ifa_name.is_null()
                && std::ffi::CStr::from_ptr(entry.ifa_name).to_bytes() == name.as_bytes()
            {
                result = Some(entry.ifa_flags & libc::IFF_UP as u32 != 0);
                break;
            }
            current = entry.ifa_next;
        }
        libc::freeifaddrs(head);
        result
    }
}
