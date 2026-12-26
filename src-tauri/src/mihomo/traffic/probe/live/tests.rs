//! 使用真实日志格式和内核快照结构，验证两条采集路径在不同到达顺序下的结果。
use super::*;
use crate::mihomo::traffic::{Baseline, Connection, Snapshot};
use serde_json::json;
use std::time::Instant;

const APP: &str = "brand:chrome";
const LINE: &str = "[TCP] 127.0.0.1:57103(chrome.exe) --> login.bee.test:443 match DomainSuffix(bee.test) using Group A[Node B]";

/// 按日志管道格式构造已脱敏批次，覆盖微秒到毫秒的换算。
fn logs(rows: &[(i64, &str)]) -> Option<Arc<Batch>> {
    let entries: Vec<_> = rows
        .iter()
        .map(|(ms, line)| {
            json!({
                "received": ms*1000+231, "level":"info", "message":line
            })
        })
        .collect();
    Some(Arc::new(
        serde_json::from_value(json!({
            "entries":entries, "lost":false, "disconnected":false
        }))
        .unwrap(),
    ))
}

/// 创建与示例日志同一源端点、带有完整多级链路的快照。
fn snapshot(recent: &mut Recent) {
    let mut row = Connection {
        id: "private-id".into(),
        start: "1970-01-01T00:00:00.110Z".into(),
        chains: vec!["Node B".into(), "Nested".into(), "Group A".into()],
        ..Default::default()
    };
    row.owner.key = APP.into();
    row.metadata.network = "tcp".into();
    row.metadata.source_ip = "127.0.0.1".into();
    row.metadata.source_port = json!("57103");
    row.metadata.host = "login.bee.test".into();
    row.metadata.destination_port = json!(443);
    let snap = Snapshot {
        connections: Some(vec![row]),
        ..Default::default()
    };
    let batch = Baseline::default().collect(&snap, 0);
    recent.record(&snap, &batch.amounts, Instant::now(), false);
}

/// 启动前的日志、其他进程和截止后的记录不能混入，采集暂停时不推进到停止时刻。
#[test]
fn bounds_and_last_batch() {
    let mut recent = Recent {
        available: true,
        sampled: 250,
        ..Default::default()
    };
    recent.observe_logs(80, logs(&[(79, LINE)]));
    assert_eq!(recent.revision, 0);
    recent.begin_capture(APP, 100);
    recent.observe_logs(
        120,
        logs(&[
            (99, LINE),
            (100, LINE),
            (102, &LINE.replace("chrome", "node")),
        ]),
    );
    let first = recent.capture(APP, 100, 200, 0).unwrap();
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.events[0].started, 100);
    assert_eq!(first.sampled, 120);
    assert!(recent.read(APP).unwrap().flows.is_empty());
    let last = LINE.replace("57103", "57104");
    recent.observe_logs(220, logs(&[(200, &last), (201, LINE)]));
    let end = recent.capture(APP, 100, 200, first.cursor).unwrap();
    assert_eq!(end.events.len(), 1);
    assert_ne!(first.events[0].key, end.events[0].key);
    assert_eq!(end.sampled, 220);
    assert!(!end.interrupted);
    assert!(
        recent
            .capture(APP, 100, 200, end.cursor)
            .unwrap()
            .events
            .is_empty()
    );
    recent.end_capture();
    assert!(recent.capture(APP, 100, 200, end.cursor).is_none());
    recent.observe_logs(260, logs(&[(240, LINE)]));
    assert_eq!(recent.revision, end.cursor);
    recent.begin_capture(APP, 250);
    assert!(recent.capture(APP, 250, 300, 0).unwrap().events.is_empty());
    recent.observe_logs(310, None);
    assert!(recent.capture(APP, 250, 300, 0).unwrap().interrupted);
}

/// 日志已发出时，后到的完整快照取代临时记录。请求重试必须重复交付撤回标识。
#[test]
fn snapshot_after_log() {
    let mut recent = Recent {
        available: true,
        sampled: 100,
        ..Default::default()
    };
    recent.begin_capture(APP, 100);
    recent.observe_logs(120, logs(&[(111, LINE)]));
    let first = recent.capture(APP, 100, 200, 0).unwrap();
    assert_eq!(first.events[0].flow.chains, ["Node B", "Group A"]);
    let text = serde_json::to_string(&first).unwrap();
    assert!(!text.contains("57103") && !text.contains("chrome.exe"));
    snapshot(&mut recent);
    let replaced = recent.capture(APP, 100, 200, first.cursor).unwrap();
    assert_eq!(replaced.removed, [first.events[0].key.clone()]);
    assert_eq!(replaced.events.len(), 1);
    assert_eq!(
        replaced.events[0].flow.chains,
        ["Node B", "Nested", "Group A"]
    );
    let retry = recent.capture(APP, 100, 200, first.cursor).unwrap();
    assert_eq!(retry.removed, replaced.removed);
    assert_eq!(retry.events[0].key, replaced.events[0].key);
    let ack = recent.capture(APP, 100, 200, retry.cursor).unwrap();
    assert!(ack.events.is_empty() && ack.removed.is_empty());
}

/// 快照先到、同域名并发和端口稍后复用时，只有同一条连接被合并。
#[test]
fn independent_sockets_and_port_reuse() {
    let mut recent = Recent::default();
    snapshot(&mut recent);
    recent.begin_capture(APP, 100);
    let first = recent.capture(APP, 100, 3000, 0).unwrap();
    assert_eq!(first.events.len(), 1);
    recent.observe_logs(
        2600,
        logs(&[
            (111, LINE),
            (112, &LINE.replace("57103", "57104")),
            (2500, LINE),
        ]),
    );
    let next = recent.capture(APP, 100, 3000, first.cursor).unwrap();
    assert_eq!(
        next.events.iter().map(|e| e.started).collect::<Vec<_>>(),
        [112, 2500]
    );
    assert!(
        recent
            .capture(APP, 100, 3000, next.cursor)
            .unwrap()
            .events
            .is_empty()
    );
}

/// 不解析无进程、共享运行时、错误行或其他应用，路径参数不传入界面。
#[test]
fn process_and_route_safety() {
    for line in [
        LINE.replace("(chrome.exe)", ""),
        LINE.replace("chrome.exe", "msedge.exe"),
        LINE.replace("chrome.exe", "node.exe"),
        LINE.replace("TCP", "DEBUG"),
        LINE.replace("login.bee.test", "secret/path"),
        LINE.replace("match", "failed"),
    ] {
        assert!(parse(&line, 1, APP).is_none());
    }
    let (_,udp)=parse("[UDP] [::1]:57000(google-chrome) --> [2001:db8::1]:53 match ProcessPath(/private/bin) using DIRECT",10,APP).unwrap();
    assert_eq!(udp.flow.host, "2001:db8::1");
    assert_eq!(udp.flow.chains, ["DIRECT"]);
    assert_eq!(udp.flow.rule, "ProcessPath");
    assert!(udp.flow.payload.is_empty());
}
