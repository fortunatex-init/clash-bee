//! Linux TUN 只在本次转发期间授权。只读 AppImage 无需安装服务或永久修改文件能力。
use super::super::{allow_network_change, interface, sockets::Listeners};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Mutex,
};

const FAILED: &str = "Linux TUN 授权失败，请检查 setpriv、桌面认证代理或免密 sudo 权限";
const BLOCKED: &str = "当前 Linux 环境限制了 CAP_NET_ADMIN，无法授权 TUN";

/// 把监管程序和已校验的内核固定为不可写映像，认证期间替换磁盘路径不能改变将要执行的程序。
fn sealed(bytes: &[u8]) -> io::Result<File> {
    // SAFETY: 名称以 NUL 结尾，成功时新描述符的所有权只交给一个 File。
    let fd = unsafe {
        libc::memfd_create(
            c"clash-bee-tun".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(bytes)?;
    let flags = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    // SAFETY: fd 在 file 存活期间有效，参数是内核定义的封存标志。
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// 系统授权工具会关闭额外描述符，降回原用户后通过父进程定位封存文件。
fn image(file: &File) -> PathBuf {
    format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd()).into()
}

/// 已授权的运行环境直接启动。边界集合只能说明授权上限，不能作为实际能力。
fn needs_auth(status: &str) -> Result<bool, String> {
    let field = |key| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::trim)
    };
    // 普通用户的有效能力未必能跨 exec 保留，只有环境能力可以传给无文件能力的子进程。
    if interface::has_net_admin(status) == Some(true)
        && (field("Uid:").and_then(|ids| ids.split_whitespace().nth(1)) == Some("0")
            || field("CapAmb:")
                .and_then(|v| u64::from_str_radix(v, 16).ok())
                .is_some_and(|mask| mask & (1 << 12) != 0))
    {
        return Ok(false);
    }
    if field("NoNewPrivs:") == Some("1")
        || field("CapBnd:")
            .and_then(|v| u64::from_str_radix(v, 16).ok())
            .is_some_and(|mask| mask & (1 << 12) == 0)
    {
        return Err(BLOCKED.into());
    }
    Ok(true)
}

/// 权限仅用于运行系统 setpriv。认证被拒或取消时绝不改走另一种授权方式。
fn command(polkit: bool, uid: u32, gid: u32) -> Command {
    let mut cmd = if polkit {
        let mut cmd = Command::new("/usr/bin/pkexec");
        cmd.arg("--disable-internal-agent");
        cmd
    } else {
        let mut cmd = Command::new("/usr/bin/sudo");
        // 不交互，也不借用用户刚在终端输入密码获得的缓存授权。
        cmd.args(["-n", "-k", "--"]);
        cmd
    };
    cmd.args(["/usr/bin/setpriv", "--no-new-privs", "--init-groups"])
        .arg(format!("--reuid={uid}"))
        .arg(format!("--regid={gid}"))
        .args([
            "--bounding-set=-all,+net_admin",
            "--inh-caps=-all,+net_admin",
            "--ambient-caps=-all,+net_admin",
            "--reset-env",
            "--",
        ]);
    cmd
}

/// 管道仅承载一次启动和只读监听查询。进程退出前保留封存文件，以供内核打开自身。
pub(crate) struct Session {
    /// 仅在监管进程确认已启动内核后才有可用的 PID。
    pub(crate) pid: u32,
    channel: Mutex<(ChildStdin, BufReader<ChildStdout>)>,
    _core: File,
}

/// 在原实例仍可转发时完成认证；等旧数据库释放后才向监管进程交付启动配置。
pub(crate) fn authorize(binary: &Path, home: &Path) -> Result<Option<(Child, Session)>, String> {
    allow_network_change()?;
    if !needs_auth(&fs::read_to_string("/proc/self/status").map_err(|_| FAILED)?)? {
        return Ok(None);
    }
    let bytes = fs::read(binary).map_err(|_| FAILED)?;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        use std::fmt::Write as _;
        let _ = write!(digest, "{byte:02x}");
    }
    if digest != env!("MIHOMO_HASH") {
        return Err("内置内核校验失败，请重新安装客户端".into());
    }
    let core = sealed(&bytes).map_err(|_| FAILED)?;
    let guard =
        sealed(include_bytes!(concat!(env!("OUT_DIR"), "/tun-guard"))).map_err(|_| FAILED)?;
    let polkit = Path::new("/usr/bin/pkexec").is_file();
    // SAFETY: getuid/getgid 不接受指针，只读取本进程的真实用户身份。
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut child = command(polkit, uid, gid)
        .current_dir("/")
        .arg(image(&guard))
        .arg(image(&core))
        .arg(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let mut output = BufReader::new(child.stdout.take().ok_or(FAILED)?);
    let mut line = String::new();
    if output.read_line(&mut line).is_err() || line.trim() != "ready" {
        drop(child.stdin.take());
        if child.wait().ok().and_then(|s| s.code()) == Some(126) && polkit {
            return Err("已取消开启 TUN".into());
        }
        return Err(FAILED.into());
    }
    let input = child.stdin.take().ok_or(FAILED)?;
    Ok(Some((
        child,
        Session {
            pid: 0,
            channel: Mutex::new((input, output)),
            _core: core,
        },
    )))
}

impl Session {
    /// 诊断可能短暂持有共享句柄，主动结束命令循环，无需等待最后一个读者释放。
    pub(crate) fn close(&self) {
        if let Ok(mut channel) = self.channel.lock() {
            let _ = writeln!(channel.0, "close");
        }
    }

    /// 只提交空载控制配置，密钥不进入命令行，返回值是实际内核而非 sudo 的 PID。
    pub(crate) fn start(&mut self, config: &serde_json::Value) -> Result<(), String> {
        let (input, output) = self.channel.get_mut().map_err(|_| FAILED)?;
        writeln!(input, "{config}").map_err(|_| FAILED)?;
        let mut line = String::new();
        output.read_line(&mut line).map_err(|_| FAILED)?;
        self.pid = line
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|id| *id > 1)
            .ok_or(FAILED)?;
        Ok(())
    }

    /// 管理端不能读取更高能力子进程的 fd，只接受监管进程返回的实际监听表。
    pub(crate) fn listeners(&self) -> io::Result<Listeners> {
        let mut channel = self.channel.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        writeln!(channel.0, "ports")?;
        let mut line = String::new();
        if channel.1.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut result = Listeners::default();
        for field in line.split_whitespace() {
            let (kind, addr) = field
                .split_at_checked(1)
                .ok_or(io::ErrorKind::InvalidData)?;
            let set = match kind {
                "t" => &mut result.tcp,
                "u" => &mut result.udp,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            };
            set.insert(addr.parse().map_err(|_| io::ErrorKind::InvalidData)?);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 云电脑允许申请能力但当前进程没有，禁止新增权限的容器则不弹窗。
    #[test]
    fn permission_boundaries() {
        assert_eq!(
            needs_auth("CapEff: 0\nCapBnd: 000001ffffffffff\nNoNewPrivs: 0"),
            Ok(true)
        );
        assert_eq!(needs_auth("CapEff: 1000\nCapAmb: 1000"), Ok(false));
        assert!(needs_auth("CapEff: 0\nCapBnd: fff").is_err());
        assert!(needs_auth("CapEff: 0\nNoNewPrivs: 1").is_err());
        assert!(authorize(Path::new("/missing"), Path::new("/")).is_err());
    }

    /// 只检查命令，不执行任何授权操作。两条路径都要还原原用户并限制能力。
    #[test]
    fn launch_is_scoped() {
        for polkit in [true, false] {
            let cmd = command(polkit, 1000, 1001);
            let args = cmd
                .get_args()
                .map(|a| a.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(args.contains(&"-k"), !polkit);
            assert_eq!(
                cmd.get_program(),
                if polkit {
                    "/usr/bin/pkexec"
                } else {
                    "/usr/bin/sudo"
                }
            );
            assert_eq!(
                args[0],
                if polkit {
                    "--disable-internal-agent"
                } else {
                    "-n"
                }
            );
            for arg in [
                "/usr/bin/setpriv",
                "--reuid=1000",
                "--regid=1001",
                "--no-new-privs",
                "--bounding-set=-all,+net_admin",
                "--inh-caps=-all,+net_admin",
                "--ambient-caps=-all,+net_admin",
            ] {
                assert!(args.contains(&arg));
            }
        }
    }

    /// 封存文件只允许读取，等候授权时不能原地替换映像。
    #[test]
    fn image_is_immutable() {
        let mut file = sealed(b"test").unwrap();
        assert!(file.write_all(b"changed").is_err());
        assert_eq!(fs::read(image(&file)).unwrap(), b"test");
    }
}
