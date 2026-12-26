//! 本地字节管道。仅允许安装账户读写数据，不授予创建管道实例或访问远程端点的权限。
use super::*;
use crate::mihomo::proxy::service_session::{Request, Session};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    sync::Mutex,
};
use windows_sys::Win32::{Storage::FileSystem::*, System::Pipes::*};

const PIPE: &str = concat!(r"\\.\pipe\ClashBee.Tun.v", env!("BEE_PROTOCOL"));
const ACCESS_MASK: u32 = 0x0012019B;
const LIMIT: usize = 32 * 1024 * 1024;

/// 描述符的内存必须覆盖创建管道或目录的整个调用。
pub(super) struct Descriptor(PSECURITY_DESCRIPTOR);
impl Descriptor {
    pub(super) fn new(sddl: &str) -> Result<Self> {
        let mut raw = null_mut();
        // SAFETY: API 为描述符分配内存，析构统一释放。
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(sddl).as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                null_mut(),
            )
        } == 0
        {
            return Err(ACCESS.into());
        }
        Ok(Self(raw))
    }
    pub(super) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: 仅释放一次由 ConvertStringSecurityDescriptor... 返回的指针。
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// 服务端必须使用独占的第一实例，客户端还会核对实际服务进程。
pub(super) fn listener(first: bool) -> Result<File> {
    listen_at(PIPE, OWNER.get().ok_or(ACCESS)?, first)
}

/// 测试使用随机管道名，任何情况下都不能连接已安装服务。
fn listen_at(path: &str, owner: &str, first: bool) -> Result<File> {
    let acl = Descriptor::new(&format!("D:P(A;;GA;;;SY)(A;;0x{ACCESS_MASK:x};;;{owner})"))?;
    let flags = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    // SAFETY: 采用同步、非阻塞字节管道，成功后将唯一句柄交给 File 管理。
    unsafe {
        let handle = CreateNamedPipeW(
            wide(path).as_ptr(),
            flags,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            8,
            65536,
            65536,
            0,
            &acl.attributes(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(ACCESS.into());
        }
        Ok(File::from_raw_handle(handle))
    }
}

/// 连接等待和服务停止共用非阻塞循环，空闲时不会创建任何内核或网卡。
pub(super) fn accept(file: &File) -> Result<bool> {
    // SAFETY: 句柄由调用者持有，非重叠模式使用空 OVERLAPPED。
    unsafe {
        if ConnectNamedPipe(file.as_raw_handle(), null_mut()) != 0 {
            return Ok(true);
        }
        match GetLastError() {
            ERROR_PIPE_CONNECTED => Ok(true),
            ERROR_PIPE_LISTENING => Ok(false),
            ERROR_NO_DATA => {
                DisconnectNamedPipe(file.as_raw_handle());
                Ok(false)
            }
            _ => Err(UNAVAILABLE.into()),
        }
    }
}

/// 只按 Windows 提供的管道对端 PID 定位实际镜像，不能由客户端传入路径或摘要。
fn client_hash(file: &File) -> Result<[u8; 32]> {
    // SAFETY: 进程仅授予路径查询权限，路径按 API 返回的 UTF-16 长度解码。
    let path = unsafe {
        let mut pid = 0;
        if GetNamedPipeClientProcessId(file.as_raw_handle(), &mut pid) == 0 {
            return Err(ACCESS.into());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(ACCESS.into());
        }
        let mut text = vec![0u16; 32768];
        let mut count = text.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, text.as_mut_ptr(), &mut count);
        CloseHandle(process);
        if ok == 0 {
            return Err(ACCESS.into());
        }
        PathBuf::from(OsString::from_wide(&text[..count as usize]))
    };
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(CONFLICT.into());
    }
    digest(&path)
}

fn available(file: &File) -> Result<usize> {
    let mut count = 0;
    // SAFETY: 不读取内容，只查询可读字节数并判断对端是否仍存活。
    if unsafe {
        PeekNamedPipe(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut count,
            null_mut(),
        )
    } == 0
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(count as usize)
}

/// 边界检查先于分配，异常长度和截断数据直接丢弃整个会话。
fn frame_size(prefix: [u8; 4]) -> Result<usize> {
    let size = u32::from_le_bytes(prefix) as usize;
    if size == 0 || size > LIMIT {
        return Err(UNAVAILABLE.into());
    }
    Ok(size)
}

fn pause(deadline: Instant) -> Result<()> {
    if host::stopping() || Instant::now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    thread::sleep(Duration::from_millis(6));
    Ok(())
}

/// 分段读取不信任的帧，客户端意外退出或服务收到停止请求时可以及时释放内核。
fn fill(file: &mut File, mut bytes: &mut [u8], deadline: Instant) -> Result<()> {
    while !bytes.is_empty() {
        let n = available(file)?.min(bytes.len());
        if n == 0 {
            pause(deadline)?;
            continue;
        }
        let read = file.read(&mut bytes[..n]).map_err(|_| UNAVAILABLE)?;
        if read == 0 {
            return Err(UNAVAILABLE.into());
        }
        bytes = &mut bytes[read..];
    }
    Ok(())
}

fn receive<T: DeserializeOwned>(file: &mut File) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(65);
    let mut prefix = [0; 4];
    fill(file, &mut prefix, deadline)?;
    let mut payload = vec![0u8; frame_size(prefix)?];
    fill(file, &mut payload, deadline)?;
    serde_json::from_slice(&payload).map_err(|_| UNAVAILABLE.into())
}

fn send<T: Serialize>(file: &mut File, value: &T) -> Result<()> {
    let data = serde_json::to_vec(value).map_err(|_| UNAVAILABLE)?;
    if data.is_empty() || data.len() > LIMIT {
        return Err(UNAVAILABLE.into());
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    for mut bytes in [&(data.len() as u32).to_le_bytes()[..], data.as_slice()] {
        while !bytes.is_empty() {
            match file.write(&bytes[..bytes.len().min(32768)]) {
                Ok(0) => pause(deadline)?,
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => pause(deadline)?,
                Err(_) => return Err(UNAVAILABLE.into()),
            }
        }
    }
    Ok(())
}

/// 客户端仅通过固定接口访问服务。不将 Mihomo 的控制器地址和口令交出服务进程。
pub(crate) struct Channel {
    /// 每次仅锁定一对请求和应答，避免并发调用读到彼此的帧。
    file: Mutex<Option<File>>,
    /// 同一会话的多次测速仍按批串行，选点、快照和停机不需要这把锁。
    delay: Mutex<()>,
}

impl Channel {
    pub(crate) fn connect() -> Result<Self> {
        allow_network_change()?;
        let pid = manager::pid()?.ok_or(NEED)?;
        let channel = Self::open(PIPE, pid)?;
        // 对端验证客户端签名成功后，才允许发送订阅或转发命令。
        if channel.call(&identity::client_signature()?)? != env!("BEE_PROTOCOL") {
            return Err(CONFLICT.into());
        }
        Ok(channel)
    }

    /// 在第一帧请求之前核对管道服务端身份。
    fn open(path: &str, pid: u32) -> Result<Self> {
        let started = Instant::now();
        let file = loop {
            match OpenOptions::new()
                .access_mode(ACCESS_MASK)
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(path)
            {
                Ok(f) => break f,
                Err(_) if started.elapsed() < Duration::from_secs(3) => {
                    thread::sleep(Duration::from_millis(60))
                }
                Err(_) => return Err(UNAVAILABLE.into()),
            }
        };
        let mut server = 0;
        // SAFETY: SCM 进程号与管道对端一致后才允许发送订阅数据。
        unsafe {
            if GetNamedPipeServerProcessId(file.as_raw_handle(), &mut server) == 0
                || server != pid
                || SetNamedPipeHandleState(file.as_raw_handle(), &PIPE_NOWAIT, null(), null()) == 0
            {
                return Err(ACCESS.into());
            }
        }
        Ok(Self {
            file: Mutex::new(Some(file)),
            delay: Mutex::new(()),
        })
    }

    /// 提交后在管道锁外等候，每次只询问本会话的当前批次，服务端仍负责实际超时。
    pub(crate) fn node_delay(
        &self,
        names: &[String],
        group: Option<&str>,
        options: &crate::config::delay::Options,
    ) -> Result<Value> {
        let _batch = self.delay.lock().map_err(|_| UNAVAILABLE)?;
        self.call(&Request::NodeDelay {
            names: names.to_vec(),
            group: group.map(str::to_owned),
            options: options.clone(),
        })?;
        loop {
            thread::sleep(Duration::from_millis(50));
            let result = self.call(&Request::TakeNodeDelay)?;
            if !result.is_null() {
                return Ok(result);
            }
        }
    }

    /// 单个转发实例串行请求。帧错误后关闭管道，不把迟到的响应误作下一次结果。
    pub(crate) fn call(&self, request: &impl Serialize) -> Result<Value> {
        let mut slot = self.file.lock().map_err(|_| UNAVAILABLE)?;
        let file = slot.as_mut().ok_or(UNAVAILABLE)?;
        match send(file, request).and_then(|_| receive::<Result<Value>>(file)) {
            Ok(reply) => reply,
            Err(error) => {
                *slot = None;
                Err(error)
            }
        }
    }
    pub(crate) fn closed(&self) -> bool {
        self.file
            .try_lock()
            .is_ok_and(|s| s.as_ref().is_none_or(|f| available(f).is_err()))
    }
}

/// 获取实际管道对端的身份，在处理任何转发请求之前验证签名并确认协议版本。
fn authenticate(file: &mut File, verify: impl FnOnce(&[u8; 32], &str) -> Result<()>) -> Result<()> {
    // 签名首帧独立限长，未认证时不分配订阅级别的缓冲区。
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut prefix = [0; 4];
    fill(file, &mut prefix, deadline)?;
    let size = frame_size(prefix)?;
    let mut payload = [0; 128];
    let payload = payload.get_mut(..size).ok_or(CONFLICT)?;
    fill(file, payload, deadline)?;
    let signature: &str = serde_json::from_slice(payload).map_err(|_| CONFLICT)?;
    verify(&client_hash(file)?, signature)?;
    send(file, &Ok::<_, String>(env!("BEE_PROTOCOL")))
}

/// 同一根管道终身只对应一个转发实例，断开、超时或服务停止时由析构回收。
pub(super) fn serve(mut file: File) -> Result<()> {
    authenticate(&mut file, identity::client)?;
    serve_session(file, Session::default())
}

/// 只处理已认证管道上的请求，所有响应仍由同一个线程按帧写入。
fn serve_session(mut file: File, mut session: Session) -> Result<()> {
    while !host::stopping() && session.alive() {
        if available(&file)? == 0 {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        let request = receive::<Request>(&mut file)?;
        let done = matches!(request, Request::Close);
        let reply = session.handle(request);
        send(&mut file, &reply)?;
        if done {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 故意不回复回环测速请求，确认同一管道能在测速结束前切换节点并读回实际选择。
    #[test]
    fn select_during_pending_node_delay() {
        let name = format!(r"\\.\pipe\ClashBee.Test.{}", uuid::Uuid::new_v4());
        let mut listener = listen_at(&name, &sid().unwrap(), true).unwrap();
        let client = Channel::open(&name, std::process::id()).unwrap();
        assert!(accept(&listener).unwrap());
        let hash = digest(&std::env::current_exe().unwrap()).unwrap();
        let (proof, verify) = identity::test_signature(hash);
        let server = thread::spawn(move || {
            authenticate(&mut listener, verify).unwrap();
            serve_session(listener, Session::isolated()).unwrap();
        });
        assert_eq!(client.call(&proof).unwrap(), env!("BEE_PROTOCOL"));
        assert_eq!(
            client.call(&Request::Snapshot).unwrap()["groups"]["main"]["now"],
            "slow"
        );
        let http = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        http.set_nonblocking(true).unwrap();
        let options = serde_json::from_value(json!({
            "url": format!("http://{}/test", http.local_addr().unwrap()), "timeout": 5000
        }))
        .unwrap();
        // 失败批次也要释放结果槽，后续请求不能读到上一批的错误。
        assert!(
            client
                .node_delay(&["missing".into()], Some("main"), &options)
                .is_err()
        );
        thread::scope(|scope| {
            let delay = scope.spawn(|| client.node_delay(&["slow".into()], Some("main"), &options));
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match http.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => pause(deadline).unwrap(),
                    Err(e) => panic!("{e}"),
                }
            };
            // 即使绕过客户端的测速锁，服务端也不能覆盖尚未取回的批次。
            assert!(
                client
                    .call(&Request::NodeDelay {
                        names: vec!["next".into()],
                        group: Some("main".into()),
                        options: options.clone()
                    })
                    .is_err()
            );
            client
                .call(&Request::Choose {
                    group: "main".into(),
                    name: "next".into(),
                })
                .unwrap();
            let view = client.call(&Request::Snapshot).unwrap();
            assert_eq!(view["groups"]["main"]["now"], "next");
            assert!(!delay.is_finished());
            socket
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
            let values = delay.join().unwrap().unwrap();
            assert!(values[0].as_u64().is_some_and(|ms| ms > 0));
        });
        assert!(client.call(&Request::TakeNodeDelay).is_err());
        client.call(&Request::Close).unwrap();
        server.join().unwrap();
    }

    /// 验证握手使用真实客户端映像，认证后仍能传输大帧并检测断开。
    #[test]
    fn isolated_real_pipe_round_trip_and_disconnect() {
        let name = format!(r"\\.\pipe\ClashBee.Test.{}", uuid::Uuid::new_v4());
        let mut listener = listen_at(&name, &sid().unwrap(), true).unwrap();
        let client = Channel::open(&name, std::process::id()).unwrap();
        assert!(accept(&listener).unwrap());
        let hash = digest(&std::env::current_exe().unwrap()).unwrap();
        let (proof, verify) = identity::test_signature(hash);
        let task = thread::spawn(move || {
            authenticate(&mut listener, verify).unwrap();
            let value = receive::<Value>(&mut listener).unwrap();
            assert_eq!(value["test"].as_str().unwrap().len(), 160000);
            send(&mut listener, &Ok::<_, String>(value)).unwrap();
            let start = Instant::now();
            while available(&listener).is_ok() && start.elapsed() < Duration::from_secs(3) {
                thread::sleep(Duration::from_millis(10));
            }
            assert!(available(&listener).is_err());
        });
        assert_eq!(client.call(&proof).unwrap(), env!("BEE_PROTOCOL"));
        let value = json!({"test":"x".repeat(160000)});
        assert_eq!(client.call(&value).unwrap(), value);
        drop(client);
        task.join().unwrap();
    }
    /// 旧版直接发送请求以及伪造签名都应在创建内核会话前断开。
    #[test]
    fn reject_unauthenticated_pipe_requests() {
        for invalid in [
            json!({"op":"Snapshot"}),
            json!("invalid"),
            json!("A".repeat(129)),
        ] {
            let name = format!(r"\\.\pipe\ClashBee.Test.{}", uuid::Uuid::new_v4());
            let listener = listen_at(&name, &sid().unwrap(), true).unwrap();
            let client = Channel::open(&name, std::process::id()).unwrap();
            assert!(accept(&listener).unwrap());
            let task = thread::spawn(move || serve(listener));
            assert!(client.call(&invalid).is_err());
            assert!(task.join().unwrap().is_err());
        }
    }

    #[test]
    fn bounds_and_pipe_rights() {
        assert_eq!(frame_size(5u32.to_le_bytes()).unwrap(), 5);
        assert!(frame_size([0; 4]).is_err());
        assert!(frame_size((LIMIT as u32 + 1).to_le_bytes()).is_err());
        assert_eq!(ACCESS_MASK & FILE_CREATE_PIPE_INSTANCE, 0);
        assert!(Channel::connect().is_err());
    }
}
