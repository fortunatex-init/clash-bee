//! 使用临时目录模拟订阅文件丢失、保存中断和下载期间的并发操作。
use super::*;

const SAMPLE: &str = "proxies: [{name: demo, type: ss}]\nmode: rule\n";

/// 旧索引缺少更新方式或选择跟随系统时均按直连读取，刷新使用各自保存的更新方式。
#[test]
fn update_route_is_scoped_and_compatible_with_old_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let local = import(&store, "local");
    let id = online(&store);
    let index = store.local.join("subscriptions.yml");
    let mut old: Value = read(&index).unwrap();
    old[0].as_object_mut().unwrap().remove("route");
    save(&index, &old).unwrap();
    let run = |value| execute_in(&store, serde_json::from_value(value).unwrap());
    assert_eq!(
        run(json!({"action":"load"})).unwrap()["profiles"][0]["route"],
        "direct"
    );
    old[0]["route"] = json!("system");
    save(&index, &old).unwrap();
    assert_eq!(
        run(json!({"action":"load"})).unwrap()["profiles"][0]["route"],
        "direct"
    );
    assert!(matches!(
        serde_json::from_value::<Request>(
            json!({"action":"import","address":"https://example.test","name":""})
        )
        .unwrap(),
        Request::Import {
            route: UpdateRoute::Direct,
            ..
        }
    ));
    assert!(
        serde_json::from_value::<Request>(
            json!({"action":"import","address":"https://example.test","name":"","route":"invalid"})
        )
        .is_err()
    );
    assert!(run(json!({"action":"updateProfile","id":local,"route":"bee"})).is_err());
    run(json!({"action":"updateProfile","id":id,"route":"bee","minutes":0})).unwrap();
    run(json!({"action":"updateProfile","id":id,"name":"changed"})).unwrap();
    let view = download::run(&store, download::Target::Refresh(id), |_, route| {
        assert_eq!(route, UpdateRoute::Bee);
        Ok((
            SAMPLE.as_bytes().to_vec(),
            Value::Null,
            "server".into(),
            Some(45),
        ))
    })
    .unwrap();
    assert_eq!(view["profiles"][0]["route"], "bee");
    assert_eq!(view["profiles"][0]["customMinutes"], 0);
    assert_eq!(view["profiles"][0]["name"], "changed");
    assert_eq!(view["profiles"][1]["route"], "direct");
    let stale = download::run(&store, download::Target::Refresh(id), |_, _| {
        run(json!({"action":"updateProfile","id":id,"route":"direct","minutes":null}))?;
        Ok((
            SAMPLE.replace("rule", "direct").into_bytes(),
            Value::Null,
            "stale".into(),
            None,
        ))
    });
    assert!(stale.is_err());
    let view = run(json!({"action":"load"})).unwrap();
    assert_eq!(view["profiles"][0]["route"], "direct");
    assert!(view["profiles"][0]["customMinutes"].is_null());
    assert_eq!(view["profiles"][0]["settings"]["mode"], "规则");
}

/// 首次导入即走用户选择的网络，同一地址再次导入保留 UUID 和本地周期。
#[test]
fn import_uses_selected_route_before_first_download() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let id = online(&store);
    execute_in(
        &store,
        serde_json::from_value(json!({"action":"updateProfile","id":id,"minutes":120})).unwrap(),
    )
    .unwrap();
    let target = |address: &str| download::Target::Import {
        address: address.into(),
        name: "Example".into(),
        route: UpdateRoute::Bee,
    };
    let fetch = |_: &str, route| {
        assert_eq!(route, UpdateRoute::Bee);
        Ok((
            SAMPLE.as_bytes().to_vec(),
            Value::Null,
            "server".into(),
            None,
        ))
    };
    let view = download::run(&store, target("https://example.test/other"), fetch).unwrap();
    assert_eq!(view["profiles"][0]["route"], "bee");
    assert_eq!(view["profiles"][1]["route"], "direct");
    let view = download::run(&store, target("https://example.test/profile"), fetch).unwrap();
    assert_eq!(view["profiles"][1]["id"], json!(id));
    assert_eq!(view["profiles"][1]["route"], "bee");
    assert_eq!(view["profiles"][1]["customMinutes"], 120);
}

/// 模拟一次正常网络响应，不读取用户订阅或访问外网。
fn online(store: &Storage) -> Uuid {
    let target = download::Target::Import {
        address: "https://example.test/profile".into(),
        name: "Online".into(),
        route: UpdateRoute::default(),
    };
    let view = download::run(store, target, |_, _| {
        Ok((
            SAMPLE.as_bytes().to_vec(),
            Value::Null,
            "Online".into(),
            Some(60),
        ))
    })
    .unwrap();
    serde_json::from_value(view["settings"]["activeProfile"].clone()).unwrap()
}

/// 下载挂起时，电源操作使用的锁必须可用，提交时不得覆盖间隔、选择或连接状态。
#[test]
fn refresh_releases_lock_and_preserves_intervening_changes() {
    use std::{sync::mpsc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let id = online(&store);
    remember_connection(&store, &json!({"ports":{"port":12345}})).unwrap();
    assert!(store.read_settings().unwrap().last_connected);
    let (ready, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            download::run(&store, download::Target::Refresh(id), move |_, _| {
                ready.send(()).unwrap();
                paused
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(|_| "下载阻塞配置写锁")?;
                Ok((
                    SAMPLE.replace("rule", "direct").into_bytes(),
                    Value::Null,
                    "New".into(),
                    Some(30),
                ))
            })
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let _guard = begin_change().unwrap();
            remember_connection(&store, &json!({"ports":null})).unwrap();
            execute_in(
                &store,
                serde_json::from_value(json!({"action":"updateProfile","id":id,"minutes":90}))
                    .unwrap(),
            )
            .unwrap();
            execute_in(
                &store,
                Request::Selection {
                    id,
                    change: SelectionChange::Field {
                        key: "mtu".into(),
                        value: json!(1400),
                    },
                },
            )
            .unwrap();
        }
        resume.send(()).unwrap();
        let view = worker.join().unwrap().unwrap();
        assert_eq!(view["settings"]["lastConnected"], false);
        assert_eq!(view["profiles"][0]["customMinutes"], 90);
        assert_eq!(view["profiles"][0]["serverMinutes"], 30);
        assert_eq!(view["profiles"][0]["selection"]["local"]["mtu"], 1400);
        assert_eq!(view["profiles"][0]["settings"]["mode"], "直连");
    });
}

/// 下载途中删除、修改原文或更换链接时丢弃旧响应，禁止覆盖新数据。
#[test]
fn rejects_stale_download_after_edit_address_change_or_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let id = online(&store);
    let path = store.profile(id);
    for action in ["edit", "address", "delete"] {
        let result = download::run(&store, download::Target::Refresh(id), |address, _| {
            match action {
                "edit" => replace(&path, SAMPLE.replace("rule", "global").as_bytes())?,
                "address" => {
                    execute_in(
                        &store,
                        serde_json::from_value(json!({
                            "action":"updateProfile", "id":id, "original":address,
                            "address":"https://example.test/new"
                        }))
                        .unwrap(),
                    )?;
                }
                _ => {
                    execute_in(&store, Request::Delete { id })?;
                }
            }
            Ok((SAMPLE.as_bytes().to_vec(), Value::Null, "old".into(), None))
        });
        assert_eq!(result.unwrap_err(), "下载期间订阅已变更，请重试");
        if action != "delete" {
            assert!(fs::read_to_string(&path).unwrap().contains("global"));
        }
    }
    assert!(!path.exists());
    assert_eq!(
        execute_in(&store, Request::Load).unwrap()["profiles"],
        json!([])
    );
}

/// 测试只操作自己的订阅目录，不启动真实转发实例。
fn fixture(dir: &tempfile::TempDir) -> Storage {
    Storage {
        settings: dir.path().join("settings.yml"),
        local: dir.path().join("data"),
    }
}

/// 按正常导入流程生成独立 UUID 和索引记录。
fn import(store: &Storage, name: &str) -> Uuid {
    let view = execute_in(
        store,
        Request::ImportFile {
            name: name.into(),
            content: SAMPLE.into(),
        },
    )
    .unwrap();
    serde_json::from_value(view["settings"]["activeProfile"].clone()).unwrap()
}

/// 非当前订阅丢失、原文或覆盖损坏时，健康订阅仍可使用且删除时跳过坏记录。
#[test]
fn isolates_broken_profiles_and_skips_them_on_delete() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let a = import(&store, "A");
    let b = import(&store, "B");
    let c = import(&store, "C");
    fs::remove_file(store.profile(b)).unwrap();
    let view = execute_in(&store, Request::Load).unwrap();
    assert_eq!(view["profiles"].as_array().unwrap().len(), 2);
    assert_eq!(view["unavailableProfiles"][0]["id"], json!(b));
    assert_eq!(view["settings"]["activeProfile"], json!(c));
    assert!(execute_in(&store, Request::Activate { id: b }).is_err());
    let next = execute_in(&store, Request::Delete { id: c }).unwrap();
    assert_eq!(next["settings"]["activeProfile"], json!(a));
    replace(&store.profile(b), b"bad: [").unwrap();
    assert_eq!(
        execute_in(&store, Request::Load).unwrap()["profiles"][0]["id"],
        json!(a)
    );
    replace(&store.profile(b), SAMPLE.as_bytes()).unwrap();
    replace(&store.selection(b), b"bad: [").unwrap();
    let next = execute_in(&store, Request::Delete { id: a }).unwrap();
    assert_eq!(next["profiles"], json!([]));
    assert!(next["settings"]["activeProfile"].is_null());
    assert_eq!(next["unavailableProfiles"][0]["name"], "B");
    let empty = execute_in(&store, Request::Delete { id: b }).unwrap();
    assert_eq!(empty["unavailableProfiles"], json!([]));
}

/// 当前项损坏不能启动恢复、偷偷改选或覆盖用户的原有选择。
#[test]
fn broken_active_profile_recovers_without_rewriting_settings() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    import(&store, "A");
    let b = import(&store, "B");
    remember_connection(&store, &json!({"ports":{"port":12345}})).unwrap();
    let original = fs::read(&store.settings).unwrap();
    fs::remove_file(store.profile(b)).unwrap();
    let view = execute_in(&store, Request::Load).unwrap();
    assert!(view["settings"]["activeProfile"].is_null());
    assert_eq!(view["settings"]["lastConnected"], false);
    assert_eq!(view["profiles"][0]["name"], "A");
    assert_eq!(fs::read(&store.settings).unwrap(), original);
    replace(&store.profile(b), SAMPLE.as_bytes()).unwrap();
    let view = execute_in(&store, Request::Load).unwrap();
    assert_eq!(view["settings"]["activeProfile"], json!(b));
    assert_eq!(view["settings"]["lastConnected"], true);
    assert_eq!(view["unavailableProfiles"], json!([]));
}

/// 离线多文件操作中途失败时，恢复已改写的文件并移除新建的文件。
#[test]
fn offline_commit_rolls_back_partial_writes() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let path = store.profile(Uuid::new_v4());
    let index = store.local.join("subscriptions.yml");
    replace(&index, b"[]").unwrap();
    let result = commit(&store, false, &[&path, &index, &store.settings], || {
        replace(&path, SAMPLE.as_bytes())?;
        replace(&index, b"changed")?;
        Err("write failed".into())
    });
    assert_eq!(result.unwrap_err(), "write failed");
    assert_eq!(fs::read(index).unwrap(), b"[]");
    assert!(!path.exists() && !store.settings.exists());
}

/// Windows 占用索引时，即使已经替换原文也要逐字节回滚，解除占用后可以重试。
#[cfg(windows)]
#[test]
fn failed_refresh_restores_original_yaml_and_allows_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    let id = online(&store);
    let path = store.profile(id);
    let index = store.local.join("subscriptions.yml");
    let original = fs::read(&index).unwrap();
    let original_profile = fs::read(&path).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&index)
        .unwrap();
    let refresh = || {
        download::run(&store, download::Target::Refresh(id), |_, _| {
            Ok((
                SAMPLE.replace("rule", "direct").into_bytes(),
                Value::Null,
                "New".into(),
                Some(30),
            ))
        })
    };
    let result = refresh();
    drop(held);
    assert_eq!(result.unwrap_err(), "保存配置失败");
    assert_eq!(fs::read(&index).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), original_profile);
    assert_eq!(store.yaml(id).unwrap(), SAMPLE);
    assert_ne!(fs::read(&path).unwrap(), SAMPLE.as_bytes());
    let view = refresh().unwrap();
    assert_eq!(view["profiles"][0]["settings"]["mode"], "直连");
    assert_eq!(view["profiles"][0]["serverMinutes"], 30);
}

/// Windows 占用全局设置时，真实文件导入的最后一步失败也不能留下索引或孤立原文。
#[cfg(windows)]
#[test]
fn failed_import_keeps_previous_profile_and_index() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(&dir);
    import(&store, "A");
    let before = execute_in(&store, Request::Load).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&store.settings)
        .unwrap();
    let result = execute_in(
        &store,
        Request::ImportFile {
            name: "B".into(),
            content: SAMPLE.into(),
        },
    );
    drop(held);
    assert!(result.is_err());
    assert_eq!(execute_in(&store, Request::Load).unwrap(), before);
    assert_eq!(
        fs::read_dir(store.local.join("profiles")).unwrap().count(),
        1
    );
}
