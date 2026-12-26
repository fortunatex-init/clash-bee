//! 使用真实日志格式和内核快照结构，验证两条采集路径在不同到达顺序下的结果。
use super::super::super::collection::parse;
use super::super::SPAN;
use super::*;
use crate::mihomo::traffic::{Baseline, Connection, Snapshot};
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const APP: &str = "brand:chrome";
const LINE: &str = "[TCP] 127.0.0.1:57103(chrome.exe) --> login.bee.test:443 match DomainSuffix(bee.test) using Group A[Node B]";

/// 微信短连接在两次采样之间结束，未开录制也应在五分钟内看到日志确认的直连。
#[test]
fn recent_includes_brief_wechat_routes_without_recording() {
    let mut recent = Recent::default();
    let line = "[TCP] 127.0.0.1:54321(Weixin.exe) --> 192.0.2.34:443 match ProcessName(Weixin.exe) using DIRECT";
    recent.record(&Snapshot::default(), &HashMap::new(), Instant::now(), false);
    recent.observe_logs(1000, logs(&[(990, line)]));
    flush(&mut recent);
    let report = recent.read("brand:wechat").unwrap();
    assert_eq!(report.flows.len(), 1);
    let (flow, total) = &report.flows[0];
    assert_eq!(flow.host, "192.0.2.34");
    assert_eq!(flow.chains, ["DIRECT"]);
    assert_eq!(flow.rule, "ProcessName");
    assert_eq!((total.count, total.bytes, total.log_only), (1, 0, 1));
    assert_eq!(report.apps[0].count, 1);
    assert!(report.processes.contains("Weixin.exe"));
    assert!(report.targets.is_empty());
    assert!(recent.read(APP).unwrap().flows.is_empty());
    assert!(!serde_json::to_string(&report).unwrap().contains("54321"));
    let at = recent.collection.brief[0].seen;
    assert_eq!(
        recent
            .report("brand:wechat", at + SPAN - Duration::from_millis(1))
            .flows
            .len(),
        1
    );
    assert!(recent.report("brand:wechat", at + SPAN).flows.is_empty());
    recent.record(&Snapshot::default(), &HashMap::new(), Instant::now(), true);
    // 清除流量只重置字节，不删除连接。
    assert_eq!(recent.read("brand:wechat").unwrap().flows.len(), 1);
}

/// 模拟下一次空快照提交。历史和五分钟汇总在同一轮完成后才会看到补采结果。
fn flush(recent: &mut Recent) {
    recent.record(&Snapshot::default(), &HashMap::new(), Instant::now(), false);
}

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

/// 同一目标同时有快照和仅日志可见的连接时，流量只计已采样字节，重读不能重复累计。
#[test]
fn mixed_sources_count_only_sampled_bytes() {
    let mut recent = Recent::default();
    snapshot(&mut recent);
    let item = recent.collection.rows.get_mut("private-id").unwrap();
    item.flow.chains.remove(1);
    item.flow.rule = "DomainSuffix".into();
    item.flow.payload = "bee.test".into();
    item.amounts.push_back((item.seen, 1024));
    recent.observe_logs(
        140,
        logs(&[
            (111, LINE),
            (113, &LINE.replace("57103", "57104")),
            (
                115,
                &LINE
                    .replace("chrome.exe", "msedge.exe")
                    .replace("57103", "57105"),
            ),
        ]),
    );
    flush(&mut recent);
    for _ in 0..2 {
        let report = recent.read(APP).unwrap();
        assert_eq!(report.flows.len(), 1);
        let (_, total) = &report.flows[0];
        assert_eq!((total.count, total.log_only, total.bytes), (2, 1, 1024));
        assert_eq!(
            report.routing_summary(),
            json!({"count":2,"exits":["Node B"]})
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap()["flows"][0][1]["logOnly"],
            1
        );
    }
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
    flush(&mut recent);
    // 五分钟视图独立于录制起点，包含开始前已确认的同应用连接。
    assert_eq!(recent.read(APP).unwrap().flows[0].1.count, 3);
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
    let report = recent.read(APP).unwrap();
    assert_eq!(report.flows.len(), 1);
    assert_eq!(
        (report.flows[0].1.count, report.flows[0].1.log_only),
        (1, 0)
    );
    assert_eq!(report.flows[0].0.chains, ["Node B", "Nested", "Group A"]);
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
    flush(&mut recent);
    let next = recent.capture(APP, 100, 3000, first.cursor).unwrap();
    let report = recent.read(APP).unwrap();
    assert_eq!(report.apps[0].count, 3);
    assert_eq!(
        report
            .flows
            .iter()
            .map(|(_, total)| total.log_only)
            .sum::<usize>(),
        2
    );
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

/// 录制已确认撤回第一条日志后，原快照不能再次吞掉复用相同端点的新连接。
#[test]
fn recording_reuses_the_collectors_pair_after_ack() {
    let mut recent = Recent::default();
    recent.begin_capture(APP, 100);
    snapshot(&mut recent);
    recent.observe_logs(120, logs(&[(111, LINE)]));
    flush(&mut recent);
    let first = recent.capture(APP, 100, 300, 0).unwrap();
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.removed.len(), 1);
    let ack = recent.capture(APP, 100, 300, first.cursor).unwrap();
    assert!(ack.removed.is_empty());

    // 第一条重送、第二条在批内重复，源地址、端口、进程和目标均未改变。
    recent.observe_logs(180, logs(&[(111, LINE), (155, LINE), (155, LINE)]));
    flush(&mut recent);
    let next = recent.capture(APP, 100, 300, ack.cursor).unwrap();
    assert_eq!(next.events.len(), 1);
    assert_eq!(next.events[0].started, 155);
    assert!(next.removed.is_empty());
    assert_eq!(recent.read(APP).unwrap().apps[0].count, 2);
}

/// 不解析无进程、共享运行时或错误行，应用归属单独过滤，路径参数不传入界面。
#[test]
fn process_and_route_safety() {
    for line in [
        LINE.replace("(chrome.exe)", ""),
        LINE.replace("chrome.exe", "node.exe"),
        LINE.replace("TCP", "DEBUG"),
        LINE.replace("login.bee.test", "secret/path"),
        LINE.replace("match", "failed"),
    ] {
        assert!(parse(&line, 1, Instant::now()).is_none());
    }
    let other = parse(&LINE.replace("chrome.exe", "msedge.exe"), 1, Instant::now()).unwrap();
    assert_ne!(other.app.key, APP);
    let udp = parse(
        "[UDP] [::1]:57000(google-chrome) --> [2001:db8::1]:53 match ProcessPath(/private/bin) using DIRECT",
        10,
        Instant::now(),
    ).unwrap().event;
    assert_eq!(udp.flow.host, "2001:db8::1");
    assert_eq!(udp.flow.chains, ["DIRECT"]);
    assert_eq!(udp.flow.rule, "ProcessPath");
    assert!(udp.flow.payload.is_empty());
}
