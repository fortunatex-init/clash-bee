//! 校验内核监听端点。连接归属另按本机源端点查询进程，不参与监听校验。
use std::{collections::HashSet, io, net::SocketAddr};

/// TCP 仅收集 LISTEN 状态，UDP 收集该进程已绑定的本地地址。
#[derive(Debug, Default)]
pub(crate) struct Listeners {
    pub tcp: HashSet<SocketAddr>,
    pub udp: HashSet<SocketAddr>,
}

impl Listeners {
    /// Go 可将 IPv4 通配地址实现为双栈监听，指定的单个地址不能由别的地址替代。
    pub fn owns(&self, addr: SocketAddr, tcp: bool) -> bool {
        let sockets = if tcp { &self.tcp } else { &self.udp };
        sockets.contains(&addr)
            || (addr.ip().is_unspecified()
                && addr.is_ipv4()
                && sockets.contains(&SocketAddr::new(
                    std::net::Ipv6Addr::UNSPECIFIED.into(),
                    addr.port(),
                )))
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        ffi::c_void,
        net::{Ipv4Addr, Ipv6Addr},
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
        NetworkManagement::IpHelper::*,
        Networking::WinSock::{AF_INET, AF_INET6},
    };

    /// IP Helper 在两次查询之间可能新增记录，缓冲区不足时按系统回报的长度重试。
    fn table(query: impl Fn(*mut c_void, &mut u32) -> u32) -> io::Result<Vec<u32>> {
        let mut words = Vec::<u32>::new();
        let mut bytes = 0;
        for _ in 0..4 {
            let buffer = if words.is_empty() {
                std::ptr::null_mut()
            } else {
                words.as_mut_ptr().cast()
            };
            match query(buffer, &mut bytes) {
                NO_ERROR => return Ok(words),
                ERROR_INSUFFICIENT_BUFFER => words.resize((bytes as usize).div_ceil(4), 0),
                code => return Err(io::Error::from_raw_os_error(code as i32)),
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
    }

    /// 四种 OWNER_PID 表均为 DWORD 计数加连续的 C 结构体。先核对长度再逐行读取。
    macro_rules! visit_rows {
        ($table:expr, $row:ty, $entry:ident, $body:block) => {{
            let data = $table;
            let Some((&count, body)) = data.split_first() else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            if count as usize > std::mem::size_of_val(body) / size_of::<$row>() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // SAFETY: 行类型只含 DWORD 和字节数组，按 DWORD 对齐；上面已检查整张表的长度。
            let rows = unsafe { std::slice::from_raw_parts(body.as_ptr().cast::<$row>(), count as usize) };
            for $entry in rows $body
        }};
    }

    macro_rules! collect {
        ($table:expr, $row:ty, $pid:expr, $out:expr, $addr:expr) => {{
            visit_rows!($table, $row, row, {
                if row.dwOwningPid == $pid {
                    let port = u16::from_be(row.dwLocalPort as u16);
                    $out.insert(SocketAddr::new(($addr)(row).into(), port));
                }
            });
        }};
    }

    /// 每个协议和地址族只查询一次。由调用方筛选所需源端点并检查 PID 是否唯一。
    pub(crate) fn visit_owners(
        tcp: bool,
        v6: bool,
        mut visit: impl FnMut(SocketAddr, u32),
    ) -> io::Result<()> {
        let family = if v6 { AF_INET6 } else { AF_INET };
        // SAFETY: table 管理对齐的写入缓冲和返回长度，visit_rows 按相应行类型校验边界。
        let data = table(|p, n| unsafe {
            if tcp {
                GetExtendedTcpTable(p, n, 0, family.into(), TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
            } else {
                GetExtendedUdpTable(p, n, 0, family.into(), UDP_TABLE_OWNER_PID, 0)
            }
        })?;
        macro_rules! owners {
            ($kind:ty, $row:ident, $ip:expr) => {
                visit_rows!(data, $kind, $row, {
                    let port = u16::from_be($row.dwLocalPort as u16);
                    if $row.dwOwningPid != 0 {
                        visit(SocketAddr::new(($ip).into(), port), $row.dwOwningPid);
                    }
                })
            };
        }
        match (tcp, v6) {
            (true, false) => owners!(
                MIB_TCPROW_OWNER_PID,
                r,
                Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes())
            ),
            (true, true) => owners!(MIB_TCP6ROW_OWNER_PID, r, Ipv6Addr::from(r.ucLocalAddr)),
            (false, false) => owners!(
                MIB_UDPROW_OWNER_PID,
                r,
                Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes())
            ),
            (false, true) => owners!(MIB_UDP6ROW_OWNER_PID, r, Ipv6Addr::from(r.ucLocalAddr)),
        }
        Ok(())
    }

    /// 服务模式和普通模式均在持有子进程句柄的一侧检查真实 PID。
    pub(super) fn read(pid: u32) -> io::Result<Listeners> {
        // SAFETY: table 持有可写缓冲区和长度，首次空指针查询只获取所需字节数。
        let tcp = |af: u16| {
            table(|p, n| unsafe {
                GetExtendedTcpTable(p, n, 0, af.into(), TCP_TABLE_OWNER_PID_LISTENER, 0)
            })
        };
        let udp = |af: u16| {
            table(|p, n| unsafe { GetExtendedUdpTable(p, n, 0, af.into(), UDP_TABLE_OWNER_PID, 0) })
        };
        let mut out = Listeners::default();
        collect!(
            tcp(AF_INET)?,
            MIB_TCPROW_OWNER_PID,
            pid,
            out.tcp,
            |r: &MIB_TCPROW_OWNER_PID| Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes())
        );
        collect!(
            tcp(AF_INET6)?,
            MIB_TCP6ROW_OWNER_PID,
            pid,
            out.tcp,
            |r: &MIB_TCP6ROW_OWNER_PID| Ipv6Addr::from(r.ucLocalAddr)
        );
        collect!(
            udp(AF_INET)?,
            MIB_UDPROW_OWNER_PID,
            pid,
            out.udp,
            |r: &MIB_UDPROW_OWNER_PID| Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes())
        );
        collect!(
            udp(AF_INET6)?,
            MIB_UDP6ROW_OWNER_PID,
            pid,
            out.udp,
            |r: &MIB_UDP6ROW_OWNER_PID| Ipv6Addr::from(r.ucLocalAddr)
        );
        Ok(out)
    }
}

#[cfg(windows)]
pub(crate) use windows::visit_owners;

/// /proc/<pid>/net 属于网络命名空间，必须再以该进程 fd 中的 socket inode 过滤。
#[cfg(target_os = "linux")]
fn linux_listeners(pid: u32) -> io::Result<Listeners> {
    use std::{
        fs,
        net::{Ipv4Addr, Ipv6Addr},
    };
    let root = format!("/proc/{pid}");
    let owned: HashSet<String> = fs::read_dir(format!("{root}/fd"))?
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter_map(|target| {
            Some(
                target
                    .to_str()?
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .to_owned(),
            )
        })
        .collect();
    let mut out = Listeners::default();
    for file in ["tcp", "tcp6", "udp", "udp6"] {
        let tcp = file.starts_with("tcp");
        let text = match fs::read_to_string(format!("{root}/net/{file}")) {
            Err(e) if file.ends_with('6') && e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        for line in text.lines().skip(1) {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 10
                || !owned.contains(fields[9])
                || fields[3] != if tcp { "0A" } else { "07" }
            {
                continue;
            }
            let Some((ip, port)) = fields[1].split_once(':') else {
                continue;
            };
            let Ok(port) = u16::from_str_radix(port, 16) else {
                continue;
            };
            let bytes: Vec<_> = ip
                .as_bytes()
                .chunks(8)
                .filter_map(|part| u32::from_str_radix(std::str::from_utf8(part).ok()?, 16).ok())
                .flat_map(u32::to_ne_bytes)
                .collect();
            let addr = match bytes.len() {
                4 => Ipv4Addr::from(<[u8; 4]>::try_from(bytes).unwrap()).into(),
                16 => Ipv6Addr::from(<[u8; 16]>::try_from(bytes).unwrap()).into(),
                _ => continue,
            };
            let sockets = if tcp { &mut out.tcp } else { &mut out.udp };
            sockets.insert(SocketAddr::new(addr, port));
        }
    }
    Ok(out)
}

/// 只按 PID 查询。附加 -i 时，关闭最后一个套接字也会让 lsof 以失败状态退出，
/// 无法区分“进程可读但未监听”和“进程不存在或无权读取”。
#[cfg(target_os = "macos")]
fn mac_listeners(pid: u32) -> io::Result<Listeners> {
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-p", &pid.to_string(), "-F0ftPnT", "-Ts"])
        .output()?;
    if !output.status.success() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    parse_mac_listeners(pid, &output.stdout)
}

/// -F0 用 NUL 分隔字段，记录末尾另有换行。普通文件名中的换行不能伪造监听记录。
#[cfg(any(target_os = "macos", test))]
fn parse_mac_listeners(pid: u32, bytes: &[u8]) -> io::Result<Listeners> {
    let text = String::from_utf8_lossy(bytes);
    let mut records = text.split("\0\n");
    if records.next() != Some(format!("p{pid}").as_str()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut out = Listeners::default();
    let mut readable = false;
    for entry in records.filter(|entry| !entry.is_empty()) {
        if !entry.starts_with('f') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let fields = || entry.split('\0');
        let Some(kind) = fields().find_map(|s| s.strip_prefix('t')) else {
            continue;
        };
        if kind == "ERR" || kind == "unknown" {
            continue;
        }
        readable = true;
        if !matches!(kind, "IPv4" | "IPv6") {
            continue;
        }
        let tcp = fields().any(|s| s == "PTCP");
        if !(if tcp {
            fields().any(|s| s == "TST=LISTEN")
        } else {
            fields().any(|s| s == "PUDP")
        }) {
            continue;
        }
        let Some(local) = fields().find_map(|s| s.strip_prefix('n')) else {
            continue;
        };
        let wildcard = if kind == "IPv6" { "[::]" } else { "0.0.0.0" };
        if let Ok(addr) = local.replace('*', wildcard).parse() {
            let sockets = if tcp { &mut out.tcp } else { &mut out.udp };
            sockets.insert(addr);
        }
    }
    if !readable {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(out)
}

/// 用只等待标准输入的子进程验证真实 lsof 命令。测试进程本身可能还有并行用例打开的端口。
#[cfg(all(test, target_os = "macos"))]
#[test]
fn mac_process_without_network_files_has_no_listeners() {
    let mut child = std::process::Command::new("/bin/cat")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let snapshot = listeners(child.id());
    // wait 会先关闭标准输入，让 cat 正常退出，再断言以免遗留子进程。
    assert!(child.wait().unwrap().success());
    let empty = snapshot.unwrap();
    assert!(empty.tcp.is_empty() && empty.udp.is_empty());
}

/// 进程仍可读取时，最后一个监听关闭应返回空快照。无进程或无权限仍然不能下结论。
#[test]
fn mac_snapshot_distinguishes_empty_from_unavailable() {
    let empty = parse_mac_listeners(42, b"p42\0\nfcwd\0tDIR\0n/tmp\0\n").unwrap();
    assert!(empty.tcp.is_empty() && empty.udp.is_empty());
    assert!(parse_mac_listeners(42, b"").is_err());
    assert!(parse_mac_listeners(42, b"p42\0\n").is_err());
    assert!(parse_mac_listeners(42, b"p42\0\nfNOFD\0tERR\0\n").is_err());
    assert!(parse_mac_listeners(42, b"p43\0\nfcwd\0tDIR\0\n").is_err());
}

/// 混合快照只提取监听 TCP 和绑定 UDP，不把文件名或已建连的 TCP 算作监听。
#[test]
fn mac_snapshot_filters_non_listeners() {
    let rows = b"p42\0\nf1\0tREG\0n/tmp/a\nf7\ntIPv4\nPTCP\nn*:4000\nTST=LISTEN\0\n\
                 f2\0tIPv4\0PTCP\0n127.0.0.1:4001\0TST=LISTEN\0\n\
                 f3\0tIPv4\0PTCP\0n127.0.0.1:4002\0TST=ESTABLISHED\0\n\
                 f4\0tIPv6\0PUDP\0n*:4003\0\n";
    let snapshot = parse_mac_listeners(42, rows).unwrap();
    assert_eq!(
        snapshot.tcp,
        HashSet::from(["127.0.0.1:4001".parse().unwrap()])
    );
    assert_eq!(snapshot.udp, HashSet::from(["[::]:4003".parse().unwrap()]));
}

/// 每次查询只返回一个子进程的监听快照，不保存连接明细。
pub(crate) fn listeners(pid: u32) -> io::Result<Listeners> {
    #[cfg(windows)]
    {
        windows::read(pid)
    }
    #[cfg(target_os = "linux")]
    {
        linux_listeners(pid)
    }
    #[cfg(target_os = "macos")]
    {
        mac_listeners(pid)
    }
}

/// 同一回环端口可以同时承载不同协议，验证时不可互相替代。
#[test]
fn finds_only_owned_listeners() {
    use std::net::{TcpListener, UdpSocket};
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tcp.local_addr().unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let own = listeners(std::process::id()).unwrap();
    assert!(own.owns(addr, true));
    assert!(own.owns(udp.local_addr().unwrap(), false));
    assert!(!Listeners::default().owns(addr, true));
}
