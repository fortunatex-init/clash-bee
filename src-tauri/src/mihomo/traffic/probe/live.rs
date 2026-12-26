//! 操作录制订阅后台采集的路由，额外的临时日志只在录制时可见。
use super::super::collection::Samples;
use super::{Capture, Event, Recent};
use crate::journal::stream::Batch;
use std::{net::SocketAddr, sync::Arc};

/// 录制游标独立于普通连接历史，保证结束前读取最后一个日志批次。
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
    /// 普通路由用于补齐短连接。临时调高级别产生的日志仍仅供本次录制使用。
    pub(crate) fn observe_logs(&mut self, through: i64, batch: Option<Arc<Batch>>) {
        let previous = self.live.through;
        self.live.through = through;
        let mut session = self.live.session.as_mut().filter(|s| previous < s.until);
        if let Some(active) = &mut session {
            active.interrupted |= batch.as_ref().is_none_or(|b| b.incomplete());
        }
        let Some(batch) = batch else { return };
        // 操作录制只接收统一采集器识别过的事件。临时调高级别时额外获得的日志不会排入历史。
        self.collection.observe(through, &batch, |row| {
            if let Some(active) = &mut session
                && (active.from..=active.until).contains(&row.event.started)
                && row.app.key == active.selected
            {
                self.revision += 1;
                active.pending.push(Pending {
                    source: row.source,
                    revision: self.revision,
                    event: row.event.clone(),
                    removed: None,
                });
            }
        });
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
        let mut samples = Samples::default();
        for p in session.pending.iter().filter(|p| p.removed.is_none()) {
            samples.expect(p.source, &p.event);
        }
        for (id, row) in &self.collection.rows {
            samples.insert(id, row, false);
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
            let matched = samples.take(p.source, e);
            if let Some((_, row)) = matched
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
                || self.sampled
                    <= e.started
                        .saturating_add(super::super::collection::SAMPLE_MS as i64)
        });
        batch.cursor = self.revision;
    }
}

#[cfg(test)]
mod tests;
