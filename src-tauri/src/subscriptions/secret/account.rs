//! 系统钥匙串只存放随机密钥，订阅文件使用独立的随机数和认证标签。
use super::FAILED;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use std::sync::Mutex;
use zeroize::Zeroizing;

/// 仅成功取得密钥后缓存。锁定或拒绝访问时允许稍后重试，绝不降级写明文。
static KEY: Mutex<Option<aead::LessSafeKey>> = Mutex::new(None);

#[cfg(all(target_os = "linux", not(test)))]
mod linux;
#[cfg(all(target_os = "linux", not(test)))]
use linux::load;

/// 部分 XFCE 会话给私有运行目录追加数字编号，登录钥匙串仍使用不带编号的目录。
#[cfg(any(target_os = "linux", test))]
fn login_runtime(value: &str) -> Option<&str> {
    let dir = match value.strip_prefix("unix:path=") {
        Some(path) => path.split(',').next()?.strip_suffix("/bus")?,
        None => value,
    };
    let (base, number) = dir.rsplit_once('-')?;
    let account = base.strip_prefix("/tmp/xdg-runtime-")?;
    (!account.is_empty()
        && !account.contains('/')
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit()))
    .then_some(base)
}

/// 使用 macOS Keychain，只有写入新数据时才可创建密钥。
#[cfg(all(target_os = "macos", not(test)))]
fn load(create: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    let entry = keyring::Entry::new("com.clashbee.app", "subscriptions-v1").map_err(|_| FAILED)?;
    match entry.get_secret() {
        Ok(bytes) => Ok(Zeroizing::new(bytes)),
        Err(keyring::Error::NoEntry) if create => {
            let key = generate()?;
            entry.set_secret(&key).map_err(|_| FAILED)?;
            let saved = Zeroizing::new(entry.get_secret().map_err(|_| FAILED)?);
            if saved != key {
                return Err(FAILED.into());
            }
            Ok(saved)
        }
        Err(_) => Err(FAILED.into()),
    }
}

/// 单元测试只使用进程内密钥，不访问开发者的真实系统钥匙串。
#[cfg(test)]
fn load(_: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    generate()
}

/// 直接使用系统随机源生成 AES-256 密钥。
fn generate() -> Result<Zeroizing<Vec<u8>>, String> {
    let mut bytes = Zeroizing::new(vec![0u8; 32]);
    SystemRandom::new().fill(&mut bytes).map_err(|_| FAILED)?;
    Ok(bytes)
}

/// 串行化首次读写，防止同进程并发初始化创建不同密钥。
fn with_key<T>(
    create: bool,
    op: impl FnOnce(&aead::LessSafeKey) -> Result<T, String>,
) -> Result<T, String> {
    let mut key = KEY.lock().map_err(|_| FAILED)?;
    if key.is_none() {
        let bytes = load(create)?;
        let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes).map_err(|_| FAILED)?;
        *key = Some(aead::LessSafeKey::new(unbound));
    }
    op(key.as_ref().ok_or(FAILED)?)
}

/// 每次保存都重新生成 96 位随机数，并把文件用途作为附加认证数据。
pub(super) fn encrypt(data: &[u8], purpose: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0; aead::NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| FAILED)?;
    let mut body = data.to_vec();
    with_key(true, |key| {
        key.seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(purpose),
            &mut body,
        )
        .map_err(|_| FAILED.into())
    })?;
    Ok([nonce.as_slice(), &body].concat())
}

/// 校验密文和用途成功后才返回原文，截断或损坏的文件只影响该条订阅。
pub(super) fn decrypt(data: &[u8], purpose: &[u8]) -> Result<Vec<u8>, String> {
    let (nonce, bytes) = data.split_at_checked(aead::NONCE_LEN).ok_or(FAILED)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| FAILED)?;
    let mut body = bytes.to_vec();
    let len = with_key(false, |key| {
        key.open_in_place(nonce, aead::Aad::from(purpose), &mut body)
            .map(|plain| plain.len())
            .map_err(|_| FAILED.into())
    })?;
    body.truncate(len);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 仅识别已知的编号会话格式，不能把任意总线地址当作文件路径。
    #[test]
    fn xfce_login_runtime() {
        let base = Some("/tmp/xdg-runtime-box");
        assert_eq!(login_runtime("unix:path=/tmp/xdg-runtime-box-3/bus"), base);
        assert_eq!(login_runtime("/tmp/xdg-runtime-box-3"), base);
        assert_eq!(
            login_runtime("unix:path=/tmp/xdg-runtime-box-3/bus,guid=abc"),
            base
        );
        for path in [
            "/tmp/xdg-runtime-box",
            "/tmp/xdg-runtime-box-x",
            "/tmp/xdg-runtime-user/dir-1",
            "/run/user/1000",
            "tcp:host=localhost",
        ] {
            assert_eq!(login_runtime(path), None);
        }
    }

    /// 三端构建均检查随机化、密文完整性和用途隔离。
    #[test]
    fn account_cipher_round_trip() {
        let data = b"demo-only";
        let mut bytes = encrypt(data, b"profile").unwrap();
        assert_ne!(bytes, encrypt(data, b"profile").unwrap());
        assert_eq!(decrypt(&bytes, b"profile").unwrap(), data);
        assert!(decrypt(&bytes, b"override").is_err());
        bytes.pop();
        assert!(decrypt(&bytes, b"profile").is_err());
        assert!(decrypt(&[], b"profile").is_err());
    }
}
