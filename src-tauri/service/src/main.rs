//! 独立的 Windows TUN 服务入口，服务的生命周期由 SCM 负责。
#![cfg_attr(windows, windows_subsystem = "windows")]

/// 只运行固定的服务分派入口，不允许借用服务进程执行桌面命令。
#[cfg(windows)]
fn main() {
    std::process::exit(clash_bee::run_windows_service());
}

/// 非 Windows 工作区检查不启动任何系统操作。
#[cfg(not(windows))]
fn main() {
    eprintln!("Clash Bee TUN 服务仅支持 Windows");
}
