//! 仅由交互用户的图标工作线程访问 Windows Shell。不会启动应用、解析网络地址或执行快捷方式。
use super::product_names::executable;
use std::{collections::HashMap, os::windows::fs::MetadataExt, path::Path};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::{Gdi::DeleteObject, Imaging::*},
        Storage::EnhancedStorage::PKEY_Link_TargetParsingPath,
        System::Com::*,
        UI::{
            Shell::{PropertiesSystem::PSGetPropertyKeyFromName, *},
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    },
    core::{HSTRING, Interface, PWSTR, w},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
    System::WindowsProgramming::DRIVE_FIXED,
};

/// 只在本机固定磁盘读取真实的 EXE，跳过可能重定向到远程位置的重解析点。
pub(crate) fn file_stamp(path: &str) -> Option<(u64, u64)> {
    if !executable(path) {
        return None;
    }
    let drive = [path.as_bytes()[0] as u16, 58, 92, 0];
    // SAFETY: drive 是带终止符的本地盘符根目录。
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != DRIVE_FIXED {
        return None;
    }
    let file = Path::new(path);
    for part in file
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if part.symlink_metadata().ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    let meta = file.symlink_metadata().ok()?;
    (meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        .then_some((meta.last_write_time(), meta.file_size()))
}

/// 线程退出前先释放 Shell 和 WIC 对象，再解除 COM 初始化。
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: 仅在本线程成功初始化 COM 后构造一次。
        unsafe { CoUninitialize() };
    }
}

/// 仅记录唯一匹配的已安装应用，重名项不互相借用图标。
type Catalog = HashMap<String, Option<IShellItem>>;

/// Shell 句柄只在当前线程使用。开始菜单和商店应用共用系统的 AppsFolder 目录。
pub(crate) struct Extractor {
    factory: IWICImagingFactory,
    apps: Option<Catalog>,
    _apartment: Apartment,
}

/// Shell 返回的字符串使用 COM 分配器。复制完成后立即归还。
fn take_text(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: 调用方仅传入 Shell 成功返回的、以 NUL 结尾的字符串。
    unsafe {
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        value
    }
}

/// 展示名与快捷方式的目标文件名都可以用于精确匹配，避免通过子串误认相似应用。
fn catalog() -> Catalog {
    let mut entries = Catalog::new();
    // SAFETY: COM 已在独立线程初始化，枚举器每次只写一个有所有权的 Shell 项。
    unsafe {
        let Ok(folder) =
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        else {
            return entries;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return entries;
        };
        loop {
            let mut slot = [None];
            let mut count = 0;
            if items.Next(&mut slot, Some(&mut count)).is_err() || count == 0 {
                break;
            }
            let Some(item) = slot[0].take() else { break };
            let display = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .ok()
                .and_then(take_text);
            let target = item
                .cast::<IShellItem2>()
                .ok()
                .and_then(|v| v.GetString(&PKEY_Link_TargetParsingPath).ok())
                .and_then(take_text)
                .filter(|s| executable(s))
                .and_then(|s| Path::new(&s).file_stem()?.to_str().map(str::to_owned));
            let mut names = Vec::new();
            for s in [display, target].into_iter().flatten() {
                let key = s.trim().to_lowercase();
                if key.is_empty() || names.contains(&key) {
                    continue;
                }
                names.push(key.clone());
                entries
                    .entry(key)
                    .and_modify(|v| *v = None)
                    .or_insert_with(|| Some(item.clone()));
            }
        }
    }
    entries
}

impl Extractor {
    /// 每个工作线程只初始化一次 Windows 图像工厂。
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: 工作线程不与界面或服务共享 COM 对象。
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let apartment = Apartment;
            let factory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            Some(Self {
                factory,
                apps: None,
                _apartment: apartment,
            })
        }
    }

    /// 从经过本机路径检查的可执行文件提取图标资源，不将通用文件类型图标当成程序图标。
    pub(crate) fn executable_png(&self, path: &str) -> Option<Vec<u8>> {
        let path = HSTRING::from(path);
        let mut icon = HICON::default();
        // SAFETY: 仅请求一个大图标，WIC 复制后无论成功与否都释放该句柄。
        unsafe {
            let count = ExtractIconExW(&path, 0, Some(&mut icon), None, 1);
            if icon.is_invalid() {
                return None;
            }
            let bitmap = self.factory.CreateBitmapFromHICON(icon);
            let _ = DestroyIcon(icon);
            if count != 1 {
                return None;
            }
            encode(&bitmap.ok()?)
        }
    }

    /// 商店包的 Shell 图标有时只是空白文档。仅在包根和 app 子目录匹配同名主程序。
    fn packaged_png(&self, item: &IShellItem, names: &[&str]) -> Option<Vec<u8>> {
        let properties = item.cast::<IShellItem2>().ok()?;
        let mut key = Default::default();
        // SAFETY: 系统属性键由固定的规范名称解析，返回路径仍需通过本机固定磁盘校验。
        let root = unsafe {
            PSGetPropertyKeyFromName(w!("System.AppUserModel.PackageInstallPath"), &mut key)
                .ok()?;
            take_text(properties.GetString(&key).ok()?)?
        };
        let dir = Path::new(&root);
        for name in names {
            if name.is_empty() || name.contains(['\\', '/', ':']) {
                continue;
            }
            let exe = format!("{name}.exe");
            for file in [dir.join("app").join(&exe), dir.join(&exe)] {
                if let Some(path) = file.to_str()
                    && file_stamp(path).is_some()
                    && let Some(png) = self.executable_png(path)
                {
                    return Some(png);
                }
            }
        }
        None
    }

    /// 按系统登记的应用名或主程序文件名获取原图，商店包由 Shell 处理缩放和资源变体。
    pub(crate) fn registered_png(&mut self, names: &[&str]) -> Option<Vec<u8>> {
        let apps = self.apps.get_or_insert_with(catalog);
        let item = names
            .iter()
            .find_map(|name| apps.get(&name.trim().to_lowercase())?.clone())?;
        self.packaged_png(&item, names).or_else(|| {
            let images = item.cast::<IShellItemImageFactory>().ok()?;
            // SAFETY: 只请求应用图标，不请求文件缩略图，位图复制完成后由调用方释放。
            unsafe {
                let handle = images
                    .GetImage(SIZE { cx: 48, cy: 48 }, SIIGBF_ICONONLY)
                    .ok()?;
                let bitmap = self.factory.CreateBitmapFromHBITMAP(
                    handle,
                    Default::default(),
                    WICBitmapUsePremultipliedAlpha,
                );
                let _ = DeleteObject(handle.into());
                encode(&bitmap.ok()?)
            }
        })
    }
}

/// 用 WIC 转换非预乘 RGBA，保留透明边缘，不把原始图标资源或其他文件内容交给 WebView。
fn encode(bitmap: &IWICBitmap) -> Option<Vec<u8>> {
    let (mut width, mut height) = (0, 0);
    // SAFETY: 校验尺寸后按同一宽高分配 RGBA 缓冲，空矩形表示整张位图。
    let pixels = unsafe {
        let rgba = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, bitmap).ok()?;
        rgba.GetSize(&mut width, &mut height).ok()?;
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        rgba.CopyPixels(std::ptr::null(), width * 4, &mut pixels)
            .ok()?;
        pixels
    };
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return None;
    }
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&pixels).ok()?;
        writer.finish().ok()?;
    }
    Some(data)
}
