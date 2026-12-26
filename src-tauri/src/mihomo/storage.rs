//! 每个订阅只发布通过校验且已成功接管端口的一代内核数据。独立测速从不访问这些文件。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;
const READ: &str = "无法读取内核缓存";
const WRITE: &str = "无法保存内核缓存";

/// 唯一的切换标记，只保存受控目录名和提供者来源摘要，不保存地址、节点参数或控制器密钥。
#[derive(Default, serde::Serialize, serde::Deserialize, PartialEq)]
struct Index {
    generation: String,
    sources: BTreeMap<String, [u8; 32]>,
}

/// 内核只可见自己的工作目录。租约与索引留在父目录，进程结束后才释放租约。
pub(super) struct Home {
    /// 同订阅预检和接管之间保留一次性授权，预检进程不消耗它。
    #[cfg(target_os = "linux")]
    pub(super) authorized: Option<super::Probe>,
    dir: TempDir,
    slot: Option<Slot>,
}

/// 同订阅重启时保留旧进程，预检阶段不能并发复制正在写入的 cache.db。
struct Slot {
    root: PathBuf,
    lease: File,
    pending: bool,
    previous: Index,
    next: Index,
}

/// 禁止沿符号链接或 Windows 目录联接跨出内核目录。
fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

/// 识别本模块创建的目录，索引中的任意相对或绝对路径均不接受。
fn owned(name: &str) -> bool {
    name.strip_prefix("run-")
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// 按本机 UUID 定位数据，不允许 Windows 服务信任前端提供的磁盘路径。
fn location(local: &Path, id: Uuid, create: bool) -> Result<PathBuf> {
    let mut path = local.to_owned();
    for part in ["mihomo", &id.to_string()] {
        path.push(part);
        if create {
            fs::create_dir_all(&path).map_err(|_| WRITE)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let meta = fs::symlink_metadata(&path).map_err(|_| READ)?;
                if linked(&meta) {
                    return Err(READ.into());
                }
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(|_| WRITE)?;
            }
        }
        let meta = fs::symlink_metadata(&path).map_err(|_| READ)?;
        if !meta.is_dir() || linked(&meta) {
            return Err(READ.into());
        }
    }
    Ok(path)
}

/// HTTP 缓存按请求来源复用，明确选择 file 的路径只参与本次恢复，不继承下载身份。
fn sources(data: &Value) -> (BTreeMap<String, [u8; 32]>, BTreeSet<String>) {
    let mut map = BTreeMap::new();
    let mut files = BTreeSet::new();
    for category in ["rule-providers", "proxy-providers"] {
        for p in data[category]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            let Some(path) = p["path"].as_str().map(Path::new) else {
                continue;
            };
            let key = path
                .components()
                .filter_map(|part| match part {
                    Component::Normal(s) => Some(s.to_string_lossy()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/")
                .to_lowercase();
            if p["type"] == "file" {
                if path
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
                {
                    files.insert(key);
                }
            } else if matches!(p["type"].as_str(), None | Some("http"))
                && let Some(url) = p["url"].as_str()
            {
                // 字段顺序不改变 HTTP 请求，值的顺序保留。索引只存摘要，不记录 URL 和凭据。
                let mut header = p["header"].clone();
                if let Some(fields) = header.as_object_mut() {
                    fields.sort_keys();
                }
                let hash = Sha256::digest(format!("{category}\0{url}\0{header}"));
                map.insert(key, hash.into());
            }
        }
    }
    (map, files)
}

/// 控制文件只能是普通文件，不从索引中拼接未经验证的路径。
fn current(root: &Path) -> Result<Index> {
    let path = root.join("active.json");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Index::default()),
        Ok(meta) if meta.is_file() && !linked(&meta) => {
            let item: Index =
                serde_json::from_slice(&fs::read(path).map_err(|_| READ)?).map_err(|_| READ)?;
            if !owned(&item.generation) {
                return Err(READ.into());
            }
            Ok(item)
        }
        _ => Err(READ.into()),
    }
}

/// 离线模拟固定读取一次已发布的缓存索引，不访问校验目录或触发下载。
pub(crate) struct RuleCache {
    root: PathBuf,
    published: Index,
    /// 使用和内核缓存迁移相同的 URL、请求头摘要，订阅更新后不误用旧文件。
    expected: BTreeMap<String, [u8; 32]>,
}

impl RuleCache {
    /// 仅定位此订阅已经成功启用的那一代，离线首次导入时允许没有缓存。
    pub(crate) fn open(local: &Path, id: Uuid, data: &Value) -> Option<Self> {
        let root = location(local, id, false).ok()?;
        let published = current(&root).ok()?;
        if !owned(&published.generation) {
            return None;
        }
        Some(Self {
            root,
            published,
            expected: sources(data).0,
        })
    }

    /// 逐层拒绝链接和目录穿越，文件缺失或内容无法读取时不能当作空集合。
    pub(crate) fn read(&self, provider: &Value) -> Option<String> {
        let path = Path::new(provider["path"].as_str()?);
        let mut file = self.root.join(&self.published.generation);
        let mut parts = Vec::new();
        for component in path.components() {
            let part = match component {
                Component::Normal(part) => part.to_str()?,
                Component::CurDir => continue,
                _ => return None,
            };
            if part.contains([':', '\\']) || crate::platform::device_name(part) {
                return None;
            }
            parts.push(part);
        }
        let key = parts.join("/").to_lowercase();
        let valid = match provider["type"].as_str() {
            Some("http") | None => self.published.sources.get(&key)? == self.expected.get(&key)?,
            Some("file") => !self.published.sources.contains_key(&key),
            _ => false,
        };
        if !valid {
            return None;
        }
        for part in parts {
            let meta = fs::symlink_metadata(&file).ok()?;
            if linked(&meta) || !meta.is_dir() {
                return None;
            }
            file.push(part);
        }
        let meta = fs::symlink_metadata(&file).ok()?;
        if linked(&meta) || !meta.is_file() {
            return None;
        }
        fs::read_to_string(file).ok()
    }
}

/// 复制普通数据文件并保留修改时间，避免每次启动都重置提供者和 GEO 的更新周期。
fn transfer(src: &Path, dst: &Path, meta: &Metadata) -> Result<()> {
    if linked(meta) || !meta.is_file() {
        return Err(READ.into());
    }
    let mut input = File::open(src).map_err(|_| READ)?;
    let mut output = File::create(dst).map_err(|_| WRITE)?;
    io::copy(&mut input, &mut output).map_err(|_| WRITE)?;
    output
        .set_modified(meta.modified().map_err(|_| READ)?)
        .map_err(|_| WRITE.to_owned())
}

impl Slot {
    /// 用户可能指定多层相对路径。只在已确认的工作目录间复制普通文件，数据库单独处理。
    fn hydrate(&self, target: &Path, files: &BTreeSet<String>) -> Result<()> {
        if self.previous.generation.is_empty() {
            return Ok(());
        }
        let from = self.root.join(&self.previous.generation);
        let mut todo = vec![PathBuf::new()];
        while let Some(dir) = todo.pop() {
            let src = from.join(&dir);
            let meta = fs::symlink_metadata(&src).map_err(|_| READ)?;
            if linked(&meta) || !meta.is_dir() {
                return Err(READ.into());
            }
            fs::create_dir_all(target.join(&dir)).map_err(|_| WRITE)?;
            for e in fs::read_dir(src).map_err(|_| READ)? {
                let e = e.map_err(|_| READ)?;
                let relative = dir.join(e.file_name());
                let key = relative.to_string_lossy().replace('\\', "/").to_lowercase();
                // 同一路径若仍用于下载，只有来源一致的 HTTP 缓存才能复用。
                let previous = self.previous.sources.get(&key);
                let stale = match self.next.sources.get(&key) {
                    Some(next) => previous != Some(next),
                    None => previous.is_some() && !files.contains(&key),
                };
                if key == "cache.db" || stale {
                    continue;
                }
                let meta = match fs::symlink_metadata(e.path()) {
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    result => result.map_err(|_| READ)?,
                };
                if linked(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    todo.push(relative);
                } else if meta.is_file() {
                    transfer(&e.path(), &target.join(relative), &meta)?;
                }
            }
        }
        if !self.pending {
            self.database(target)?;
        }
        Ok(())
    }

    /// 仅在旧进程完全退出后复制数据库，以免截取到未提交的 fake-IP、选择或存储事务。
    fn database(&self, target: &Path) -> Result<()> {
        if self.previous.generation.is_empty() {
            return Ok(());
        }
        let parent = self.root.join(&self.previous.generation);
        if linked(&fs::symlink_metadata(&parent).map_err(|_| READ)?) {
            return Err(READ.into());
        }
        let src = parent.join("cache.db");
        match fs::symlink_metadata(&src) {
            Ok(meta) => transfer(&src, &target.join("cache.db"), &meta),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            _ => Err(READ.into()),
        }
    }
}

impl Home {
    /// 离线测速运行在一次性目录内，不加载订阅提供者、GEO 和历史数据库。
    pub(super) fn probe() -> Result<Self> {
        Ok(Self {
            #[cfg(target_os = "linux")]
            authorized: None,
            dir: tempfile::tempdir().map_err(|_| "无法创建内核临时目录")?,
            slot: None,
        })
    }

    /// 先从已发布的一代恢复文件，随包数据库仅补缺失项，绝不覆盖在线更新结果。
    pub(super) fn prepare(local: &Path, id: Uuid, data: &Value) -> Result<Self> {
        #[cfg(windows)]
        let protected = crate::platform::windows::service::runtime_home()?;
        #[cfg(windows)]
        let local = protected.as_deref().unwrap_or(local);
        let root = location(local, id, true)?;
        let lease = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(root.join("lease"))
            .map_err(|_| WRITE)?;
        let pending = match lease.try_lock() {
            Ok(()) => false,
            Err(fs::TryLockError::WouldBlock) => true,
            Err(_) => return Err(READ.into()),
        };
        let previous = current(&root)?;
        let dir = tempfile::Builder::new()
            .prefix("run-")
            .rand_bytes(16)
            .tempdir_in(&root)
            .map_err(|_| WRITE)?;
        let generation = dir
            .path()
            .file_name()
            .and_then(|f| f.to_str())
            .filter(|s| owned(s))
            .ok_or(WRITE)?
            .to_owned();
        let (sources, files) = sources(data);
        let slot = Slot {
            root,
            lease,
            pending,
            previous,
            next: Index {
                generation,
                sources,
            },
        };
        slot.hydrate(dir.path(), &files)?;
        for (name, bytes) in [
            (
                "country.mmdb",
                include_bytes!("../../target/country.mmdb").as_slice(),
            ),
            (
                "geosite.dat",
                include_bytes!("../../target/geosite.dat").as_slice(),
            ),
        ] {
            let path = dir.path().join(name);
            if !path.exists() {
                fs::write(path, bytes).map_err(|_| "无法准备规则数据库")?;
            }
        }
        Ok(Self {
            #[cfg(target_os = "linux")]
            authorized: None,
            dir,
            slot: Some(slot),
        })
    }

    /// 工作目录传给内核的 -d，运行配置只走内存和标准输入。
    pub(super) fn path(&self) -> &Path {
        self.dir.path()
    }

    /// 同一订阅的旧实例持有数据库锁时，首次加载只用于校验。
    pub(super) fn pending(&self) -> bool {
        self.slot.as_ref().is_some_and(|s| s.pending)
    }

    /// 校验进程退出后再接管数据库。另一客户端已切换过版本时禁止覆盖。
    pub(super) fn resume(&mut self) -> Result<()> {
        let slot = self.slot.as_mut().filter(|s| s.pending).ok_or(READ)?;
        slot.lease.try_lock().map_err(|_| READ)?;
        if current(&slot.root)? != slot.previous {
            return Err(READ.into());
        }
        slot.database(self.dir.path())?;
        slot.pending = false;
        Ok(())
    }

    /// 所有校验通过才切换索引。失败候选由 TempDir 自动移除，上次有效文件不变。
    pub(super) fn publish(&mut self) -> Result<()> {
        let slot = self.slot.as_ref().filter(|s| !s.pending).ok_or(WRITE)?;
        let data = serde_json::to_vec(&slot.next).map_err(|_| WRITE)?;
        crate::config::replace(&slot.root.join("active.json"), &data).map_err(|_| WRITE)?;
        self.dir.disable_cleanup(true);
        if !slot.previous.generation.is_empty() {
            remove_generation(&slot.root, &slot.previous.generation);
        }
        Ok(())
    }
}

/// 仅供离线模拟测试构造真实缓存索引，不需要启动内核。
#[cfg(test)]
pub(crate) fn test_rule_cache(local: &Path, id: Uuid, data: &Value) -> PathBuf {
    let mut home = Home::prepare(local, id, data).unwrap();
    home.publish().unwrap();
    home.path().to_owned()
}

/// 删除范围限定为当前 UUID 下程序生成的工作目录，跳过链接和未知内容。
fn remove_generation(root: &Path, name: &str) {
    if owned(name) {
        let path = root.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !linked(&m)) {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// 删除订阅成功后清理对应缓存，保留其余订阅和仍被进程占用的目录。
pub(crate) fn forget(local: &Path, id: Uuid) {
    let Ok(root) = location(local, id, false) else {
        return;
    };
    let Ok(lock) = File::options().write(true).open(root.join("lease")) else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    if let Ok(entries) = fs::read_dir(&root) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                remove_generation(&root, name);
            }
        }
    }
    let _ = fs::remove_file(root.join("active.json"));
    drop(lock);
    let _ = fs::remove_file(root.join("lease"));
    let _ = fs::remove_dir(root);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 预检不复制占用中的数据库，失败不污染当前版本。切换订阅不会共享文件。
    #[test]
    fn preflight_preserves_last_good_generation() {
        let temp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let data = json!({"proxy-providers":{"p":{"url":"https://example.test/one","path":"./providers/nodes.yaml"}}});
        let start = || Home::prepare(temp.path(), id, &data).unwrap();
        let mut live = start();
        fs::create_dir(live.path().join("providers")).unwrap();
        fs::write(live.path().join("providers/nodes.yaml"), "nodes").unwrap();
        fs::write(live.path().join("country.mmdb"), "updated").unwrap();
        fs::write(live.path().join("cache.db"), "one").unwrap();
        live.publish().unwrap();
        let mut candidate = start();
        assert!(candidate.pending());
        assert!(!candidate.path().join("cache.db").exists());
        assert!(candidate.resume().is_err());
        assert_eq!(
            fs::read(candidate.path().join("country.mmdb")).unwrap(),
            b"updated"
        );
        fs::write(live.path().join("cache.db"), "latest").unwrap();
        let old = live.path().to_owned();
        drop(live);
        candidate.resume().unwrap();
        assert_eq!(
            fs::read(candidate.path().join("cache.db")).unwrap(),
            b"latest"
        );
        drop(candidate);
        assert!(old.is_dir());
        let next = start();
        assert!(next.path().join("providers/nodes.yaml").exists());
        drop(next);
        let new_source = json!({"proxy-providers":{"p":{"url":"https://example.test/two","path":"./providers/nodes.yaml"}}});
        let mut fresh = Home::prepare(temp.path(), id, &new_source).unwrap();
        assert!(!fresh.path().join("providers/nodes.yaml").exists());
        fresh.publish().unwrap();
        assert!(!old.exists());
        drop(fresh);
        let other = Home::prepare(temp.path(), Uuid::new_v4(), &data).unwrap();
        assert!(!other.path().join("cache.db").exists());
        forget(temp.path(), id);
        assert!(!temp.path().join("mihomo").join(id.to_string()).exists());
        assert!(other.path().exists());
    }

    /// 同路径切到 file 保留本地内容；删除来源和变更请求头都不能沿用旧 HTTP 缓存。
    #[test]
    fn file_sources_survive_without_reusing_stale_http_cache() {
        let temp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let url = "https://example.test/secret";
        let original = json!({
            "proxy-providers":{
                "local":{"type":"http","url":url,"path":"./nodes.yaml"},
                "removed":{"type":"http","url":url,"path":"removed.yaml"},
                "changed":{"type":"http","url":url,"path":"changed.yaml","header":{"Authorization":["private-token"]}}
            },
            "rule-providers":{
                "kept":{"type":"http","url":url,"path":"rules.yaml","header":{"X-App":"Bee","X-Locale":"zh"}}
            }
        });
        let mut live = Home::prepare(temp.path(), id, &original).unwrap();
        for path in ["nodes.yaml", "removed.yaml", "changed.yaml", "rules.yaml"] {
            fs::write(live.path().join(path), "cached").unwrap();
        }
        live.publish().unwrap();
        let index = fs::read_to_string(live.path().parent().unwrap().join("active.json")).unwrap();
        assert!(
            !index.contains("secret")
                && !index.contains("private-token")
                && !index.contains("Authorization")
        );
        drop(live);
        let updated = json!({
            "proxy-providers":{
                "local":{"type":"file","path":"nodes.yaml"},
                "changed":{"type":"http","url":url,"path":"changed.yaml","header":{"Authorization":["different-token"]}}
            },
            "rule-providers":{
                "kept":{"type":"http","url":url,"path":"rules.yaml","header":{"X-Locale":"zh","X-App":"Bee"}}
            }
        });
        let mut next = Home::prepare(temp.path(), id, &updated).unwrap();
        assert_eq!(fs::read(next.path().join("nodes.yaml")).unwrap(), b"cached");
        assert!(next.path().join("rules.yaml").exists());
        assert!(!next.path().join("changed.yaml").exists());
        assert!(!next.path().join("removed.yaml").exists());
        fs::write(next.path().join("nodes.yaml"), "local").unwrap();
        next.publish().unwrap();
        drop(next);
        // 本地文件不能被误标为旧 URL 的缓存，改回 HTTP 时必须重新获取。
        let restored = Home::prepare(temp.path(), id, &original).unwrap();
        assert!(!restored.path().join("nodes.yaml").exists());
    }

    /// 索引被破坏时不解析相对路径到其他配置目录。
    #[test]
    fn reject_invalid_generation() {
        assert!(!owned("../profiles"));
        assert!(!owned("run-12345678901234/."));
        assert!(owned("run-1234567890123456"));
    }
}
