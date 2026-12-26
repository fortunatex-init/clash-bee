//! 沙盘只读取能归属到指定订阅的历史连接，不读取日志、进程路径或其他订阅的流量。
use super::{Result, STORAGE, open_reader};
use rusqlite::params;
use serde::Serialize;
use std::path::Path;
use uuid::Uuid;

/// 同一应用、目标和原出口按历史命中分开，避免把不同的改道原因混成一条。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sample {
    app_id: String,
    product: String,
    pub process: String,
    pub host: String,
    pub node: String,
    pub route: String,
    /// 仅展示采集时的序号和脱敏命中信息，不能用旧序号索引当前规则。
    position: usize,
    rule: String,
    payload: String,
    count: u64,
    bytes: u64,
}

/// 小时分段只参与窗口内的字节累加，连接数按唯一序号计算。边读边筛选以免复制完整历史。
pub(crate) fn visit(
    local: &Path,
    id: Uuid,
    since: i64,
    mut accept: impl FnMut(Sample),
) -> Result<()> {
    let Some(db) = open_reader(local)? else {
        return Ok(());
    };
    if !db
        .table_exists(None, "connection_rule_hits")
        .map_err(|_| STORAGE)?
    {
        return Ok(());
    }
    let mut statement = db
        .prepare(
            "SELECT c.app_id,c.product,c.process,c.host,c.node,c.route,r.position,c.rule,c.payload,
                count(DISTINCT c.seq),sum(h.download+h.upload)
         FROM connection_rule_hits r JOIN connections c ON c.seq=r.seq
         JOIN connection_hours h ON h.seq=c.seq
         WHERE r.profile=?1 AND h.hour>=?2
         GROUP BY c.app_id,c.product,c.process,c.host,c.node,c.route,r.position,c.rule,c.payload
         ORDER BY 11 DESC, 10 DESC, c.host,c.process,c.node",
        )
        .map_err(|_| STORAGE)?;
    let rows = statement
        .query_map(params![id.as_bytes().as_slice(), since], |row| {
            Ok(Sample {
                app_id: row.get(0)?,
                product: row.get(1)?,
                process: row.get(2)?,
                host: row.get(3)?,
                node: row.get(4)?,
                route: row.get(5)?,
                position: row.get(6)?,
                rule: row.get(7)?,
                payload: row.get(8)?,
                count: row.get(9)?,
                bytes: row.get(10)?,
            })
        })
        .map_err(|_| STORAGE)?;
    for row in rows {
        accept(row.map_err(|_| STORAGE)?);
    }
    Ok(())
}

/// 只用本订阅已归属的历史。跨小时连接数不翻倍，窗口外的字节和无明细流量不参与。
#[cfg(test)]
#[test]
fn sandbox_counts_only_attributed_bytes_in_window() {
    use super::super::storage;
    let dir = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let db = storage::open(dir.path()).unwrap();
    for seq in 1..=4 {
        db.execute("INSERT INTO connections VALUES (?1,?1,0,0,'web.exe','','TCP','example.org','','','','','HK','proxy','[]','Match','',900,900,'app')",[seq]).unwrap();
        if seq < 4 {
            let profile = if seq == 3 { Uuid::nil() } else { id };
            db.execute(
                "INSERT INTO connection_rule_hits VALUES (?1,1,0,?2,zeroblob(32))",
                params![seq, profile.as_bytes().as_slice()],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO connection_hours VALUES (?1,0,0,12,8),(?1,3600,3600000,4,1)",
            [seq],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO history_extra(hour,down,up) VALUES(3600,500,40)",
        [],
    )
    .unwrap();
    let totals = |start| {
        let mut out = Vec::new();
        visit(dir.path(), id, start, |sample| {
            out.push((sample.count, sample.bytes))
        })
        .unwrap();
        out
    };
    assert_eq!(totals(0), [(2, 50)]);
    assert_eq!(totals(3600), [(2, 10)]);
    assert!(totals(7200).is_empty());
}
