//! 构建时按 Rust 目标准备唯一的正式版 sidecar。终端用户无须联网获取内核。
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Cursor, Read},
    path::PathBuf,
    time::Duration,
};
const VERSION: &str = "v1.19.35";

/// 与官方该版本的发布归档一一对应，升级时连同版本和校验值一起更新。
fn target(os: &str, arch: &str) -> (&'static str, &'static str) {
    match (os, arch) {
        ("windows", "x86_64") => (
            "windows-amd64-compatible",
            "ef7dd4dfd66a3c0f89325b6a69a946ca0962f5419c2e35df70d64647cde5dc6a",
        ),
        ("windows", "aarch64") => (
            "windows-arm64",
            "1c97ca17a867bad9a5052cb3a3e2773c7ae6da814acb662c6047549ed7c243d2",
        ),
        ("windows", "x86") => (
            "windows-386",
            "0b1c077a61c8580ae5d679f48ff8366b8bfddd8862dfbdc9319b86ccce816527",
        ),
        ("macos", "aarch64") => (
            "darwin-arm64",
            "82964a173f0c8741e22cf361dd9b78da1e8840c02ec0a1af6b5aa849a684aed7",
        ),
        ("macos", "x86_64") => (
            "darwin-amd64-compatible",
            "59d6ff6d2e9d38ea5716e430edb400c3492eafb4e9e3eda6b3d933dd5f6f6147",
        ),
        ("linux", "aarch64") => (
            "linux-arm64",
            "c905e5b269be631c0b0335ea23e26693d168f01ffc6bedcd818f6e7fa86fcf94",
        ),
        ("linux", "x86_64") => (
            "linux-amd64-compatible",
            "798912cbd19709af3851cfa774870c60750f6475d78dbf3379b56c68cd81ed6f",
        ),
        ("linux", "x86") => (
            "linux-386",
            "139ca52dd4514cbe27e49643885005e82058e9a52ec966d71ee4bf971a901423",
        ),
        ("linux", "arm") => (
            "linux-armv7",
            "d25c93042cbb908e84b48a02eb048fd134954d275b79fbe60d1da726614c8a68",
        ),
        _ => panic!("没有该目标的 Mihomo 正式版: {os}/{arch}"),
    }
}

/// 与发布页使用同样的小写十六进制摘要。
fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

/// 优先使用本地已校验归档。解压时只读取可执行文件，忽略归档内的路径。
fn prepare() -> Result<(), Box<dyn std::error::Error>> {
    let triple = env::var("TARGET")?;
    let os = env::var("CARGO_CFG_TARGET_OS")?;
    let (platform, expected) = target(&os, &env::var("CARGO_CFG_TARGET_ARCH")?);
    let (ext, suffix) = if os == "windows" {
        ("zip", ".exe")
    } else {
        ("gz", "")
    };
    let package = format!("mihomo-{platform}-{VERSION}.{ext}");
    let cache = PathBuf::from("target").join(&package);
    let bytes = if cache.is_file() {
        fs::read(&cache)?
    } else {
        reqwest::blocking::Client::builder()
            .user_agent("Clash-Bee-build")
            .timeout(Duration::from_secs(180))
            .build()?
            .get(format!(
                "https://github.com/MetaCubeX/mihomo/releases/download/{VERSION}/{package}"
            ))
            .send()?
            .error_for_status()?
            .bytes()?
            .to_vec()
    };
    if digest(&bytes) != expected {
        return Err(format!("Mihomo 校验失败: {}", cache.display()).into());
    }
    if !cache.exists() {
        fs::create_dir_all("target")?;
        fs::write(&cache, &bytes)?
    }
    let mut exe = Vec::new();
    if os == "windows" {
        let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))?;
        let index = archive
            .file_names()
            .position(|name| name.starts_with("mihomo") && name.ends_with(".exe"))
            .ok_or("归档缺少内核")?;
        archive.by_index(index)?.read_to_end(&mut exe)?;
    } else {
        flate2::read::GzDecoder::new(bytes.as_slice()).read_to_end(&mut exe)?;
    }
    let sidecar = PathBuf::from(format!("binaries/mihomo-{triple}{suffix}"));
    fs::create_dir_all("binaries")?;
    if fs::read(&sidecar).as_deref().ok() != Some(exe.as_slice()) {
        fs::write(&sidecar, &exe)?
    }
    // Unix 主机构建 Unix 包时直接写入执行位。Windows 文件系统缺少该元数据，
    // 从这类产物启动时由目标端为已校验的内核创建私有可执行副本。
    #[cfg(unix)]
    if matches!(os.as_str(), "linux" | "macos") {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o755))?;
    }
    println!("cargo:rustc-env=MIHOMO_VERSION={VERSION}");
    println!("cargo:rustc-env=MIHOMO_HASH={}", digest(&exe));
    println!("cargo:rerun-if-changed=build.rs");
    Ok(())
}

/// 订阅中的 GEOIP/GEOSITE 规则依赖这两个数据文件。按提交固定构建输入，客户端离线可用。
fn geodata() -> Result<(), Box<dyn std::error::Error>> {
    const REV: &str = "5a44a8bcba68372f696b0a933b928137620bec17";
    for (name, expected) in [
        (
            "country.mmdb",
            "5f1f154a7e42033876932006ecec6439569d021de000c7e00a6d32a7b7514cd9",
        ),
        (
            "geosite.dat",
            "efc67820c087c8ab64add55bb659ae8dc539692f799304d817d5a2fc3298937b",
        ),
    ] {
        let path = PathBuf::from("target").join(name);
        if !fs::read(&path).is_ok_and(|bytes| digest(&bytes) == expected) {
            let response = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()?
                .get(format!(
                    "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/{REV}/{name}"
                ))
                .send()?
                .error_for_status()?
                .bytes()?;
            if digest(&response) != expected {
                return Err(format!("{name} 校验失败").into());
            }
            fs::write(&path, response)?;
        }
        println!("cargo:rerun-if-changed={}", path.display());
    }
    Ok(())
}

/// Windows 客户端和服务只内嵌公钥。签名种子由 Git 忽略，清理 target 不会更换身份。
fn windows_identity() -> Result<(), Box<dyn std::error::Error>> {
    use ring::{
        rand::{SecureRandom, SystemRandom},
        signature::{Ed25519KeyPair, KeyPair},
    };
    use std::io::Write;
    let path = PathBuf::from("service/release.key");
    if !path.exists() {
        let mut seed = [0; 32];
        SystemRandom::new()
            .fill(&mut seed)
            .map_err(|_| "无法创建服务签名密钥")?;
        let mut file = fs::File::create_new(&path)?;
        file.write_all(&seed)?;
        file.sync_all()?;
    }
    let key = Ed25519KeyPair::from_seed_unchecked(&fs::read(&path)?)
        .map_err(|_| "服务签名密钥无效，请恢复原有密钥")?;
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out.join("service.pub"), key.public_key().as_ref())?;
    let manifest: toml::Value = toml::from_str(&fs::read_to_string("service/Cargo.toml")?)?;
    let package = &manifest["package"];
    let version = package["version"].as_str().ok_or("缺少服务版本")?;
    let protocol = package["metadata"]["tun"]["protocol"]
        .as_integer()
        .ok_or("缺少服务协议版本")?;
    println!("cargo:rustc-env=BEE_SERVICE_VERSION={version}");
    println!("cargo:rustc-env=BEE_PROTOCOL={protocol}");
    println!("cargo:rerun-if-changed=service/Cargo.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    fs::create_dir_all("binaries/windows")?;
    Ok(())
}

/// Linux 授权后的监管进程只依赖标准库，不加载 AppImage 的 WebKit 和桌面插件。
fn linux_guard() {
    let source = "src/platform/linux/tun_guard.rs";
    let target = env::var("TARGET").unwrap();
    let mut compiler = std::process::Command::new(env::var_os("RUSTC").unwrap());
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        compiler
            .arg("-C")
            .arg(format!("linker={}", PathBuf::from(linker).display()));
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("tun-guard");
    let status = compiler
        .args(["--edition=2024", "--target", &target, "-O", source, "-o"])
        .arg(output)
        .status()
        .expect("无法构建 Linux TUN 监管进程");
    assert!(status.success(), "Linux TUN 监管进程构建失败");
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-changed=src/platform/sockets.rs");
}

/// Tauri 负责去掉目标三元组后缀，并把 sidecar 安装到客户端旁边。
fn main() {
    prepare().expect("无法准备内置 Mihomo 正式版");
    geodata().expect("无法准备规则数据库");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        linux_guard();
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_identity().expect("无法准备 Windows 服务身份");
    }
    tauri_build::build()
}
