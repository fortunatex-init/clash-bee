//! 客户端独立保存两类历史。只有交互用户进程打开数据库，系统服务仅移交脱敏事件。
pub(crate) mod events;
pub(crate) mod stream;
#[cfg(test)]
mod tests;
use crate::mihomo::traffic::history;
use chrono::{Local, TimeZone, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tempfile::NamedTempFile;

const STORAGE: &str = "无法读取或写入日志，请检查本机存储";
const EXPORT: &str = "日志导出失败，请检查保存位置";
#[cfg(test)]
const RETENTION: i64 = 30 * 24 * 3600 * 1_000_000;
/// 浏览器分批导出沿用原有批量大小，与页面显示条数无关。
const EXPORT_BATCH: u16 = 100;
type Result<T> = std::result::Result<T, String>;
static STORE: OnceLock<Journal> = OnceLock::new();

/// 查询与偏好保存共用相同的分页选项，旧请求默认读取 10 条。
pub(crate) fn page_size(size: Option<u16>) -> Result<u16> {
    match size.unwrap_or(crate::DEFAULT_PAGE_SIZE) {
        n @ (10 | 20 | 50 | 100) => Ok(n),
        _ => Err("日志每页条数无效".into()),
    }
}

/// 只用枚举选择日志来源，不接受外部提供的表名、文件或目录。
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Source {
    Core,
    Client,
}
impl Source {
    /// 固定名称也用于导出文件名。
    fn key(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Client => "client",
        }
    }
}

/// received 记录接收时刻，避免只提供时分秒的内核记录在跨天或批量写入时归错日期。
#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    received: i64,
    level: String,
    message: String,
    english: Option<String>,
    fields: Option<String>,
}

/// 时间均为当前用户选择的本地日期对应的毫秒边界，end 为开区间。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Filter {
    source: Source,
    /// 只用于列表查询，导出时由后端指定批量大小。
    page_size: Option<u16>,
    #[serde(default)]
    query: String,
    level: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    #[serde(default)]
    english: bool,
    #[serde(default)]
    structured: bool,
    /// 暂停或翻页时锁定已见记录，后续写入不会挤走历史页中的记录。
    snapshot: Option<i64>,
}

/// 日志与内核控制分离，读取、清除和保存文件都不获取代理管理锁。
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub(crate) enum Request {
    /// 仅接收页面上已分组的标识，不允许通过前端指定可执行文件路径。
    AppIcons {
        ids: Vec<String>,
        known: Option<u64>,
    },
    ConnectionHistory {
        filter: history::Filter,
    },
    /// 规则模拟器只需应用归属和进程名，不读取访问目标。
    SimulationApps,
    LogHistory {
        filter: Filter,
        before: Option<i64>,
        known: Option<i64>,
    },
    ClearLogs {
        source: Source,
    },
    ExportLogs {
        filter: Filter,
        before: Option<i64>,
    },
}

/// 数据库句柄串行批量写入。历史读取使用 WAL 的独立快照，不让保存对话框占住采集线程。
struct Journal {
    path: PathBuf,
    settings: PathBuf,
    writer: Mutex<Option<Connection>>,
    /// 仅在本次会话内复用连接列表的统计和相邻页位置。
    history_pages: history::Pages,
    failed: [AtomicBool; 2],
}

impl Journal {
    /// 日志独立于偏好、订阅和流量文件。存储暂时不可用时允许下次写入重试。
    fn new(local: PathBuf, settings: PathBuf) -> Self {
        Self {
            path: local.join("logs.sqlite3"),
            settings,
            writer: Mutex::new(None),
            history_pages: history::Pages::default(),
            failed: [AtomicBool::new(false), AtomicBool::new(false)],
        }
    }

    /// 首次建表。清除时间戳用于拦截在清除前已采集、清除后才送达的批次。
    fn open(&self) -> rusqlite::Result<Connection> {
        let db = Connection::open(&self.path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch(
            "PRAGMA auto_vacuum=INCREMENTAL;
          PRAGMA journal_mode=WAL;
          PRAGMA secure_delete=ON;
          PRAGMA synchronous=NORMAL;
          CREATE TABLE IF NOT EXISTS logs(
            id INTEGER PRIMARY KEY AUTOINCREMENT, source TEXT NOT NULL, received INTEGER NOT NULL,
            level TEXT NOT NULL, message TEXT NOT NULL, english TEXT, fields TEXT);
          CREATE INDEX IF NOT EXISTS logs_by_source ON logs(source,id);
          CREATE INDEX IF NOT EXISTS logs_by_time ON logs(received);
          CREATE TABLE IF NOT EXISTS cleared(source TEXT PRIMARY KEY, through INTEGER NOT NULL);",
        )?;
        Ok(db)
    }

    /// 在工作进程中使用固定数据库。读写失败只影响日志，不向调用方返回含文件路径的数据库错误。
    fn write<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut slot = self.writer.lock().map_err(|_| STORAGE)?;
        if slot.is_none() {
            std::fs::create_dir_all(self.path.parent().ok_or(STORAGE)?).map_err(|_| STORAGE)?;
            *slot = Some(self.open().map_err(|_| STORAGE)?);
        }
        f(slot.as_mut().ok_or(STORAGE)?).map_err(|_| STORAGE.into())
    }

    /// 批量插入，跨进程也通过同一写事务和清除水位保证顺序。
    fn append(&self, source: Source, entries: &[Entry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let result = self.write(|db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let floor: i64 = tx.query_row(
                "SELECT COALESCE(MAX(through),0) FROM cleared WHERE source=?1",
                [source.key()],
                |row| row.get(0),
            )?;
            {
                let mut statement = tx.prepare_cached(
                    "INSERT INTO logs(source,received,level,message,english,fields)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                )?;
                for item in entries.iter().filter(|v| v.received > floor) {
                    statement.execute(params![
                        source.key(),
                        item.received,
                        item.level,
                        item.message,
                        item.english,
                        item.fields
                    ])?;
                }
            }
            tx.commit()
        });
        self.failed[source as usize].store(result.is_err(), Ordering::Relaxed);
        result
    }

    /// 仅删除指定来源。新记录继续接收，订阅、连接与流量统计保持不变。
    fn clear(&self, source: Source, at: i64) -> Result<()> {
        self.write(|db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT INTO cleared(source,through) VALUES (?1,?2)
                 ON CONFLICT(source) DO UPDATE SET through=max(through,excluded.through)",
                params![source.key(), at],
            )?;
            tx.execute(
                "DELETE FROM logs WHERE source=?1 AND received<=?2",
                params![source.key(), at],
            )?;
            tx.commit()?;
            let _ = db.execute_batch("PRAGMA incremental_vacuum; PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(())
        })
    }

    /// 使用同一个时钟分别清理各类历史，任一清理失败不阻塞其余任务。
    fn prune(&self, now: i64) -> Result<()> {
        use crate::config::HistoryScope;
        let result = self.prune_scope(now, HistoryScope::Connection);
        let quality = self.prune_scope(now, HistoryScope::NodeQuality);
        self.prune_scope(now, HistoryScope::Log)?;
        result.and(quality)
    }

    /// 手动设置只清理当前页面的归档，不访问其他数据库。
    fn prune_scope(&self, now: i64, scope: crate::config::HistoryScope) -> Result<()> {
        if matches!(scope, crate::config::HistoryScope::NodeQuality) {
            let hours = crate::config::quality_hours(&self.settings)?;
            return crate::mihomo::traffic::quality::prune(
                self.path.parent().ok_or(STORAGE)?,
                now / 1000 - hours * 3_600_000,
            );
        }
        let (connections, logs) = crate::config::history_hours(&self.settings)?;
        if matches!(scope, crate::config::HistoryScope::Connection) {
            return history::prune(
                self.path.parent().ok_or(STORAGE)?,
                history::cutoff(now / 1000, connections),
            );
        }
        self.write(|db| {
            db.execute(
                "DELETE FROM logs WHERE received<?1",
                [now - logs * 3_600_000_000],
            )?;
            db.execute_batch("PRAGMA incremental_vacuum(256);")
        })
    }
    /// 查询与导出复用同一过滤条件。游标取自日志 ID，跨页期间仍允许实时写入。
    fn scan(
        &self,
        filter: &Filter,
        before: Option<i64>,
        known: Option<i64>,
        mut file: Option<&mut dyn Write>,
    ) -> Result<Value> {
        self.write(|_| Ok(()))?;
        let source = filter.source.key();
        let db =
            Connection::open_with_flags(&self.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|_| STORAGE)?;
        db.busy_timeout(Duration::from_secs(3))
            .map_err(|_| STORAGE)?;
        let tx = db.unchecked_transaction().map_err(|_| STORAGE)?;
        let latest: i64 = tx
            .query_row(
                "SELECT COALESCE(max(id),0) FROM logs WHERE source=?1",
                [source],
                |r| r.get(0),
            )
            .map_err(|_| STORAGE)?;
        let snapshot = filter.snapshot.unwrap_or(latest).min(latest);
        let failed = self.failed[filter.source as usize].load(Ordering::Relaxed);
        if known == Some(snapshot) && file.is_none() {
            return Ok(json!({"unchanged":true,"failed":failed}));
        }
        let start = filter
            .start
            .unwrap_or(0)
            .saturating_mul(1000)
            .max(now() - crate::config::history_hours(&self.settings)?.1 * 3_600_000_000);
        let end = filter.end.unwrap_or(i64::MAX).saturating_mul(1000);
        // 多取一条判断是否还有下一页，桌面端导出直接流式读取全部匹配记录。
        let size = page_size(filter.page_size)?;
        let limit = if file.is_some() {
            -1
        } else {
            i64::from(size) + 1
        };
        let mut statement = tx.prepare(
        "SELECT id, received, level, CASE WHEN ?1 THEN COALESCE(english,message) ELSE message END AS content,fields
         FROM logs WHERE source=?2 AND id<=?3 AND received>=?4 AND received<?5
           AND (?6 IS NULL OR level=?6)
           AND (?7='' OR instr(lower(content),lower(?7))>0 OR instr(lower(fields),lower(?7))>0)
         ORDER BY id DESC LIMIT ?8",
        ).map_err(|_|STORAGE)?;
        let top = before.map_or(snapshot, |id| snapshot.min(id.saturating_sub(1)));
        let mut cursor = statement
            .query(params![
                filter.english,
                source,
                top,
                start,
                end,
                filter.level,
                filter.query.trim(),
                limit
            ])
            .map_err(|_| STORAGE)?;
        let mut items = Vec::new();
        let mut more = false;
        while let Some(row) = cursor.next().map_err(|_| STORAGE)? {
            if items.len() == usize::from(size) {
                more = true;
                break;
            }
            let item = Record::read(row).map_err(|_| STORAGE)?;
            if let Some(writer) = file.as_deref_mut() {
                item.write(writer, filter.structured)?;
            } else {
                items.push(item);
            }
        }
        Ok(json!({"rows":items,"more":more,"snapshot":snapshot,"failed":failed}))
    }

    /// 桌面导出流式写临时文件，完整成功后再替换用户明确选择的目标。
    fn save(&self, filter: &Filter, path: &Path) -> Result<()> {
        let parent = path.parent().ok_or(EXPORT)?;
        let folder = parent.canonicalize().map_err(|_| EXPORT)?;
        let local = self
            .path
            .parent()
            .ok_or(EXPORT)?
            .canonicalize()
            .map_err(|_| EXPORT)?;
        if folder.starts_with(local)
            || path == self.settings
            || (self.settings.exists()
                && path
                    .canonicalize()
                    .is_ok_and(|v| Some(v) == self.settings.canonicalize().ok()))
        {
            return Err("请选择应用数据目录以外的位置".into());
        }
        let mut tmp = NamedTempFile::new_in(parent).map_err(|_| EXPORT)?;
        {
            let mut writer = std::io::BufWriter::new(tmp.as_file_mut());
            self.scan(filter, None, None, Some(&mut writer))?;
            writer.flush().map_err(|_| EXPORT)?;
        }
        tmp.as_file().sync_all().map_err(|_| EXPORT)?;
        tmp.persist(path).map_err(|_| EXPORT)?;
        Ok(())
    }
}

/// 前端只得到已脱敏文本。客户端日志根据当前语言选择本地化文案。
#[derive(Serialize, Deserialize)]
struct Record {
    id: i64,
    at: i64,
    level: String,
    message: String,
    fields: Option<String>,
}
impl Record {
    /// 内部微秒用于清除水位，WebView 使用毫秒时间戳。
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            at: row.get::<_, i64>(1)? / 1000,
            level: row.get(2)?,
            message: row.get(3)?,
            fields: row.get(4)?,
        })
    }

    /// 每条记录只占一行，日志中的控制字符不允许伪造新的时间戳行。
    fn write(&self, file: &mut dyn Write, structured: bool) -> Result<()> {
        let at = Local.timestamp_millis_opt(self.at).single().ok_or(EXPORT)?;
        let detail = if structured {
            self.fields.as_deref().unwrap_or("")
        } else {
            ""
        };
        writeln!(
            file,
            "{} [{}] {}{}{}",
            at.format("%Y-%m-%d %H:%M:%S"),
            self.level.to_ascii_uppercase(),
            self.message.replace(['\n', '\r'], " "),
            if detail.is_empty() { "" } else { " " },
            detail
        )
        .map_err(|_| EXPORT.into())
    }
}

/// 日志时间使用 Unix 微秒，各平台统一使用本地时间展示。
fn now() -> i64 {
    Utc::now().timestamp_micros()
}

/// 进程初始化只在普通桌面和开发桥执行，Windows 服务不访问交互用户数据。
pub(crate) fn init() {
    let Ok((local, settings)) = crate::config::log_paths() else {
        return;
    };
    crate::mihomo::traffic::icons::init(local.clone());
    if STORE.set(Journal::new(local, settings)).is_err() {
        return;
    }
    if let Some(db) = STORE.get() {
        let _ = db.prune(now());
        client("info", "Clash Bee 已启动", "Clash Bee started");
        let _ = std::thread::Builder::new()
            .name("log-retention".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(3600));
                    let _ = db.prune(now());
                }
            });
    }
}

/// 缩短窗口后立即回收过期行，失败时仍按新窗口查询，并由定时任务重试。
pub(crate) fn prune_history(scope: crate::config::HistoryScope) {
    if let Some(db) = STORE.get() {
        let _ = db.prune_scope(now(), scope);
    }
}

/// 最后一批内核记录写完后关闭长期持有的 SQLite 连接，让系统回收临时 WAL 文件。
pub(crate) fn shutdown() {
    client("info", "Clash Bee 已退出", "Clash Bee exited");
    if let Some(db) = STORE.get()
        && let Ok(mut slot) = db.writer.lock()
    {
        drop(slot.take());
    }
}

/// 只接受应用生成的事件文案，不写入完整请求、配置内容、控制器信息和订阅地址。
pub(crate) fn client(level: &str, zh: &str, en: &str) {
    if let Some(db) = STORE.get() {
        let _ = db.append(
            Source::Client,
            &[Entry {
                received: now(),
                level: level.into(),
                message: zh.into(),
                english: Some(en.into()),
                fields: None,
            }],
        );
    }
}

impl Request {
    /// 浏览器开发桥按页取得导出内容，桌面端使用原生文件对话框，不从前端接收文件路径。
    pub(crate) fn execute(self, web: bool) -> Result<Value> {
        let db = STORE.get().ok_or(STORAGE)?;
        match self {
            Self::AppIcons { ids, known } => {
                crate::mihomo::traffic::icons::query(db.path.parent().ok_or(STORAGE)?, ids, known)
            }
            Self::SimulationApps => {
                let hours = crate::config::history_hours(&db.settings)?.0;
                let traffic = crate::config::traffic_retention_hours() as i64;
                let now_ms = now() / 1000;
                history::simulation_apps(
                    db.path.parent().ok_or(STORAGE)?,
                    history::cutoff(now_ms, hours),
                    history::cutoff(now_ms, traffic) / 1000,
                )
            }
            Self::ConnectionHistory { filter } => {
                let hours = crate::config::history_hours(&db.settings)?.0;
                db.history_pages.query(
                    db.path.parent().ok_or(STORAGE)?,
                    filter,
                    history::cutoff(now() / 1000, hours),
                )
            }
            Self::LogHistory {
                filter,
                before,
                known,
            } => db.scan(&filter, before, known, None),
            Self::ClearLogs { source } => {
                db.clear(source, now())?;
                Ok(Value::Null)
            }
            Self::ExportLogs { mut filter, before } => {
                filter.page_size = Some(EXPORT_BATCH);
                let name = format!(
                    "clash-bee-{}-{}.log",
                    filter.source.key(),
                    Local::now().format("%Y%m%d-%H%M%S")
                );
                if web {
                    let mut page = db.scan(&filter, before, None, None)?;
                    let items: Vec<Record> =
                        serde_json::from_value(page["rows"].take()).map_err(|_| EXPORT)?;
                    let mut bytes = Vec::new();
                    for item in &items {
                        item.write(&mut bytes, filter.structured)?;
                    }
                    return Ok(
                        json!({"file":name,"text":String::from_utf8(bytes).map_err(|_|EXPORT)?,"snapshot":page["snapshot"],"before":items.last().map(|r|r.id),"more":page["more"]}),
                    );
                }
                #[cfg(target_os = "linux")]
                let path = {
                    use crate::config::Language;
                    let language = if filter.english {
                        Language::En
                    } else {
                        Language::Zh
                    };
                    crate::platform::SaveDialog::Logs.choose(name, &language)?
                };
                #[cfg(not(target_os = "linux"))]
                let path = rfd::FileDialog::new()
                    .add_filter("Log", &["log", "txt"])
                    .set_file_name(name)
                    .save_file();
                let Some(path) = path else {
                    return Ok(Value::Bool(false));
                };
                db.save(&filter, &path)?;
                Ok(Value::Bool(true))
            }
        }
    }
}
