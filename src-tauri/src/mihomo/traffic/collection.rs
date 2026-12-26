//! 每个转发实例共用一份连接采集结果。日志只补充明细，不能进入流量计数基线。
use super::{Bytes, Connection, Snapshot, applications, history};
use crate::journal::stream::Batch;
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

/// 探针和已提交路由的去重窗口，归档的保留期独立控制。
pub(super) const SPAN: Duration = Duration::from_secs(300);
/// 按内核建立时间和日志接收时间匹配，避免端口复用时吞掉后续连接。
pub(super) const SAMPLE_MS: u64 = 1000;

/// 已结束的连接也保留到最后一次观测过期。进程路径仅供主窗口确认精确规则。
pub(super) struct Observation {
    pub(super) seen: Instant,
    /// 按内核的建立时间区分新连接和旧长连接，不能用流量变化代替。
    pub(super) started: Option<i64>,
    pub(super) network: String,
    /// 按源端点关联快照和日志，不将源端点发给探针窗口。
    pub(super) source: Option<SocketAddr>,
    /// 同一目标在快照中可能有域名和解析地址，而日志仅提供其中一个。
    ip: String,
    /// 录制窗口确认撤回后仍需记住配对的日志，避免端口复用时再次消耗同一条快照。
    paired: Option<String>,
    pub(super) port: Option<u16>,
    pub(super) revision: u64,
    pub(super) app: applications::Owner,
    pub(super) process: String,
    pub(super) target: String,
    pub(super) flow: Flow,
    pub(super) amounts: VecDeque<(Instant, u64)>,
}

/// 使用连接标识的本地散列去重，归属补全或清空流量计数后不会重复追加。
#[derive(Clone, Serialize)]
pub(super) struct Event {
    pub(super) key: String,
    pub(super) started: i64,
    pub(super) network: String,
    pub(super) port: Option<u16>,
    #[serde(flatten)]
    pub(super) flow: Flow,
}

/// 同一域名可同时命中不同规则或经过不同策略组，完整路径参与合并。
#[derive(Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Flow {
    pub(super) host: String,
    pub(super) chains: Vec<String>,
    pub(super) rule: String,
    pub(super) payload: String,
}

/// 只保留历史明细和配对需要的字段，进程文件名不能替代已确认的应用路径。
pub(super) struct Logged {
    pub(super) source: SocketAddr,
    /// 仅在本轮事务提交后用于窗口过期判断。
    pub(super) seen: Instant,
    pub(super) app: applications::Owner,
    pub(super) process: String,
    pub(super) event: Event,
}

impl Observation {
    /// 仅为新连接建立一次明细，之后按同一内核 ID 持续更新归属和字节增量。
    fn new(row: &Connection, now: Instant) -> Self {
        let m = &row.metadata;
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
            revision: 0,
            ip: history::safe(&m.destination_ip).into(),
            paired: None,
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
    }
}

/// 仅接受 Mihomo 明确标注进程和成功路由的 TCP/UDP 消息，忽略拨号失败、无进程及自由文本。
pub(super) fn parse(line: &str, received: i64, seen: Instant) -> Option<Logged> {
    let (network, rest) = line.strip_prefix('[')?.split_once("] ")?;
    if !matches!(network, "TCP" | "UDP") || line.contains(['\r', '\n', '\0']) {
        return None;
    }
    let (client, rest) = rest.split_once(" --> ")?;
    let (source, process) = client.strip_suffix(')')?.split_once('(')?;
    let source: SocketAddr = source.parse().ok()?;
    if source.port() == 0 {
        return None;
    }
    let (target, route) = rest.split_once(' ')?;
    let (host, port) = target.rsplit_once(':')?;
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if history::safe(host).is_empty() {
        return None;
    }
    let (rule, path) = if let Some(path) = route.strip_prefix("using ") {
        ("", path)
    } else {
        route.strip_prefix("match ")?.split_once(" using ")?
    };
    let (rule, payload) = rule
        .strip_suffix(')')
        .and_then(|r| r.split_once('('))
        .unwrap_or((rule, ""));
    if !rule.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || path.is_empty() {
        return None;
    }
    // 内核显示为 策略组[实际出口]，快照及界面约定链首为最终出口。
    let chains = match path.strip_suffix(']').and_then(|r| r.split_once('[')) {
        Some((group, node)) if !group.is_empty() && !node.is_empty() => {
            vec![node.into(), group.into()]
        }
        _ => vec![path.into()],
    };
    // 日志没有内核连接 ID。同一微秒内按原路由消息区分并发连接，重送的同一条消息使用同一编号。
    let mut hash = DefaultHasher::new();
    line.hash(&mut hash);
    Some(Logged {
        seen,
        source,
        app: applications::log_owner(process)?,
        process: process.into(),
        event: Event {
            key: format!("log:{received}:{:016x}", hash.finish()),
            started: received / 1000,
            network: network.into(),
            port: Some(port.parse().ok()?),
            flow: Flow {
                host: host.into(),
                chains,
                rule: rule.into(),
                payload: history::safe(payload).into(),
            },
        },
    })
}

type SocketKey = (SocketAddr, bool, Option<u16>);

/// 录制增量和后台采集共用同一个匹配器，源端点、协议和目标端口均须相同。
#[derive(Default)]
pub(super) struct Samples<'a> {
    sockets: HashMap<SocketKey, Vec<(&'a str, i64, &'a Observation)>>,
}

impl<'a> Samples<'a> {
    /// 仅为需要核对的端点建索引，避免为五分钟内的每个长连接重复分配。
    pub(super) fn expect(&mut self, source: SocketAddr, event: &Event) {
        self.sockets
            .entry((source, event.network == "TCP", event.port))
            .or_default();
    }

    /// 新快照直接入索引以匹配先到的日志，旧快照只索引新日志涉及的端点。
    pub(super) fn insert(&mut self, id: &'a str, row: &'a Observation, fresh: bool) {
        if let (Some(source), Some(started)) = (row.source, row.started)
            && matches!(row.network.as_str(), "TCP" | "UDP")
        {
            let key = (source, row.network == "TCP", row.port);
            if fresh {
                self.sockets
                    .entry(key)
                    .or_default()
                    .push((id, started, row));
            } else if let Some(entries) = self.sockets.get_mut(&key) {
                entries.push((id, started, row));
            }
        }
    }

    /// 逐个消耗同一时间范围内目标一致的候选，优先使用时间最接近的快照。
    pub(super) fn take(
        &mut self,
        source: SocketAddr,
        event: &Event,
    ) -> Option<(&'a str, &'a Observation)> {
        let rows = self
            .sockets
            .get_mut(&(source, event.network == "TCP", event.port))?;
        let target = &event.flow.host;
        let idx = rows
            .iter()
            .enumerate()
            .filter(|(_, (_, at, row))| {
                row.paired.as_ref().is_none_or(|key| key == &event.key)
                    && at.abs_diff(event.started) <= SAMPLE_MS
                    && (row.flow.host.eq_ignore_ascii_case(target)
                        || row.ip.eq_ignore_ascii_case(target)
                        || row.flow.host.is_empty())
            })
            .min_by_key(|(_, (id, at, _))| (at.abs_diff(event.started), *id))?
            .0;
        let (id, _, row) = rows.swap_remove(idx);
        Some((id, row))
    }
}

/// 采样与日志线程只在准备、提交两个阶段共享内存，写数据库期间不阻塞日志接收。
#[derive(Default)]
pub(super) struct Collector {
    /// 上次事务成功后可见的内核连接。
    pub(super) rows: HashMap<String, Observation>,
    /// 已确认只有日志的连接，历史库与探针使用同一份记录。
    pub(super) brief: VecDeque<Arc<Logged>>,
    /// 未提交的普通日志按接收顺序保留，失败时不移动队首。
    pending: VecDeque<Arc<Logged>>,
    /// 只用于识别同一条日志的重送，不按目标域名或秒数去重。
    received: HashMap<String, Instant>,
}

/// 一次采样的明细变更，与流量统计的 Batch 分开，提交前不改变可见数据。
#[derive(Default)]
pub(super) struct Changes {
    fresh: HashMap<String, Observation>,
    consumed: usize,
    /// 新增的仅日志连接。
    pub(super) added: Vec<Arc<Logged>>,
    /// 已有的日志记录获得快照，沿用同一条历史序号。
    pub(super) promoted: HashMap<String, Arc<Logged>>,
    /// 同批或后到日志与已采样连接的对应关系。
    pub(super) matched: HashMap<String, Arc<Logged>>,
}

impl Collector {
    /// 一次解析和去重，录制可立即显示，普通历史与五分钟汇总在下一次事务提交后同时可见。
    pub(super) fn observe(
        &mut self,
        through: i64,
        batch: &Batch,
        mut capture: impl FnMut(&Logged),
    ) {
        let now = Instant::now();
        for (received, line, private) in batch.routes() {
            let age = Duration::from_millis(through.saturating_sub(received / 1000).max(0) as u64);
            let Some(seen) = now.checked_sub(age) else {
                continue;
            };
            let Some(row) = parse(line, received, seen) else {
                continue;
            };
            if private {
                capture(&row);
                continue;
            }
            if self.received.insert(row.event.key.clone(), seen).is_none() {
                capture(&row);
                self.pending.push_back(Arc::new(row));
            }
        }
    }

    /// 优先用新快照替换已入库的日志，再让新日志匹配尚未使用的快照。
    pub(super) fn prepare(&self, snapshot: &Snapshot, now: Instant) -> Changes {
        let mut changes = Changes {
            consumed: self.pending.len(),
            ..Default::default()
        };
        for row in snapshot.connections.iter().flatten() {
            if !row.id.is_empty() && !self.rows.contains_key(&row.id) {
                changes
                    .fresh
                    .entry(row.id.clone())
                    .or_insert_with(|| Observation::new(row, now));
            }
        }
        if self.pending.is_empty() && (self.brief.is_empty() || changes.fresh.is_empty()) {
            return changes;
        }
        let mut samples = Samples::default();
        for (id, row) in &changes.fresh {
            samples.insert(id, row, true);
        }
        if !samples.sockets.is_empty() {
            for log in &self.brief {
                if let Some((id, _)) = samples.take(log.source, &log.event) {
                    changes.promoted.insert(id.into(), log.clone());
                }
            }
        }
        if !self.pending.is_empty() {
            for log in &self.pending {
                samples.expect(log.source, &log.event);
            }
            for (id, row) in &self.rows {
                if row.paired.is_none() {
                    samples.insert(id, row, false);
                }
            }
        }
        for log in &self.pending {
            if let Some((id, _)) = samples.take(log.source, &log.event) {
                changes.matched.insert(id.into(), log.clone());
            } else {
                changes.added.push(log.clone());
            }
        }
        changes
    }

    /// 只发布本次提交的队首和配对结果，提交期间到达的日志留给下一次采样。
    pub(super) fn publish(&mut self, changes: Changes, now: Instant, revision: &mut u64) {
        self.pending.drain(..changes.consumed);
        self.received
            .retain(|_, seen| now.duration_since(*seen) < SPAN);
        self.brief.extend(changes.added);
        let replaced: std::collections::HashSet<_> = changes
            .promoted
            .values()
            .map(|log| &log.event.key)
            .collect();
        self.brief.retain(|log| {
            now.duration_since(log.seen) < SPAN && !replaced.contains(&log.event.key)
        });
        for (id, mut row) in changes.fresh {
            *revision += 1;
            row.revision = *revision;
            self.rows.insert(id, row);
        }
        for (id, log) in changes.promoted.into_iter().chain(changes.matched) {
            if let Some(row) = self.rows.get_mut(&id) {
                row.paired = Some(log.event.key.clone());
                // 归属晚到时日志只补显示信息，不能扩大分流目标，也不回写流量基线。
                if row.app.key.is_empty() {
                    row.app.clone_from(&log.app);
                    row.process.clone_from(&log.process);
                    *revision += 1;
                    row.revision = *revision;
                }
            }
        }
    }

    /// 字节增量全部来自原始快照，清除统计时不丢失已确认的连接与配对状态。
    pub(super) fn update(
        &mut self,
        snapshot: &Snapshot,
        amounts: &HashMap<String, Bytes>,
        now: Instant,
        clear: bool,
        revision: &mut u64,
    ) {
        for row in snapshot.connections.iter().flatten() {
            let Some(amount) = amounts.get(&row.id) else {
                continue;
            };
            let Some(item) = self.rows.get_mut(&row.id) else {
                continue;
            };
            let m = &row.metadata;
            if clear {
                // 重置流量基线后以原连接键重新交付，录制窗口替换同一行，日志配对状态保留。
                *revision += 1;
                item.revision = *revision;
            }
            if !row.owner.key.is_empty() && item.app != row.owner {
                // 首帧可能尚未识别进程，按归属更新的顺序补发，不改变建立时间。
                *revision += 1;
                item.revision = *revision;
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

        self.rows.retain(|_, row| {
            if clear {
                row.amounts.clear();
            }
            while row
                .amounts
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at) >= SPAN)
            {
                row.amounts.pop_front();
            }
            now.duration_since(row.seen) < SPAN
        });
    }
}
