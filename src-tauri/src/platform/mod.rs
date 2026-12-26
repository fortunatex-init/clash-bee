//! 桌面网络只允许转向本应用已就绪的回环端口。测试环境不能写入宿主系统。
pub(crate) mod interface;
pub(crate) mod sockets;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as native;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as native;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as native;

#[cfg(target_os = "linux")]
pub(crate) use linux::dialog::SaveDialog;
#[cfg(target_os = "linux")]
pub(crate) use linux::tun;
pub(crate) use native::icons;

type Result<T> = std::result::Result<T, String>;

/// Windows 对各级路径的设备名忽略大小写、扩展名和尾随空格，备份迁移后也要能安全使用。
pub(crate) fn device_name(part: &str) -> bool {
    let name = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        name.as_str(),
        "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
    ) || name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// 隔离目录供调试进程和自动化使用。真实网络的写入口都必须经过此检查。
pub fn allow_network_change() -> Result<()> {
    if cfg!(test) || (cfg!(debug_assertions) && std::env::var_os("CLASH_BEE_TEST_DIR").is_some()) {
        return Err("隔离测试不会更改系统代理或启用 TUN".into());
    }
    Ok(())
}

/// 只读当前桌面代理，既不改变会话所有权，也不把代理地址和认证信息返回给界面。
pub(crate) fn proxy_state(port: Option<u16>) -> &'static str {
    if allow_network_change().is_err() {
        return "unknown";
    }
    native::System
        .read()
        .map(|settings| native::classify_proxy(&settings, port))
        .unwrap_or("unknown")
}

/// 系统代理使用 IPv4 回环端口，只认本机地址，不发起额外的域名解析。
fn proxy_matches(host: &str, actual: Option<u16>, expected: Option<u16>) -> bool {
    expected.is_some_and(|port| port != 0 && Some(port) == actual)
        && (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost"))
}

/// 启用前校验权限，避免中途打断现有转发。禁用时不做权限拦截。
pub fn check_tun() -> Result<()> {
    allow_network_change()?;
    #[cfg(windows)]
    windows::check_admin()?;
    Ok(())
}

/// 平台只负责本机设置的读写。保存和还原都不接受前端传入的任意代理地址。
pub(crate) trait Backend {
    type Settings: PartialEq + Clone;
    fn read(&self) -> Result<Self::Settings>;
    /// 默认连接上下文无需重新定位。按服务区分代理的平台必须读取原服务。
    fn read_for(&self, _original: &Self::Settings) -> Result<Self::Settings> {
        self.read()
    }
    fn target(&self, before: &Self::Settings, port: u16) -> Result<Self::Settings>;
    /// 用户确认接管残留代理后，断开时把系统代理关回未启用状态。
    fn released(&self, current: &Self::Settings) -> Result<Self::Settings>;
    fn write(&self, value: &Self::Settings) -> Result<()>;
}

/// before 是首次接管前的快照。换端口时只更新 installed，不能覆盖最初备份。
struct Owned<S> {
    before: S,
    installed: S,
}

/// 只在本次会话仍拥有系统代理时恢复，不能覆盖用户或其他代理软件后续的修改。
pub(crate) struct Proxy<B: Backend> {
    backend: B,
    owned: Option<Owned<B::Settings>>,
    /// 仅在本次接管后回读到不同设置时标记，供界面区分外部变更与正常关闭。
    changed_externally: bool,
}
pub type SystemProxy = Proxy<native::System>;

impl<B: Backend> Proxy<B> {
    pub const fn new(backend: B) -> Self {
        Self {
            backend,
            owned: None,
            changed_externally: false,
        }
    }

    /// 只报告已经确认的变更，不额外读取或修改系统设置。
    pub fn changed_externally(&self) -> bool {
        self.changed_externally
    }

    /// 检测到外部接管后立即放弃所有权。重新开启必须由用户明确操作。
    pub fn active(&mut self) -> Result<bool> {
        if let Some(record) = &self.owned {
            if self.backend.read_for(&record.installed)? == record.installed {
                return Ok(true);
            }
            self.owned = None;
            self.changed_externally = true;
        }
        Ok(false)
    }

    /// 写入前记下旧值，写入后回读核对。平台拒绝应用时尽可能恢复本次变动。
    /// `adopt` 仅在用户确认自动处理后为真，此时认领已经指向本端口的系统代理。
    pub fn enable(&mut self, port: u16, explicit: bool, adopt: bool) -> Result<()> {
        if !explicit && self.owned.is_none() {
            return Ok(());
        }
        let current = match &self.owned {
            Some(record) => self.backend.read_for(&record.installed)?,
            None => self.backend.read()?,
        };
        if self.owned.as_ref().is_some_and(|o| o.installed != current) {
            self.owned = None;
            self.changed_externally = true;
            if !explicit {
                return Ok(());
            }
        }
        let target = self.backend.target(&current, port)?;
        if current == target && self.owned.is_some() {
            return Ok(());
        }
        if current == target {
            if !adopt {
                return Err("系统代理已指向该端口，请检查其他代理程序".into());
            }
            // 残留设置已经等于目标，无需再写一次。断开时关闭代理，避免继续指向已停止的端口。
            self.owned = Some(Owned {
                before: self.backend.released(&current)?,
                installed: current,
            });
            self.changed_externally = false;
            return Ok(());
        }
        self.install(current, target)?;
        self.changed_externally = false;
        Ok(())
    }

    /// 提交一次端口变更或临时释放，始终保留会话开始前的系统快照。
    fn install(&mut self, current: B::Settings, target: B::Settings) -> Result<()> {
        let result = self.backend.write(&target);
        let observed = self
            .backend
            .read_for(&target)
            .or_else(|_| self.backend.read_for(&target));
        if result.is_err() || observed.as_ref() != Ok(&target) {
            // 回读失败时保留原始快照，恢复操作会再次核对所有权，避免盲目写回。
            if observed.is_err() || observed.as_ref() == Ok(&target) {
                let previous = self.owned.take();
                let before = previous
                    .as_ref()
                    .map(|o| o.before.clone())
                    .unwrap_or_else(|| current.clone());
                self.owned = Some(Owned {
                    before,
                    installed: target.clone(),
                });
                let actual = self.backend.read_for(&target)?;
                if actual == target {
                    self.backend.write(&current)?;
                }
                self.owned = previous;
            }
            return Err("系统代理未能生效，请检查系统网络设置".into());
        }
        let before = self.owned.take().map(|o| o.before).unwrap_or(current);
        self.owned = Some(Owned {
            before,
            installed: target,
        });
        Ok(())
    }

    /// 系统代理和内核缓存一起提交。发布失败要退回上一代端口，停机才恢复最早的系统设置。
    pub fn publish<T>(
        &mut self,
        port: Option<u16>,
        initial: bool,
        adopt: bool,
        publish: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let previous = self.owned.as_ref().map(|record| record.installed.clone());
        if let Some(port) = port {
            self.enable(port, initial, adopt)?;
        } else if self.active()?
            && let Some(record) = &self.owned
        {
            // 纯 TUN 或独立监听器不使用 HTTP 系统代理。确认发布前仍保留回滚所需的快照。
            self.install(record.installed.clone(), record.before.clone())?;
        }
        match publish() {
            Ok(active) => {
                if port.is_none() {
                    self.owned = None;
                }
                Ok(active)
            }
            Err(error) => {
                if let Some(previous) = previous {
                    // 发布期间外部程序可能已经接管，写回前必须重新确认所有权。
                    if self.active()?
                        && let Some(record) = &self.owned
                        && record.installed != previous
                        && let Err(rollback) = self.install(record.installed.clone(), previous)
                    {
                        self.restore()?;
                        return Err(rollback);
                    }
                } else {
                    self.restore()?;
                }
                Err(error)
            }
        }
    }

    /// 关闭、退出和内核异常时共用。失败保留快照，允许下次重试。
    pub fn restore(&mut self) -> Result<()> {
        if !self.active()? {
            self.changed_externally = false;
            return Ok(());
        }
        if let Some(record) = &self.owned {
            self.backend.write(&record.before)?;
            if self.backend.read_for(&record.before)? != record.before {
                return Err("系统代理恢复失败，请检查系统网络设置".into());
            }
        }
        self.owned = None;
        Ok(())
    }
}

impl SystemProxy {
    pub const fn desktop() -> Self {
        Self::new(native::System)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// 只在内存验证接管和恢复逻辑，任何测试都不会调用桌面设置写接口。
    struct Memory {
        current: std::rc::Rc<Cell<u16>>,
        fail: Cell<bool>,
    }
    impl Backend for Memory {
        type Settings = u16;
        fn read(&self) -> Result<u16> {
            Ok(self.current.get())
        }
        fn target(&self, _: &u16, port: u16) -> Result<u16> {
            Ok(port)
        }
        fn released(&self, _: &u16) -> Result<u16> {
            Ok(0)
        }
        fn write(&self, value: &u16) -> Result<()> {
            if self.fail.get() {
                return Err("denied".into());
            }
            self.current.set(*value);
            Ok(())
        }
    }

    #[test]
    fn port_change_keeps_original_and_restores_once() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(1080)),
            fail: Cell::new(false),
        });
        p.enable(8123, true, false).unwrap();
        p.enable(8124, false, false).unwrap();
        assert_eq!(p.backend.current.get(), 8124);
        p.backend.fail.set(true);
        assert!(p.restore().is_err());
        p.backend.fail.set(false);
        p.restore().unwrap();
        assert_eq!(p.backend.current.get(), 1080);
        p.restore().unwrap();
        assert!(!p.active().unwrap());
    }

    #[test]
    fn never_reclaim_external_proxy_during_refresh_or_shutdown() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(1080)),
            fail: Cell::new(false),
        });
        p.enable(8123, true, false).unwrap();
        p.backend.current.set(5000);
        p.enable(8124, false, false).unwrap();
        assert!(p.changed_externally());
        p.restore().unwrap();
        assert!(!p.changed_externally());
        assert_eq!(p.backend.current.get(), 5000);
        p.enable(8125, true, false).unwrap();
        p.restore().unwrap();
        assert_eq!(p.backend.current.get(), 5000);
    }

    /// 轮询识别外部修改后持续提示，直到用户主动重新接管或关闭。
    #[test]
    fn external_change_survives_polling_until_explicit_enable() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(1080)),
            fail: Cell::new(false),
        });
        assert!(!p.changed_externally());
        p.enable(8123, true, false).unwrap();
        p.backend.current.set(5000);
        for _ in 0..2 {
            assert!(!p.active().unwrap());
            assert!(p.changed_externally());
            assert_eq!(p.backend.current.get(), 5000);
        }
        p.enable(8123, true, false).unwrap();
        assert!(!p.changed_externally());
        assert!(p.active().unwrap());
    }

    /// 新端口遭拒不能导致丢失已有代理的恢复能力。
    #[test]
    fn rejected_retarget_preserves_original_snapshot() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(1080)),
            fail: Cell::new(false),
        });
        p.enable(8123, true, false).unwrap();
        p.backend.fail.set(true);
        assert!(p.enable(8124, false, false).is_err());
        assert_eq!(p.backend.current.get(), 8123);
        p.backend.fail.set(false);
        p.restore().unwrap();
        assert_eq!(p.backend.current.get(), 1080);
    }

    /// 模拟新内核已经监听、缓存发布却失败的时刻，不触碰真实系统代理。
    #[test]
    fn failed_publish_restores_live_port_then_original_settings() {
        for next in [Some(8124), None] {
            let mut p = Proxy::new(Memory {
                current: std::rc::Rc::new(Cell::new(1080)),
                fail: Cell::new(false),
            });
            p.enable(8123, true, false).unwrap();
            let failed = p.publish(next, false, false, || Err::<(), _>("publish".into()));
            assert_eq!(failed.unwrap_err(), "publish");
            assert!(p.active().unwrap());
            assert_eq!(p.backend.current.get(), 8123);
            p.restore().unwrap();
            assert_eq!(p.backend.current.get(), 1080);
        }
    }

    /// 无兼容端口的方案成功接替后应释放代理。首次连接发布失败也不能留下占用。
    #[test]
    fn switching_to_tun_releases_proxy_and_first_publish_can_fail() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(1080)),
            fail: Cell::new(false),
        });
        assert!(
            p.publish(Some(8123), true, false, || Err::<(), _>("failed".into()))
                .is_err()
        );
        assert_eq!(p.backend.current.get(), 1080);
        p.publish(Some(8123), true, false, || Ok(())).unwrap();
        p.publish(None, false, false, || Ok(())).unwrap();
        assert_eq!(p.backend.current.get(), 1080);
        assert!(!p.active().unwrap());
        assert!(!p.changed_externally());
    }

    /// 新端口发布过程中被其他程序接管时，不得把旧端口或原始设置写回。
    #[test]
    fn failed_publish_does_not_override_external_changes() {
        let current = std::rc::Rc::new(Cell::new(1080));
        let mut p = Proxy::new(Memory {
            current: current.clone(),
            fail: Cell::new(false),
        });
        for next in [Some(8124), None] {
            p.enable(8123, true, false).unwrap();
            let failed = p.publish(next, false, false, || {
                assert_eq!(current.get(), next.unwrap_or(1080));
                current.set(5000);
                Err::<(), _>("failed".into())
            });
            assert!(failed.is_err());
            assert!(!p.active().unwrap());
            p.restore().unwrap();
            assert_eq!(current.get(), 5000);
            current.set(1080);
        }
    }

    /// 未确认时拒绝认领残留代理。用户选择自动处理后接管，断开再关闭系统代理。
    #[test]
    fn adopt_existing_proxy_only_after_confirmation() {
        let mut p = Proxy::new(Memory {
            current: std::rc::Rc::new(Cell::new(8123)),
            fail: Cell::new(false),
        });
        assert_eq!(
            p.enable(8123, true, false).unwrap_err(),
            "系统代理已指向该端口，请检查其他代理程序"
        );
        assert_eq!(p.backend.current.get(), 8123);
        p.enable(8123, true, true).unwrap();
        assert!(p.active().unwrap());
        p.restore().unwrap();
        assert_eq!(p.backend.current.get(), 0);
    }

    #[test]
    fn tests_cannot_write_host_network() {
        assert!(check_tun().is_err());
        assert!(allow_network_change().is_err());
        assert_eq!(proxy_state(Some(7890)), "unknown");
    }

    /// 外部主机、错误端口、缺少 HTTP 入口都不能当成本应用的回环代理。
    #[test]
    fn proxy_requires_local_host_and_known_port() {
        assert!(proxy_matches("127.0.0.1", Some(7890), Some(7890)));
        assert!(proxy_matches("LOCALHOST", Some(7890), Some(7890)));
        assert!(!proxy_matches("127.0.0.1.example", Some(7890), Some(7890)));
        assert!(!proxy_matches("127.0.0.1", Some(7891), Some(7890)));
        assert!(!proxy_matches("127.0.0.1", None, None));
    }
}
