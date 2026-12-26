//! 操作录制的内核日志补采。只消费本转发实例的脱敏批次，不回查日志库或写入连接表。
use super::{Capture, Event, Flow, Recent, applications, history};
use crate::journal::stream::Batch;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};

/// 仅在相邻的快照周期内匹配同一端点，防止端口复用吞掉另一条短连接。
const SAMPLE_MS: i64 = 1000;

/// 只在准备好日志后订阅，非录制期间不保留脱敏批次。
#[derive(Default)]
pub(super) struct Live {
    through: i64,
    session: Option<Session>,
}

/// 一个浮窗只能录制一个应用。下一次录制即使应用不变也要重置区间和待确认事件。
struct Session {
    selected: String,
    from: i64,
    until: i64,
    interrupted: bool,
    pending: Vec<Pending>,
}

/// 日志缺少内核连接 ID，保留源端点直到能与后续快照配对。
struct Pending {
    source: SocketAddr,
    revision: u64,
    event: Event,
    /// 已匹配的临时事件须等窗口确认撤回后才能丢弃，避免 IPC 重试产生重复记录。
    removed: Option<u64>,
}

impl Recent {
    /// 仅在本次录制内解析日志，两个批次之间没有日志也要推进停止时使用的时间。
    pub(crate) fn observe_logs(&mut self, through: i64, batch: Option<Arc<Batch>>) {
        let previous = self.live.through;
        self.live.through = through;
        if let Some(session) = &mut self.live.session
            && previous < session.until
        {
            session.ingest(batch.as_deref(), &mut self.revision);
        }
    }

    /// 起点和日志订阅在同一把锁下确定，第一批数据不必等待界面下一次轮询。
    pub(crate) fn begin_capture(&mut self, selected: &str, from: i64) {
        self.live.session = Some(Session {
            selected: selected.to_owned(),
            from,
            until: i64::MAX,
            interrupted: false,
            pending: Vec::new(),
        });
    }

    /// 迟到的读取不能重开已结束的录制、切换应用或延长已确定的截止时间。
    pub(super) fn accepts(&mut self, selected: &str, from: i64, until: i64) -> bool {
        let Some(session) = &mut self.live.session else {
            return false;
        };
        if session.selected != selected || session.from != from {
            return false;
        }
        session.until = session.until.min(until);
        true
    }

    /// 关闭窗口或恢复普通探针读数时立即结束订阅，不积累整次录制的副本。
    pub(crate) fn end_capture(&mut self) {
        self.live.session = None;
    }

    /// 两路数据的先后顺序不固定。按协议、源端点和目标端口找候选，在其中按建立时间就近一对一匹配。
    pub(super) fn merge_logs(&mut self, after: u64, batch: &mut Capture) {
        let Some(session) = &mut self.live.session else {
            return;
        };
        batch.sampled = batch.sampled.min(self.live.through);
        batch.interrupted = session.interrupted;
        if session.pending.is_empty() {
            return;
        }
        let mut sockets = HashMap::<_, Vec<_>>::new();
        // 仅为还未确认的日志构建索引，大量历史连接不在每次轮询时重复分配。
        for p in &session.pending {
            if p.removed.is_none() {
                sockets
                    .entry((p.source, p.event.network == "TCP", p.event.port))
                    .or_default();
            }
        }
        for row in self.rows.values() {
            if let (Some(source), Some(started)) = (row.source, row.started)
                && matches!(row.network.as_str(), "TCP" | "UDP")
                && let Some(entries) = sockets.get_mut(&(source, row.network == "TCP", row.port))
            {
                entries.push((started, row));
            }
        }
        session.pending.retain_mut(|p| {
            if let Some(rev) = p.removed {
                if rev <= after {
                    return false;
                }
                batch.removed.push(p.event.key.clone());
                return true;
            }
            let e = &p.event;
            if e.started > session.until {
                return false;
            }
            let matched = sockets
                .get_mut(&(p.source, e.network == "TCP", e.port))
                .and_then(|rows| {
                    // 两者时间分别来自内核和本地接收，防止端口被后续连接复用时吞掉新事件。
                    let idx = rows
                        .iter()
                        .enumerate()
                        .filter(|(_, (at, row))| {
                            at.abs_diff(e.started) <= SAMPLE_MS as u64
                                && (row.flow.host.eq_ignore_ascii_case(&e.flow.host)
                                    || row.flow.host.is_empty())
                        })
                        .min_by_key(|(_, (at, _))| at.abs_diff(e.started))?
                        .0;
                    Some(rows.swap_remove(idx).1)
                });
            if let Some(row) = matched
                && (!row.app.key.is_empty() || row.started.is_some_and(|t| t < session.from))
            {
                // 快照可能给出更准确的应用归属、建立时间和链路。临时记录即使已经下发也要撤回。
                self.revision += 1;
                p.removed = Some(self.revision);
                batch.removed.push(e.key.clone());
                return true;
            }
            if p.revision > after {
                batch.events.push(e.clone());
            }
            // 窗口已确认收到且快照已覆盖时，只在窗口保留该短连接。
            p.revision > after
                || matched.is_some()
                || self.sampled <= e.started.saturating_add(SAMPLE_MS)
        });
        batch.cursor = self.revision;
    }
}

impl Session {
    /// 收到截止时间后不再接收新连接。丢批或断流时沿用原有录制不完整提示。
    fn ingest(&mut self, batch: Option<&Batch>, revision: &mut u64) {
        self.interrupted |= batch.is_none_or(Batch::incomplete);
        let Some(batch) = batch else { return };
        for (started, line) in batch.routes() {
            if (self.from..=self.until).contains(&started)
                && let Some((source, mut event)) = parse(line, started, &self.selected)
            {
                *revision += 1;
                event.key = format!("log-{revision}");
                self.pending.push(Pending {
                    source,
                    revision: *revision,
                    event,
                    removed: None,
                });
            }
        }
    }
}

/// 仅接受 Mihomo 明确标注进程和成功路由的 TCP/UDP 消息，忽略拨号失败、无进程及自由文本。
fn parse(line: &str, started: i64, selected: &str) -> Option<(SocketAddr, Event)> {
    let (network, rest) = line.strip_prefix('[')?.split_once("] ")?;
    if !matches!(network, "TCP" | "UDP") || line.contains(['\r', '\n', '\0']) {
        return None;
    }
    let (client, rest) = rest.split_once(" --> ")?;
    let (source, process) = client.strip_suffix(')')?.split_once('(')?;
    let source: SocketAddr = source.parse().ok()?;
    if source.port() == 0 || applications::log_owner(process)? != selected {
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
    Some((
        source,
        Event {
            key: String::new(),
            started,
            network: network.into(),
            port: Some(port.parse().ok()?),
            flow: Flow {
                host: host.into(),
                chains,
                rule: rule.into(),
                payload: history::safe(payload).into(),
            },
        },
    ))
}

#[cfg(test)]
mod tests;
