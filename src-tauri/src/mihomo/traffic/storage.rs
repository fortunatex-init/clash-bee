//! 连接明细与流量共用同一个 SQLite 文件。汇总和明细各自保留，互不级联清除。
use super::{AppLabel, Bytes, Hour, Result};
use rusqlite::{Connection, params};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

pub(super) const FILE: &str = "connections.sqlite3";
const READ: &str = "无法读取流量统计";
const SAVE: &str = "无法保存流量统计";

/// 只初始化当前表结构，不扫描或改写外部文件。统计与明细分别通过外键清理。
fn schema(db: &Connection) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
        PRAGMA auto_vacuum=INCREMENTAL;
        PRAGMA journal_mode=WAL;
        PRAGMA synchronous=NORMAL;
        PRAGMA secure_delete=ON;
        BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS connections(
          seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
          started INTEGER NOT NULL, seen INTEGER NOT NULL,
          process TEXT NOT NULL, product TEXT NOT NULL,
          network TEXT NOT NULL, host TEXT NOT NULL, ip TEXT NOT NULL, port TEXT NOT NULL,
          source TEXT NOT NULL, source_port TEXT NOT NULL,
          node TEXT NOT NULL, route TEXT NOT NULL, chains TEXT NOT NULL,
          rule TEXT NOT NULL, payload TEXT NOT NULL,
          download INTEGER NOT NULL, upload INTEGER NOT NULL, app_id TEXT NOT NULL DEFAULT '');
        CREATE INDEX IF NOT EXISTS history_seen ON connections(seen);
        CREATE INDEX IF NOT EXISTS history_started ON connections(started DESC,seq DESC);
        CREATE TABLE IF NOT EXISTS connection_rule_hits(
            seq INTEGER PRIMARY KEY REFERENCES connections(seq) ON DELETE CASCADE,
            position INTEGER NOT NULL, local INTEGER NOT NULL,
            profile BLOB NOT NULL, fingerprint BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS rule_scope ON connection_rule_hits(profile,fingerprint);
        CREATE TABLE IF NOT EXISTS connection_hours(
            seq INTEGER NOT NULL REFERENCES connections(seq) ON DELETE CASCADE,
            hour INTEGER NOT NULL, seen INTEGER NOT NULL, download INTEGER NOT NULL, upload INTEGER NOT NULL,
            PRIMARY KEY(seq,hour)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS connection_time ON connection_hours(hour,seq);
        CREATE TABLE IF NOT EXISTS history_extra(
        hour INTEGER PRIMARY KEY, down INTEGER NOT NULL, up INTEGER NOT NULL,
        legacy_down INTEGER NOT NULL DEFAULT 0, legacy_up INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS traffic_hours(
        hour INTEGER PRIMARY KEY, up INTEGER NOT NULL, down INTEGER NOT NULL, direct INTEGER NOT NULL, proxy INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS traffic_ranks(
        hour INTEGER NOT NULL REFERENCES traffic_hours(hour) ON DELETE CASCADE,
        kind TEXT NOT NULL, key TEXT NOT NULL, legacy_bytes INTEGER NOT NULL, name TEXT NOT NULL, process TEXT NOT NULL,
        upload INTEGER NOT NULL DEFAULT 0, download INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(hour,kind,key)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS node_quality(
          seq INTEGER PRIMARY KEY, profile BLOB NOT NULL, node BLOB NOT NULL,
          target BLOB NOT NULL, host TEXT NOT NULL, tested INTEGER NOT NULL, delay INTEGER);
        CREATE INDEX IF NOT EXISTS quality_lookup ON node_quality(profile,node,tested,seq);
        CREATE INDEX IF NOT EXISTS quality_expiry ON node_quality(tested);
        CREATE TABLE IF NOT EXISTS node_delay(
          profile BLOB NOT NULL, scope BLOB NOT NULL, tested INTEGER NOT NULL, delay INTEGER,
          PRIMARY KEY(profile,scope)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS delay_expiry ON node_delay(tested);
        CREATE TABLE IF NOT EXISTS app_icons(
        app_id TEXT PRIMARY KEY, icon BLOB NOT NULL, updated_at INTEGER NOT NULL,
        priority INTEGER NOT NULL, fingerprint TEXT NOT NULL) WITHOUT ROWID;
        COMMIT;",
    )
}

/// 仅访问本机的 SQLite 数据库。
pub(super) fn open(local: &Path) -> Result<Connection> {
    fs::create_dir_all(local).map_err(|_| SAVE)?;
    let db = Connection::open(local.join(FILE)).map_err(|_| READ)?;
    schema(&db).map_err(|_| SAVE)?;
    Ok(db)
}

/// 新采样只累计两个方向。已有的不分方向合计仍参与展示，不能因归属变更被挪走。
pub(super) fn add_sample(db: &Connection, hour: u64, h: &Hour<Bytes>) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO traffic_hours VALUES(?,?,?,?,?)
        ON CONFLICT(hour) DO UPDATE SET up=up+excluded.up,down=down+excluded.down,
        direct=direct+excluded.direct,proxy=proxy+excluded.proxy",
    )?
    .execute(params![hour, h.up, h.down, h.direct, h.proxy])?;
    let mut stmt = db.prepare_cached(
        "INSERT INTO traffic_ranks(hour,kind,key,upload,download,legacy_bytes,name,process) VALUES(?,?,?,?,?,0,?,?)
        ON CONFLICT(hour,kind,key) DO UPDATE SET upload=upload+excluded.upload,
        download=download+excluded.download,
        name=coalesce(nullif(excluded.name,''),name),process=coalesce(nullif(excluded.process,''),process)",
    )?;
    for (kind, rows) in [("app", &h.apps), ("host", &h.hosts), ("node", &h.nodes)] {
        for (key, amount) in rows {
            let label = if kind == "app" {
                h.app_labels.get(key)
            } else {
                None
            };
            stmt.execute(params![
                hour,
                kind,
                key,
                amount.up,
                amount.down,
                label.map_or("", |v| v.name.as_str()),
                label.map_or("", |v| v.process.as_str())
            ])?;
        }
    }
    Ok(())
}

/// 异步识别出宿主时只转移本小时已分配的字节。清除后不重新带回旧排行。
pub(super) fn debit(db: &Connection, hour: u64, key: &str, amount: Bytes) -> rusqlite::Result<()> {
    db.prepare_cached(
        "UPDATE traffic_ranks SET upload=upload-?3,download=download-?4
         WHERE hour=?1 AND kind='app' AND key=?2",
    )?
    .execute(params![hour, key, amount.up, amount.down])?;
    db.prepare_cached(
        "DELETE FROM traffic_ranks WHERE hour=?1 AND kind='app' AND key=?2
         AND upload=0 AND download=0 AND legacy_bytes=0",
    )?
    .execute(params![hour, key])?;
    Ok(())
}

/// 按页面请求区间读取小时与排行，沿用前端原有的数据结构。
pub(super) fn range(
    db: &Connection,
    start: u64,
    end: u64,
) -> rusqlite::Result<BTreeMap<u64, Hour>> {
    let bounds = [start.min(i64::MAX as u64), end.min(i64::MAX as u64)];
    let mut hours = BTreeMap::new();
    let mut totals = db.prepare_cached(
        "SELECT hour,up,down,direct,proxy FROM traffic_hours WHERE hour>=? AND hour<?",
    )?;
    let mut rows = totals.query(bounds)?;
    while let Some(r) = rows.next()? {
        hours.insert(
            r.get(0)?,
            Hour {
                up: r.get(1)?,
                down: r.get(2)?,
                direct: r.get(3)?,
                proxy: r.get(4)?,
                ..Default::default()
            },
        );
    }
    let mut ranks = db.prepare_cached(
        "SELECT hour,kind,key,upload+download+legacy_bytes,name,process
         FROM traffic_ranks WHERE hour>=? AND hour<?",
    )?;
    let mut rows = ranks.query(bounds)?;
    while let Some(r) = rows.next()? {
        let Some(h) = hours.get_mut(&r.get::<_, u64>(0)?) else {
            continue;
        };
        let key: String = r.get(2)?;
        let table = match r.get::<_, String>(1)?.as_str() {
            "app" => {
                let name: String = r.get(4)?;
                if !name.is_empty() {
                    h.app_labels.insert(
                        key.clone(),
                        AppLabel {
                            name,
                            process: r.get(5)?,
                        },
                    );
                }
                &mut h.apps
            }
            "host" => &mut h.hosts,
            _ => &mut h.nodes,
        };
        table.insert(key, r.get(3)?);
    }
    Ok(hours)
}
