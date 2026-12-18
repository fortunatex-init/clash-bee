//! 通过 SCM 管理唯一的 Clash Bee 服务，路径与原账户不匹配时拒绝操作。
use super::*;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT};

const EXE: &str = "ClashBeeService.exe";
const CORE: &str = "mihomo.exe";

/// 管理器及服务句柄都使用 CloseServiceHandle。
struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: 只封装 SCM 返回的有效句柄。
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}

fn manager(install: bool) -> Result<Sc> {
    let access = if install {
        SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE
    } else {
        SC_MANAGER_CONNECT
    };
    // SAFETY: 仅访问本机的默认 SCM 数据库。
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() {
        Err(ACCESS.into())
    } else {
        Ok(Sc(h))
    }
}

fn open(scm: &Sc, access: u32) -> Result<Option<Sc>> {
    // SAFETY: 服务名为编译期常量，句柄由调用方持有。
    unsafe {
        let h = OpenServiceW(scm.0, wide(NAME).as_ptr(), access);
        if !h.is_null() {
            Ok(Some(Sc(h)))
        } else if GetLastError() == ERROR_SERVICE_DOES_NOT_EXIST {
            Ok(None)
        } else {
            Err(ACCESS.into())
        }
    }
}

/// 连接管道前要核对服务的真实进程 ID。
fn query(service: &Sc) -> Result<SERVICE_STATUS_PROCESS> {
    let mut info = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    // SAFETY: 缓冲区大小与查询类型一致。
    if unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&raw mut info).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(ACCESS.into());
    }
    Ok(info)
}

pub(super) fn pid() -> Result<Option<u32>> {
    let Some(service) = open(&manager(false)?, SERVICE_QUERY_STATUS)? else {
        return Ok(None);
    };
    let info = query(&service)?;
    Ok(
        (info.dwCurrentState == SERVICE_RUNNING && info.dwProcessId != 0)
            .then_some(info.dwProcessId),
    )
}

/// 三个受保护文件任一变化就重新验证。兼容性与桌面程序的文件摘要无关。
fn current() -> Result<bool> {
    use std::{sync::Mutex, time::SystemTime};
    type Stamp = (SystemTime, u64);
    static LAST: Mutex<Option<([Stamp; 3], bool)>> = Mutex::new(None);
    let root = directory()?;
    let paths = [
        root.join(EXE),
        root.join(CORE),
        root.join(identity::SIGNATURES),
    ];
    let mut stamps = [(SystemTime::UNIX_EPOCH, 0); 3];
    for (stamp, path) in stamps.iter_mut().zip(&paths) {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Ok(false);
        };
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(false);
        }
        *stamp = (meta.modified().map_err(|_| ACCESS)?, meta.len());
    }
    let mut cache = LAST.lock().map_err(|_| ACCESS)?;
    if let Some((known, same)) = *cache
        && known == stamps
    {
        return Ok(same);
    }
    let same = identity::service(&paths[0], &paths[1], &paths[2]).is_ok();
    *cache = Some((stamps, same));
    Ok(same)
}

pub(super) fn ready() -> Result<bool> {
    Ok(pid()?.is_some() && current()?)
}

pub(super) fn status() -> Result<Value> {
    let service = open(&manager(false)?, SERVICE_QUERY_STATUS)?;
    let running = service
        .as_ref()
        .map(query)
        .transpose()?
        .is_some_and(|s| s.dwCurrentState == SERVICE_RUNNING);
    Ok(
        json!({"supported":true,"installed":service.is_some(),"running":running,"update":service.is_some() && !current()?}),
    )
}

/// 安装路径不可由订阅、前端或普通用户设置。
fn command(root: &Path, owner: &str) -> String {
    format!("\"{}\" --bee-service {owner}", root.join(EXE).display())
}

/// 在停止、覆盖或删除前核验已注册的完整命令，避免碰到同名的其他服务。
fn check_image(service: &Sc, expected: &str) -> Result<()> {
    let mut buf = vec![0usize; 8192 / size_of::<usize>()];
    let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let mut needed = 0;
    // SAFETY: SCM 查询缓冲区保证了指针对齐，二进制路径在缓冲区存活时读取。
    unsafe {
        if QueryServiceConfigW(service.0, cfg, 8192, &mut needed) == 0 {
            return Err(ACCESS.into());
        }
        let ptr = (*cfg).lpBinaryPathName;
        if ptr.is_null()
            || std::slice::from_raw_parts(ptr, lstrlenW(ptr) as usize)
                != expected.encode_utf16().collect::<Vec<_>>()
        {
            return Err(CONFLICT.into());
        }
    }
    Ok(())
}

fn wait(service: &Sc, expected: u32) -> Result<()> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        let state = query(service)?.dwCurrentState;
        if state == expected {
            return Ok(());
        }
        if expected == SERVICE_RUNNING && state == SERVICE_STOPPED {
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }
    Err(FAILED.into())
}

fn stop(service: &Sc) -> Result<()> {
    let status = query(service)?;
    if status.dwCurrentState == SERVICE_STOPPED {
        return Ok(());
    }
    // SCM 的停止通知先于进程完全退出，替换程序文件前还要等待映像解锁。
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    let process = if status.dwProcessId != 0 {
        // SAFETY: 仅申请同步权限，句柄由本方法自动关闭。
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, status.dwProcessId);
            if handle.is_null() {
                None
            } else {
                Some(OwnedHandle::from_raw_handle(handle))
            }
        }
    } else {
        None
    };
    if status.dwCurrentState != SERVICE_STOP_PENDING {
        let mut result = SERVICE_STATUS::default();
        // SAFETY: 调用者已核对服务路径，输出参数为本地结构体。
        if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut result) } == 0 {
            return Err(FAILED.into());
        }
    }
    wait(service, SERVICE_STOPPED)?;
    // SAFETY: 同一进程的同步句柄在等待期间保持有效。
    if let Some(process) = process
        && unsafe { WaitForSingleObject(process.as_raw_handle(), 5000) } != WAIT_OBJECT_0
    {
        return Err(FAILED.into());
    }
    Ok(())
}

fn start(service: &Sc) -> Result<()> {
    // SAFETY: 不向服务注入其他参数。
    if unsafe { StartServiceW(service.0, 0, null()) } == 0 {
        return Err(FAILED.into());
    }
    wait(service, SERVICE_RUNNING)
}

fn register(scm: &Sc, image: &str) -> Result<Sc> {
    // SAFETY: 创建独立服务，开机只启动管道监听，应用未连接时不运行内核。
    let h = unsafe {
        CreateServiceW(
            scm.0,
            wide(NAME).as_ptr(),
            wide(DISPLAY).as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            wide(image).as_ptr(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
        )
    };
    if h.is_null() {
        Err(FAILED.into())
    } else {
        Ok(Sc(h))
    }
}

/// 新目录不从用户目录继承 ACL。普通用户只读服务文件，运行目录仅 SYSTEM 和管理员可用。
fn create(path: &Path, access: &str) -> Result<()> {
    let descriptor = pipe::Descriptor::new(access)?;
    let security = descriptor.attributes();
    // SAFETY: 描述符与路径在同步创建期间有效。
    if unsafe { CreateDirectoryW(wide(path).as_ptr(), &security) } == 0 {
        return Err(CONFLICT.into());
    }
    Ok(())
}

fn checked(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|_| CONFLICT)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(CONFLICT.into());
    }
    Ok(())
}

/// 使用目标目录 ACL 创建新文件，只在核验摘要后替换，避免复制用户目录的写权限。
fn stage(root: &Path, source: &Path) -> Result<tempfile::NamedTempFile> {
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|_| FAILED)?;
    let mut input = fs::File::open(source).map_err(|_| FAILED)?;
    std::io::copy(&mut input, tmp.as_file_mut()).map_err(|_| FAILED)?;
    tmp.as_file().sync_all().map_err(|_| FAILED)?;
    Ok(tmp)
}

/// 只清理本服务拥有的固定文件。对未识别目录内容不做递归删除。
fn clean(root: &Path) {
    for name in [EXE, CORE, identity::SIGNATURES] {
        let _ = fs::remove_file(root.join(name));
    }
    // 卸载时只处理受保护目录中已识别的订阅缓存，避免旧数据阻塞下次安装。
    let home = root.join("runtime");
    let profiles = home.join("mihomo");
    if checked(&home).is_ok()
        && checked(&profiles).is_ok()
        && let Ok(entries) = fs::read_dir(&profiles)
    {
        for entry in entries.flatten() {
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
            {
                crate::mihomo::storage::forget(&home, id);
            }
        }
        let _ = fs::remove_dir(profiles);
    }
    let _ = fs::remove_dir(home);
    let _ = fs::remove_dir(root);
}

/// 操作由 UAC 确认后执行，升级失败时恢复原有服务、内核、签名和运行状态。
pub(super) fn admin(action: Action, owner: &str) -> Result<()> {
    allow_network_change()?;
    super::super::check_admin()?;
    let root = directory()?;
    let image = command(&root, owner);
    let scm = manager(action == Action::Install)?;
    let existing = open(&scm, SERVICE_ALL_ACCESS)?;
    if let Some(service) = &existing {
        check_image(service, &image)?;
        checked(&root)?;
        checked(&root.join("runtime"))?;
    }
    if action != Action::Install {
        let service = existing.as_ref().ok_or(ACCESS)?;
        stop(service)?;
        if action == Action::Restart {
            return start(service);
        }
        // SAFETY: 只删除刚刚校验并已停止的同一 SCM 对象。
        if unsafe { DeleteService(service.0) } == 0 {
            return Err(FAILED.into());
        }
        clean(&root);
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|_| FAILED)?
        .with_file_name(EXE);
    let signature_path = root.join(identity::SIGNATURES);
    let core = crate::mihomo::binary()?;
    let fresh = existing.is_none();
    if fresh {
        create(
            &root,
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)",
        )?;
    }
    let result = (|| -> Result<()> {
        if fresh {
            create(&root.join("runtime"), "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")?;
        }
        let host = stage(&root, &exe)?;
        let engine = stage(&root, &core)?;
        let signatures = stage(&root, &exe.with_file_name(identity::SIGNATURES))?;
        // 校验受保护的临时副本，任何检查失败都不停止现有服务。
        identity::service(host.path(), engine.path(), signatures.path())?;
        let mut backup = None;
        let mut was_running = false;
        if let Some(service) = &existing {
            was_running = query(service)?.dwCurrentState == SERVICE_RUNNING;
            backup = Some((
                stage(&root, &root.join(EXE))?,
                stage(&root, &root.join(CORE))?,
                signature_path
                    .try_exists()
                    .map_err(|_| FAILED)?
                    .then(|| stage(&root, &signature_path))
                    .transpose()?,
            ));
            stop(service)?;
        }
        let install = (|| -> Result<()> {
            engine.persist(root.join(CORE)).map_err(|_| FAILED)?;
            host.persist(root.join(EXE)).map_err(|_| FAILED)?;
            signatures.persist(&signature_path).map_err(|_| FAILED)?;
            if let Some(service) = &existing {
                return start(service);
            }
            let service = register(&scm, &image)?;
            if let Err(error) = start(&service) {
                let _ = stop(&service);
                // SAFETY: 只撤回本次新建的服务。
                unsafe {
                    DeleteService(service.0);
                }
                return Err(error);
            }
            Ok(())
        })();
        if install.is_err()
            && let (Some((app, engine, signatures)), Some(service)) = (backup, &existing)
        {
            let _ = stop(service);
            engine.persist(root.join(CORE)).map_err(|_| FAILED)?;
            app.persist(root.join(EXE)).map_err(|_| FAILED)?;
            if let Some(signatures) = signatures {
                signatures.persist(&signature_path).map_err(|_| FAILED)?;
            } else if signature_path.try_exists().map_err(|_| FAILED)? {
                // 旧版服务没有签名文件，升级回滚时移除本次新增的文件。
                fs::remove_file(&signature_path).map_err(|_| FAILED)?;
            }
            if was_running {
                start(service)?;
            }
        }
        install
    })();
    if fresh && result.is_err() {
        clean(&root);
    }
    result
}

/// 先在普通权限下校验安装源，缺件或签名错误时不弹出无效的 UAC 提示。
pub(super) fn check_package() -> Result<()> {
    let exe = std::env::current_exe().map_err(|_| ACCESS)?;
    identity::client_signature()?;
    identity::service(
        &exe.with_file_name(EXE),
        &exe.with_file_name(CORE),
        &exe.with_file_name(identity::SIGNATURES),
    )
}
