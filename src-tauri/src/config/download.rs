//! 下载前记录目标版本，联网时不持有配置锁，提交时合并最新的用户设置。
use super::*;
use crate::mihomo::proxy;

/// 导入同一地址时沿用原订阅，刷新只更新指定 UUID。
pub(super) enum Target {
    Import {
        address: String,
        name: String,
        route: UpdateRoute,
    },
    Refresh(Uuid),
}

/// 地址、刷新时间与原文共同识别过期请求，手动编辑原文不会更新刷新时间。
#[derive(PartialEq)]
struct Revision {
    id: Uuid,
    updated_at: u64,
    address: String,
    /// 用户切换下载路径后，旧路径取得的响应不得覆盖新设置。
    route: UpdateRoute,
    raw: Option<Vec<u8>>,
}

impl Target {
    /// 在锁内查找目标，允许已有订阅的原文丢失后重新下载。
    fn revision(&self, store: &Storage, entries: &[Entry]) -> Result<Option<Revision>> {
        let current = match self {
            Self::Import { address, .. } => entries
                .iter()
                .find(|e| e.address().is_ok_and(|url| &url == address)),
            Self::Refresh(id) => entries.iter().find(|e| e.id == *id),
        };
        let Some(entry) = current else {
            return Ok(None);
        };
        let raw = match fs::read(store.profile(entry.id)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(_) => return Err("无法读取订阅文件".into()),
        };
        Ok(Some(Revision {
            id: entry.id,
            updated_at: entry.updated_at,
            address: entry.address()?,
            route: entry.route,
            raw,
        }))
    }
}

/// 下载期间允许切换代理。回锁后重新读取索引、偏好和覆盖，禁止复活已删除的订阅。
pub(super) fn run(
    store: &Storage,
    target: Target,
    fetch: impl FnOnce(&str, UpdateRoute) -> Result<(Vec<u8>, Value, String, Option<u32>)>,
) -> Result<Value> {
    let index = store.local.join("subscriptions.yml");
    let version = {
        let _guard = begin_change()?;
        // 与其他配置操作一致，全局设置不可读时不发起下载。
        store.read_settings()?;
        let entries: Vec<Entry> = read(&index)?;
        target.revision(store, &entries)?
    };
    let (address, route) = match &target {
        Target::Import { address, route, .. } => (address.as_str(), *route),
        Target::Refresh(_) => {
            let current = version.as_ref().ok_or("订阅不存在")?;
            (current.address.as_str(), current.route)
        }
    };
    let (bytes, usage, title, server_minutes) = fetch(address, route)?;
    let protected_url = secret::transform(address.as_bytes(), true)?;
    let _guard = begin_change()?;
    let entries: Vec<Entry> = read(&index)?;
    if target.revision(store, &entries)? != version {
        return Err("下载期间订阅已变更，请重试".into());
    }
    let id = version.map_or_else(Uuid::new_v4, |v| v.id);
    let old = entries.iter().find(|e| e.id == id);
    let (name, activate) = match target {
        Target::Import { name, .. } => (name, true),
        Target::Refresh(_) => (old.ok_or("订阅不存在")?.name.clone(), false),
    };
    let entry = Entry {
        id,
        name: if name.trim().is_empty() {
            title
        } else {
            name.trim().to_owned()
        },
        updated_at: timestamp(),
        protected_url,
        server_minutes,
        custom_minutes: old.and_then(|e| e.custom_minutes),
        route,
        usage,
    };
    save_profile(
        store,
        store.read_settings()?,
        entries,
        entry,
        bytes,
        activate,
    )
}

/// 本地导入和联网更新共用秒级更新时间。
pub(super) fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// 在配置锁内读取下载完成时的实际运行状态，纯 TUN 实例的端口对象也可能为空。
pub(super) fn save_profile(
    store: &Storage,
    settings: Settings,
    entries: Vec<Entry>,
    entry: Entry,
    bytes: Vec<u8>,
    activate: bool,
) -> Result<Value> {
    let running = proxy::status()["ports"].is_object();
    save_with(
        store,
        settings,
        entries,
        entry,
        bytes,
        activate,
        running.then_some(|plan| proxy::set(Ok(plan), false)),
    )
}

/// 只在切换到另一份订阅且没有入口时暂缓启用。刷新和重导当前订阅仍需与运行配置保持一致。
fn save_with(
    store: &Storage,
    mut settings: Settings,
    mut entries: Vec<Entry>,
    entry: Entry,
    bytes: Vec<u8>,
    activate: bool,
    apply: Option<impl FnOnce(proxy::Plan) -> Result<()>>,
) -> Result<Value> {
    let id = entry.id;
    validate_edit(store, id, &bytes)?;
    let current = settings.active_profile == Some(id);
    // 在写入前生成候选方案，避免缺少入口时改写当前订阅或向运行中的内核提交失败请求。
    let plan = if apply.is_some() && (activate || current) {
        let mut plan = proxy::plan(id, &bytes, store.overrides(id)?, &store.local)?;
        plan.system_proxy = settings.system_proxy;
        Some(plan)
    } else {
        None
    };
    let deferred = activate && !current && plan.as_ref().is_some_and(|p| !p.has_inbound());
    let activate = activate && !deferred;
    let index = store.local.join("subscriptions.yml");
    let profile = store.profile(id);
    let mut paths = vec![profile.as_path(), index.as_path()];
    if activate {
        settings.active_profile = Some(id);
        paths.push(store.settings.as_path());
    }
    if let Some(old) = entries.iter_mut().find(|e| e.id == id) {
        *old = entry;
    } else {
        entries.insert(0, entry);
    }
    transaction(
        &paths,
        || {
            store.write_raw(id, &bytes)?;
            save(&index, &entries)?;
            if activate {
                store.save_settings(&settings)?;
            }
            Ok(())
        },
        || {
            if !deferred && let (Some(apply), Some(plan)) = (apply, plan) {
                apply(plan)?;
            }
            Ok(())
        },
    )?;
    let mut view = store.view(&settings, &entries)?;
    if deferred {
        view["importNeedsInbound"] = json!(true);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "proxies: [{name: demo, type: ss}]\n";

    /// 仅在临时目录保存订阅，使用回调模拟已运行的内核，不操作本机网络。
    fn import_running(
        store: &Storage,
        id: Uuid,
        yaml: &str,
        apply: impl FnOnce(proxy::Plan) -> Result<()>,
    ) -> Result<Value> {
        save_with(
            store,
            store.read_settings()?,
            read(&store.local.join("subscriptions.yml"))?,
            Entry {
                id,
                name: "New".into(),
                updated_at: timestamp(),
                usage: Value::Null,
                protected_url: Vec::new(),
                server_minutes: None,
                custom_minutes: None,
                route: UpdateRoute::default(),
            },
            format!("{SAMPLE}{yaml}").into_bytes(),
            true,
            Some(apply),
        )
    }

    /// 在线导入无入口配置只新增订阅，重载后仍选中原订阅，补齐本地入口后可以切换。
    #[test]
    fn saves_without_switching_until_an_inbound_is_available() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let old = execute_in(
            &store,
            Request::ImportFile {
                content: format!("{SAMPLE}mixed-port: 7890\n"),
                name: "Old".into(),
            },
        )
        .unwrap();
        let settings = fs::read(&store.settings).unwrap();
        let id = Uuid::new_v4();
        let view = import_running(&store, id, "mixed-port: 0\ntun: {enable: false}", |_| {
            panic!("无入口时不应调用内核")
        })
        .unwrap();
        assert_eq!(view["importNeedsInbound"], true);
        assert_eq!(view["settings"], old["settings"]);
        assert_eq!(fs::read(&store.settings).unwrap(), settings);
        let loaded = execute_in(&store, Request::Load).unwrap();
        assert!(loaded.get("importNeedsInbound").is_none());
        assert_eq!(loaded["settings"], old["settings"]);
        assert_eq!(loaded["profiles"][0]["id"], json!(id));
        assert_eq!(loaded["profiles"][1], old["profiles"][0]);

        store.write_overrides(id, b"local: {port: 7891}").unwrap();
        let applied = std::cell::Cell::new(false);
        let view = import_running(&store, id, "", |plan| {
            assert!(plan.has_inbound());
            applied.set(true);
            Ok(())
        })
        .unwrap();
        assert!(applied.get());
        assert_eq!(view["settings"]["activeProfile"], json!(id));
        assert!(view.get("importNeedsInbound").is_none());
    }

    /// TUN 是有效入口。其他启用错误仍须回滚，不能被误报为已导入。
    #[test]
    fn failed_activation_still_rolls_back_import() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let id = Uuid::new_v4();
        let error = import_running(&store, id, "tun: {enable: true}", |plan| {
            assert!(plan.has_inbound());
            Err("模拟启用失败".into())
        })
        .unwrap_err();
        assert_eq!(error, "模拟启用失败");
        assert!(!store.profile(id).exists());
        assert!(!store.local.join("subscriptions.yml").exists());
        assert!(!store.settings.exists());
    }
}
