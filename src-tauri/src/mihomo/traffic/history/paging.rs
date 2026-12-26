//! 列表只记住上一页的汇总和排序边界，不长期持有 SQLite 读事务或整批连接明细。
use super::{Connection, Filter, PAGE};
use rusqlite::ToSql;
use std::sync::Mutex;

/// 先按整点索引缩小范围，再用实际观测毫秒处理边界，右端点不包含在内。
const HOURS: &str = "h.hour>=?1/3600000*3600 AND h.hour<=(?2-1)/3600000*3600
                     AND h.seen>=?1 AND h.seen<?2";
/// 时间相同时，连接序号决定先后，顺序与 history_started 索引一致。
type Key = (i64, i64);

/// 汇总属于固定筛选快照。未归属的流量不能重复计入明细或流向。
#[derive(Clone, Copy)]
pub(super) struct Summary {
    pub total: i64,
    pub download: i64,
    pub upload: i64,
    pub targets: i64,
    pub other_down: i64,
    pub other_up: i64,
    /// 直接定位历史日期的最新命中项，避免从今天向前扫描整库。
    newest: i64,
}

/// 单个用户数据目录只保留一个列表位置，筛选条件包含快照序号，不含页码。
struct Page {
    filter: Filter,
    /// 保留期滚动后，即使日期输入框没变也需要重新统计。
    start: i64,
    offset: i64,
    summary: Summary,
    first: Key,
    last: Key,
}

/// 仅在读取或替换上一页状态时加锁，耗时的查询互不阻塞。
#[derive(Default)]
pub(crate) struct Pages(Mutex<Option<Page>>);

/// 向前翻页时先按升序取最近的十条，外层仍按时间倒序展示。
#[derive(Clone, Copy)]
pub(super) enum Cursor {
    Previous(Key),
    Next(Key),
}

impl Pages {
    /// 只允许同一快照下的相邻页复用汇总，首查、刷新、跳页和图表独立计算。
    pub(super) fn adjacent(
        &self,
        filter: &Filter,
        start: i64,
        offset: i64,
    ) -> Option<(Summary, Cursor)> {
        if filter.flow || filter.snapshot.is_none() {
            return None;
        }
        let cached = self.0.lock().ok()?;
        let page = cached.as_ref()?;
        if page.start != start || page.filter != *filter || offset >= page.summary.total {
            return None;
        }
        let cursor = if offset == page.offset + PAGE {
            Cursor::Next(page.last)
        } else if offset + PAGE == page.offset {
            Cursor::Previous(page.first)
        } else {
            return None;
        };
        Some((page.summary, cursor))
    }

    /// 替换上一次的定位信息，内存占用不随翻页数或连接数增长。
    pub(super) fn remember(
        &self,
        filter: Filter,
        start: i64,
        offset: i64,
        summary: Summary,
        first: Key,
        last: Key,
    ) {
        if let Ok(mut cached) = self.0.lock() {
            *cached = Some(Page {
                filter,
                start,
                offset,
                summary,
                first,
                last,
            });
        }
    }
}

/// 连接数按序号去重，字节直接累加窗口内的小时增量，省去按连接分组的中间表。
pub(super) fn summarize(
    db: &Connection,
    f: &Filter,
    whole: bool,
    conditions: &str,
    args: &[&dyn ToSql],
) -> rusqlite::Result<Summary> {
    let sql = if whole {
        format!(
            "SELECT count(*),sum(download),sum(upload),count(DISTINCT host),max(started)
            FROM connections WHERE seen>=?1 AND seen<?2 AND {conditions}"
        )
    } else {
        format!("SELECT count(DISTINCT h.seq),sum(h.download),sum(h.upload),count(DISTINCT host),max(started)
            FROM connection_hours h JOIN connections ON connections.seq=h.seq
            WHERE {HOURS} AND {conditions}")
    };
    let mut summary = db.query_row(&sql, args, |r| {
        let amount = |i: usize| r.get::<_, Option<i64>>(i).map(Option::unwrap_or_default);
        Ok(Summary {
            total: r.get(0)?,
            download: amount(1)?,
            upload: amount(2)?,
            targets: r.get(3)?,
            newest: amount(4)?,
            other_down: 0,
            other_up: 0,
        })
    })?;
    // 有筛选条件时无法判断差额的来源。旧版校正量按完整时间范围抵扣。
    if f.query.trim().is_empty() && f.protocol.is_empty() && f.route.is_empty() {
        (summary.other_down, summary.other_up) = db.query_row(
            "SELECT coalesce(sum(down)+max(0,sum(legacy_down)),0),
             coalesce(sum(up)+max(0,sum(legacy_up)),0) FROM history_extra
             WHERE hour*1000>=? AND hour*1000<?",
            &args[..2],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
    }
    Ok(summary)
}

/// 从已有排序索引取一页序号，再按主键汇总这一页的小时分段。流向图仍包含所有命中路径。
pub(super) fn predicate(
    conditions: &str,
    whole: bool,
    flow: bool,
    summary: Summary,
    offset: i64,
    cursor: Option<Cursor>,
) -> String {
    let selected = if flow {
        "seq<=?3".to_owned()
    } else {
        // 游标来自库中整数，关键词、协议、出口和日期始终使用占位符。
        let (boundary, order, skip) = match cursor {
            Some(Cursor::Next((at, seq))) => (format!("(started,seq)<({at},{seq})"), "DESC", 0),
            Some(Cursor::Previous((at, seq))) => (format!("(started,seq)>({at},{seq})"), "ASC", 0),
            None => (format!("started<={}", summary.newest), "DESC", offset),
        };
        let observed = if whole {
            "seen>=?1 AND seen<?2".to_owned()
        } else {
            format!(
                "EXISTS(SELECT 1 FROM connection_hours h WHERE h.seq=connections.seq AND {HOURS})"
            )
        };
        let limit = PAGE.min(summary.total - offset);
        format!(
            "seq IN (SELECT seq FROM connections INDEXED BY history_started
            WHERE {boundary} AND {conditions} AND {observed}
            ORDER BY started {order},seq {order} LIMIT {limit} OFFSET {skip})"
        )
    };
    let source = if whole {
        format!(
            "(SELECT *,seen AS observed,download AS received,upload AS sent
            FROM connections WHERE {selected} AND seen>=?1 AND seen<?2) AS connections"
        )
    } else {
        format!(
            "connections JOIN (
            SELECT seq AS ref,max(seen) AS observed,sum(download) AS received,sum(upload) AS sent
            FROM connection_hours h WHERE {selected} AND {HOURS} GROUP BY seq
            ) ON seq=ref"
        )
    };
    if flow {
        format!(" FROM {source} WHERE {conditions}")
    } else {
        format!(" FROM {source}")
    }
}
