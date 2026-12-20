//! 使用临时目录验证分时计量与两个页面的独立清理。
use super::*;
use std::fs;

/// 直接核对数据库的两个方向和旧合计，避免仅比较页面总量而漏掉方向颠倒。
fn rank(db: &rusqlite::Connection, hour: u64, kind: &str, key: &str) -> (u64, u64, u64) {
    db.query_row(
        "SELECT upload,download,legacy_bytes FROM traffic_ranks WHERE hour=? AND kind=? AND key=?",
        rusqlite::params![hour, kind, key],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

/// 新库只建立当前结构。目录中偶然出现的 JSON 不能影响统计或被重命名。
#[test]
fn sqlite_is_the_only_statistics_source() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let unrelated = local.join("traffic.json");
    fs::write(&unrelated, b"unrelated").unwrap();
    for _ in 0..2 {
        let db = storage::open(local).unwrap();
        assert!(!db.table_exists(None, "migrations").unwrap());
        assert!(storage::range(&db, 0, u64::MAX).unwrap().is_empty());
    }
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
}

/// 应用归属修正只能转走新连接的两个方向，不得丢失已保存的不分方向合计。
#[test]
fn directional_credits_do_not_move_legacy_totals() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let db = storage::open(local).unwrap();
    db.execute_batch(
        "INSERT INTO traffic_hours VALUES(3600,30,70,100,0);
        INSERT INTO traffic_ranks(hour,kind,key,name,process,legacy_bytes) VALUES
        (3600,'app','node','Node.js','node.exe',45),
        (3600,'host','a.test','','',45),(3600,'node','DIRECT','','',45);",
    )
    .unwrap();
    let mut recorder = history::Recorder::default();
    for (app, up, down) in [
        ("node", 3, 7),
        ("node", 5, 15),
        ("editor", 8, 22),
        ("editor", 8, 22),
    ] {
        let mut s: Snapshot = serde_json::from_value(json!({
            "uploadTotal":up,"downloadTotal":down,
            "connections":[{"id":"one","upload":up,"download":down,"chains":["DIRECT"],
                "metadata":{"process":"node.exe","host":"a.test"}}]
        }))
        .unwrap();
        s.connections.as_mut().unwrap()[0].owner = Owner {
            key: app.into(),
            name: app.into(),
        };
        recorder.sample(local, &s, 3600000, 1.0, false).unwrap();
        if app == "node" {
            assert_eq!(rank(&db, 3600, "app", "node"), (up, down, 45));
        }
    }
    let db = storage::open(local).unwrap();
    assert_eq!(rank(&db, 3600, "app", "node"), (0, 0, 45));
    assert_eq!(rank(&db, 3600, "app", "editor"), (8, 22, 0));
    assert_eq!(rank(&db, 3600, "host", "a.test"), (8, 22, 45));
    assert_eq!(rank(&db, 3600, "node", "DIRECT"), (8, 22, 45));
    let hours = storage::range(&db, 0, 7200).unwrap();
    assert_eq!(hours[&3600].apps.values().sum::<u64>(), 75);
    assert_eq!(hours[&3600].hosts["a.test"], 75);
    assert_eq!(hours[&3600].nodes["DIRECT"], 75);
}

/// 清空统计后，重开数据库不会还原已清空的数据。
#[test]
fn clear_changes_only_history() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    fs::write(local.join("settings.yml"), b"dark: true").unwrap();
    let hour = chrono::Utc::now().timestamp() as u64 / 3600 * 3600;
    let db = storage::open(local).unwrap();
    let mut h = Hour {
        down: 90,
        direct: 90,
        ..Default::default()
    };
    for (ranks, key) in [
        (&mut h.apps, "brand:steam"),
        (&mut h.hosts, "a.test"),
        (&mut h.nodes, "DIRECT"),
    ] {
        ranks.insert(key.into(), Bytes { up: 0, down: 90 });
    }
    storage::add_sample(&db, hour, &h).unwrap();
    let summary = view(local, None, None).unwrap();
    assert!(summary.get("hours").is_none());
    assert_eq!(summary["today"]["down"], 90);
    let hours = storage::range(&db, 0, u64::MAX).unwrap();
    assert_eq!(rank(&db, hour, "app", "brand:steam"), (0, 90, 0));
    assert_eq!(hours[&hour].apps["brand:steam"], 90);
    assert_eq!(hours[&hour].nodes["DIRECT"], 90);
    assert_eq!(hours[&hour].hosts["a.test"], 90);
    clear(local).unwrap();
    assert_eq!(
        view(local, None, None).unwrap()["today"],
        json!({"up":0,"down":0})
    );
    assert_eq!(
        view(local, Some(0), Some(u64::MAX)).unwrap()["hours"],
        json!([])
    );
    let again = storage::open(local).unwrap();
    assert!(storage::range(&again, 0, u64::MAX).unwrap().is_empty());
    assert_eq!(
        again
            .query_row("SELECT count(*) FROM traffic_ranks", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(fs::read(local.join("settings.yml")).unwrap(), b"dark: true");
}

/// 今日从本机零点开始，与过去 24 小时及未来时间的记录分开。
#[test]
fn today_uses_local_day_and_both_directions() {
    use chrono::{Local, TimeZone};
    let now = Local
        .with_ymd_and_hms(2026, 1, 16, 12, 30, 0)
        .single()
        .unwrap();
    let hour = now.timestamp() as u64 / 3600 * 3600;
    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::load(dir.path()).unwrap();
    for (time, up, down) in [
        (hour - 18 * 3600, 100, 200),
        (hour - 3600, 3, 5),
        (hour, 7, 11),
        (hour + 3600, 100, 200),
    ] {
        storage::add_sample(
            &archive.db,
            time,
            &Hour {
                up,
                down,
                ..Default::default()
            },
        )
        .unwrap();
    }
    assert_eq!(archive.today(now).unwrap(), (10, 16));
}

/// 控制器的空列表显示为零，空闲连接也属于当前连接。
#[test]
fn count_includes_idle_connections() {
    let empty: Snapshot = serde_json::from_value(json!({"connections":null})).unwrap();
    let live: Snapshot = serde_json::from_value(json!({"connections":[
        {"id":"idle"}, {"id":"busy","download":32}
    ]}))
    .unwrap();
    assert_eq!(empty.connection_count(), 0);
    assert_eq!(live.connection_count(), 2);
}

/// 连接增量、未归属流量和内核计数重置不应导致重复统计。
#[test]
fn totals_and_ranks_use_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = history::Recorder::default();
    for (total, node) in [(100, "DIRECT"), (145, "Node A"), (145, "Node A")] {
        let mut s:Snapshot=serde_json::from_value(json!({"downloadTotal":total,"connections":[
                {"id":"one","metadata":{"process":"app.exe","host":"test.local"},"download":total,"chains":[node,"Group"]}
            ]})).unwrap();
        s.identify();
        b.sample(dir.path(), &s, 3600000, 1.0, false).unwrap();
    }
    b.sample(
        dir.path(),
        &Snapshot {
            upload_total: 8,
            ..Default::default()
        },
        3600000,
        1.0,
        false,
    )
    .unwrap();
    let db = storage::open(dir.path()).unwrap();
    let hour = storage::range(&db, 0, u64::MAX)
        .unwrap()
        .remove(&3600)
        .unwrap();
    assert_eq!(
        (hour.direct, hour.proxy, hour.up, hour.down),
        (100, 45, 8, 145)
    );
    assert_eq!(hour.apps.values().copied().collect::<Vec<_>>(), [145]);
    assert_eq!(hour.app_labels.values().next().unwrap().process, "app.exe");
    assert_eq!(hour.hosts["test.local"], 145);
    assert_eq!(hour.nodes["Node A"], 45);
}
/// 主程序与辅助进程共用排行，不保存进程路径。重启后按同一应用读取累计值。
#[test]
fn grouped_apps_keep_totals() {
    let dir = tempfile::tempdir().unwrap();
    let db = storage::open(dir.path()).unwrap();
    let mut b = history::Recorder::default();
    // Windows 可从安装目录识别内置 Node，Unix 使用原生程序名，避免依赖本机进程树。
    #[cfg(windows)]
    let cursor = json!({"process":"node.exe","processPath":r"D:\Private\Cursor\resources\node.exe","host":"b.test"});
    #[cfg(unix)]
    let cursor = json!({"process":"cursor","processPath":"/Private/cursor","host":"b.test"});
    let mut snapshot:Snapshot=serde_json::from_value(json!({"downloadTotal":60,"connections":[
            {"id":"test-alpha","metadata":{"process":"Steam.exe","processPath":r"C:\Private\Steam\Steam.exe","host":"a.test"},"download":10,"chains":["DIRECT"]},
            {"id":"test-beta","metadata":{"process":"SteamWebHelper.exe","host":"a.test"},"download":20,"chains":["DIRECT"]},
            {"id":"test-gamma","metadata":cursor,"download":30,"chains":["HK"]}
        ]})).unwrap();
    snapshot.identify();
    b.sample(dir.path(), &snapshot, 3600000, 1.0, false)
        .unwrap();
    let hour = storage::range(&db, 0, u64::MAX)
        .unwrap()
        .remove(&3600)
        .unwrap();
    assert_eq!(hour.apps.len(), 2);
    assert_eq!(hour.apps["brand:steam"], 30);
    assert_eq!(hour.apps["brand:cursor"], 30);
    assert_eq!(hour.apps.values().sum::<u64>(), hour.down);
    assert_eq!(hour.hosts["a.test"], 30);
    assert_eq!(hour.nodes["HK"], 30);
    let text = serde_json::to_string(&hour).unwrap();
    assert!(!text.contains("Private") && !text.contains("test-alpha"));
    let restored: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(restored["appLabels"]["brand:cursor"]["name"], "Cursor");
}

/// 先有流量、后识别宿主时仅转移本连接本小时的额度，不影响另一个使用同一运行时的程序。
#[test]
fn reassign_only_this_connections_current_hour() {
    let dir = tempfile::tempdir().unwrap();
    let db = storage::open(dir.path()).unwrap();
    let mut b = history::Recorder::default();
    let sample = |host: &str, bytes: u64| {
        let mut s: Snapshot =
            serde_json::from_value(json!({"downloadTotal":bytes+10,"connections":[
                {"id":"one","metadata":{"process":"node.exe"},"download":bytes},
                {"id":"two","metadata":{"process":"node.exe"},"download":10}
            ]}))
            .unwrap();
        for (row, key) in s
            .connections
            .as_mut()
            .unwrap()
            .iter_mut()
            .zip([host, "node"])
        {
            row.owner = Owner {
                key: key.into(),
                name: key.into(),
            };
        }
        s
    };
    b.sample(dir.path(), &sample("node", 80), 3600000, 1.0, false)
        .unwrap();
    b.sample(dir.path(), &sample("editor", 80), 3600100, 1.0, false)
        .unwrap();
    let first = storage::range(&db, 0, u64::MAX)
        .unwrap()
        .remove(&3600)
        .unwrap();
    assert_eq!(first.apps["editor"], 80);
    assert_eq!(first.apps["node"], 10);
    b.sample(dir.path(), &sample("editor", 90), 7200000, 1.0, false)
        .unwrap();
    b.sample(dir.path(), &sample("studio", 100), 7200100, 1.0, false)
        .unwrap();
    let next = storage::range(&db, 0, u64::MAX)
        .unwrap()
        .remove(&7200)
        .unwrap();
    assert_eq!(first.apps.values().sum::<u64>(), 90);
    assert_eq!(next.apps["studio"], 20);
    assert_eq!(next.apps.values().sum::<u64>(), 20);
}

/// 直接访问 IP 的连接没有 host，需按控制器的全大写 IP 后缀读取地址。
#[test]
fn ip_fallback_when_host_is_empty() {
    let s = serde_json::from_value(json!({"uploadTotal":70,"connections":[
        {"id":"two","upload":70,"metadata":{"host":"","destinationIP":"127.0.0.1"}}
    ]}))
    .unwrap();
    let hour = Baseline::default().collect(&s, 3600).totals;
    assert_eq!(hour.hosts["127.0.0.1"].up, 70);
}

/// 过期和当前数据跨重启仍按相同窗口截取。
#[test]
fn thirty_day_window_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Archive::load(dir.path()).unwrap();
    for key in [0, 3600, 720 * 3600] {
        storage::add_sample(&a.db, key, &Hour::default()).unwrap();
    }
    a.prune(720 * 3600, 30 * 24).unwrap();
    let again = Archive::load(dir.path()).unwrap();
    assert_eq!(
        storage::range(&again.db, 0, u64::MAX)
            .unwrap()
            .into_keys()
            .collect::<Vec<_>>(),
        [3600, 720 * 3600]
    );
}

/// 缩短窗口后，仍在范围内的小时不受影响。
#[test]
fn shorter_window_drops_older_hours() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Archive::load(dir.path()).unwrap();
    let hour = 10 * 24 * 3600;
    for key in [hour - 48 * 3600, hour - 23 * 3600, hour] {
        storage::add_sample(&a.db, key, &Hour::default()).unwrap();
    }
    a.prune(hour, 24).unwrap();
    assert_eq!(
        storage::range(&a.db, 0, u64::MAX)
            .unwrap()
            .into_keys()
            .collect::<Vec<_>>(),
        [hour - 23 * 3600, hour]
    );
}

/// 排行按应用归并，连接明细仍保留各自的真实进程名。
#[test]
fn chatgpt_and_wecom_share_ranks_with_their_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut snapshot: Snapshot =
        serde_json::from_value(json!({"downloadTotal":70,"uploadTotal":5,"connections":[
            {"id":"a","metadata":{"process":"ChatGPT.exe"},"download":10},
            {"id":"b","metadata":{"process":"codex.exe"},"download":20},
            {"id":"c","metadata":{"process":"node_repl.exe"},"upload":5},
            {"id":"d","metadata":{"process":"WXWork.exe"},"download":25},
            {"id":"e","metadata":{"process":"WeMail.exe"},"download":15}
        ]}))
        .unwrap();
    snapshot.identify();
    history::Recorder::default()
        .sample(dir.path(), &snapshot, 3600000, 1.0, false)
        .unwrap();
    let db = storage::open(dir.path()).unwrap();
    assert_eq!(rank(&db, 3600, "app", "brand:chatgpt"), (5, 30, 0));
    assert_eq!(rank(&db, 3600, "app", "brand:wecom"), (0, 40, 0));
    let hour = storage::range(&db, 0, 7200).unwrap().remove(&3600).unwrap();
    assert_eq!(hour.apps.len(), 2);
    assert_eq!(hour.apps.values().sum::<u64>(), 75);
    assert_eq!(
        db.query_row(
            "SELECT count(DISTINCT process) FROM connections WHERE app_id='brand:chatgpt'",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        3
    );
}

/// 即使前端没有轮询也能取到完整窗口，真实零速率保留，旧实例的点不会写入数据库。
#[test]
fn recent_speeds_are_bounded_and_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::load(dir.path()).unwrap();
    for i in 1..=42 {
        archive.record_speed(i * 2, i * 6, 2.0);
    }
    archive.record_speed(0, 0, 1.0);
    let points = json!(archive.samples);
    assert_eq!(points.as_array().unwrap().len(), 40);
    assert_eq!(points[0], json!({"up":4,"down":12}));
    assert_eq!(points[38], json!({"up":42,"down":126}));
    assert_eq!(points[39], json!({"up":0,"down":0}));
    assert!(Archive::load(dir.path()).unwrap().samples.is_empty());
}
