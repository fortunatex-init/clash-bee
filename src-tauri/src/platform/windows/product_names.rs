//! 仅根据内核报告的本机程序路径读取版本资源中的名称，供连接列表与历史记录使用。
use crate::mihomo::applications::Version;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    ptr::null_mut,
    sync::{LazyLock, Mutex, mpsc},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    },
    System::WindowsProgramming::DRIVE_FIXED,
};

/// 仅允许盘符开头的标准可执行文件路径，拒绝 UNC、设备命名空间和备用数据流。
pub(super) fn executable(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 7
        && b[0].is_ascii_alphabetic()
        && b[1..3] == *b":\\"
        && b[b.len() - 4..].eq_ignore_ascii_case(b".exe")
        && !path[3..].contains([':', '/', '\0'])
        && path[3..]
            .split('\\')
            .all(|part| !matches!(part, "" | "." | "..") && !crate::platform::device_name(part))
}

/// 读取版本资源里的本地化产品名。系统组件的产品名通常都是 Windows，优先使用文件说明。
fn product_name(filename: &[u16]) -> Option<Version> {
    if filename.last() != Some(&0) {
        return None;
    }
    // SAFETY: 文件名为带终止符的 UTF-16，缓冲区大小由系统按字节返回。
    let size = unsafe { GetFileVersionInfoSizeW(filename.as_ptr(), null_mut()) };
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: 分配的字节数至少为 size，查询期间不再改动或释放缓冲区。
    if unsafe { GetFileVersionInfoW(filename.as_ptr(), 0, size, buffer.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: &str| {
        let key: Vec<_> = key.encode_utf16().chain([0]).collect();
        let mut ptr = null_mut();
        let mut len = 0;
        // SAFETY: 仅将返回地址用于计算偏移，使用安全切片检查版本资源里的范围。
        if unsafe { VerQueryValueW(buffer.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut len) } == 0
        {
            return None;
        }
        let offset = (ptr as usize).checked_sub(buffer.as_ptr() as usize)? / 2;
        // Translation 的长度以字节计，字符串的长度以 UTF-16 码元计。
        Some((buffer.get(offset..)?, len as usize))
    };
    let (table, bytes) = query(r"\VarFileInfo\Translation")?;
    for [lang, code] in table.get(..bytes / 2)?.as_chunks::<2>().0 {
        let field = |key: &str| {
            let (text, len) = query(&format!(r"\StringFileInfo\{lang:04x}{code:04x}\{key}"))?;
            let value = String::from_utf16_lossy(text.get(..len)?);
            let value = value.trim_matches(|c: char| c.is_control() || c.is_whitespace());
            // 版本字段由文件提供，路径和 URL 不能作为产品名进入归档。
            (!value.is_empty() && !value.contains(['/', '\\', '\0'])).then(|| value.to_owned())
        };
        let product = field("ProductName");
        let generic = product.as_deref().is_none_or(|s| {
            s.starts_with("Microsoft® Windows®")
                || s.starts_with("Microsoft Windows")
                || s == "Electron"
        });
        let name = if generic {
            field("FileDescription")
        } else {
            product
        };
        let company = field("CompanyName").unwrap_or_default();
        if name.is_some() || !company.is_empty() {
            return Some(Version {
                name: name.unwrap_or_default(),
                company,
            });
        }
    }
    None
}

/// 只读取本机固定磁盘上的可执行文件，不运行程序。
pub(crate) fn read_product_name(path: &str) -> Option<Version> {
    if !executable(path) {
        return None;
    }
    let root = [path.as_bytes()[0] as u16, 58, 92, 0];
    let name: Vec<_> = path.encode_utf16().chain([0]).collect();
    // SAFETY: root 为经过校验且以 NUL 结尾的盘符根目录。
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED || !Path::new(path).is_file() {
        return None;
    }
    product_name(&name)
}

/// 当前活动程序的名称缓存。查不到产品名时，界面使用品牌名称或进程名。
static APPS: LazyLock<Mutex<HashMap<String, Option<Version>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 在独立工作线程串行提取，避免大量新连接堵塞内核轮询。队列满时下次刷新再试。
static JOBS: LazyLock<mpsc::SyncSender<String>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::sync_channel::<String>(64);
    std::thread::spawn(move || {
        for path in rx {
            let name = read_product_name(&path);
            if let Ok(mut cache) = APPS.lock()
                && let Some(slot) = cache.get_mut(&path)
            {
                *slot = name;
            }
        }
    });
    tx
});

/// 连接列表和后台采样共用一个异步队列。完整路径只作内存索引，不写入历史。
pub(crate) fn lookup<'a>(paths: impl Iterator<Item = &'a str>) -> HashMap<&'a str, Version> {
    let paths: HashSet<_> = paths.filter(|s| executable(s)).collect();
    let mut names = HashMap::new();
    let Ok(mut cache) = APPS.lock() else {
        return names;
    };
    cache.retain(|path, _| paths.contains(path.as_str()));
    for path in paths {
        match cache.get(path) {
            Some(Some(name)) => {
                names.insert(path, name.clone());
            }
            None if JOBS.try_send(path.to_owned()).is_ok() => {
                cache.insert(path.to_owned(), None);
            }
            _ => {}
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_local_executable_names() {
        assert!(executable(r"C:\Program Files\应用\app.EXE"));
        for name in [
            r"\\host\app.exe",
            r"\\?\C:\app.exe",
            r"C:\x:alt.exe",
            r"C:\..\app.exe",
            r"C:\a.dll",
            "app.exe",
            "C:\\a\0.exe",
        ] {
            assert!(!executable(name));
        }
    }

    #[test]
    fn reads_windows_product_name() {
        let exe = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");
        let name = read_product_name(exe.to_str().unwrap());
        assert!(name.is_some_and(|s| !s.name.is_empty()));
    }
}
