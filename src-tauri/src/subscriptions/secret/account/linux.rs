//! XFCE 的图形会话与登录钥匙串可能位于不同的 D-Bus，总线选择仅作用于 Secret Service。
use super::{FAILED, generate};
use secret_service::{EncryptionType, Error, blocking::SecretService};
use std::{
    collections::HashMap,
    fs,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
};
use zbus::blocking::connection::Builder;
use zeroize::Zeroizing;

/// 只尝试同一账户的私有目录，不跟随符号链接，也不枚举其他用户或其他图形会话。
fn user_bus(dir: &Path, uid: u32) -> Option<UnixStream> {
    let parent = fs::symlink_metadata(dir).ok()?;
    if !parent.is_dir() || parent.uid() != uid || parent.mode() & 0o077 != 0 {
        return None;
    }
    let path = dir.join("bus");
    let socket = fs::symlink_metadata(&path).ok()?;
    if !socket.file_type().is_socket() || socket.uid() != uid {
        return None;
    }
    UnixStream::connect(path).ok()
}

/// 只在总线缺少服务时尝试登录会话。已锁定、拒绝授权和密钥缺失都不能切换钥匙串。
fn unavailable(error: &Error) -> bool {
    match error {
        Error::Unavailable => true,
        Error::Zbus(zbus::Error::MethodError(name, ..)) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        Error::ZbusFdo(
            zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_),
        ) => true,
        _ => false,
    }
}

/// 先沿用桌面总线。回退连接只交给密钥库，不能修改进程环境影响托盘、代理或其他线程。
fn connect() -> Result<SecretService<'static>, String> {
    match SecretService::connect(EncryptionType::Dh) {
        Ok(service) => return Ok(service),
        Err(error) if unavailable(&error) => (),
        Err(_) => return Err(FAILED.into()),
    }
    // SAFETY: geteuid 无参数，只读取当前进程的有效用户编号。
    let uid = unsafe { libc::geteuid() };
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let base = super::login_runtime(&address).or_else(|| super::login_runtime(&runtime));
    for dir in base
        .into_iter()
        .map(PathBuf::from)
        .chain([PathBuf::from(format!("/run/user/{uid}"))])
    {
        let Some(stream) = user_bus(&dir, uid) else {
            continue;
        };
        let connection = Builder::async_io_unix_stream(stream)
            .build()
            .map_err(|_| FAILED)?;
        match SecretService::connect_with_existing(EncryptionType::Dh, connection) {
            Ok(service) => return Ok(service),
            Err(error) if unavailable(&error) => (),
            Err(_) => return Err(FAILED.into()),
        }
    }
    Err(FAILED.into())
}

/// 沿用 rc.4 的 keyring 查询属性，已有密钥只读。新密钥写入默认集合后必须回读一致。
pub(super) fn load(create: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    let service = connect()?;
    let mut attributes = HashMap::from([
        ("service", "com.clashbee.app"),
        ("username", "subscriptions-v1"),
        ("target", "default"),
    ]);
    let matches = service
        .search_items(attributes.clone())
        .map_err(|_| FAILED)?;
    let mut items = matches.unlocked.into_iter().chain(matches.locked);
    if let Some(item) = items.next() {
        if items.next().is_some() {
            return Err(FAILED.into());
        }
        if item.is_locked().map_err(|_| FAILED)? {
            item.unlock().map_err(|_| FAILED)?;
        }
        return item
            .get_secret()
            .map(Zeroizing::new)
            .map_err(|_| FAILED.into());
    }
    if !create {
        return Err(FAILED.into());
    }
    let collection = match service.get_default_collection() {
        Err(Error::NoResult) => service.create_collection("default", "default"),
        result => result,
    }
    .map_err(|_| FAILED)?;
    if collection.is_locked().map_err(|_| FAILED)? {
        collection.unlock().map_err(|_| FAILED)?;
    }
    attributes.insert("application", "rust-keyring");
    let key = generate()?;
    let item = collection
        .create_item(
            "subscriptions-v1@com.clashbee.app:default",
            attributes,
            &key,
            false,
            "application/octet-stream",
        )
        .map_err(|_| FAILED)?;
    let saved = Zeroizing::new(item.get_secret().map_err(|_| FAILED)?);
    if saved != key {
        return Err(FAILED.into());
    }
    Ok(saved)
}
