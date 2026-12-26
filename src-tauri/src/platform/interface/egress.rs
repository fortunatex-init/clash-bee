//! 竞技场只读系统默认路由。TUN 常用更具体的分段路由，不能按目标地址反查出口。
#[cfg(windows)]
use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_IF_ROW2, MIB_IPFORWARD_ROW2};

/// 每个节点重新选择一次，避免从上一轮沿用已经断开的网卡名。
pub(crate) fn physical() -> Option<String> {
    default_route(false).or_else(|| default_route(true))
}

/// Windows 按默认路由代价与接口代价之和排序，等价时优先较小的接口编号。
#[cfg(windows)]
fn default_route(v6: bool) -> Option<String> {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{
            FreeMibTable, GetIpForwardTable2, GetIpInterfaceEntry, MIB_IPFORWARD_TABLE2,
            MIB_IPINTERFACE_ROW,
        },
        Networking::WinSock::{AF_INET, AF_INET6},
    };
    let family = if v6 { AF_INET6 } else { AF_INET };
    let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
    // SAFETY: 系统分配含 NumEntries 行的变长表，行只在释放表之前使用。
    if unsafe { GetIpForwardTable2(family, &mut table) } != 0 || table.is_null() {
        return None;
    }
    let routes: &[MIB_IPFORWARD_ROW2] = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast(),
            (*table).NumEntries as usize,
        )
    };
    let best = routes
        .iter()
        .filter_map(|route| {
            if route.DestinationPrefix.PrefixLength != 0
                || route.Loopback
                || route.ValidLifetime == 0
            {
                return None;
            }
            let index = route.InterfaceIndex;
            let adapter = windows_adapter(index)?;
            if !is_hardware(&adapter) {
                return None;
            }
            let mut ip = MIB_IPINTERFACE_ROW {
                Family: family,
                InterfaceIndex: index,
                ..Default::default()
            };
            // SAFETY: 只查询当前地址族和接口编号对应的参数，系统同步填充此结构。
            if unsafe { GetIpInterfaceEntry(&mut ip) } != 0 || !ip.Connected {
                return None;
            }
            let cost = u64::from(route.Metric) + u64::from(ip.Metric);
            Some((cost, index, alias(&adapter)?))
        })
        .min();
    // SAFETY: 只释放本次 GetIpForwardTable2 成功返回的表，best 已拥有独立字符串。
    unsafe { FreeMibTable(table.cast()) };
    best.map(|(_, _, name)| name)
}

/// 使用本机接口编号查询描述，避免以网卡别名或语言猜测设备类型。
#[cfg(windows)]
fn windows_adapter(index: u32) -> Option<MIB_IF_ROW2> {
    use windows_sys::Win32::NetworkManagement::IpHelper::GetIfEntry2;
    let mut row = MIB_IF_ROW2 {
        InterfaceIndex: index,
        ..Default::default()
    };
    // SAFETY: 接口编号已设置，row 在整个同步调用期间有效。
    (unsafe { GetIfEntry2(&mut row) } == 0).then_some(row)
}

/// NDIS 的 HardwareInterface 是状态标志最低位。软件模拟的以太网卡即使有默认路由也不能入选。
#[cfg(windows)]
fn is_hardware(row: &MIB_IF_ROW2) -> bool {
    use windows_sys::Win32::NetworkManagement::{
        IpHelper::{IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_WWANPP, IF_TYPE_WWANPP2},
        Ndis::IfOperStatusUp,
    };
    row.OperStatus == IfOperStatusUp
        && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
        && matches!(
            row.Type,
            IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2
        )
}

/// Mihomo 在 Windows 接受接口别名，保留空格和本地化字符。
#[cfg(windows)]
fn alias(row: &MIB_IF_ROW2) -> Option<String> {
    let len = row.Alias.iter().position(|v| *v == 0)?;
    String::from_utf16(&row.Alias[..len])
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// Linux 主路由表保留物理网关。sysfs 的 device 链接排除 TUN、回环、软件桥和容器接口。
#[cfg(target_os = "linux")]
fn default_route(v6: bool) -> Option<String> {
    let path = if v6 {
        "/proc/net/ipv6_route"
    } else {
        "/proc/net/route"
    };
    let table = std::fs::read_to_string(path).ok()?;
    table
        .lines()
        .filter_map(|line| linux_route(line, v6))
        .filter(|(_, name)| {
            std::path::Path::new("/sys/class/net")
                .join(name)
                .join("device")
                .exists()
                && super::lookup(name) == Some(true)
        })
        .min()
        .map(|(_, name)| name.to_owned())
}

/// 两种地址族的内核表列顺序和 metric 进制不同，忽略失效路由和拒绝路由。
#[cfg(any(target_os = "linux", test))]
fn linux_route(line: &str, v6: bool) -> Option<(u32, &str)> {
    let cols: Vec<_> = line.split_whitespace().collect();
    let (name, flags, cost) = match cols.as_slice() {
        [
            "00000000000000000000000000000000",
            "00",
            _,
            "00",
            _,
            cost,
            _,
            _,
            flags,
            name,
        ] if v6 => (name, flags, u32::from_str_radix(cost, 16).ok()?),
        [name, "00000000", _, flags, _, _, cost, "00000000", ..] if !v6 => {
            (name, flags, cost.parse().ok()?)
        }
        _ => return None,
    };
    let flags = u32::from_str_radix(flags, 16).ok()?;
    (flags & 0x201 == 1).then_some((cost, name))
}

/// macOS 的默认路由可能同时存在于 utun 和硬件服务，按系统顺序只接受在线的 en 设备。
#[cfg(target_os = "macos")]
fn default_route(v6: bool) -> Option<String> {
    let routes = std::process::Command::new("/usr/sbin/netstat")
        .args(["-rn", "-f", if v6 { "inet6" } else { "inet" }])
        .output()
        .ok()?;
    if !routes.status.success() {
        return None;
    }
    std::str::from_utf8(&routes.stdout)
        .ok()?
        .lines()
        .filter_map(mac_route)
        .find(|name| super::lookup(name) == Some(true))
        .map(str::to_owned)
}

/// 只接受通过网关的正常默认路由，不使用 VPN 和点对点接口。
#[cfg(any(target_os = "macos", test))]
fn mac_route(line: &str) -> Option<&str> {
    let mut fields = line.split_whitespace();
    if fields.next()? != "default" {
        return None;
    }
    fields.next()?;
    let flags = fields.next()?;
    let name = fields.next()?;
    let id = name.strip_prefix("en")?;
    (flags.contains('U')
        && flags.contains('G')
        && !flags.contains(['R', 'B'])
        && !id.is_empty()
        && id.bytes().all(|c| c.is_ascii_digit()))
    .then_some(name)
}

/// 隔离测试不依赖外部网络或实体设备，只允许绑定操作系统回环接口。
#[cfg(test)]
pub(crate) fn loopback() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::NetworkManagement::IpHelper::GetBestInterface;
        let mut index = 0;
        // SAFETY: 仅查询本机回环地址的接口，输出指针指向有效的 u32。
        assert_eq!(
            unsafe { GetBestInterface(u32::from_ne_bytes([127, 0, 0, 1]), &mut index) },
            0
        );
        alias(&windows_adapter(index).unwrap()).unwrap()
    }
    #[cfg(target_os = "linux")]
    {
        "lo".into()
    }
    #[cfg(target_os = "macos")]
    {
        "lo0".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 不让 TUN 分段路由、不可达的 IPv6 缺省项或 VPN 网关成为硬件出口。
    #[test]
    fn unix_routes() {
        assert_eq!(
            linux_route("wlan0 00000000 01010101 0003 0 0 100 00000000 0 0 0", false),
            Some((100, "wlan0"))
        );
        assert!(linux_route("tun0 00000000 00000000 0001 0 0 0 00000080 0 0 0", false).is_none());
        let v6 = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000064 00000000 00000000 00000003 eth0";
        assert_eq!(linux_route(v6, true), Some((100, "eth0")));
        assert!(linux_route(&v6.replace("00000003", "00000201"), true).is_none());
        assert_eq!(mac_route("default 192.0.2.1 UGScg en0"), Some("en0"));
        assert_eq!(mac_route("default fe80::1%en1 UGcIg en1"), Some("en1"));
        assert!(mac_route("default link#12 UCSg utun2").is_none());
    }

    /// 接口别名可以任意修改，筛选只依赖系统报告的硬件属性和在线状态。
    #[cfg(windows)]
    #[test]
    fn virtual_adapters_are_excluded() {
        use windows_sys::Win32::NetworkManagement::{
            IpHelper::{IF_TYPE_ETHERNET_CSMACD, MIB_IF_ROW2},
            Ndis::IfOperStatusUp,
        };
        let mut row = MIB_IF_ROW2 {
            Type: IF_TYPE_ETHERNET_CSMACD,
            OperStatus: IfOperStatusUp,
            ..Default::default()
        };
        assert!(!is_hardware(&row));
        row.InterfaceAndOperStatusFlags._bitfield = 1;
        assert!(is_hardware(&row));
        row.OperStatus = 0;
        assert!(!is_hardware(&row));
    }
}
