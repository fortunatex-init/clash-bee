//! 通过 GIO 读取 XDG 桌面项。GTK 主题查询在主线程完成，图像缩放和编码留在后台。
use crate::mihomo::applications::linux::Desktop;
use gtk::{gio, gio::prelude::*, glib, prelude::IconThemeExt};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};

/// GIO 负责本地化、用户目录优先级及 Exec 解析，不执行命令，也不将 GTK 对象跨线程传递。
fn entries() -> Vec<Desktop> {
    gio::AppInfo::all()
        .into_iter()
        .filter_map(|app| {
            let id = app.id()?.to_string();
            if !id.ends_with(".desktop") || id.contains('/') {
                return None;
            }
            let mut exe = app.executable()?;
            if !exe.is_absolute()
                && let Some(path) = glib::find_program_in_path(&exe)
            {
                exe = path;
            }
            let exe = exe.canonicalize().unwrap_or(exe).to_str()?.to_owned();
            let mut icons = Vec::new();
            if let Some(icon) = app.icon() {
                if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
                    icons.extend(themed.names().iter().map(ToString::to_string));
                } else if let Some(file) = icon.downcast_ref::<gio::FileIcon>()
                    && let Some(path) = file.file().path()
                    && let Some(name) = path.to_str()
                {
                    icons.push(name.into());
                }
            }
            Some(Desktop {
                id,
                name: app.name().to_string(),
                exe,
                icons,
            })
        })
        .collect()
}

/// 实时采样和图标线程共享只读登记表，定期感知软件安装与更新。
pub(crate) fn catalog() -> Arc<Vec<Desktop>> {
    static APPS: LazyLock<Mutex<(Instant, Arc<Vec<Desktop>>)>> =
        LazyLock::new(|| Mutex::new((Instant::now(), Arc::new(entries()))));
    let mut cache = APPS.lock().unwrap_or_else(|e| e.into_inner());
    if cache.0.elapsed() > Duration::from_secs(60) {
        *cache = (Instant::now(), Arc::new(entries()));
    }
    cache.1.clone()
}

/// 只接受 GIO 返回的桌面项 ID，图标名或映像变化时失效。
pub(crate) fn file_stamp(id: &str) -> Option<(u64, u64)> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let entries = catalog();
    let app = entries.iter().find(|app| app.id == id)?;
    let mut digest = DefaultHasher::new();
    app.icons.hash(&mut digest);
    app.exe.hash(&mut digest);
    let stamp = std::fs::metadata(&app.exe)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_secs());
    Some((stamp, digest.finish()))
}

/// GTK 对象只能在已初始化的主线程使用。无图形会话时放弃主题图标。
fn themed(names: Vec<String>) -> Option<PathBuf> {
    if !gtk::is_initialized() {
        return None;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    glib::idle_add_once(move || {
        if !gtk::is_initialized_main_thread() {
            return;
        }
        let path = gtk::IconTheme::default().and_then(|theme| {
            names.iter().filter(|n| !n.contains('/')).find_map(|name| {
                theme
                    .lookup_icon(name, 64, gtk::IconLookupFlags::empty())?
                    .filename()
            })
        });
        let _ = tx.send(path);
    });
    rx.recv_timeout(Duration::from_secs(1)).ok().flatten()
}

/// 仅解码本机常规图片，前端始终收到小尺寸 PNG。
fn png(app: &Desktop) -> Option<Vec<u8>> {
    if app.icons.is_empty() {
        return None;
    }
    let path = app
        .icons
        .iter()
        .map(Path::new)
        .find(|p| p.is_absolute())
        .map(Path::to_owned)
        .or_else(|| themed(app.icons.clone()))?;
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 64, 64, true)
        .ok()?
        .save_to_bufferv("png", &[])
        .ok()
}

/// 与其他平台共用的后台图标工作接口。
pub(crate) struct Extractor;
impl Extractor {
    /// GIO 按需初始化，不创建额外图形会话。
    pub(crate) fn new() -> Option<Self> {
        Some(Self)
    }
    /// 仅从已登记的桌面项中选择图标。
    pub(crate) fn executable_png(&self, id: &str) -> Option<Vec<u8>> {
        png(catalog().iter().find(|app| app.id == id)?)
    }
    /// 历史记录只能按名称或程序名唯一匹配。
    pub(crate) fn registered_png(&mut self, names: &[&str]) -> Option<Vec<u8>> {
        let entries = catalog();
        for name in names.iter().filter(|s| !s.is_empty()) {
            let mut candidates = entries.iter().filter(|app| {
                app.name.eq_ignore_ascii_case(name)
                    || app
                        .id
                        .trim_end_matches(".desktop")
                        .eq_ignore_ascii_case(name)
                    || Path::new(&app.exe)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case(name))
            });
            if let Some(app) = candidates.next()
                && candidates.next().is_none()
                && let Some(data) = png(app)
            {
                return Some(data);
            }
        }
        None
    }
}

/// 无需显示服务器，验证本机文件可在后台按比例缩小并编码为 PNG。
#[test]
fn absolute_icon_is_resized_without_a_display() {
    use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("示例.png");
    let source = Pixbuf::new(Colorspace::Rgb, true, 8, 128, 64).unwrap();
    source.fill(0x3465a4ff);
    std::fs::write(&path, source.save_to_bufferv("png", &[]).unwrap()).unwrap();
    let app = Desktop {
        icons: vec![path.to_str().unwrap().into()],
        ..Desktop::default()
    };
    let output = png(&app).unwrap();
    assert!(output.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(&output[16..24], &[0, 0, 0, 64, 0, 0, 0, 32]);
}
