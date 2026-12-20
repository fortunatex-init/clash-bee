//! 发布签名绑定程序用途、服务版本、协议、内核和具体映像。客户端版本不参与服务兼容判断。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;

pub(super) const SIGNATURES: &str = "ClashBeeService.sig";
const PUBLIC_KEY: &[u8; 32] = include_bytes!(concat!(env!("OUT_DIR"), "/service.pub"));
const INVALID: &str = "无法验证客户端或服务签名，请重新安装客户端";

/// 兼容 Tauri 在打包时分别写入 NSIS、MSI 类型标记。只认可签名覆盖的完整文件。
#[derive(Deserialize)]
struct Signatures {
    service: String,
    clients: std::collections::BTreeMap<String, String>,
}

impl Signatures {
    /// 限制签名文件体积，缺失或格式错误时不允许加载服务。
    fn read(path: &Path) -> Result<Self> {
        let file = fs::File::open(path).map_err(|_| INVALID)?;
        if file.metadata().map_err(|_| INVALID)?.len() > 4096 {
            return Err(INVALID.into());
        }
        serde_json::from_reader(file.take(4097)).map_err(|_| INVALID.into())
    }
}

/// 与打包签名的输入格式统一，采用固定长度的小写摘要。
fn hex(hash: &[u8; 32]) -> String {
    use std::fmt::Write;
    hash.iter().fold(String::with_capacity(64), |mut s, v| {
        let _ = write!(s, "{v:02x}");
        s
    })
}

/// 客户端与服务的签名不可互用，接口或内核变化后也不能复用旧签名。
fn message(role: &str, hash: &[u8; 32]) -> String {
    format!(
        "ClashBee|{role}|{}|{}|{}|{}",
        env!("BEE_SERVICE_VERSION"),
        env!("BEE_PROTOCOL"),
        env!("MIHOMO_HASH"),
        hex(hash)
    )
}

/// 校验完整映像的 Ed25519 签名。程序运行时只读取公钥和发布签名。
fn verify(key: &[u8], role: &str, hash: &[u8; 32], signature: &str) -> Result<()> {
    let bytes = STANDARD.decode(signature).map_err(|_| INVALID)?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message(role, hash).as_bytes(), &bytes)
        .map_err(|_| INVALID.into())
}

/// 核对已安装或暂存的服务程序和内核，旧版客户端副本没有独立服务签名。
pub(super) fn service(image: &Path, engine: &Path, signatures: &Path) -> Result<()> {
    let signatures = Signatures::read(signatures)?;
    verify(PUBLIC_KEY, "service", &digest(image)?, &signatures.service)?;
    if hex(&digest(engine)?) != env!("MIHOMO_HASH") {
        return Err("内置内核校验失败，请重新安装客户端".into());
    }
    Ok(())
}

/// 只有客户端读取自己的签名文件，SYSTEM 不根据用户请求读取外部签名路径。
pub(super) fn client_signature() -> Result<String> {
    let exe = std::env::current_exe().map_err(|_| ACCESS)?;
    let hash = digest(&exe)?;
    let mut signatures = Signatures::read(&exe.with_file_name(SIGNATURES))?;
    let signature = signatures.clients.remove(&hex(&hash)).ok_or(INVALID)?;
    client(&hash, &signature)?;
    Ok(signature)
}

/// 服务从管道对端进程自行计算摘要，不能采信请求中声明的程序身份。
pub(super) fn client(hash: &[u8; 32], signature: &str) -> Result<()> {
    verify(PUBLIC_KEY, "client", hash, signature)
}

/// 隔离管道测试只使用测试密钥，避免将测试程序的签名授予正式服务。
#[cfg(test)]
pub(super) fn test_signature(
    hash: [u8; 32],
) -> (String, impl FnOnce(&[u8; 32], &str) -> Result<()>) {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let signature = STANDARD.encode(key.sign(message("client", &hash).as_bytes()).as_ref());
    (signature, move |hash, proof| {
        verify(key.public_key().as_ref(), "client", hash, proof)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// 同一发布者的不同客户端可共用服务，未签名、跨用途及不同发布者的程序一律拒绝。
    #[test]
    fn compatible_builds_require_an_authentic_signature() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let other = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
        let public = key.public_key().as_ref();
        for hash in [[1; 32], [2; 32]] {
            let sign = |msg: &str| STANDARD.encode(key.sign(msg.as_bytes()).as_ref());
            let text = message("client", &hash);
            let signature = sign(&text);
            assert!(verify(public, "client", &hash, &signature).is_ok());
            assert!(verify(public, "service", &hash, &signature).is_err());
            assert!(verify(public, "client", &[0; 32], &signature).is_err());
            for index in [2, 3, 4] {
                let mut old = text.split('|').collect::<Vec<_>>();
                old[index] = "old";
                assert!(verify(public, "client", &hash, &sign(&old.join("|"))).is_err());
            }
            assert!(verify(other.public_key().as_ref(), "client", &hash, &signature).is_err());
        }
    }
}
