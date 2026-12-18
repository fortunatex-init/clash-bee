//! 两个 Unix 平台的批处理与短期端点缓存。宿主的查找方式和应用优先级由各自策略决定。
use super::*;
use std::{
    net::SocketAddr,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// 只用本机协议与源地址匹配，不能按目标主机推测归属。
pub(super) type Endpoint = (bool, SocketAddr);

/// 只有一个进程持有该端点时才能使用。UDP 还需检查同端口通配绑定。
pub(super) fn unique<T: Eq + Copy>(map: &HashMap<Endpoint, Option<T>>, key: Endpoint) -> Option<T> {
    let (tcp, addr) = key;
    let exact = map.get(&key);
    let ip = if addr.is_ipv4() {
        std::net::Ipv4Addr::UNSPECIFIED.into()
    } else {
        std::net::Ipv6Addr::UNSPECIFIED.into()
    };
    let any = if tcp {
        None
    } else {
        map.get(&(false, SocketAddr::new(ip, addr.port())))
    };
    match (exact, any) {
        (Some(a), Some(b)) if a != b => None,
        _ => exact.or(any).copied().flatten(),
    }
}

/// 连接在端点复用后仍可能短暂留在快照中，不能用新进程解释旧连接。
struct Cached {
    path: String,
    start: String,
    endpoint: Endpoint,
    host: Option<String>,
    checked: Instant,
    seen: Instant,
}

/// 按连接缓存，避免每秒重复扫描进程表。失败短暂退避，不缓存跨连接的归属。
pub(super) fn parents<'a>(
    rows: &[Probe<'a>],
    needed: impl Fn(&Probe<'_>) -> bool,
    scan: impl FnOnce(&[(&Probe<'_>, Endpoint)]) -> HashMap<String, String>,
) -> HashMap<&'a str, String> {
    static CACHE: LazyLock<Mutex<HashMap<String, Cached>>> = LazyLock::new(Default::default);
    let mut hosts = HashMap::new();
    let Ok(mut cache) = CACHE.lock() else {
        return hosts;
    };
    cache.retain(|_, v| v.seen.elapsed() < Duration::from_secs(10));
    let mut pending = Vec::new();
    for row in rows {
        if row.id.is_empty() || !row.path.starts_with('/') || !needed(row) {
            continue;
        }
        let Some(endpoint) = row.endpoint() else {
            continue;
        };
        if let Some(hit) = cache.get_mut(row.id)
            && hit.path == row.path
            && hit.start == row.start
            && hit.endpoint == endpoint
            && (hit.host.is_some() || hit.checked.elapsed() < Duration::from_secs(3))
        {
            hit.seen = Instant::now();
            if let Some(host) = &hit.host {
                hosts.insert(row.id, host.clone());
            }
        } else {
            pending.push((row, endpoint));
        }
    }
    if !pending.is_empty() {
        // 避免枚举系统进程期间阻塞另一条采样路径命中已有缓存。
        drop(cache);
        let mut found = scan(&pending);
        let Ok(mut cache) = CACHE.lock() else {
            return hosts;
        };
        let now = Instant::now();
        for (row, endpoint) in pending {
            let host = found.remove(row.id);
            if let Some(path) = &host {
                hosts.insert(row.id, path.clone());
            }
            cache.insert(
                row.id.into(),
                Cached {
                    path: row.path.into(),
                    start: row.start.into(),
                    endpoint,
                    host,
                    checked: now,
                    seen: now,
                },
            );
        }
    }
    hosts
}

/// 相同进程、路径和已核实宿主每批只识别一次。图标候选仅由系统策略给出。
pub(super) fn batch(
    rows: &[Probe<'_>],
    hosts: &HashMap<&str, String>,
    mut classify: impl FnMut(&str, &str, Option<&str>) -> (Owner, Option<String>, Option<String>),
) -> Vec<Owner> {
    let mut groups = HashMap::new();
    rows.iter()
        .map(|r| {
            let exe = file(r.process, r.path);
            let host = hosts.get(r.id).map(String::as_str);
            groups
                .entry((exe, r.path, host))
                .or_insert_with(|| {
                    let (owner, direct, parent) = classify(exe, r.path, host);
                    if !owner.key.is_empty() {
                        icons::observe(&owner, direct, parent);
                    }
                    owner
                })
                .clone()
        })
        .collect()
}

/// 没有系统登记信息时匹配完整进程名。Unix 路径大小写敏感，不能将两个安装混为一组。
pub(super) fn fallback(exe: &str, path: &str) -> Owner {
    let name = stem(exe);
    let key = name.to_lowercase();
    if let Some(b) = brand(&key).or_else(|| brands::standalone(&key, "")) {
        return branded(b);
    }
    if !path.is_empty() {
        opaque("exe", path, name)
    } else if !name.is_empty() {
        opaque("process", name, name)
    } else {
        Owner::default()
    }
}

/// 共享解释器可能携带次版本号，不能把 python 工具链中的普通程序都当解释器。
pub(super) fn interpreter(exe: &str) -> bool {
    runtime(exe)
        || exe
            .strip_prefix("python3.")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}
