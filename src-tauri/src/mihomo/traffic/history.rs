//! 本机连接明细。连接属性单独保留，流量按小时分摊，不保存请求内容、凭据、程序路径或每秒采样点。
#[cfg(test)]
mod tests;
use super::{
    Baseline, Result, Snapshot, access,
    storage::{self, FILE, open},
};
use crate::mihomo::applications::{self, Owner};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const STORAGE: &str = "无法读取或写入连接历史";
/// 列表与日志共用默认值，流向查询仍统计全部命中记录。
const PAGE: i64 = crate::DEFAULT_PAGE_SIZE as i64;
static FAILED: AtomicBool = AtomicBool::new(false);

/// 只保留进程文件名。路径型规则和 URL 不写入历史。
pub(super) fn safe(text: &str) -> &str {
    if text.contains(['/', '\\', '?', '#', '@']) {
        ""
    } else {
        text
    }
}

/// 兼容内核用数字或字符串返回端口。
fn port(value: &Value) -> String {
    match value {
        Value::Number(v) => v.to_string(),
        Value::String(v) if v.bytes().all(|c| c.is_ascii_digit()) => v.clone(),
        _ => String::new(),
    }
}

/// 每个内核独占计数基线，写入失败时等待下次采样重试。
#[derive(Default)]
pub(super) struct Recorder {
    baseline: Baseline,
    /// 仅跟踪上一轮仍存活的连接。空闲时合并对最后观测时间的写入。
    active: HashMap<String, Saved>,
    last_seen: i64,
}

/// 缓存只在事务提交后更新，失败后下一轮仍能重试。
#[derive(Clone)]
struct Saved {
    written: i64,
    upload: u64,
    download: u64,
    owner: Owner,
}

impl Recorder {
    /// 单次采样只算一次增量，两个页面要么同时更新，要么都保持上次的状态。
    pub(super) fn sample(
        &mut self,
        local: &Path,
        snapshot: &Snapshot,
        now: i64,
        elapsed: f64,
        clear: bool,
    ) -> Result<()> {
        let hour = (now / 3_600_000 * 3600) as u64;
        let mut batch = self.baseline.collect(snapshot, hour);
        let result = access(local, |archive| {
            archive.prune(hour, crate::config::traffic_retention_hours())?;
            let tx = archive.db.transaction().map_err(|_| STORAGE)?;
            let next = self
                .write(&tx, snapshot, now, hour, &batch)
                .map_err(|_| STORAGE)?;
            let extra = batch.extra;
            if extra.up > 0 || extra.down > 0 {
                tx.execute(
                    "INSERT INTO history_extra(hour,down,up) VALUES(?,?,?) ON CONFLICT(hour) DO UPDATE SET
                    down=down+excluded.down,up=up+excluded.up",
                    params![hour, extra.down, extra.up],
                )
                .map_err(|_| STORAGE)?;
            }
            let h = &batch.totals;
            if clear {
                tx.execute("DELETE FROM traffic_hours", [])
                    .map_err(|_| STORAGE)?;
                for counter in batch.next.connections.values_mut() {
                    counter.credited = Default::default();
                }
            } else if h.up > 0 || h.down > 0 || !batch.debits.is_empty() {
                for (key, n) in &batch.debits {
                    storage::debit(&tx, hour, key, *n).map_err(|_| STORAGE)?;
                }
                storage::add_sample(&tx, hour, h).map_err(|_| STORAGE)?;
            }
            tx.commit().map_err(|_| STORAGE)?;
            if clear {
                archive.samples.clear();
            } else {
                archive.record_speed(h.up, h.down, elapsed);
            }
            archive.failed = false;
            self.baseline = batch.next;
            self.active = next;
            self.last_seen = now;
            Ok(())
        });
        FAILED.store(result.is_err(), Ordering::Relaxed);
        result
    }

    /// 内核停止时补齐空闲连接的最后观测时间，不重复计量字节。
    pub(super) fn finish(&mut self, local: &Path) {
        if self.active.is_empty() {
            return;
        }
        let result = access(local, |a| {
            let tx = a.db.transaction().map_err(|_| STORAGE)?;
            self.close(&tx, &HashMap::new()).map_err(|_| STORAGE)?;
            tx.commit().map_err(|_| STORAGE.into())
        });
        if result.is_err() {
            FAILED.store(true, Ordering::Relaxed);
        }
    }

    /// 仅修正实际观测到的最后一个小时，跨小时的旧流量不移动。
    fn close(&self, tx: &Connection, next: &HashMap<String, Saved>) -> rusqlite::Result<()> {
        let mut close = tx.prepare_cached("UPDATE connections SET seen=?1 WHERE id=?2")?;
        let mut end = tx.prepare_cached(
            "UPDATE connection_hours SET seen=?1
             WHERE seq=(SELECT seq FROM connections WHERE id=?2) AND hour=?1/3600000*3600",
        )?;
        for (id, saved) in &self.active {
            if saved.written != self.last_seen && !next.contains_key(id) {
                close.execute(params![self.last_seen, id])?;
                end.execute(params![self.last_seen, id])?;
            }
        }
        Ok(())
    }

    /// 同一连接跨小时仍只有一个序号，日期筛选按分段字节计算，空闲跨小时也留下观测记录。
    fn write(
        &self,
        tx: &Connection,
        snapshot: &Snapshot,
        now: i64,
        hour: u64,
        batch: &super::Batch,
    ) -> rusqlite::Result<HashMap<String, Saved>> {
        let rows = snapshot.connections.as_deref().unwrap_or_default();
        let mut next = HashMap::with_capacity(rows.len());
        let mut slice = tx.prepare_cached(
            "INSERT INTO connection_hours VALUES(?,?,?,?,?)
            ON CONFLICT(seq,hour) DO UPDATE SET seen=excluded.seen,
            download=download+excluded.download,upload=upload+excluded.upload",
        )?;
        let mut insert = tx.prepare_cached(
                "INSERT INTO connections
              (id,started,seen,process,product,network,host,ip,port,source,source_port,node,route,chains,rule,payload,download,upload,app_id)
              VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
              ON CONFLICT(id) DO UPDATE SET seen=excluded.seen,
                download=download+excluded.download,upload=upload+excluded.upload,
                product=coalesce(nullif(excluded.product,''),connections.product),
                app_id=coalesce(nullif(excluded.app_id,''),connections.app_id),
                process=coalesce(nullif(excluded.process,''),connections.process),
                host=coalesce(nullif(excluded.host,''),connections.host),
                ip=coalesce(nullif(excluded.ip,''),connections.ip),
                chains=excluded.chains,node=excluded.node,route=excluded.route RETURNING seq",
            )?;
        for row in rows.iter().filter(|r| !r.id.is_empty()) {
            if next.contains_key(&row.id) {
                continue;
            }
            let m = &row.metadata;
            let process = applications::file(&m.process, &m.process_path);
            let owner = &row.owner;
            // 归属变化必须立即更新，即使连接空闲、产品同名或字节数未变。
            if let Some(saved) = self.active.get(&row.id)
                && saved.upload == row.upload
                && saved.download == row.download
                && (owner.key.is_empty() || owner == &saved.owner)
                && saved.written / 3_600_000 == now / 3_600_000
                && (0..10_000).contains(&(now - saved.written))
            {
                next.insert(row.id.clone(), saved.clone());
                continue;
            }
            let started = chrono::DateTime::parse_from_rfc3339(&row.start)
                .map(|d| d.timestamp_millis())
                .unwrap_or(now);
            let host = [&m.host, &m.sniff_host, &m.destination_ip]
                .into_iter()
                .map(|v| safe(v))
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            let node = row.chains.first().map(String::as_str).unwrap_or_default();
            let route = match node {
                "DIRECT" => "direct",
                "" | "PASS" | "REJECT" | "REJECT-DROP" => "other",
                _ => "proxy",
            };
            let chains = json!(&row.chains).to_string();
            let amount = batch.amounts[&row.id];
            let seq: i64 = insert.query_row(
                params![
                    row.id,
                    started,
                    now,
                    process,
                    owner.name,
                    m.network.to_ascii_uppercase(),
                    host,
                    safe(&m.destination_ip),
                    port(&m.destination_port),
                    safe(&m.source_ip),
                    port(&m.source_port),
                    node,
                    route,
                    chains,
                    row.rule,
                    safe(&row.rule_payload),
                    amount.down,
                    amount.up,
                    owner.key
                ],
                |r| r.get(0),
            )?;
            slice.execute(params![seq, hour, now, amount.down, amount.up])?;
            next.insert(
                row.id.clone(),
                Saved {
                    written: now,
                    upload: row.upload,
                    download: row.download,
                    owner: owner.clone(),
                },
            );
        }
        self.close(tx, &next)?;
        Ok(next)
    }
}

/// 与流量统计共用小时窗口，避免同样天数在最早一小时出现偏差。
pub(crate) fn cutoff(now_ms: i64, hours: i64) -> i64 {
    super::first_hour(
        (now_ms.max(0) / 3_600_000 * 3600) as u64,
        hours.max(1) as u64,
    ) as i64
        * 1000
}

/// 清理连接及分段，不删除统计小时或排行。仍存活的长连接只移除过期部分。
pub(crate) fn prune(local: &Path, cutoff: i64) -> Result<()> {
    if !local.join(FILE).exists() {
        return Ok(());
    }
    let mut db = open(local)?;
    let tx = db.transaction().map_err(|_| STORAGE)?;
    // 长连接仍保留元数据时，从累计列中同步扣除已过期的分段。
    tx.execute(
        "UPDATE connections SET download=download-expired.d,upload=upload-expired.u FROM
        (SELECT seq AS ref,sum(download) AS d,sum(upload) AS u FROM connection_hours
        WHERE hour<=?1/3600000*3600 AND seen<?1 GROUP BY seq) AS expired
        WHERE seq=expired.ref AND seen>=?1",
        [cutoff],
    )
    .map_err(|_| STORAGE)?;
    tx.execute(
        "DELETE FROM connection_hours WHERE hour<=?1/3600000*3600 AND seen<?1",
        [cutoff],
    )
    .map_err(|_| STORAGE)?;
    tx.execute("DELETE FROM history_extra WHERE hour*1000<?1", [cutoff])
        .map_err(|_| STORAGE)?;
    tx.execute("DELETE FROM connections WHERE seen<?1", [cutoff])
        .map_err(|_| STORAGE)?;
    tx.commit().map_err(|_| STORAGE)?;
    db.execute_batch("PRAGMA incremental_vacuum(256);")
        .map_err(|_| STORAGE.into())
}

/// 时间是本地日历转换的 Unix 毫秒，结束时间不含在内。翻页时固定最大序号，排除新连接。
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Filter {
    start: Option<i64>,
    end: Option<i64>,
    query: String,
    protocol: String,
    route: String,
    page: u32,
    snapshot: Option<i64>,
    flow: bool,
    /// 历史列表打开分流时跨页汇总进程与出口，无需返回每个目标域名。
    routing: bool,
    /// 品牌别名由界面统一解析，只作为参数参与查询。
    aliases: Vec<String>,
}

/// 缩短窗口立即影响查询，数据库清理失败也不会展示过期数据。
pub(crate) fn query(local: &Path, filter: Filter, cutoff: i64) -> Result<Value> {
    let failed = FAILED.load(Ordering::Relaxed);
    if !local.join(FILE).try_exists().map_err(|_| STORAGE)? {
        return Ok(
            json!({"rows":[],"total":0,"download":0,"upload":0,"targets":0,"snapshot":0,"failed":failed}),
        );
    }
    let db =
        Connection::open_with_flags(local.join(FILE), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| STORAGE)?;
    db.busy_timeout(Duration::from_secs(2))
        .map_err(|_| STORAGE)?;
    scan(&db, filter, cutoff, failed).map_err(|_| STORAGE.into())
}

/// 统计、明细与流向共用筛选条件。流向按完整路径汇总，避免把同一出口上的无关连接串联。
fn scan(db: &Connection, f: Filter, cutoff: i64, failed: bool) -> rusqlite::Result<Value> {
    let tx = db.unchecked_transaction()?;
    let snapshot = match f.snapshot {
        Some(id) => id,
        None => tx.query_row("SELECT coalesce(max(seq),0) FROM connections", [], |row| {
            row.get::<_, i64>(0)
        })?,
    };
    // 全部日期是最常用的查询。确认没有尚待清理的分段后，直接用同一事务维护的累计列，
    // 避免每次翻页都对整个保留窗口的小时分段做两次分组。
    let start = cutoff.max(f.start.unwrap_or(0));
    let end = f.end.unwrap_or(i64::MAX);
    let whole = f.start.is_none()
        && f.end.is_none()
        && start % 3_600_000 == 0
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM connection_hours WHERE hour<?)",
            [start / 1000],
            |r| r.get::<_, bool>(0),
        )?;
    let source = if whole {
        "(SELECT *,seen AS observed,download AS received,upload AS sent FROM connections WHERE seen>=?1 AND seen<?2)"
    } else {
        "connections JOIN (
        SELECT seq AS ref,max(seen) AS observed,sum(download) AS received,sum(upload) AS sent
        FROM connection_hours WHERE hour>=?1/3600000*3600 AND hour<=(?2-1)/3600000*3600
        AND seen>=?1 AND seen<?2 AND seq<=?3 GROUP BY seq
      ) ON seq=ref"
    };
    let predicate = format!(" FROM {source} WHERE seq<=?3
      AND (?4='' OR network=?4) AND (?5='' OR route=?5)
      AND (?6='' OR instr(lower(process),lower(?6)) OR instr(lower(product),lower(?6))
        OR instr(lower(host||':'||port),lower(?6)) OR instr(ip,?6) OR instr(source||':'||source_port,?6)
        OR instr(lower(rule||' '||payload),lower(?6)) OR instr(lower(chains),lower(?6))
        OR instr(lower(id),lower(?6)) OR (app_id NOT LIKE 'brand:%' AND
          (lower(process) IN (SELECT value FROM json_each(?7)) OR lower(product) IN (SELECT value FROM json_each(?7))))
        OR (app_id LIKE 'brand:%' AND instr(substr(app_id,7),lower(?6))))");
    let args = params![
        start,
        end,
        snapshot,
        f.protocol,
        f.route,
        f.query.trim(),
        json!(f.aliases).to_string()
    ];
    let summary = format!(
        "SELECT count(*),coalesce(sum(received),0),coalesce(sum(sent),0),
         count(DISTINCT host){predicate}"
    );
    let (total, download, upload, targets): (i64, i64, i64, i64) =
        tx.query_row(&summary, args, |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    // 未采样到明细的流量仅进入无条件总量。搜索或筛选出口、协议时绝不猜测来源。
    let (other_down, other_up): (i64, i64) =
        if f.query.trim().is_empty() && f.protocol.is_empty() && f.route.is_empty() {
            tx.query_row(
                "SELECT coalesce(sum(down)+max(0,sum(legacy_down)),0),
            coalesce(sum(up)+max(0,sum(legacy_up)),0) FROM history_extra
            WHERE hour*1000>=? AND hour*1000<?",
                params![start, end],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
        } else {
            (0, 0)
        };
    let offset = (i64::from(f.page.saturating_sub(1)) * PAGE).min((total - 1).max(0) / PAGE * PAGE);
    // 仅插入固定 SQL 片段和已约束的数值。列表分页，图表读取全部命中路径。
    let sql = if f.flow && f.routing {
        format!(
            "SELECT process,product,'',node,sum(received),sum(sent),count(*),app_id{predicate}
            GROUP BY process,product,node,app_id"
        )
    } else if f.flow {
        format!(
            "SELECT process,product,host,node,sum(received),sum(sent),count(*),app_id{predicate}
            GROUP BY process,product,host,node,app_id"
        )
    } else {
        format!("SELECT process,product,host,node,received,sent,1,id,started,observed,ip,port,source,source_port,network,chains,rule,payload,app_id
         {predicate} ORDER BY started DESC,seq DESC LIMIT {PAGE} OFFSET {offset}")
    };
    let mut statement = tx.prepare(&sql)?;
    let mut cursor = statement.query(args)?;
    let mut rows = Vec::new();
    while let Some(row) = cursor.next()? {
        let text = |i: usize| row.get::<_, String>(i);
        let num = |i: usize| row.get::<_, i64>(i);
        let mut item = json!({"metadata":{"process":text(0)?,"host":text(2)?},"product":text(1)?,
            "appId":text(if f.flow {7}else{18})?, "download":num(4)?,"upload":num(5)?,"count":num(6)?});
        if f.flow {
            item["chains"] = json!([text(3)?]);
        } else {
            item["id"] = json!(text(7)?);
            item["started"] = json!(num(8)?);
            item["seen"] = json!(num(9)?);
            let meta = &mut item["metadata"];
            meta["destinationIP"] = json!(text(10)?);
            meta["destinationPort"] = json!(text(11)?);
            meta["sourceIP"] = json!(text(12)?);
            meta["sourcePort"] = json!(text(13)?);
            meta["network"] = json!(text(14)?);
            item["chains"] = serde_json::from_str(&text(15)?).unwrap_or_else(|_| json!([]));
            item["rule"] = json!(text(16)?);
            item["rulePayload"] = json!(text(17)?);
        }
        rows.push(item);
    }
    Ok(
        json!({"rows":rows,"snapshot":snapshot,"total":total,"download":download+other_down,"extraDownload":other_down,
        "upload":upload+other_up,"extraUpload":other_up,"targets":targets,"page":offset/PAGE+1,"pageSize":PAGE,"failed":failed}),
    )
}
