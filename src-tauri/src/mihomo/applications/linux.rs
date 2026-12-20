//! Linux 仅用已登记的桌面项、进程映像和本地套接字确认宿主，绝不执行桌面项中的命令。
use super::*;
use std::net::{IpAddr, SocketAddr};

/// Linux 的桌面项与本机进程策略。
pub(super) struct Linux;

/// 只保留匹配和取图所需的桌面登记信息，不保存命令行。
#[derive(Default)]
pub(crate) struct Desktop {
    /// 桌面文件的稳定 ID，图标线程据此回查已安装项。
    pub id: String,
    pub name: String,
    /// 由 GIO 解析的可执行文件，绝对路径优先。
    pub exe: String,
    /// 系统主题名或本机图标文件。
    #[cfg(target_os = "linux")]
    pub icons: Vec<String>,
}

/// 通用启动器或解释器不能代表使用它的任一应用。
fn shared(exe: &str) -> bool {
    unix::interpreter(exe)
        || matches!(
            exe,
            "sh" | "bash"
                | "zsh"
                | "fish"
                | "dash"
                | "env"
                | "flatpak"
                | "snap"
                | "systemd"
                | "bwrap"
                | "xdg-open"
                | "wine"
                | "wine64"
                | "gio"
                | "gtk-launch"
                | "gjs"
        )
}

/// 路径匹配优先于命令名。重名登记项如果无法消歧，不能借用其中任意一个的身份。
fn desktop<'a>(apps: &'a [Desktop], exe: &str, path: &str) -> Option<&'a Desktop> {
    if exe.is_empty() || shared(exe) || shared(file("", path)) {
        return None;
    }
    let mut matched = None;
    let mut best = 0;
    for app in apps {
        let rank = if !path.is_empty() && app.exe == path {
            3
        } else if app.exe == exe {
            2
        } else if path.is_empty() && file("", &app.exe) == exe {
            1
        } else {
            continue;
        };
        if rank > best {
            best = rank;
            matched = Some(app)
        } else if rank == best {
            matched = None
        }
    }
    matched
}

/// 已知产品跨平台共用品牌键；未知产品按桌面文件 ID 归属，桌面翻译不影响历史分组。
fn registered(app: &Desktop) -> Owner {
    let key = app.id.trim_end_matches(".desktop");
    if let Some(b) = brand(&key.to_lowercase())
        .or_else(|| brand(&file("", &app.exe).to_lowercase()))
        .or_else(|| brand(&app.name.to_lowercase()))
    {
        branded(b)
    } else {
        opaque("desktop", &app.id, &app.name)
    }
}

/// 仅为可能被多个程序共用的助手查询父进程。
fn needs_host(exe: &str) -> bool {
    unix::interpreter(exe)
        || matches!(
            exe,
            "jcef_helper" | "cef_server" | "QtWebEngineProcess" | "chrome_crashpad_handler"
        )
}

/// 只有已核实的桌面应用才能接收共享运行时的流量。没有匹配时保留实际进程。
fn classify(
    apps: &[Desktop],
    exe: &str,
    path: &str,
    parent: Option<&str>,
) -> (Owner, Option<String>, Option<String>) {
    if let Some(app) = desktop(apps, exe, path) {
        return (registered(app), Some(app.id.clone()), None);
    }
    if needs_host(exe)
        && let Some(host) = parent
        && !matches!(
            file("", host),
            "gnome-terminal-server"
                | "konsole"
                | "xterm"
                | "kitty"
                | "alacritty"
                | "wezterm-gui"
                | "xfce4-terminal"
        )
        && let Some(app) = desktop(apps, file("", host), host)
    {
        return (registered(app), None, Some(app.id.clone()));
    }
    (unix::fallback(exe, path), None, None)
}

/// /proc/net 以主机字节序给出每个 32 位字，双栈套接字映射回对应的 IPv4 地址。
fn socket(line: &str) -> Option<(SocketAddr, u64)> {
    let mut fields = line.split_whitespace();
    let (hex, port) = fields.nth(1)?.split_once(':')?;
    let inode = fields.nth(7)?.parse().ok()?;
    if inode == 0 || !matches!(hex.len(), 8 | 32) || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, word) in hex.as_bytes().as_chunks::<8>().0.iter().enumerate() {
        let n = u32::from_str_radix(std::str::from_utf8(word).ok()?, 16).ok()?;
        bytes[i * 4..i * 4 + 4].copy_from_slice(&n.to_ne_bytes());
    }
    let ip = if hex.len() == 8 {
        IpAddr::from(<[u8; 4]>::try_from(&bytes[..4]).ok()?)
    } else {
        IpAddr::from(bytes).to_canonical()
    };
    Some((
        SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?),
        inode,
    ))
}

/// stat 第二列可能包含空格和右括号，按最后一个右括号定位父 PID 和启动时钟。
fn identity(stat: &str) -> Option<(u32, u64)> {
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    Some((fields.nth(1)?.parse().ok()?, fields.nth(17)?.parse().ok()?))
}

/// 先筛选目标端口和映像，再检查进程实际持有的 socket inode。共享描述符一律跳过。
#[cfg(target_os = "linux")]
fn scan(rows: &[(&Probe<'_>, unix::Endpoint)]) -> HashMap<String, String> {
    use std::{collections::HashSet, fs};
    let mut owners = HashMap::new();
    let paths: HashSet<_> = rows.iter().map(|(r, _)| r.path).collect();
    let ports: HashSet<_> = rows
        .iter()
        .map(|(_, (tcp, addr))| (*tcp, addr.port()))
        .collect();
    for file in ["tcp", "tcp6", "udp", "udp6"] {
        let tcp = file.starts_with("tcp");
        if !ports.iter().any(|(t, _)| *t == tcp) {
            continue;
        }
        let Ok(net) = fs::read_to_string(format!("/proc/net/{file}")) else {
            continue;
        };
        for (addr, inode) in net.lines().filter_map(socket) {
            if ports.contains(&(tcp, addr.port())) {
                owners
                    .entry((tcp, addr))
                    .and_modify(|v| {
                        if *v != Some(inode) {
                            *v = None
                        }
                    })
                    .or_insert(Some(inode));
            }
        }
    }
    let wanted: HashSet<_> = owners.values().flatten().copied().collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    let mut holders = HashMap::new();
    let Ok(procs) = fs::read_dir("/proc") else {
        return HashMap::new();
    };
    for entry in procs.flatten() {
        let root = entry.path();
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let Ok(exe) = fs::read_link(root.join("exe")) else {
            continue;
        };
        if !exe.to_str().is_some_and(|p| paths.contains(p)) {
            continue;
        }
        let Ok(fds) = fs::read_dir(root.join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            let Some(inode) = link.to_str().and_then(|s| {
                s.strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .parse::<u64>()
                    .ok()
            }) else {
                continue;
            };
            if wanted.contains(&inode) {
                holders
                    .entry(inode)
                    .and_modify(|v: &mut Option<std::path::PathBuf>| {
                        if v.as_ref() != Some(&root) {
                            *v = None
                        }
                    })
                    .or_insert(Some(root.clone()));
            }
        }
    }
    let boot = fs::read_to_string("/proc/stat").ok().and_then(|s| {
        s.lines()
            .find_map(|l| l.strip_prefix("btime ")?.parse::<i64>().ok())
    });
    // SAFETY: sysconf 查询系统时钟频率，无指针参数。
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as i64;
    let read = |root: &std::path::Path| identity(&fs::read_to_string(root.join("stat")).ok()?);
    rows.iter()
        .filter_map(|(r, key)| {
            let inode = unix::unique(&owners, *key)?;
            let child = holders.get(&inode)?.as_ref()?;
            let (pid, birth) = read(child)?;
            if pid <= 1 || fs::read_link(child.join("exe")).ok()?.to_str()? != r.path {
                return None;
            }
            if let (Some(boot), Ok(start)) = (boot, chrono::DateTime::parse_from_rfc3339(r.start))
                && ticks > 0
                && start.timestamp() < boot + birth as i64 / ticks
            {
                return None;
            }
            let parent = std::path::PathBuf::from(format!("/proc/{pid}"));
            let host = fs::read_link(parent.join("exe")).ok()?.to_str()?.to_owned();
            if read(&parent)?.1 > birth || read(child)? != (pid, birth) || host == r.path {
                return None;
            }
            Some((r.id.into(), host))
        })
        .collect()
}

impl Resolver for Linux {
    /// 一批连接共享同一个桌面清单快照，只有可共享的进程需要额外检查 /proc。
    fn resolve(&self, rows: &[Probe<'_>]) -> Vec<Owner> {
        #[cfg(target_os = "linux")]
        let apps = crate::platform::icons::catalog();
        #[cfg(not(target_os = "linux"))]
        let apps = Vec::new();
        #[cfg(target_os = "linux")]
        let hosts = unix::parents(rows, |r| needs_host(file(r.process, r.path)), scan);
        #[cfg(not(target_os = "linux"))]
        let hosts = HashMap::new();
        unix::batch(rows, &hosts, |exe, path, host| {
            classify(&apps, exe, path, host)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 共享解释器按核实过的宿主区分，桌面登记项重名时不按列表顺序选择。
    #[test]
    fn desktop_identity_and_host_are_unambiguous() {
        let apps = [
            ("one", "/opt/one/editor"),
            ("two", "/opt/two/editor"),
            ("terminal", "/usr/bin/konsole"),
            ("script", "/usr/bin/node"),
        ]
        .map(|(id, exe)| Desktop {
            id: format!("{id}.desktop"),
            name: "Editor".into(),
            exe: exe.into(),
            #[cfg(target_os = "linux")]
            icons: Vec::new(),
        });
        let owner = |host| classify(&apps, "node", "/usr/bin/node", Some(host));
        let one = owner("/opt/one/editor");
        assert_eq!(one.0, classify(&apps, "editor", "/opt/one/editor", None).0);
        assert_eq!(one.2.as_deref(), Some("one.desktop"));
        assert_ne!(one.0, owner("/opt/two/editor").0);
        assert_eq!(owner("/usr/bin/konsole").0.key, "brand:node");
        assert_eq!(owner("/tmp/editor").0.key, "brand:node");
        assert!(desktop(&apps, "editor", "").is_none());
        assert_ne!(
            unix::fallback("demo", "/opt/A/demo"),
            unix::fallback("demo", "/opt/a/demo")
        );
    }

    /// proc 表解析包括 IPv6、带右括号的进程名和不完整的记录。
    #[test]
    fn proc_evidence_requires_a_real_socket() {
        for (hex, addr) in [
            ("0100007F", "127.0.0.1:8080"),
            ("00000000000000000000000001000000", "[::1]:8080"),
        ] {
            let line = format!("0: {hex}:1F90 remote 01 q t r uid timeout 893 1");
            assert_eq!(socket(&line), Some((addr.parse().unwrap(), 893)));
        }
        assert!(socket("0: 00000000:0000 remote 01 q t r uid timeout 0").is_none());
        assert_eq!(
            identity(&format!("25 (tool ) name) S 19 {} 456 99", "0 ".repeat(17))),
            Some((19, 456))
        );
        assert!(identity("25 (gone)").is_none());
    }
}
