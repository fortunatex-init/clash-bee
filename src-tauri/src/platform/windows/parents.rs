//! 仅为可能属于宿主应用的进程查询本机端点。PID、路径和父进程信息均不进入历史库。
use super::product_names::executable;
use crate::{mihomo::applications::Probe, platform::sockets};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE},
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

/// 父子关系来自同一快照，实际使用前再校验进程创建时间，防止 PID 被重用。
fn parent_ids() -> HashMap<u32, u32> {
    let mut ids = HashMap::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: 快照句柄只在当前线程使用。结构体按要求初始化并在枚举结束后关闭句柄。
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return ids;
        }
        let mut ok = Process32FirstW(handle, &mut entry);
        while ok != 0 {
            ids.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            ok = Process32NextW(handle, &mut entry);
        }
        CloseHandle(handle);
    }
    ids
}

/// 从同一个只读句柄取得进程镜像和创建时间，不读取命令行、环境或内存。
fn image(pid: u32) -> Option<(String, u64)> {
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
            let (parent, created) = images.entry(ppid).or_insert_with(|| image(ppid)).as_ref()?;
            (*created <= birth && !parent.eq_ignore_ascii_case(r.path)).then(|| parent.clone())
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
