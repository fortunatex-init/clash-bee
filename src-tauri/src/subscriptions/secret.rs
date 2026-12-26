//! 订阅与覆盖只在内存中解密。受保护的密文不与旧版 UTF-8 原文混用。

#[cfg(any(not(windows), test))]
mod account;

const MAGIC: &[u8] = b"\x89CBEE\x01";
/// 客户端日志也按此固定错误识别密钥问题，不记录系统服务的原始响应。
pub(crate) const FAILED: &str = "无法加密或解密本地订阅，请检查系统账户和密钥存储";

/// 只给新写入的内容加版本标记，保护范围包含订阅 UUID 和文件用途。
pub(crate) fn seal(data: &[u8], purpose: &str) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    let body = dpapi(data, true, purpose.as_bytes())?;
    #[cfg(not(windows))]
    let body = account::encrypt(data, purpose.as_bytes())?;
    Ok([MAGIC, &body].concat())
}

/// 旧版文件只读兼容。无法识别的二进制版本和解密失败的密文均不得当作 YAML 返回。
pub(crate) fn open(data: Vec<u8>, purpose: &str) -> Result<Vec<u8>, String> {
    let Some(body) = data.strip_prefix(MAGIC) else {
        std::str::from_utf8(&data).map_err(|_| FAILED)?;
        return Ok(data);
    };
    #[cfg(windows)]
    return dpapi(body, false, purpose.as_bytes());
    #[cfg(not(windows))]
    account::decrypt(body, purpose.as_bytes())
}

/// 保持 Windows 现有订阅地址的 DPAPI 格式，兼容旧索引。
#[cfg(windows)]
pub fn transform(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    dpapi(data, protect, &[])
}

/// macOS 和 Linux 旧索引使用原始链接字节，新保存的地址与订阅文件分开保护。
#[cfg(not(windows))]
pub fn transform(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    if protect {
        seal(data, "url")
    } else {
        open(data.to_vec(), "url")
    }
}

/// 当前 Windows 用户的 DPAPI 负责保管密钥，程序目录和便携目录都不保存解密密钥。
#[cfg(windows)]
fn dpapi(data: &[u8], protect: bool, purpose: &[u8]) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(|_| FAILED)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: purpose.len().try_into().map_err(|_| FAILED)?,
        pbData: purpose.as_ptr().cast_mut(),
    };
    let extra = if purpose.is_empty() { null() } else { &entropy };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: 输入切片在系统调用期间保持有效。成功后先复制返回的缓冲区，再且仅释放一次。
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(FAILED.into());
        }
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let bytes = buffer.to_vec();
        if !protect {
            zeroize::Zeroize::zeroize(buffer);
        }
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}
