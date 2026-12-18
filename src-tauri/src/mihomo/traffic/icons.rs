//! 本机应用图标只按应用标识读取。PNG 单独批量传输，避免随每秒连接快照重复发送。
use super::{Result, storage};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) use worker::{init, observe};

/// 进程内版本只在持久化成功后增长，前端首次请求不带版本。
static REVISION: AtomicU64 = AtomicU64::new(1);

/// 查询不接受路径。缓存暂不可用时允许界面保留原始名称和首字。
pub(crate) fn query(local: &Path, ids: Vec<String>, known: Option<u64>) -> Result<Value> {
    let revision = REVISION.load(Ordering::Acquire);
    if known == Some(revision) {
        return Ok(json!({"revision":revision}));
    }
    let mut icons = serde_json::Map::new();
    let path = local.join(storage::FILE);
    if path.exists() {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "无法读取流量统计")?;
        if db
            .table_exists(None, "app_icons")
            .map_err(|_| "无法读取流量统计")?
        {
            icons = read(&db, &ids).map_err(|_| "无法读取流量统计")?;
        }
    }
    worker::missing(
        ids.into_iter()
            .filter(|id| !icons.contains_key(id))
            .collect(),
    );
    Ok(json!({"revision":revision,"icons":icons}))
}

/// 只返回本应用生成的 PNG，限制异常库中单条记录的大小。
fn read(db: &Connection, ids: &[String]) -> rusqlite::Result<serde_json::Map<String, Value>> {
    let mut result = serde_json::Map::new();
    let mut stmt = db.prepare(
        "SELECT app_id,icon FROM app_icons
        WHERE app_id IN (SELECT value FROM json_each(?)) AND length(icon) BETWEEN 8 AND 524288",
    )?;
    let mut rows = stmt.query([json!(ids).to_string()])?;
    while let Some(row) = rows.next()? {
        let bytes: Vec<u8> = row.get(1)?;
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            result.insert(
                row.get(0)?,
                Value::String(format!("data:image/png;base64,{}", STANDARD.encode(bytes))),
            );
        }
    }
    Ok(result)
}

mod worker {
    use super::*;
    use crate::{
        mihomo::applications::{Owner, icon_names},
        platform::icons::{Extractor, file_stamp},
    };
    use rusqlite::{OptionalExtension, params};
    use sha2::{Digest, Sha256};
    use std::{
        collections::HashMap,
        path::PathBuf,
        sync::{OnceLock, mpsc},
        time::{Duration, Instant},
    };

    /// 路径仅在本机采样与工作线程之间传递。历史查询只传标识，不能指定要读取的文件。
    enum Job {
        Live(Owner, Option<String>, Option<String>),
        History(Vec<String>),
    }
    static JOBS: OnceLock<mpsc::SyncSender<Job>> = OnceLock::new();

    /// 延迟打开数据库和初始化平台图标接口，不占用转发实例、实时采样或界面线程。
    pub(crate) fn init(local: PathBuf) {
        let (tx, rx) = mpsc::sync_channel(256);
        if JOBS.set(tx).is_err() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("app-icons".into())
            .spawn(move || {
                let mut worker = None;
                for job in rx {
                    if worker.is_none() {
                        let Ok(db) = storage::open(&local) else {
                            continue;
                        };
                        let Some(extractor) = Extractor::new() else {
                            continue;
                        };
                        worker = Some(Worker {
                            db,
                            extractor,
                            recent: HashMap::new(),
                        });
                    }
                    if let Some(w) = &mut worker {
                        match job {
                            Job::Live(owner, direct, host) => {
                                w.lookup(&owner, direct.as_deref(), host.as_deref())
                            }
                            Job::History(ids) => w.history(ids),
                        }
                    }
                }
            });
    }

    /// 工作队列繁忙时由后续快照重试，不等待磁盘或 Shell。
    pub(crate) fn observe(owner: &Owner, direct: Option<String>, host: Option<String>) {
        if let Some(tx) = JOBS.get() {
            let _ = tx.try_send(Job::Live(owner.clone(), direct, host));
        }
    }

    /// 仅在首次展示未缓存应用时尝试从系统登记的应用补齐。
    pub(super) fn missing(ids: Vec<String>) {
        if !ids.is_empty()
            && let Some(tx) = JOBS.get()
        {
            let _ = tx.try_send(Job::History(ids));
        }
    }

    /// 只有当前工作线程持有图像工厂。按来源去重，低优先级请求不会阻止主程序升级缓存。
    struct Worker {
        db: Connection,
        extractor: Extractor,
        recent: HashMap<(String, u8), Instant>,
    }

    /// 源文件的摘要只用于失效判断，数据库不存储程序路径。
    fn fingerprint(path: &str) -> Option<String> {
        let (stamp, size) = file_stamp(path)?;
        Some(STANDARD.encode(Sha256::digest(format!("{path}\0{stamp}\0{size}"))))
    }

    impl Worker {
        /// 同一应用、同一来源在刷新间隔内不再检查磁盘，包括无图标和无访问权限的程序。
        fn due(&mut self, id: &str, priority: u8) -> bool {
            let key = (id.to_owned(), priority);
            if self
                .recent
                .get(&key)
                .is_some_and(|last| last.elapsed() < Duration::from_secs(300))
            {
                return false;
            }
            if self.recent.len() >= 1024 {
                self.recent
                    .retain(|_, last| last.elapsed() < Duration::from_secs(300));
            }
            self.recent.insert(key, Instant::now());
            true
        }

        /// 仅当出现更可信的来源或文件已更新时才提取。提取失败保留已有的可用图标。
        fn lookup(&mut self, owner: &Owner, direct: Option<&str>, host: Option<&str>) {
            let id = &owner.key;
            let priority = if direct.is_some() {
                3
            } else if host.is_some() {
                2
            } else {
                1
            };
            if !self.due(id, priority) {
                return;
            }
            let Ok(saved) = self
                .db
                .query_row(
                    "SELECT priority,fingerprint FROM app_icons WHERE app_id=?",
                    [id],
                    |row| Ok((row.get::<_, u8>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()
            else {
                self.recent.remove(&(id.clone(), priority));
                return;
            };
            for (rank, path) in [(3, direct), (2, host)] {
                let Some(path) = path else { continue };
                if saved.as_ref().is_some_and(|(p, _)| *p > rank) {
                    return;
                }
                let Some(tag) = fingerprint(path) else {
                    continue;
                };
                if saved.as_ref().is_some_and(|(p, s)| *p == rank && s == &tag) {
                    return;
                }
                if let Some(png) = self.extractor.executable_png(path) {
                    self.save(id, rank, &tag, &png);
                    return;
                }
            }
            if saved.is_some() {
                return;
            }
            let name = owner.name.as_str();
            let keys = icon_names(id).unwrap_or_else(|| vec![name]);
            if let Some(png) = self.extractor.registered_png(&keys) {
                self.save(id, 1, "", &png);
            }
        }

        /// 只写 PNG 和更新信息，独立事务避免与统计采样相互回滚。
        fn save(&mut self, id: &str, priority: u8, tag: &str, png: &[u8]) {
            if png.len() > 524288 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                return;
            }
            let result = self.db.execute(
                "INSERT INTO app_icons(app_id,icon,updated_at,priority,fingerprint)
                VALUES(?,?,unixepoch(),?,?) ON CONFLICT(app_id) DO UPDATE SET
                icon=excluded.icon,updated_at=excluded.updated_at,priority=excluded.priority,fingerprint=excluded.fingerprint
                WHERE excluded.priority>=app_icons.priority",
                params![id,png,priority,tag],
            );
            match result {
                Ok(1) => {
                    REVISION.fetch_add(1, Ordering::Release);
                }
                Err(_) => {
                    self.recent.remove(&(id.to_owned(), priority));
                }
                _ => (),
            }
        }

        /// 缺少实时路径的应用只能用已知品牌或已保存的应用名称匹配注册项。
        fn history(&mut self, ids: Vec<String>) {
            let mut pending = Vec::new();
            for id in ids {
                if let Some(names) = icon_names(&id) {
                    self.lookup(
                        &Owner {
                            key: id,
                            name: names[0].into(),
                        },
                        None,
                        None,
                    );
                } else if !id.is_empty() && self.due(&id, 0) {
                    pending.push(id);
                }
            }
            if pending.is_empty() {
                return;
            }
            let Ok(owners) = self.names(&pending) else {
                return;
            };
            for owner in owners {
                self.lookup(&owner, None, None);
            }
        }

        /// 只允许在本机历史中出现过的名称参与 Shell 匹配。
        fn names(&self, ids: &[String]) -> rusqlite::Result<Vec<Owner>> {
            let mut query = self.db.prepare(
                "WITH wanted AS (SELECT value AS id FROM json_each(?1))
                SELECT app_id,coalesce(nullif(product,''),process) FROM connections
                WHERE app_id IN (SELECT id FROM wanted)
                UNION SELECT key,coalesce(nullif(name,''),process) FROM traffic_ranks
                WHERE kind='app' AND key IN (SELECT id FROM wanted)",
            )?;
            query
                .query_map([json!(ids).to_string()], |r| {
                    let mut name: String = r.get(1)?;
                    if name.to_ascii_lowercase().ends_with(".exe") {
                        name.truncate(name.len() - 4);
                    }
                    Ok(Owner {
                        key: r.get(0)?,
                        name,
                    })
                })?
                .collect()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 用系统自带的真实图标验证图像解码、来源优先级、数据库重开和指纹复用。
        #[cfg(windows)]
        #[test]
        fn native_png_is_shared_and_survives_reopen() {
            let temp = tempfile::tempdir().unwrap();
            let local = temp.path();
            let path = format!(r"{}\explorer.exe", std::env::var("SystemRoot").unwrap());
            let owner = Owner {
                key: "exe:test".into(),
                name: "Explorer".into(),
            };
            let ids = vec![owner.key.clone()];
            let mut worker = Worker {
                db: storage::open(local).unwrap(),
                extractor: Extractor::new().unwrap(),
                recent: HashMap::new(),
            };
            let before = query(local, ids.clone(), None).unwrap();
            worker.lookup(&owner, None, Some(&path));
            let host = query(local, ids.clone(), before["revision"].as_u64()).unwrap();
            let uri = host["icons"][&owner.key].as_str().unwrap();
            let bytes = STANDARD
                .decode(uri.strip_prefix("data:image/png;base64,").unwrap())
                .unwrap();
            let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
            let frame = decoder.next_frame(&mut pixels).unwrap();
            assert_eq!(frame.color_type, png::ColorType::Rgba);
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
            worker.lookup(&owner, Some(&path), None);
            worker.save(&owner.key, 1, "", &bytes);
            let (priority, tag, updated): (u8, String, i64) = worker
                .db
                .query_row(
                    "SELECT priority,fingerprint,updated_at FROM app_icons",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(priority, 3);
            assert_eq!(Some(tag), fingerprint(&path));
            assert!(updated > 0);
            worker
                .db
                .execute("UPDATE app_icons SET updated_at=1", [])
                .unwrap();
            drop(worker);
            let mut reopened = Worker {
                db: storage::open(local).unwrap(),
                extractor: Extractor::new().unwrap(),
                recent: HashMap::new(),
            };
            reopened.lookup(&owner, Some(&path), None);
            assert_eq!(
                reopened
                    .db
                    .query_row("SELECT updated_at FROM app_icons", [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                1
            );
            let cached = query(local, ids.clone(), None).unwrap();
            assert_eq!(cached["icons"], host["icons"]);
            assert!(
                query(local, ids, cached["revision"].as_u64())
                    .unwrap()
                    .get("icons")
                    .is_none()
            );
        }

        /// 仅从本地历史补齐名称，忽略不存在的名称和其他排行维度。
        #[test]
        fn only_recorded_apps_can_supply_names() {
            let temp = tempfile::tempdir().unwrap();
            let worker = Worker {
                db: storage::open(temp.path()).unwrap(),
                extractor: Extractor::new().unwrap(),
                recent: HashMap::new(),
            };
            worker
                .db
                .execute_batch(
                    "INSERT INTO traffic_hours VALUES(3600,1,1,1,1);
                INSERT INTO traffic_ranks(hour,kind,key,name,process,legacy_bytes) VALUES
                    (3600,'app','process:demo','','Demo.EXE',1),
                    (3600,'app','exe:known','Editor','edit.exe',1),
                    (3600,'host','host.example','','',1);",
                )
                .unwrap();
            let rows = worker
                .names(&[
                    "process:demo".into(),
                    "exe:known".into(),
                    "process:host.example".into(),
                    "process:missing".into(),
                ])
                .unwrap();
            assert_eq!(rows.len(), 2);
            assert!(
                rows.iter()
                    .any(|r| r.name == "Demo" && r.key == "process:demo")
            );
            assert!(
                rows.iter()
                    .any(|r| r.name == "Editor" && r.key == "exe:known")
            );
        }

        /// 拒绝网络、设备、备用流和缺失文件，前端不能指定程序路径。
        #[test]
        fn invalid_icon_sources_are_ignored() {
            for path in [
                r"\\server\share\x.exe",
                r"\\?\C:\x.exe",
                r"C:\a:x.exe",
                r"C:\..\x.exe",
                "a.exe",
            ] {
                assert!(fingerprint(path).is_none());
            }
            let temp = tempfile::tempdir().unwrap();
            assert!(fingerprint(temp.path().join("missing.exe").to_str().unwrap()).is_none());
            let db = storage::open(temp.path()).unwrap();
            db.execute(
                "INSERT INTO app_icons VALUES('bad',x'0000000000000000',1,1,'')",
                [],
            )
            .unwrap();
            assert!(read(&db, &["bad".into()]).unwrap().is_empty());
        }
    }
}
