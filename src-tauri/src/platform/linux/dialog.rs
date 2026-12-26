//! 用应用已初始化的 GTK 打开保存窗口，避免 XFCE 缺少桌面门户时静默取消。
use crate::config::Language;
use gtk::{FileChooserAction, FileChooserDialog, FileFilter, ResponseType, glib, prelude::*};
use std::{path::PathBuf, sync::mpsc};

const FAILED: &str = "无法打开文件保存窗口，请检查桌面会话";

/// 各导出入口只传入文件名和显示语言。目录保护、加密和写入仍由原调用方完成。
pub(crate) enum SaveDialog {
    Logs,
    Profile,
    Backup,
}

impl SaveDialog {
    /// 标题和筛选器随导出类型切换，自动语言跟随 GTK 当前语言环境。
    pub(crate) fn choose(
        self,
        name: String,
        language: &Language,
    ) -> Result<Option<PathBuf>, String> {
        let english = match language {
            Language::Auto => !glib::language_names()
                .first()
                .is_some_and(|lang| lang.starts_with("zh")),
            Language::Zh => false,
            Language::En => true,
        };
        let (zh, en, label, patterns): (_, _, _, &'static [&'static str]) = match self {
            Self::Logs => (
                "导出日志",
                "Export logs",
                "Log (*.log, *.txt)",
                &["*.log", "*.txt"],
            ),
            Self::Profile => (
                "导出订阅文件",
                "Export profile",
                "YAML (*.yml, *.yaml)",
                &["*.yml", "*.yaml"],
            ),
            Self::Backup => (
                "导出加密备份",
                "Export encrypted backup",
                "Clash Bee (*.cbbackup)",
                &["*.cbbackup"],
            ),
        };
        let title = if english { en } else { zh };
        save_path(name, english, title, label, patterns)
    }
}

/// 导出请求来自工作线程。主线程异步响应用户选择，只有明确取消才返回空路径。
fn save_path(
    name: String,
    english: bool,
    title: &'static str,
    label: &'static str,
    patterns: &'static [&'static str],
) -> Result<Option<PathBuf>, String> {
    if !gtk::is_initialized() || gtk::is_initialized_main_thread() {
        return Err(FAILED.into());
    }
    let (tx, rx) = mpsc::channel();
    glib::idle_add_once(move || {
        if !gtk::is_initialized_main_thread() {
            return;
        }
        let parent = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.is_active());
        let (cancel, save) = if english {
            ("Cancel", "Save")
        } else {
            ("取消", "保存")
        };
        let dialog = FileChooserDialog::with_buttons(
            Some(title),
            parent.as_ref(),
            FileChooserAction::Save,
            &[(cancel, ResponseType::Cancel), (save, ResponseType::Accept)],
        );
        dialog.set_modal(true);
        dialog.set_do_overwrite_confirmation(true);
        dialog.set_current_name(&name.replace('\0', "_"));
        let filter = FileFilter::new();
        filter.set_name(Some(label));
        for pattern in patterns {
            filter.add_pattern(pattern);
        }
        dialog.add_filter(filter);
        dialog.connect_response(move |dialog, response| {
            let result = match response {
                ResponseType::Accept => {
                    dialog.filename().map(Some).ok_or_else(|| FAILED.to_owned())
                }
                ResponseType::Cancel | ResponseType::DeleteEvent => Ok(None),
                _ => Err(FAILED.into()),
            };
            let _ = tx.send(result);
            // SAFETY: 只在 GTK 主线程销毁本次创建的窗口，之后不再访问它。
            unsafe { dialog.destroy() };
        });
        dialog.present();
    });
    rx.recv().map_err(|_| FAILED)?
}
