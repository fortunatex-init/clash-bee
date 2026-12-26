//! 探针只看当前转发实例。每个连接保留一份归属、出口和五分钟内非零增量，不写入磁盘。
use super::{Bytes, Snapshot, applications, history};
use serde::Serialize;
mod live;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SPAN: Duration = Duration::from_secs(300);
pub(crate) type Shared = Arc<Mutex<Recent>>;

/// 只按客户端识别的稳定应用标识分组，不能使用域名或展示名推断归属。
#[derive(Default)]
pub(crate) struct Recent {
    rows: HashMap<String, Observation>,
    /// 仅录制使用，日志补采不参与五分钟汇总、连接历史或流量计费。
    live: live::Live,
    /// 每个实例独立递增，录制只需传递本次以来新识别的连接。
    revision: u64,
    /// 最后一次成功采样的时间，停止录制时等待覆盖截止时刻的采样。
    sampled: i64,
    /// 首帧和采样异常时保持未知，避免把失败当作没有流量。
    pub(super) available: bool,
}

/// 已结束的连接也保留到最后一次观测过期。进程路径仅供主窗口确认精确规则。
struct Observation {
    seen: Instant,
    /// 按内核的建立时间区分新连接和旧长连接，不能用流量变化代替。
    started: Option<i64>,
    network: String,
    /// 源端点仅用于在内存中关联快照和日志，不发送给窗口。
    source: Option<std::net::SocketAddr>,
    port: Option<u16>,
    revision: u64,
    app: applications::Owner,
    process: String,
    target: String,
    flow: Flow,
    amounts: VecDeque<(Instant, u64)>,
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

/// 使用连接标识的本地散列去重，归属补全或清空流量计数后不会重复追加。
#[derive(Clone, Serialize)]
struct Event {
    key: String,
    started: i64,
    network: String,
    port: Option<u16>,
    #[serde(flatten)]
    flow: Flow,
}

/// 同一域名可同时命中不同规则或经过不同策略组，完整路径参与合并。
#[derive(Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Flow {
    host: String,
    chains: Vec<String>,
    rule: String,
    payload: String,
}

/// 流量合计与连接条数独立，零字节连接仍然可以展示路径。
#[derive(Default, Serialize)]
pub(crate) struct Total {
    count: usize,
    bytes: u64,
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
    /// 使用采样事务实际分配的字节数，长连接仅计算窗口内增量，空闲时也淘汰旧数据。
    pub(super) fn record(
        &mut self,
        snapshot: &Snapshot,
        amounts: &HashMap<String, Bytes>,
        now: Instant,
        clear: bool,
    ) {
        if clear {
            self.rows.clear();
        }
        self.available = true;
        self.sampled = chrono::Utc::now().timestamp_millis();
        self.rows.retain(|_, row| {
            while row
                .amounts
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at) >= SPAN)
            {
                row.amounts.pop_front();
            }
            now.duration_since(row.seen) < SPAN
        });
        for row in snapshot.connections.iter().flatten() {
            let Some(amount) = amounts.get(&row.id) else {
                continue;
            };
            let m = &row.metadata;
            let item = self.rows.entry(row.id.clone()).or_insert_with(|| {
                self.revision += 1;
                let process = applications::file(&m.process, &m.process_path).to_owned();
                let target = if m.process_path.is_empty() {
                    process.clone()
                } else {
                    m.process_path.clone()
                };
                Observation {
                    seen: now,
                    started: chrono::DateTime::parse_from_rfc3339(&row.start)
                        .ok()
                        .map(|d| d.timestamp_millis()),
                    revision: self.revision,
                    network: m.network.to_ascii_uppercase(),
                    source: m
                        .source_ip
                        .parse()
                        .ok()
                        .zip(applications::source_port(&m.source_port))
                        .map(|(ip, port)| std::net::SocketAddr::new(ip, port)),
                    port: m
                        .destination_port
                        .as_u64()
                        .and_then(|n| n.try_into().ok())
                        .or_else(|| m.destination_port.as_str()?.parse().ok()),
                    app: row.owner.clone(),
                    process,
                    target,
                    flow: Flow {
                        host: [&m.host, &m.sniff_host, &m.destination_ip]
                            .into_iter()
                            .map(|s| history::safe(s))
                            .find(|s| !s.is_empty())
                            .unwrap_or_default()
                            .into(),
                        chains: row.chains.clone(),
                        rule: row.rule.clone(),
                        payload: history::safe(&row.rule_payload).into(),
                    },
                    amounts: VecDeque::new(),
                }
            });
            if !row.owner.key.is_empty() && item.app != row.owner {
                // 首帧可能尚未识别进程，按归属更新的顺序补发，不改变建立时间。
                self.revision += 1;
                item.revision = self.revision;
                item.app.clone_from(&row.owner);
            }
            // 初次采样可能还没有进程证据，后续得到完整路径时优先使用精确匹配。
            if item.process.is_empty()
                || (!m.process_path.is_empty() && item.target == item.process)
            {
                item.process = applications::file(&m.process, &m.process_path).to_owned();
                item.target.clone_from(if m.process_path.is_empty() {
                    &item.process
                } else {
                    &m.process_path
                });
            }
            if !clear && amount.total() > 0 && item.amounts.back().is_none_or(|(at, _)| *at != now)
            {
                item.amounts.push_back((now, amount.total()));
            }
            item.seen = now;
        }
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
            for (id, item) in &self.rows {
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

    /// 仅统计可确认应用的记录，读时再过滤一次，防止采样中断后展示过期流量。
    fn report(&self, selected: &str, now: Instant) -> Report {
        let mut apps = BTreeMap::new();
        let mut flows = BTreeMap::<&Flow, Total>::new();
        let mut processes = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for item in self.rows.values() {
            let id = &item.app.key;
            if id.is_empty()
                || id == applications::CORE_DNS
                || now.duration_since(item.seen) >= SPAN
            {
                continue;
            }
            let app = apps.entry(id).or_insert_with(|| App {
                id: id.clone(),
                name: item.app.name.clone(),
                process: item.process.clone(),
                count: 0,
            });
            app.count += 1;
            if selected != id {
                continue;
            }
            if !item.process.is_empty() {
                processes.insert(item.process.clone());
                targets.insert(item.target.clone());
            }
            let total = flows.entry(&item.flow).or_default();
            total.count += 1;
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
