//! macOS 按最外层应用包归并内嵌助手。包外共享解释器需要端点和父进程两项证据。
use super::*;
use std::path::{Path, PathBuf};

/// macOS 的应用包、进程及图标来源策略。
pub(super) struct MacOs;

/// 嵌套 Helper.app、XPC 和 Framework 归属外层应用。普通同名目录不参与。
fn root(path: &str) -> Option<&str> {
    let (base, _) = path.split_once(".app/Contents/")?;
    ((path.starts_with('/') || Path::new(path).is_absolute())
        && !base.split('/').any(|p| p == ".."))
    .then(|| &path[..base.len() + 4])
}

/// Bundle ID 优先于本地化名称，未登记的 ID 只保存摘要。
fn bundle_owner(path: &Path) -> Option<Owner> {
    let info = path.join("Contents/Info.plist");
    let meta = info.metadata().ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    let data = plist::Value::from_file(info).ok()?;
    let fields = data.as_dictionary()?;
    let text = |key: &str| {
        fields
            .get(key)?
            .as_string()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let name = text("CFBundleDisplayName")
        .or_else(|| text("CFBundleName"))
        .unwrap_or(path.file_stem()?.to_str()?);
    let id = text("CFBundleIdentifier").unwrap_or("");
    let known = match id.to_ascii_lowercase().as_str() {
        "com.openai.chat" | "com.openai.codex" => Some("chatgpt"),
        "com.tencent.xinwechat" => Some("wechat"),
        "com.tencent.weworkmac" => Some("wecom"),
        "com.google.chrome" => Some("chrome"),
        "com.microsoft.vscode" => Some("code"),
        "com.apple.safari" => Some("safari"),
        "com.jetbrains.intellij" => Some("idea64"),
        "com.jetbrains.webstorm" => Some("webstorm64"),
        _ => None,
    };
    if let Some(b) = known
        .and_then(brand)
        .or_else(|| text("CFBundleExecutable").and_then(|v| brand(&v.to_lowercase())))
        .or_else(|| brand(&name.to_lowercase()))
    {
        return Some(branded(b));
    }
    Some(if id.is_empty() {
        opaque("install", path.to_str()?, name)
    } else {
        opaque("bundle", id, name)
    })
}

/// 包内进程直接采用包身份，外部工具只继承已核实的非终端应用。
fn classify(
    exe: &str,
    path: &str,
    host: Option<&str>,
    mut inspect: impl FnMut(&str) -> Option<Owner>,
) -> (Owner, Option<String>, Option<String>) {
    if let Some(app) = root(path)
        && let Some(owner) = inspect(app)
    {
        return (owner, Some(app.into()), None);
    }
    if unix::interpreter(exe)
        && let Some(app) = host.and_then(root)
        && !matches!(
            file("", app),
            "Terminal.app"
                | "iTerm.app"
                | "Warp.app"
                | "Alacritty.app"
                | "kitty.app"
                | "Ghostty.app"
        )
        && let Some(owner) = inspect(app)
    {
        return (owner, None, Some(app.into()));
    }
    (unix::fallback(exe, path), None, None)
}

/// lsof 字段输出按进程和描述符分组。只保留本机端点，忽略远端地址。
fn endpoints(text: &str) -> HashMap<unix::Endpoint, Option<u32>> {
    let mut result = HashMap::new();
    let (mut pid, mut protocol, mut v6) = (None, None, false);
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok();
            protocol = None;
        } else if line.starts_with('f') {
            protocol = None;
            v6 = false;
        } else if line == "tIPv6" {
            v6 = true;
        } else if line == "PTCP" || line == "PUDP" {
            protocol = Some(line == "PTCP");
        } else if let (Some(pid), Some(tcp), Some(addr)) = (pid, protocol, line.strip_prefix('n')) {
            let local = addr
                .split("->")
                .next()
                .unwrap_or_default()
                .replace('*', if v6 { "[::]" } else { "0.0.0.0" });
            if let Ok(addr) = local.parse() {
                result
                    .entry((tcp, addr))
                    .and_modify(|p| {
                        if *p != Some(pid) {
                            *p = None
                        }
                    })
                    .or_insert(Some(pid));
            }
        }
    }
    result
}

/// 从系统取得真实映像和启动时间，进程在两次读取间退出或被复用时放弃匹配。
#[cfg(target_os = "macos")]
fn process(pid: u32) -> Option<(String, u32, u64)> {
    let pid = i32::try_from(pid).ok()?;
    let info = || {
        let mut data = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: 系统仅写给定长度，完整写入后才读取结构。
        let n = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                data.as_mut_ptr().cast(),
                size,
            )
        };
        if n != size {
            return None;
        }
        // SAFETY: 返回长度已核实，proc_bsdinfo 仅含整数和固定大小的数组。
        let data = unsafe { data.assume_init() };
        Some((
            data.pbi_ppid,
            data.pbi_start_tvsec * 1_000_000 + data.pbi_start_tvusec,
        ))
    };
    let (ppid, birth) = info()?;
    let mut buffer = [0u8; 4096];
    // SAFETY: 传入实际可写的缓冲区大小，使用系统返回的有效字节数。
    let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if n <= 0 || info()? != (ppid, birth) {
        return None;
    }
    Some((
        std::str::from_utf8(buffer.get(..n as usize)?)
            .ok()?
            .trim_end_matches('\0')
            .into(),
        ppid,
        birth,
    ))
}

/// 每批只读取一次端点快照；权限不足时保留进程自身归属。
fn scan(rows: &[(&Probe<'_>, unix::Endpoint)]) -> HashMap<String, String> {
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", "-i", "-FpftPn"])
            .output()
        else {
            return HashMap::new();
        };
        let owners = endpoints(&String::from_utf8_lossy(&out.stdout));
        let mut images = HashMap::new();
        rows.iter()
            .filter_map(|(r, key)| {
                let pid = unix::unique(&owners, *key)?;
                let (path, parent, birth) =
                    images.entry(pid).or_insert_with(|| process(pid)).clone()?;
                if path != r.path
                    || parent <= 1
                    || chrono::DateTime::parse_from_rfc3339(r.start)
                        .is_ok_and(|t| t.timestamp_micros() < birth as i64)
                {
                    return None;
                }
                let (host, _, created) = images
                    .entry(parent)
                    .or_insert_with(|| process(parent))
                    .as_ref()?;
                (*created <= birth && host != r.path).then(|| (r.id.to_owned(), host.clone()))
            })
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = rows;
        HashMap::new()
    }
}

/// 同一个应用包的多个进程复用元数据，也短暂缓存无权限或已卸载的包。
type Packages = HashMap<PathBuf, (std::time::Instant, Option<Owner>)>;

impl Resolver for MacOs {
    /// 缓存活跃包，避免每个连接都读取同一份 Info.plist。
    fn resolve(&self, rows: &[Probe<'_>]) -> Vec<Owner> {
        use std::{
            sync::{LazyLock, Mutex},
            time::{Duration, Instant},
        };
        static PACKAGES: LazyLock<Mutex<Packages>> = LazyLock::new(Default::default);
        let hosts = unix::parents(
            rows,
            |r| root(r.path).is_none() && unix::interpreter(file(r.process, r.path)),
            scan,
        );
        let mut packages = PACKAGES.lock().unwrap_or_else(|e| e.into_inner());
        packages.retain(|_, (then, _)| then.elapsed() < Duration::from_secs(60));
        unix::batch(rows, &hosts, |exe, path, host| {
            classify(exe, path, host, |app| {
                let p = Path::new(app);
                packages
                    .entry(p.to_owned())
                    .or_insert_with(|| (Instant::now(), bundle_owner(p)))
                    .1
                    .clone()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 用临时二进制 plist 验证嵌套助手和包外解释器都采用主包的身份及图标。
    #[test]
    fn nested_and_external_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("Localized.app");
        std::fs::create_dir_all(package.join("Contents")).unwrap();
        let fields = HashMap::from([
            ("CFBundleIdentifier", "com.openai.chat"),
            ("CFBundleName", "本地化名称"),
        ]);
        plist::to_file_binary(package.join("Contents/Info.plist"), &fields).unwrap();
        let app = package.to_str().unwrap();
        let path = format!("{app}/Contents/Frameworks/Child.app/Contents/MacOS/Child");
        let inspect = |p: &str| bundle_owner(Path::new(p));
        let (owner, icon, _) = classify("Child", &path, None, inspect);
        assert_eq!(owner.key, "brand:chatgpt");
        assert_eq!(icon.as_deref(), Some(app));
        assert_eq!(
            classify("node", "/usr/bin/node", Some(&path), inspect),
            (owner, None, Some(app.into()))
        );
        assert_eq!(
            classify(
                "node",
                "/usr/bin/node",
                Some("/Applications/Terminal.app/Contents/MacOS/Terminal"),
                |_| panic!()
            )
            .0
            .key,
            "brand:node"
        );
        assert!(root("/tmp/Test.app.backup/Contents/node").is_none());
    }

    /// 端口复用、通配 UDP 与精确绑定冲突时，不能把流量分给任一候选进程。
    #[test]
    fn ambiguous_socket_never_selects_a_host() {
        let map = endpoints(
            "p7\nf2\ntIPv4\nPTCP\nn127.0.0.1:8000->127.0.0.1:7890\nf3\ntIPv4\nPUDP\nn*:9000\np8\nf1\ntIPv4\nPUDP\nn127.0.0.1:9000",
        );
        assert_eq!(
            unix::unique(&map, (true, "127.0.0.1:8000".parse().unwrap())),
            Some(7)
        );
        assert_eq!(
            unix::unique(&map, (false, "127.0.0.1:9000".parse().unwrap())),
            None
        );
        assert_eq!(
            unix::unique(&map, (false, "127.0.0.2:9000".parse().unwrap())),
            Some(7)
        );
    }
}
