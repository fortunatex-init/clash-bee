//! 本机连接明细。连接属性单独保留，流量按小时分摊，不保存请求内容、凭据、程序路径或每秒采样点。
mod short;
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
    time::{Duration, Instant},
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
    /// 仅在本次采样成功后推进探针窗口，避免事务重试重复计量。
    pub(super) observations: super::probe::Shared,
    baseline: Baseline,
    /// 与当前内核共享不可变索引，历史记录永远使用采集时的规则。
    hits: std::sync::Arc<super::Index>,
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
    /// 仅在新实例激活时更换索引，不跨内核重用旧连接的命中。
    pub(super) fn new(hits: std::sync::Arc<super::Index>) -> Self {
        Self {
            hits,
            ..Self::default()
        }
    }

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
        // 计数先且只使用原始快照。日志队列到事务提交后才消费，写入失败时下次重新配对。
        let at = Instant::now();
        let changes = self
            .observations
            .lock()
            .map_err(|_| STORAGE)?
            .collection
            .prepare(snapshot, at);
        let result = access(local, |archive| {
            archive.prune(hour, crate::config::traffic_retention_hours())?;
            let tx = archive.db.transaction().map_err(|_| STORAGE)?;
            let next = self
                .write(&tx, snapshot, now, hour, &batch, &changes)
                .map_err(|_| STORAGE)?;
            short::write(&tx, &changes).map_err(|_| STORAGE)?;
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
            self.baseline = std::mem::take(&mut batch.next);
            self.active = next;
            self.last_seen = now;
            Ok(())
        });
        FAILED.store(result.is_err(), Ordering::Relaxed);
        if result.is_ok()
            && let Ok(mut recent) = self.observations.lock()
        {
            recent.commit(changes, snapshot, &batch.amounts, at, clear);
        }
        result
    }

    /// 停机时即使最后一次快照读取失败，也要提交剩余日志并补齐空闲连接的观测时间。
    pub(super) fn finish(&mut self, local: &Path) {
        let tail = self
            .observations
            .lock()
            .ok()
            .map(|recent| {
                recent
                    .collection
                    .prepare(&Snapshot::default(), Instant::now())
            })
            .unwrap_or_default();
        if self.active.is_empty() && tail.added.is_empty() && tail.matched.is_empty() {
            return;
        }
        let result = access(local, |a| {
            let tx = a.db.transaction().map_err(|_| STORAGE)?;
            short::write(&tx, &tail).map_err(|_| STORAGE)?;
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
        changes: &super::collection::Changes,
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
              (id,started,seen,process,product,network,host,ip,port,source,source_port,node,route,chains,rule,payload,download,upload,app_id,seq)
              VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
              ON CONFLICT(id) DO UPDATE SET seen=excluded.seen,
                download=download+excluded.download,upload=upload+excluded.upload,
                product=coalesce(nullif(excluded.product,''),connections.product),
                app_id=coalesce(nullif(excluded.app_id,''),connections.app_id),
                process=coalesce(nullif(excluded.process,''),connections.process),
                host=coalesce(nullif(excluded.host,''),connections.host),
                ip=coalesce(nullif(excluded.ip,''),connections.ip),
                chains=excluded.chains,node=excluded.node,route=excluded.route RETURNING seq",
            )?;
        let mut save_hit = tx.prepare_cached(
            "INSERT OR IGNORE INTO connection_rule_hits(seq,position,local,profile,fingerprint) VALUES(?,?,?,?,?)",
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
            let route = route_kind(node);
            let previous = short::replace(tx, changes, &row.id)?;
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
                    owner.key,
                    previous
                ],
                |r| r.get(0),
            )?;
            // 仅首次观测核对完整条件。原始进程路径不会随定位信息写入数据库。
            if !self.active.contains_key(&row.id)
                && let Some(policy) = row.chains.last()
                && let Some(hit) = self.hits.lookup(&row.rule, &row.rule_payload, policy)
            {
                save_hit.execute(params![
                    seq,
                    hit.position,
                    hit.local,
                    self.hits.profile.as_bytes().as_slice(),
                    hit.fingerprint.as_slice()
                ])?;
            }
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

/// 两种来源按同一链首判定出口，拒绝或未知路径不算代理。
fn route_kind(node: &str) -> &'static str {
    match node {
        "DIRECT" => "direct",
        "" | "PASS" | "REJECT" | "REJECT-DROP" => "other",
        _ => "proxy",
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
#[derive(Deserialize, Default, PartialEq, Eq)]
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
    /// 回放只读连接的存续区间，不使用小时累计流量。
    replay: bool,
    /// 仅返回整段时间轴的峰值，不读取应用、域名等连接明细。
    replay_overview: bool,
    /// 指定回放窗口或明细分段的起点（毫秒）。首次进入时按筛选结果定位。
    replay_start: Option<i64>,
    /// 历史列表打开分流时跨页汇总进程与出口，无需返回每个目标域名。
    routing: bool,
    /// 品牌别名由界面统一解析，只作为参数参与查询。
    aliases: Vec<String>,
}

/// 只读查询不创建数据库，便携版首次打开规则页也可直接手动输入。
fn open_reader(local: &Path) -> Result<Option<Connection>> {
    if !local.join(FILE).try_exists().map_err(|_| STORAGE)? {
        return Ok(None);
    }
    let db =
        Connection::open_with_flags(local.join(FILE), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| STORAGE)?;
    db.busy_timeout(Duration::from_secs(2))
        .map_err(|_| STORAGE)?;
    Ok(Some(db))
}

mod paging;
pub(crate) use paging::Pages;
mod replay;
pub(crate) mod sandbox;

/// 按历史保留期对连接去重，跨小时仅累加窗口内的上下行增量。无法唯一匹配的行返回空值。
pub(crate) fn rule_stats(
    local: &Path,
    profile: uuid::Uuid,
    data: &Value,
    sources: &[usize],
    hours: i64,
) -> Result<Value> {
    let index = super::Index::new(profile, data, sources);
    let since = cutoff(chrono::Utc::now().timestamp_millis(), hours) / 1000;
    let rows = rule_totals(
        local,
        &index,
        data["rules"].as_array().map_or(0, Vec::len),
        since,
    )?;
    Ok(json!({"days":hours/24,"rows":rows}))
}

/// 只用规则摘要关联历史，旧版本没有归属的连接不参与。未建立历史库时明确返回零。
fn rule_totals(
    local: &Path,
    index: &super::Index,
    count: usize,
    since: i64,
) -> Result<Vec<Option<(u64, u64)>>> {
    let mut totals = vec![None; count];
    let mut positions = HashMap::new();
    for hit in index.unique() {
        totals[hit.position - 1] = Some((0, 0));
        positions.insert(hit.fingerprint, hit.position - 1);
    }
    let Some(db) = open_reader(local)? else {
        return Ok(totals);
    };
    if !db
        .table_exists(None, "connection_rule_hits")
        .map_err(|_| STORAGE)?
    {
        return Ok(totals);
    }
    let mut stmt = db
        .prepare(
            "SELECT r.fingerprint,count(DISTINCT r.seq),sum(h.upload+h.download)
         FROM connection_rule_hits r JOIN connection_hours h ON h.seq=r.seq
         WHERE r.profile=?1 AND h.hour>=?2 GROUP BY r.fingerprint",
        )
        .map_err(|_| STORAGE)?;
    let rows = stmt
        .query_map(params![index.profile.as_bytes().as_slice(), since], |row| {
            Ok((row.get::<_, [u8; 32]>(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|_| STORAGE)?;
    for row in rows {
        let (key, hits, bytes) = row.map_err(|_| STORAGE)?;
        if let Some(&i) = positions.get(&key) {
            totals[i] = Some((hits, bytes));
        }
    }
    Ok(totals)
}

/// 连接按毫秒、排行按整点秒独立筛选。只投影应用字段，跨小时和跨来源的重复记录合并。
pub(crate) fn simulation_apps(local: &Path, seen_ms: i64, hour_s: i64) -> Result<Value> {
    let Some(db) = open_reader(local)? else {
        return Ok(json!([]));
    };
    let mut statement = db.prepare(
        "SELECT app_id, process, product, max(at) AS recent FROM (
            SELECT app_id, process, product, seen AS at FROM connections WHERE seen >= ?1
            UNION ALL
            SELECT key, process, name, hour * 1000 FROM traffic_ranks WHERE kind='app' AND hour >= ?2
        ) WHERE process <> '' GROUP BY app_id, process, product ORDER BY recent DESC, process"
    ).map_err(|_| STORAGE)?;
    let rows = statement
        .query_map(params![seen_ms, hour_s], |row| {
            Ok(
                json!({"appId":row.get::<_, String>(0)?, "process":row.get::<_, String>(1)?,
            "product":row.get::<_, String>(2)?}),
            )
        })
        .map_err(|_| STORAGE)?;
    Ok(Value::Array(
        rows.collect::<rusqlite::Result<_>>().map_err(|_| STORAGE)?,
    ))
}

impl Pages {
    /// 每次读取使用独立事务，翻页期间不占用数据库连接或阻塞后台采样。
    pub(crate) fn query(&self, local: &Path, filter: Filter, cutoff: i64) -> Result<Value> {
        let failed = FAILED.load(Ordering::Relaxed);
        let Some(db) = open_reader(local)? else {
            return Ok(
                json!({"rows":[],"total":0,"download":0,"upload":0,"targets":0,"snapshot":0,"failed":failed}),
            );
        };
        let tx = db.unchecked_transaction().map_err(|_| STORAGE)?;
        scan(&tx, filter, cutoff, failed, self, true).map_err(|_| STORAGE.into())
    }
}

/// 统计、明细与流向共用筛选条件。流向按完整路径汇总，避免把同一出口上的无关连接串联。
fn scan(
    tx: &Connection,
    mut f: Filter,
    cutoff: i64,
    failed: bool,
    pages: &Pages,
    allow_cursor: bool,
) -> rusqlite::Result<Value> {
    let snapshot = match f.snapshot {
        Some(id) => id,
        None => tx.query_row("SELECT coalesce(max(seq),0) FROM connections", [], |row| {
            row.get::<_, i64>(0)
        })?,
    };
    // 仅当覆盖全部分段时才能使用累计列，缩短保留期后尚未清理的分段也要排除。
    let start = cutoff.max(f.start.unwrap_or(0));
    let end = f.end.unwrap_or(i64::MAX);
    let whole = !f.replay
        && f.start.is_none()
        && f.end.is_none()
        && start % 3_600_000 == 0
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM connection_hours WHERE hour<?)",
            [start / 1000],
            |r| r.get::<_, bool>(0),
        )?;
    // 旧记录没有归属字段。读取时按内核 DNS 证据补上标识，不改写已保存的历史。
    let dns = "process='' AND source='' AND source_port IN ('','0') AND app_id=''";
    let product = format!("CASE WHEN {dns} AND product='' THEN '内核 DNS' ELSE product END");
    let app_id = format!("CASE WHEN {dns} THEN 'core:dns' ELSE app_id END");
    let conditions = format!("connections.seq<=?3
      AND (?4='' OR network=?4) AND (?5='' OR route=?5)
      AND (?6='' OR instr(lower(process),lower(?6)) OR instr(lower(product),lower(?6))
        OR instr(lower(host||':'||port),lower(?6)) OR instr(ip,?6) OR instr(source||':'||source_port,?6)
        OR instr(lower(rule||' '||payload),lower(?6)) OR instr(lower(chains),lower(?6))
        OR instr(lower(id),lower(?6)) OR (app_id NOT LIKE 'brand:%' AND
          (lower(process) IN (SELECT value FROM json_each(?7)) OR lower(product) IN (SELECT value FROM json_each(?7))))
        OR (app_id LIKE 'brand:%' AND instr(substr(app_id,7),lower(?6)))
        OR ((app_id='core:dns' OR ({dns}))
          AND (instr('内核 dns',lower(?6)) OR instr('core dns',lower(?6)) OR instr('core:dns',lower(?6)))))");
    let aliases = json!(f.aliases).to_string();
    if f.replay {
        // 上界只限制建立时间，允许跨窗口、跨日的长连接在回放时继续出现。
        // 优先从最近的观测记录定位，再排序窗口内的结果，避免为开始时间排序扫描所有旧连接。
        let predicate = format!(
            "FROM connections INDEXED BY history_seen
             WHERE seen>=?1 AND started<?2 AND started<=seen AND {conditions}"
        );
        let args = |lo: i64, hi: i64| {
            (
                lo,
                hi,
                snapshot,
                &f.protocol,
                &f.route,
                f.query.trim(),
                &aliases,
            )
        };
        let limit = end.min(chrono::Utc::now().timestamp_millis().saturating_add(1));
        if start >= limit {
            return Ok(json!({"rows":[],"snapshot":snapshot,"failed":failed}));
        }
        // 自选范围只限制在保留期内，十分钟是默认回放长度和每次明细的最大跨度。
        const WINDOW: i64 = 600_000;
        let (lo, hi) = if let Some(at) = f.replay_start {
            let lo = at.max(start);
            if lo >= limit {
                return Ok(json!({"rows":[],"snapshot":snapshot,"failed":failed}));
            }
            let hi = if f.replay_overview {
                limit
            } else {
                (lo + WINDOW).min(limit)
            };
            (lo, hi)
        } else {
            let latest: Option<i64> = tx.query_row(
                &format!("SELECT max(seen) {predicate}"),
                args(start, limit),
                |row| row.get(0),
            )?;
            let hi = latest.map_or(limit, |ms| ms.saturating_add(1).min(limit));
            let lo = ((hi - 1) / 1000 * 1000 - WINDOW + 1000).max(start);
            (lo, hi)
        };
        if f.replay_overview {
            // 沿已有观测时间索引逆序扫描，只传少量峰值。后续分段共享这个最大记录序号。
            let mut statement = tx.prepare(&format!(
                "SELECT started,seen {predicate} ORDER BY seen DESC"
            ))?;
            let mut cursor = statement.query(args(lo, hi))?;
            let mut overview = replay::Overview::new(lo, hi);
            while let Some(row) = cursor.next()? {
                overview.observe(row.get(0)?, row.get(1)?);
            }
            return Ok(overview.finish(snapshot, failed));
        }
        let sql = format!(
            "SELECT seq,started,seen,process,{product},{app_id},host,node,network
             {predicate} ORDER BY started DESC,seq DESC"
        );
        let mut stmt = tx.prepare(&sql)?;
        let mut cursor = stmt.query(args(lo, hi))?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next()? {
            let text = |i| row.get::<_, String>(i);
            rows.push(json!({
                "id":row.get::<_, i64>(0)?, "started":row.get::<_, i64>(1)?,
                "seen":row.get::<_, i64>(2)?, "process":text(3)?, "product":text(4)?,
                "appId":text(5)?, "host":text(6)?, "node":text(7)?, "network":text(8)?
            }));
        }
        let mut result = json!({"snapshot":snapshot,"failed":failed,"start":lo,"end":hi});
        result["rows"] = Value::Array(rows);
        return Ok(result);
    }
    // 页码只决定读取位置，不属于筛选条件。刷新请求没有快照，始终重新统计。
    let requested = i64::from(std::mem::take(&mut f.page).saturating_sub(1)) * PAGE;
    let cached = if allow_cursor {
        pages.adjacent(&f, start, requested)
    } else {
        None
    };
    let args = params![
        start,
        end,
        snapshot,
        f.protocol,
        f.route,
        f.query.trim(),
        aliases
    ];
    let summary = match cached {
        Some((summary, _)) => summary,
        None => paging::summarize(tx, &f, whole, &conditions, args)?,
    };
    let offset = requested.min((summary.total - 1).max(0) / PAGE * PAGE);
    let predicate = paging::predicate(
        &conditions,
        whole,
        f.flow,
        summary,
        offset,
        cached.map(|(_, cursor)| cursor),
    );
    // 仅插入固定 SQL 片段和已约束的数值。列表分页，图表读取全部命中路径。
    // 首次升级后可能尚未开始采样。旧库只读查询不创建表，也不以当前订阅回填历史。
    let has_hits = !f.flow && tx.table_exists(None, "connection_rule_hits")?;
    let sql = if f.flow && f.routing {
        format!(
            "SELECT process,{product},'',node,sum(received),sum(sent),count(*),{app_id},sum(id GLOB 'log:*'){predicate}
            GROUP BY process,{product},node,{app_id}"
        )
    } else if f.flow {
        format!(
            "SELECT process,{product},host,node,sum(received),sum(sent),count(*),{app_id},sum(id GLOB 'log:*'){predicate}
            GROUP BY process,{product},host,node,{app_id}"
        )
    } else {
        format!("SELECT process,{product},host,node,received,sent,1,id,started,observed,ip,port,source,source_port,network,chains,rule,payload,{app_id},seq
         {predicate} ORDER BY started DESC,seq DESC")
    };
    // 在分页后关联，汇总与流向查询不付出连接规则表的额外成本。
    let sql = if has_hits {
        format!("SELECT page.*,hit.position,hit.local FROM ({sql}) AS page
            LEFT JOIN connection_rule_hits AS hit ON hit.seq=page.seq ORDER BY page.started DESC,page.seq DESC")
    } else {
        sql
    };
    let mut statement = tx.prepare(&sql)?;
    let mut cursor = statement.query(args)?;
    let mut rows = Vec::new();
    let mut bounds = None;
    while let Some(row) = cursor.next()? {
        let text = |i: usize| row.get::<_, String>(i);
        let num = |i: usize| row.get::<_, i64>(i);
        let mut item = json!({"metadata":{"process":text(0)?,"host":text(2)?},"product":text(1)?,
            "appId":text(if f.flow {7}else{18})?, "download":num(4)?,"upload":num(5)?,"count":num(6)?});
        if f.flow {
            item["chains"] = json!([text(3)?]);
            item["logOnly"] = json!(num(8)?);
        } else {
            let key = (num(8)?, num(19)?);
            bounds.get_or_insert((key, key)).1 = key;
            let id = text(7)?;
            item["logOnly"] = json!(usize::from(id.starts_with("log:")));
            item["id"] = json!(id);
            item["started"] = json!(key.0);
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
            if has_hits && let Some(position) = row.get::<_, Option<i64>>(20)? {
                item["ruleHit"] = json!({"position":position,"local":row.get::<_,bool>(21)?});
            }
        }
        rows.push(item);
    }
    // 采样期间应用或出口归属可能改变。游标读到的条数与快照不符时，按当前事务重新定位。
    if cached.is_some() && rows.len() as i64 != (summary.total - offset).min(PAGE) {
        f.page = (offset / PAGE + 1) as u32;
        return scan(tx, f, cutoff, failed, pages, false);
    }
    if let Some((first, last)) = bounds {
        f.snapshot = Some(snapshot);
        pages.remember(f, start, offset, summary, first, last);
    }
    let paging::Summary {
        total,
        download,
        upload,
        targets,
        other_down,
        other_up,
        ..
    } = summary;
    Ok(
        json!({"rows":rows,"snapshot":snapshot,"total":total,"download":download+other_down,"extraDownload":other_down,
        "upload":upload+other_up,"extraUpload":other_up,"targets":targets,"page":offset/PAGE+1,"pageSize":PAGE,"failed":failed}),
    )
}
