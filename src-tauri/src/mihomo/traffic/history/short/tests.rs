//! 用隔离的 SQLite 和同一批内核数据对照两条路径，验证去重、失败重试与流量守恒。
use super::super::{Filter, Pages, Recorder, Snapshot, open, prune, storage};
use serde_json::{Value, json};
use std::path::Path;

const LINE: &str = "[TCP] 127.0.0.1:57103(Weixin.exe) --> 192.0.2.34:443 match ProcessName(Weixin.exe) using DIRECT";

/// 保留日志管道的微秒时标，重送同一条消息时不改变接收时间。
fn observe(r: &Recorder, ms: i64, lines: &[&str]) {
    let entries: Vec<_> = lines
        .iter()
        .map(|line| {
            json!({
                "received": ms*1000+27, "level":"info", "message":line
            })
        })
        .collect();
    let batch =
        serde_json::from_value(json!({"entries": entries, "lost":false, "disconnected":false}))
            .unwrap();
    r.observations
        .lock()
        .unwrap()
        .observe_logs(ms + 1, Some(std::sync::Arc::new(batch)));
}

/// 快照含完整域名和目标 IP，日志只含 IP。保留部分无法归属的字节验证差额不变。
fn snapshot() -> Snapshot {
    let mut snap: Snapshot = serde_json::from_value(json!({
        "downloadTotal": 150, "uploadTotal": 32, "connections":[{
            "id":"live-1", "start":"1970-01-01T00:00:01.000Z",
            "download":100,"upload":20,"chains":["DIRECT"],"rule":"ProcessName","rulePayload":"Weixin.exe",
            "metadata":{"process":"Weixin.exe","sourceIP":"127.0.0.1","sourcePort":"57103","network":"tcp",
            "destinationIP":"192.0.2.34","host":"a.example","destinationPort":443}
        }]
    })).unwrap();
    snap.identify();
    snap
}

/// 读取历史筛选与探针的真实返回结构，不绕过分页或应用识别。
fn history(local: &Path, filter: Filter) -> Value {
    Pages::default().query(local, filter, 0).unwrap()
}

/// 通过探针公开给窗口的结构检查应用分组、出口和计数。
fn probe(r: &Recorder) -> Value {
    json!(r.observations.lock().unwrap().read("brand:wechat").unwrap())
}

/// 同一快照分别配合无日志、日志先到、同批和快照先到，重复投递不应重复写库。
#[test]
fn shared_routes_preserve_accounting_in_both_orders() {
    let mut reference = None;
    for order in ["control", "before", "same", "after"] {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let mut r = Recorder::default();
        let snap = snapshot();
        let brief = LINE.replace("57103", "57104");
        if order == "before" || order == "same" {
            observe(&r, 1001, &[LINE, &brief]);
        }
        if order == "before" {
            r.sample(local, &Snapshot::default(), 1050, 1.0, false)
                .unwrap();
            let page = history(local, Filter::default());
            assert_eq!(page["total"], 2);
            assert_eq!(page["rows"][0]["logOnly"], 1);
            assert_eq!(probe(&r)["flows"][0][1]["logOnly"], 2);
        }
        r.sample(local, &snap, 1100, 1.0, false).unwrap();
        if order != "control" {
            observe(&r, 1001, &[LINE, &brief]);
            observe(&r, 1001, &[LINE, &brief]);
        }
        r.sample(local, &snap, 2200, 1.0, false).unwrap();
        let page = history(local, Filter::default());
        let db = open(local).unwrap();
        let totals = json!([
            storage::range(&db, 0, 3600).unwrap(),
            page["download"],
            page["upload"],
            page["extraDownload"],
            page["extraUpload"]
        ]);
        assert_eq!(page["download"], 150);
        assert_eq!(page["upload"], 32);
        assert_eq!(page["extraDownload"], 50);
        assert_eq!(page["extraUpload"], 12);
        if order == "control" {
            reference = Some(totals);
            assert_eq!(page["total"], 1);
            continue;
        }
        assert_eq!(Some(&totals), reference.as_ref(), "{order}");
        assert_eq!(page["total"], 2, "{order}");
        assert_eq!(page["rows"][0]["logOnly"], 1);
        assert_eq!(page["rows"][0]["metadata"]["destinationIP"], "192.0.2.34");
        assert_eq!(page["rows"][1]["id"], "live-1");
        assert_eq!(page["rows"][1]["download"], 100);
        assert_eq!(page["rows"][1]["logOnly"], 0);
        if order == "before" {
            let seq: i64 = db
                .query_row("SELECT seq FROM connections WHERE id='live-1'", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(seq, 1);
        }
        let report = probe(&r);
        assert_eq!(report["apps"][0]["count"], 2);
        assert_eq!(report["flows"][0][1]["bytes"], 120);
        assert_eq!(report["flows"][1][1]["logOnly"], 1);
        for flow in [false, true] {
            let filtered = history(
                local,
                Filter {
                    flow,
                    protocol: "TCP".into(),
                    query: "Weixin".into(),
                    route: "direct".into(),
                    start: Some(1),
                    end: Some(3000),
                    ..Default::default()
                },
            );
            assert_eq!(filtered["total"], 2);
            assert_eq!(filtered["download"], 100);
            assert_eq!(filtered["upload"], 20);
            assert_eq!(
                filtered["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|row| row["logOnly"] == 1)
                    .count(),
                1
            );
        }
    }
}

/// 清空流量时保留短连接和已建立的配对，清除后只统计新增字节。
#[test]
fn clearing_traffic_preserves_pairs_and_resets_only_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut r = Recorder::default();
    let mut snap = snapshot();
    let brief = LINE.replace("57103", "57104");
    observe(&r, 1001, &[LINE, &brief]);
    r.sample(local, &snap, 1100, 1.0, false).unwrap();
    r.sample(local, &snap, 1200, 1.0, true).unwrap();
    let db = open(local).unwrap();
    assert!(storage::range(&db, 0, 3600).unwrap().is_empty());
    assert_eq!(probe(&r)["apps"][0]["count"], 2);

    observe(&r, 1001, &[LINE, &brief]);
    snap.download_total += 7;
    snap.upload_total += 3;
    let row = &mut snap.connections.as_mut().unwrap()[0];
    row.download += 7;
    row.upload += 3;
    r.sample(local, &snap, 2300, 1.0, false).unwrap();
    let hours = storage::range(&db, 0, 3600).unwrap();
    assert_eq!((hours[&0].down, hours[&0].up), (7, 3));
    let report = probe(&r);
    assert_eq!(report["apps"][0]["count"], 2);
    assert_eq!(report["flows"][0][1]["bytes"], 10);
    assert_eq!(report["flows"][1][1]["logOnly"], 1);
    let page = history(local, Filter::default());
    assert_eq!(page["total"], 2);
    assert_eq!(page["download"], 157);
    assert_eq!(page["upload"], 35);
}

/// 事务失败期间不提前公布五分钟数据，重试成功后仅写一条明细并沿用正常的过期清理。
#[test]
fn rollback_then_retry_short_connection() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let db = open(local).unwrap();
    let mut r = Recorder::default();
    r.sample(local, &Snapshot::default(), 900, 1.0, false)
        .unwrap();
    observe(&r, 1000, &[LINE]);
    db.execute_batch("CREATE TRIGGER reject_brief BEFORE INSERT ON connection_hours BEGIN SELECT raise(ABORT,'test'); END;").unwrap();
    assert!(
        r.sample(local, &Snapshot::default(), 1100, 1.0, false)
            .is_err()
    );
    assert_eq!(history(local, Filter::default())["total"], 0);
    assert_eq!(probe(&r)["flows"], json!([]));
    db.execute_batch("DROP TRIGGER reject_brief;").unwrap();
    r.sample(local, &Snapshot::default(), 2200, 1.0, false)
        .unwrap();
    r.sample(local, &Snapshot::default(), 3300, 1.0, false)
        .unwrap();
    assert_eq!(history(local, Filter::default())["total"], 1);
    assert_eq!(probe(&r)["flows"][0][1]["count"], 1);
    assert!(storage::range(&db, 0, 3600).unwrap().is_empty());
    prune(local, 1001).unwrap();
    assert_eq!(history(local, Filter::default())["total"], 0);
}

/// 停机时最后一批 IPv6 日志没有后续快照，仍能查到真实出口，路径和共享运行时不进入历史。
#[test]
fn finish_flushes_only_confirmed_routes() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut r = Recorder::default();
    observe(
        &r,
        3599999,
        &[
            "[UDP] [::1]:54321(WeChatAppEx.exe) --> [2001:db8::1]:53 match ProcessPath(/private/bin) using G[Node]",
            &LINE.replace("Weixin.exe", "node.exe"),
            &LINE.replace("match", "failed"),
        ],
    );
    r.finish(local);
    let page = history(
        local,
        Filter {
            start: Some(0),
            end: Some(3600000),
            ..Default::default()
        },
    );
    assert_eq!(page["total"], 1);
    let row = &page["rows"][0];
    assert_eq!(row["appId"], "brand:wechat");
    assert_eq!(row["metadata"]["destinationIP"], "2001:db8::1");
    assert_eq!(row["chains"], json!(["Node", "G"]));
    assert!(!page.to_string().contains("private"));
}
