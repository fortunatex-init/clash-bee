//! 探针只看当前转发实例。每个连接保留一份归属、出口和五分钟内非零增量，不写入磁盘。
use super::{
    Bytes, Snapshot, applications,
    collection::{Changes, Collector, Event, Flow, SPAN},
};
use serde::Serialize;
mod live;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Instant,
};

#[cfg(test)]
use std::time::Duration;
pub(crate) type Shared = Arc<Mutex<Recent>>;

/// 只按客户端识别的稳定应用标识分组，不能使用域名或展示名推断归属。
#[derive(Default)]
pub(crate) struct Recent {
    /// 历史库和五分钟汇总共用已提交的连接和日志配对状态。
    pub(super) collection: Collector,
    /// 仅提供本次操作录制的增量游标和临时日志。
    live: live::Live,
    /// 每个实例独立递增，录制只需传递本次以来新识别的连接。
    revision: u64,
    /// 最后一次成功采样的时间，停止录制时等待覆盖截止时刻的采样。
    sampled: i64,
    /// 首帧和采样异常时保持未知，避免把失败当作没有流量。
    pub(super) available: bool,
}

/// 只发送当前应用的连接信息。路径、请求内容及可用于关闭连接的内核 ID 不离开采样端。
#[derive(Serialize)]
pub(crate) struct Capture {
    cursor: u64,
    sampled: i64,
    events: Vec<Event>,
    /// 快照晚到时撤回先前的临时事件，由内核连接记录接替。
    removed: Vec<String>,
    interrupted: bool,
}

/// 流量合计与连接条数独立，零字节连接仍然可以展示路径。
#[derive(Default, Serialize)]
pub(crate) struct Total {
    count: usize,
    bytes: u64,
    /// 只有日志的连接无法获知字节数，不能按实测零流量展示。
    #[serde(rename = "logOnly")]
    log_only: usize,
}

/// 列表不包含域名、程序路径、端点和内核凭据。
#[derive(Serialize)]
pub(crate) struct App {
    pub id: String,
    pub name: String,
    pub process: String,
    pub count: usize,
}

/// 只有用户选中的应用才返回路径明细。
#[derive(Serialize)]
pub(crate) struct Report {
    pub apps: Vec<App>,
    pub flows: Vec<(Flow, Total)>,
    processes: BTreeSet<String>,
    #[serde(skip)]
    pub targets: BTreeSet<String>,
}

impl Report {
    /// 打开分流编辑器时只需连接数和去重后的实际出口，不跨窗口传输访问目标。
    pub(crate) fn routing_summary(&self) -> serde_json::Value {
        let count = self
            .flows
            .iter()
            .map(|(_, total)| total.count)
            .sum::<usize>();
        let exits = self
            .flows
            .iter()
            .filter_map(|(flow, _)| flow.chains.first())
            .collect::<BTreeSet<_>>();
        serde_json::json!({ "count": count, "exits": exits })
    }
}

impl Recent {
    /// 历史和探针在同一采样成功后更新，录制只接收新增或更新过的快照。
    pub(super) fn commit(
        &mut self,
        changes: Changes,
        snapshot: &Snapshot,
        amounts: &HashMap<String, Bytes>,
        now: Instant,
        clear: bool,
    ) {
        self.collection.publish(changes, now, &mut self.revision);
        self.collection
            .update(snapshot, amounts, now, clear, &mut self.revision);
        self.available = true;
        self.sampled = chrono::Utc::now().timestamp_millis();
    }

    /// 内存测试使用与后台相同的准备和提交顺序，跳过 SQLite。
    #[cfg(test)]
    fn record(
        &mut self,
        snapshot: &Snapshot,
        amounts: &HashMap<String, Bytes>,
        now: Instant,
        clear: bool,
    ) {
        let changes = self.collection.prepare(snapshot, now);
        self.commit(changes, snapshot, amounts, now, clear);
    }

    /// 只交付所选应用的增量。日志与快照分开推进，停止前两者都要越过截止时间。
    pub(crate) fn capture(
        &mut self,
        selected: &str,
        from: i64,
        until: i64,
        after: u64,
    ) -> Option<Capture> {
        if selected.is_empty() || selected == applications::CORE_DNS {
            return None;
        }
        if !self.available || !self.accepts(selected, from, until) {
            return None;
        }
        let mut events = Vec::new();
        if after < self.revision {
            for (id, item) in &self.collection.rows {
                if item.revision <= after || item.app.key != selected || item.seen.elapsed() >= SPAN
                {
                    continue;
                }
                let Some(started) = item.started.filter(|t| (from..=until).contains(t)) else {
                    continue;
                };
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut key = DefaultHasher::new();
                id.hash(&mut key);
                events.push(Event {
                    key: format!("{:x}", key.finish()),
                    started,
                    network: item.network.clone(),
                    port: item.port,
                    flow: item.flow.clone(),
                });
            }
        }
        let mut batch = Capture {
            cursor: self.revision,
            sampled: self.sampled,
            events,
            removed: Vec::new(),
            interrupted: false,
        };
        self.merge_logs(after, &mut batch);
        Some(batch)
    }

    /// 采样不可用时不返回上一帧数据。
    pub(crate) fn read(&self, selected: &str) -> Option<Report> {
        self.available
            .then(|| self.report(selected, Instant::now()))
    }

    /// 快照优先。日志仅补充未匹配的连接数和路径，不推断流量或可写入分流规则的进程路径。
    fn report(&self, selected: &str, now: Instant) -> Report {
        let mut apps = BTreeMap::new();
        let mut flows = BTreeMap::<&Flow, Total>::new();
        let mut processes = BTreeSet::new();
        let mut targets = BTreeSet::new();
        let sampled = self
            .collection
            .rows
            .values()
            .filter(|item| now.duration_since(item.seen) < SPAN)
            .map(|item| (&item.app, &item.process, &item.flow, Some(item)));
        let brief = self
            .collection
            .brief
            .iter()
            .filter(|log| now.duration_since(log.seen) < SPAN)
            .map(|item| (&item.app, &item.process, &item.event.flow, None));
        for (owner, process, flow, sample) in sampled.chain(brief) {
            let id = &owner.key;
            if id.is_empty() || id == applications::CORE_DNS {
                continue;
            }
            let app = apps.entry(id).or_insert_with(|| App {
                id: id.clone(),
                name: owner.name.clone(),
                process: process.clone(),
                count: 0,
            });
            app.count += 1;
            if selected != id {
                continue;
            }
            if !process.is_empty() {
                processes.insert(process.clone());
            }
            let total = flows.entry(flow).or_default();
            total.count += 1;
            let Some(item) = sample else {
                total.log_only += 1;
                continue;
            };
            if !item.target.is_empty() {
                targets.insert(item.target.clone());
            }
            total.bytes += item
                .amounts
                .iter()
                .rev()
                .take_while(|(at, _)| now.duration_since(*at) < SPAN)
                .map(|(_, n)| *n)
                .sum::<u64>();
        }
        let mut flows: Vec<_> = flows.into_iter().map(|(k, v)| (k.clone(), v)).collect();
        flows.sort_by_key(|(_, v)| std::cmp::Reverse(v.bytes));
        let mut apps: Vec<_> = apps.into_values().collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.count));
        Report {
            apps,
            flows,
            processes,
            targets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mihomo::traffic::{Baseline, Connection};

    /// 仅保留锁定应用在录制区间内新建的连接，归属晚到和流量重置使用同一编号。
    #[test]
    fn capture_tracks_new_connections_by_start_and_owner() {
        let mut recent = Recent::default();
        let mut rows = vec![];
        for (id, app, ms) in [
            ("old", "bee", 99),
            ("other", "browser", 120),
            ("late", "", 101),
            ("new", "bee", 100),
            ("end", "bee", 200),
            ("future", "bee", 201),
        ] {
            let mut row = Connection {
                id: format!("private-{id}"),
                start: format!("1970-01-01T00:00:00.{ms:03}Z"),
                chains: vec!["DIRECT".into()],
                rule_payload: "/private/path".into(),
                ..Default::default()
            };
            row.owner.key = app.into();
            row.metadata.host = "a.example".into();
            row.metadata.process_path = "/private/bee".into();
            row.metadata.destination_port = serde_json::json!("443");
            rows.push(row);
        }
        let mut snapshot = Snapshot {
            connections: Some(rows),
            ..Default::default()
        };
        let batch = Baseline::default().collect(&snapshot, 0);
        recent.begin_capture("bee", 100);
        assert!(recent.capture("bee", 100, 200, 0).is_none());
        recent.record(&snapshot, &batch.amounts, Instant::now(), false);
        let first = recent.capture("bee", 100, 200, 0).unwrap();
        assert_eq!(first.events.len(), 2);
        assert_eq!(first.events[0].port, Some(443));
        assert!(!serde_json::to_string(&first).unwrap().contains("private"));
        assert!(
            recent
                .capture("bee", 100, 200, first.cursor)
                .unwrap()
                .events
                .is_empty()
        );
        snapshot.connections.as_mut().unwrap()[2].owner.key = "bee".into();
        recent.record(&snapshot, &batch.amounts, Instant::now(), false);
        let late = recent.capture("bee", 100, 200, first.cursor).unwrap();
        assert_eq!(late.events.len(), 1);
        assert_eq!(late.events[0].started, 101);
        recent.record(&snapshot, &batch.amounts, Instant::now(), true);
        let reset = recent.capture("bee", 100, 200, late.cursor).unwrap();
        assert!(reset.events.iter().any(|e| e.key == late.events[0].key));
    }

    /// 首帧、事务失败、真实零流量必须分开。确认归属晚到时还原该连接先前已分配的字节。
    #[test]
    fn late_owner_and_clear() {
        let mut recent = Recent::default();
        assert!(recent.read("bee").is_none());
        let mut row = Connection {
            id: "one".into(),
            download: 45,
            ..Default::default()
        };
        row.metadata.process_path = "/local/bee".into();
        let mut sample = Snapshot {
            download_total: 12,
            connections: Some(vec![row]),
            ..Default::default()
        };
        let at = Instant::now();
        let first = Baseline::default().collect(&sample, 0);
        recent.record(&sample, &first.amounts, at, false);
        assert!(recent.read("bee").unwrap().apps.is_empty());
        sample.connections.as_mut().unwrap()[0].owner.key = "bee".into();
        let next = first.next.collect(&sample, 0);
        recent.record(&sample, &next.amounts, at + Duration::from_secs(1), false);
        let report = recent.report("bee", at + Duration::from_secs(1));
        assert_eq!(report.flows[0].1.bytes, 12);
        assert!(report.targets.contains("/local/bee"));
        recent.record(&sample, &next.amounts, at + Duration::from_secs(2), true);
        assert_eq!(
            recent.report("bee", at + Duration::from_secs(2)).flows[0]
                .1
                .bytes,
            0
        );
        recent.available = false;
        assert!(recent.read("bee").is_none());
    }

    /// 同域名不同出口不能合并，跨五分钟长连接仅保留新增字节，已关闭的连接自动过期。
    #[test]
    fn rolling_window_preserves_routes() {
        let at = Instant::now();
        let mut recent = Recent::default();
        let mut baseline = Baseline::default();
        let mut snapshot = Snapshot {
            download_total: 30,
            connections: Some(vec![]),
            ..Default::default()
        };
        for (id, app, chain) in [
            ("a", "bee", "DIRECT"),
            ("b", "bee", "Node"),
            ("c", "other", "Node"),
        ] {
            let mut row = Connection {
                id: id.into(),
                download: 10,
                chains: vec![chain.into()],
                ..Default::default()
            };
            row.owner.key = app.into();
            row.metadata.host = "a.example".into();
            row.metadata.process_path = "/private/bee".into();
            snapshot.connections.as_mut().unwrap().push(row);
        }
        let batch = baseline.collect(&snapshot, 0);
        recent.record(&snapshot, &batch.amounts, at, false);
        baseline = batch.next;
        let report = recent.report("bee", at);
        assert_eq!(report.flows.len(), 2);
        assert_eq!(
            report.routing_summary(),
            serde_json::json!({"count":2,"exits":["DIRECT","Node"]})
        );
        assert_eq!(report.flows.iter().map(|(_, t)| t.bytes).sum::<u64>(), 20);
        assert!(!serde_json::to_string(&report).unwrap().contains("/private"));
        let rows = snapshot.connections.as_mut().unwrap();
        rows.truncate(1);
        rows[0].download += 7;
        snapshot.download_total += 7;
        let batch = baseline.collect(&snapshot, 0);
        recent.record(
            &snapshot,
            &batch.amounts,
            at + Duration::from_secs(2),
            false,
        );
        let report = recent.report("bee", at + SPAN);
        assert_eq!(report.flows.len(), 1);
        assert_eq!(report.flows[0].1.bytes, 7);
        assert!(
            recent
                .report("bee", at + SPAN + Duration::from_secs(2))
                .flows
                .is_empty()
        );
    }
}
