//! setpriv 降回桌面用户后才进入这里。只监管一个随包内核，管道断开时立即回收。
#[allow(dead_code)]
#[path = "../sockets.rs"]
mod sockets;

use std::{
    io::{self, BufRead, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

/// 只接受非特权用户和单独的 CAP_NET_ADMIN。降权失败时不读取任何配置。
fn authorized() -> bool {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return false;
    };
    let field = |key| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::trim)
    };
    field("Uid:").is_some_and(|ids| ids.split_whitespace().all(|id| id != "0"))
        && field("NoNewPrivs:") == Some("1")
        && ["CapEff:", "CapPrm:", "CapAmb:", "CapBnd:"]
            .iter()
            .all(|key| field(*key).and_then(|v| u64::from_str_radix(v, 16).ok()) == Some(1 << 12))
}

/// 监督器与子进程权限一致，按 PID 和套接字 inode 核实端口，不接受客户端指定的查询 PID。
fn monitor(child: &mut Child, config: &[u8]) -> io::Result<()> {
    child
        .stdin
        .take()
        .ok_or(io::ErrorKind::BrokenPipe)?
        .write_all(config)?;
    let mut output = io::stdout().lock();
    writeln!(output, "{}", child.id())?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if line.as_deref().ok() != Some("ports") || tx.send(()).is_err() {
                break;
            }
        }
    });
    while child.try_wait()?.is_none() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(()) => {
                if let Ok(ports) = sockets::listeners(child.id()) {
                    for addr in ports.tcp {
                        write!(output, "t{addr} ")?;
                    }
                    for addr in ports.udp {
                        write!(output, "u{addr} ")?;
                    }
                }
                writeln!(output)?;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
    }
    Ok(())
}

/// 两个参数由原生端固定为已封存的内核映像和独立工作目录。启动配置只通过匿名管道传输。
fn main() -> io::Result<()> {
    if !authorized() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let args: Vec<_> = std::env::args_os().collect();
    let [_, core, home] = args.as_slice() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    writeln!(io::stdout(), "ready")?;
    let mut config = String::new();
    if io::stdin().read_line(&mut config)? == 0 || !config.starts_with('{') {
        return Ok(());
    }
    let mut child = Command::new(core)
        .current_dir(home)
        .arg("-d")
        .arg(home)
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let result = monitor(&mut child, config.as_bytes());
    let _ = child.kill();
    child.wait()?;
    result
}
