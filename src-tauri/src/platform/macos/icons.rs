//! 读取系统为本机应用包提供的图标，包括仅使用 Assets.car 的应用。全程不启动应用。
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::path::Path;

/// 以包目录和描述文件的更新时间作为缓存指纹，不接受其他文件。
pub(crate) fn file_stamp(path: &str) -> Option<(u64, u64)> {
    let app = Path::new(path);
    if !app.is_absolute()
        || app.extension()? != "app"
        || app
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    let info = app.join("Contents/Info.plist").metadata().ok()?;
    if !info.is_file() {
        return None;
    }
    let modified = app
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .max(info.modified().ok()?);
    Some((
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos() as u64,
        info.len(),
    ))
}

/// 只在图标工作线程创建 Cocoa 临时对象。
pub(crate) struct Extractor;
impl Extractor {
    /// 无需持有全局窗口或启动图形会话。
    pub(crate) fn new() -> Option<Self> {
        Some(Self)
    }

    /// 要求系统选择适合 64 点的图像表示，再编码成前端统一使用的 PNG。
    pub(crate) fn executable_png(&self, path: &str) -> Option<Vec<u8>> {
        file_stamp(path)?;
        autoreleasepool(|_| {
            let image = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
            let mut rect = NSRect::new(NSPoint::new(0., 0.), NSSize::new(64., 64.));
            // SAFETY: rect 在调用期间有效，无绘图上下文或额外提示。
            let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
            let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
            // SAFETY: 空字典不含类型不匹配的属性值。
            let data = unsafe {
                rep.representationUsingType_properties(
                    NSBitmapImageFileType::PNG,
                    &NSDictionary::new(),
                )
            }?;
            Some(data.to_vec())
        })
    }

    /// 无实时路径的旧记录仅按已登记名称在标准应用目录匹配，禁止名称携带路径。
    pub(crate) fn registered_png(&mut self, names: &[&str]) -> Option<Vec<u8>> {
        for dir in [
            Some("/Applications".into()),
            Some("/System/Applications".into()),
            dirs::home_dir().map(|d| d.join("Applications")),
        ]
        .into_iter()
        .flatten()
        {
            for name in names {
                if name.is_empty() || name.contains(['/', '\\', '\0']) {
                    continue;
                }
                let path = dir.join(format!("{name}.app"));
                if let Some(png) = path.to_str().and_then(|p| self.executable_png(p)) {
                    return Some(png);
                }
            }
        }
        None
    }
}

/// 使用系统自带的 Finder 包校验指纹和原生 PNG 转换，不要求安装第三方应用。
#[test]
fn finder_icon_is_a_local_png() {
    let path = "/System/Library/CoreServices/Finder.app";
    assert!(file_stamp(path).is_some());
    let icon = Extractor::new().unwrap().executable_png(path).unwrap();
    assert!(icon.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(icon.len() <= 524288);
    assert!(file_stamp("../Finder.app").is_none());
}
