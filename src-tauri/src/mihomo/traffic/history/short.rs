//! 仅把后台已去重的普通路由写入连接明细。没有字节证据，不更新任何流量汇总、排行或差额。
use super::super::collection::Changes;
use super::{Connection, route_kind};
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use std::net::IpAddr;
#[cfg(test)]
mod tests;

/// 后到的快照在同一事务内复用旧序号。外键同时移除日志占用的零字节小时段，跨小时也只留真实采样。
pub(super) fn replace(
    tx: &Connection,
    changes: &Changes,
    id: &str,
) -> rusqlite::Result<Option<i64>> {
    let Some(log) = changes.promoted.get(id) else {
        return Ok(None);
    };
    tx.prepare_cached("DELETE FROM connections WHERE id=? RETURNING seq")?
        .query_row([&log.event.key], |r| r.get(0))
        .optional()
}

/// 日志仅有接收时刻，按这个时间建立查询分段。log: 前缀区分未知流量与已采样的零字节。
pub(super) fn write(tx: &Connection, changes: &Changes) -> rusqlite::Result<()> {
    if !changes.added.is_empty() {
        let mut insert = tx.prepare_cached(
            "INSERT INTO connections
            (id,started,seen,process,product,network,host,ip,port,source,source_port,node,route,chains,rule,payload,download,upload,app_id)
            VALUES (?1,?2,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,0,0,?16)
            ON CONFLICT(id) DO NOTHING RETURNING seq"
        )?;
        let mut slice = tx.prepare_cached(
            "INSERT INTO connection_hours(seq,hour,seen,download,upload) VALUES(?1,?2/3600000*3600,?2,0,0)"
        )?;
        for log in &changes.added {
            let event = &log.event;
            let flow = &event.flow;
            let node = flow.chains.first().map_or("", String::as_str);
            let ip = if flow.host.parse::<IpAddr>().is_ok() {
                flow.host.as_str()
            } else {
                ""
            };
            let seq: Option<i64> = insert
                .query_row(
                    params![
                        event.key,
                        event.started,
                        log.process,
                        log.app.name,
                        event.network,
                        flow.host,
                        ip,
                        event.port.map(|port| port.to_string()).unwrap_or_default(),
                        log.source.ip().to_string(),
                        log.source.port().to_string(),
                        node,
                        route_kind(node),
                        json!(&flow.chains).to_string(),
                        flow.rule,
                        flow.payload,
                        log.app.key
                    ],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(seq) = seq {
                slice.execute(params![seq, event.started])?;
            }
        }
    }
    // 同一条连接的进程可能稍后才识别。只补充尚未归属的历史明细，不改内核快照和应用流量归属。
    if !changes.matched.is_empty() || !changes.promoted.is_empty() {
        let mut fill = tx.prepare_cached(
            "UPDATE connections SET app_id=?2, product=?3,process=?4 WHERE id=?1 AND app_id=''",
        )?;
        for (id, log) in changes.matched.iter().chain(&changes.promoted) {
            fill.execute(params![id, log.app.key, log.app.name, log.process])?;
        }
    }
    Ok(())
}
