//! Windows SCM 派发入口。服务启动时仅创建本机命名管道，停止时等待会话回收内核。
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::System::JobObjects::*;

static STOP: AtomicBool = AtomicBool::new(false);

pub(super) fn stopping() -> bool {
    STOP.load(Ordering::Acquire)
}

/// ServiceMain 回调由 Windows 创建的线程调用，分派表在主线程内保持存活。
pub(super) fn dispatch() -> Result<()> {
    let mut name = wide(NAME);
    let entries = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: 最后一项是空哨兵。
    if unsafe { StartServiceCtrlDispatcherW(entries.as_ptr()) } == 0 {
        return Err(FAILED.into());
    }
    Ok(())
}

unsafe extern "system" fn control(
    code: u32,
    _: u32,
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => STOP.store(true, Ordering::Release),
        SERVICE_CONTROL_INTERROGATE => (),
        _ => return ERROR_CALL_NOT_IMPLEMENTED,
    }
    NO_ERROR
}

/// 耗时的连接关闭和网卡清理不在 SCM 回调中执行。
fn report(handle: SERVICE_STATUS_HANDLE, state: u32, error: u32) {
    let pending = matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING);
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: error,
        dwCheckPoint: u32::from(pending),
        dwWaitHint: if pending { 60_000 } else { 0 },
        ..Default::default()
    };
    // SAFETY: 状态句柄来自当前服务，结构体在同步调用时有效。
    unsafe {
        SetServiceStatus(handle, &status);
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    // SAFETY: 无需回调上下文，停止信号通过进程内原子量传递。
    let handle =
        unsafe { RegisterServiceCtrlHandlerExW(wide(NAME).as_ptr(), Some(control), null()) };
    if handle.is_null() {
        return;
    }
    report(handle, SERVICE_START_PENDING, 0);
    let result = run(handle);
    report(
        handle,
        SERVICE_STOPPED,
        if result.is_ok() {
            0
        } else {
            ERROR_SERVICE_SPECIFIC_ERROR
        },
    );
}

/// 允许旧实例继续工作，同时校验下一份订阅。只有客户端提交生效后才打开 TUN。
fn run(handle: SERVICE_STATUS_HANDLE) -> Result<()> {
    let mut listener = pipe::listener(true)?;
    let mut sessions: Vec<thread::JoinHandle<()>> = Vec::new();
    report(handle, SERVICE_RUNNING, 0);
    let result = (|| -> Result<()> {
        while !stopping() {
            sessions.retain(|t| !t.is_finished());
            if sessions.len() < 5 && pipe::accept(&listener)? {
                let client = std::mem::replace(&mut listener, pipe::listener(false)?);
                sessions.push(thread::spawn(move || {
                    let _ = pipe::serve(client);
                }));
            } else {
                thread::sleep(Duration::from_millis(45));
            }
        }
        Ok(())
    })();
    STOP.store(true, Ordering::Release);
    report(handle, SERVICE_STOP_PENDING, 0);
    drop(listener);
    for worker in sessions {
        let _ = worker.join();
    }
    result
}

/// 服务异常崩溃时由 Windows 关闭其内核子进程。作业只包含本服务创建的单个子进程。
pub(crate) fn guard(child: &std::process::Child) -> Result<OwnedHandle> {
    // SAFETY: 仅将有效的自有子进程加入新建的匿名作业，作业随 OwnedHandle 自动关闭。
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(FAILED.into());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err(FAILED.into());
        }
        Ok(job)
    }
}
