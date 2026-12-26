//! 通过进程快照识别 TUN 内核和连接所属的宿主应用。PID、路径和父进程信息均不进入历史库。
use super::product_names::executable;
use crate::{mihomo::applications::Probe, platform::sockets};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_NO_MORE_FILES, FILETIME, GetLastError, INVALID_HANDLE_VALUE},
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

/// 在同一份快照中读取父子关系和可执行文件名。枚举中途失败时不能据此认定子进程唯一。
fn visit_processes(mut visit: impl FnMut(&PROCESSENTRY32W)) -> Option<()> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: 快照句柄只在当前线程使用。结构体按要求初始化并在枚举结束后关闭句柄。
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut ok = Process32FirstW(handle, &mut entry);
        while ok != 0 {
            visit(&entry);
            ok = Process32NextW(handle, &mut entry);
        }
        let complete = GetLastError() == ERROR_NO_MORE_FILES;
        CloseHandle(handle);
        complete.then_some(())
    }
}

/// 连接归属还会校验进程创建时间，防止 PID 被重用。
fn parent_ids() -> HashMap<u32, u32> {
    let mut ids = HashMap::new();
    visit_processes(|entry| {
        ids.insert(entry.th32ProcessID, entry.th32ParentProcessID);
    })
    .map(|()| ids)
    .unwrap_or_default()
}

/// 普通客户端可能无权打开 SYSTEM 启动的内核，端口诊断只需快照中的直接子进程信息。
pub(super) fn service_core(service: u32) -> Option<u32> {
    let mut children = Vec::new();
    visit_processes(|entry| {
        if entry.th32ParentProcessID == service {
            children.push(*entry);
        }
    })?;
    unique_core(&children)
}

/// 只接受唯一且文件名匹配的子进程，多会话或重启交叠期间不猜测所属内核。
fn unique_core(children: &[PROCESSENTRY32W]) -> Option<u32> {
    let [child] = children else {
        return None;
    };
    let end = child.szExeFile.iter().position(|&c| c == 0)?;
    String::from_utf16(&child.szExeFile[..end])
        .ok()?
        .eq_ignore_ascii_case("mihomo.exe")
        .then_some(child.th32ProcessID)
}

/// 从同一个只读句柄取得进程镜像和创建时间，不读取命令行、环境或内存。
pub(super) fn image(pid: u32) -> Option<(String, u64)> {
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: 路径缓冲区长度以 UTF-16 码元计。所有输出均在栈上或当前向量内有效。
    let ok = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0
            && GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) != 0;
        CloseHandle(process);
        ok
    };
    if !ok {
        return None;
    }
    let path = String::from_utf16(path.get(..length as usize)?).ok()?;
    let created = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    executable(&path).then_some((path, created))
}

/// 窗口和套接字共用父进程校验。PID 被复用或父子镜像相同时不推断宿主。
fn verified_parent(path: &str, birth: u64, parent: &(String, u64)) -> Option<String> {
    let (host, created) = parent;
    (*created <= birth && !host.eq_ignore_ascii_case(path)).then(|| host.clone())
}

/// 只在本机识别期间保留窗口进程与已核实的直接宿主路径。
pub(crate) struct WindowImage {
    pub path: String,
    pub host: Option<String>,
}

/// 一次枚举共用一份快照。相同解释器路径下不同 PID 可能由不同的宿主启动。
pub(crate) fn window_images(ids: &[u32]) -> Vec<WindowImage> {
    let parents = parent_ids();
    let mut hosts = HashMap::new();
    ids.iter()
        .filter_map(|&pid| {
            let (path, birth) = image(pid)?;
            let host = parents.get(&pid).and_then(|&ppid| {
                let parent = hosts.entry(ppid).or_insert_with(|| image(ppid)).as_ref()?;
                verified_parent(&path, birth, parent)
            });
            Some(WindowImage { path, host })
        })
        .collect()
}

/// 同一个地址和端口可能由多个进程复用，遇到歧义就放弃父进程推断。
#[derive(Default)]
struct Owners(HashMap<(bool, SocketAddr), u32>);

impl Owners {
    fn insert(&mut self, tcp: bool, addr: SocketAddr, pid: u32) {
        self.0
            .entry((tcp, addr))
            .and_modify(|p| {
                if *p != pid {
                    *p = 0
                }
            })
            .or_insert(pid);
    }
    /// UDP 通配绑定只能在没有冲突的情况下补充精确匹配。
    fn unique(&self, tcp: bool, addr: SocketAddr) -> Option<u32> {
        let exact = self.0.get(&(tcp, addr)).copied();
        let any = if tcp {
            None
        } else {
            let ip = if addr.is_ipv4() {
                std::net::Ipv4Addr::UNSPECIFIED.into()
            } else {
                std::net::Ipv6Addr::UNSPECIFIED.into()
            };
            self.0
                .get(&(tcp, SocketAddr::new(ip, addr.port())))
                .copied()
        };
        if let (Some(a), Some(b)) = (exact, any)
            && a != b
        {
            return None;
        }
        exact.or(any).filter(|pid| *pid != 0)
    }
}

/// 连接 ID 在内核会话中唯一。额外比对进程路径，不能按 node.exe 的路径共享宿主。
struct Entry {
    path: String,
    host: Option<String>,
    checked: Instant,
    seen: Instant,
}
static CACHE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);

/// 同一批只枚举一次相关端点与进程关系。成功后沿用至连接消失，失败时短暂退避。
pub(crate) fn lookup<'a>(rows: &[Probe<'a>]) -> HashMap<&'a str, String> {
    let mut out = HashMap::new();
    let mut pending = Vec::new();
    let mut tables = HashSet::new();
    let Ok(mut cache) = CACHE.lock() else {
        return out;
    };
    cache.retain(|_, e| e.seen.elapsed() < Duration::from_secs(10));
    for r in rows {
        if !r.needs_parent() || !executable(r.path) || r.id.is_empty() {
            continue;
        }
        let Some((tcp, addr)) = r.endpoint() else {
            continue;
        };
        if let Some(e) = cache.get_mut(r.id)
            && e.path == r.path
            && (e.host.is_some() || e.checked.elapsed() < Duration::from_secs(3))
        {
            e.seen = Instant::now();
            if let Some(host) = &e.host {
                out.insert(r.id, host.clone());
            }
            continue;
        }
        tables.insert((tcp, addr.is_ipv6()));
        pending.push((r, tcp, addr));
    }
    if pending.is_empty() {
        return out;
    }
    let mut owners = Owners::default();
    for (tcp, v6) in tables {
        let _ = sockets::visit_owners(tcp, v6, |a, pid| owners.insert(tcp, a, pid));
    }
    let mut parents = None;
    let mut images = HashMap::new();
    for (r, tcp, addr) in pending {
        let host = (|| {
            let pid = owners.unique(tcp, addr)?;
            let ppid = *parents.get_or_insert_with(parent_ids).get(&pid)?;
            let (child, birth) = images.entry(pid).or_insert_with(|| image(pid)).as_ref()?;
            if !child.eq_ignore_ascii_case(r.path) {
                return None;
            }
            let birth = *birth;
            // Windows FILETIME 自 1601 年起按 100ns 计时。连接创建后启动的进程不能拥有这条连接。
            if let Ok(start) = chrono::DateTime::parse_from_rfc3339(r.start)
                && start.timestamp_millis() < (birth / 10_000) as i64 - 11_644_473_600_000
            {
                return None;
            }
            let parent = images.entry(ppid).or_insert_with(|| image(ppid)).as_ref()?;
            verified_parent(r.path, birth, parent)
        })();
        if let Some(path) = &host {
            out.insert(r.id, path.clone());
        }
        let now = Instant::now();
        cache.insert(
            r.id.to_owned(),
            Entry {
                path: r.path.to_owned(),
                host,
                checked: now,
                seen: now,
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已复用的父 PID 和同映像启动器不能接管解释器的应用身份。
    #[test]
    fn parent_must_predate_child_and_have_a_distinct_image() {
        let host = (r"C:\app\editor.exe".to_owned(), 20);
        assert_eq!(
            verified_parent(r"C:\python.exe", 21, &host),
            Some(host.0.clone())
        );
        assert_eq!(verified_parent(r"C:\python.exe", 19, &host), None);
        assert_eq!(verified_parent(r"c:\APP\Editor.exe", 21, &host), None);
    }

    /// 用不存在的 PID 构造快照，确保诊断不依赖打开内核进程或读取完整路径。
    #[test]
    fn tun_core_uses_only_the_unique_child_snapshot() {
        let mut core = PROCESSENTRY32W {
            th32ProcessID: u32::MAX,
            ..Default::default()
        };
        for (slot, unit) in core.szExeFile.iter_mut().zip("MiHoMo.ExE".encode_utf16()) {
            *slot = unit;
        }
        assert_eq!(unique_core(&[core]), Some(core.th32ProcessID));
        assert_eq!(unique_core(&[]), None);
        let mut other = core;
        other.th32ProcessID -= 1;
        assert_eq!(unique_core(&[core, other]), None);
        other.szExeFile[0] = b'x' as u16;
        assert_eq!(unique_core(&[other]), None);
        assert_eq!(unique_core(&[core, other]), None);
    }

    #[test]
    fn ambiguous_ports_cannot_claim_an_app() {
        let mut owners = Owners::default();
        let ip = "127.0.0.1:5050".parse().unwrap();
        owners.insert(false, "0.0.0.0:5050".parse().unwrap(), 1);
        assert_eq!(owners.unique(false, ip), Some(1));
        owners.insert(false, ip, 2);
        assert_eq!(owners.unique(false, ip), None);
        owners.insert(true, ip, 3);
        assert_eq!(owners.unique(true, ip), Some(3));
        owners.insert(true, ip, 4);
        assert_eq!(owners.unique(true, ip), None);
    }

    /// 使用当前测试进程的回环连接验证真实端口归属，不依赖外网或代理。
    #[test]
    fn loopback_identifies_test_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _server = listener.accept().unwrap();
        let mut owners = Owners::default();
        sockets::visit_owners(true, false, |addr, pid| owners.insert(true, addr, pid)).unwrap();
        let pid = std::process::id();
        assert_eq!(owners.unique(true, client.local_addr().unwrap()), Some(pid));
        assert!(parent_ids().contains_key(&pid));
        assert!(image(pid).is_some());
    }
}
