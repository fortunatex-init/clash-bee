//! 每个代理实例有自己的累计计数基线，历史按设置中的天数保留小时汇总。
mod collection;
pub(crate) mod history;
pub(crate) mod icons;
pub(crate) mod probe;
pub(crate) mod quality;
mod storage;
use super::applications::{self, Owner, Probe};
use super::rule_hits::Index;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, String>;

/// 采样用 Bytes 分方向累计排行，界面读取合计字节数。时间键是 UTC 小时起点的 Unix 秒。
#[derive(Default, Serialize)]
struct Hour<T = u64> {
    up: u64,
    down: u64,
    direct: u64,
    proxy: u64,
    /// 按应用标识计量，显示名称和进程名独立保存。
    apps: BTreeMap<String, T>,
    #[serde(rename = "appLabels", skip_serializing_if = "BTreeMap::is_empty")]
    app_labels: BTreeMap<String, AppLabel>,
    hosts: BTreeMap<String, T>,
    nodes: BTreeMap<String, T>,
}

/// 小时排行只保存显示名称和代表进程文件名，不保存 PID 或完整路径。
#[derive(Serialize)]
struct AppLabel {
    name: String,
    process: String,
}

/// 内核只返回活动连接。已关闭的短连接仍计入总量，无法确知来源时不猜测其代理类型。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Snapshot {
    upload_total: u64,
    download_total: u64,
    connections: Option<Vec<Connection>>,
}

impl Snapshot {
    /// 每个采样只归属一次，连接历史和应用流量排行复用结果，不依赖历史数据库写入成功。
    fn identify(&mut self) {
        let Some(rows) = self.connections.as_mut() else {
            return;
        };
        let probes: Vec<_> = rows
            .iter()
            .map(|row| {
                let m = &row.metadata;
                Probe {
                    id: &row.id,
                    process: &m.process,
                    path: &m.process_path,
                    network: &m.network,
                    source: &m.source_ip,
                    port: &m.source_port,
                    start: &row.start,
                }
            })
            .collect();
        let owners = applications::resolve(&probes);
        for (row, owner) in rows.iter_mut().zip(owners) {
            row.owner = owner;
        }
    }

    /// 内核用 null 表示没有活动连接，仍在连接但未传输字节的也要计数。
    fn connection_count(&self) -> usize {
        self.connections.as_ref().map_or(0, Vec::len)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Connection {
    /// 客户端自行识别，内核及服务无法通过序列化字段指定应用。
    #[serde(skip)]
    owner: Owner,
    id: String,
    upload: u64,
    download: u64,
    metadata: Metadata,
    chains: Vec<String>,
    start: String,
    rule: String,
    #[serde(rename = "rulePayload")]
    rule_payload: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Metadata {
    process: String,
    /// 路径只用于本机识别产品，绝不写入连接数据库。
    #[serde(skip_serializing)]
    process_path: String,
    network: String,
    #[serde(rename = "sourceIP")]
    source_ip: String,
    source_port: Value,
    destination_port: Value,
    host: String,
    sniff_host: String,
    #[serde(rename = "destinationIP")]
    destination_ip: String,
}

/// 同一内核的总计数与各连接计数仅在事务提交后推进，失败后仍能从旧基线重试。
#[derive(Default)]
struct Baseline {
    up: u64,
    down: u64,
    connections: HashMap<String, Counted>,
}

/// 每个方向独立计量，避免上传增量挤占下载额度。
#[derive(Default, Clone, Copy, Serialize)]
struct Bytes {
    up: u64,
    down: u64,
}

impl Bytes {
    /// 仅在不区分方向的直连、代理汇总和空流量判断中合计。
    fn total(self) -> u64 {
        self.up + self.down
    }
}

impl std::ops::AddAssign for Bytes {
    /// 对同一应用、目标或节点逐方向累加，不丢失上下行比例。
    fn add_assign(&mut self, other: Self) {
        self.up += other.up;
        self.down += other.down;
    }
}

/// 仅记录活跃连接的上次读数与本小时已分配给应用的额度。
#[derive(Default, Clone)]
struct Counted {
    raw: Bytes,
    hour: u64,
    app: String,
    credited: Bytes,
}

/// 一个采样同时驱动流量汇总、连接明细和无法归属的差额。
#[derive(Default)]
struct Batch {
    next: Baseline,
    totals: Hour<Bytes>,
    /// 每个连接当次实际获分的上传、下载量，按相同时间桶写入明细。
    amounts: HashMap<String, Bytes>,
    extra: Bytes,
    /// 异步取得进程归属后从原应用移走的流量。
    debits: BTreeMap<String, Bytes>,
}

/// 计数器回退视为重新从零起算，绝不产生负增量。
fn delta(n: u64, old: u64) -> u64 {
    n.checked_sub(old).unwrap_or(n)
}

impl Baseline {
    /// 以全局增量为上限逐方向分配，快照中已消失的短连接只计入未归属总量。
    fn collect(&self, snapshot: &Snapshot, bucket: u64) -> Batch {
        let mut batch = Batch::default();
        batch.next.up = snapshot.upload_total;
        batch.next.down = snapshot.download_total;
        let h = &mut batch.totals;
        h.up = delta(snapshot.upload_total, self.up);
        h.down = delta(snapshot.download_total, self.down);
        batch.extra = Bytes {
            up: h.up,
            down: h.down,
        };
        for row in snapshot.connections.iter().flatten() {
            if row.id.is_empty() || batch.amounts.contains_key(&row.id) {
                continue;
            }
            let mut last = self.connections.get(&row.id).cloned().unwrap_or_default();
            if last.hour != bucket || row.upload < last.raw.up || row.download < last.raw.down {
                last.credited = Bytes::default();
                last.hour = bucket;
            }
            let amount = Bytes {
                up: delta(row.upload, last.raw.up).min(batch.extra.up),
                down: delta(row.download, last.raw.down).min(batch.extra.down),
            };
            batch.extra.up -= amount.up;
            batch.extra.down -= amount.down;
            batch.amounts.insert(row.id.clone(), amount);
            last.raw = Bytes {
                up: row.upload,
                down: row.download,
            };
            let change = amount.total();
            let owner = &row.owner;
            let mut moved = Bytes::default();
            if !owner.key.is_empty() && last.app != owner.key {
                moved = last.credited;
                if moved.total() > 0 {
                    *batch.debits.entry(last.app.clone()).or_default() += moved;
                }
                last.app.clone_from(&owner.key);
            }
            let m = &row.metadata;
            if !last.app.is_empty() && (change > 0 || moved.total() > 0) {
                let rank = h.apps.entry(last.app.clone()).or_default();
                *rank += amount;
                *rank += moved;
                last.credited += amount;
                if !owner.name.is_empty() {
                    h.app_labels.insert(
                        last.app.clone(),
                        AppLabel {
                            name: owner.name.clone(),
                            process: applications::file(&m.process, &m.process_path).to_owned(),
                        },
                    );
                }
            }
            batch.next.connections.insert(row.id.clone(), last);
            if change == 0 {
                continue;
            }
            if let Some(host) = [&m.host, &m.sniff_host, &m.destination_ip]
                .into_iter()
                .map(|s| history::safe(s))
                .find(|v| !v.is_empty())
            {
                *h.hosts.entry(host.to_owned()).or_default() += amount;
            }
            if let Some(node) = row.chains.first().filter(|n| !n.is_empty()) {
                match node.as_str() {
                    "DIRECT" => h.direct += change,
                    "REJECT" | "REJECT-DROP" | "PASS" => (),
                    _ => h.proxy += change,
                }
                *h.nodes.entry(node.clone()).or_default() += amount;
            }
        }
        batch
    }
}

/// 连接在采样与统计页之间串行使用，历史列表通过 WAL 独立读取一致快照。
struct Archive {
    local: PathBuf,
    db: rusqlite::Connection,
    /// 当前转发实例最近的真实速率，页面轮询只读，断开后不从小时数据补点。
    samples: VecDeque<Bytes>,
    failed: bool,
    cutoff: Option<u64>,
}
static ARCHIVE: Mutex<Option<Archive>> = Mutex::new(None);

/// 当前小时向前保留指定小时数。两类记录使用相同的半开时间范围。
fn first_hour(hour: u64, span: u64) -> u64 {
    hour.saturating_sub(span.saturating_sub(1) * 3600)
}

impl Archive {
    /// 按本机目录打开当前统计库。
    fn load(local: &Path) -> Result<Self> {
        Ok(Self {
            local: local.to_owned(),
            db: storage::open(local)?,
            samples: VecDeque::new(),
            failed: false,
            cutoff: None,
        })
    }

    /// 只在采样事务成功后追加，避免切换页面或强制轮询造成重复采样。
    fn record_speed(&mut self, up: u64, down: u64, elapsed: f64) {
        if self.samples.len() == 40 {
            self.samples.pop_front();
        }
        self.samples.push_back(Bytes {
            up: (up as f64 / elapsed) as u64,
            down: (down as f64 / elapsed) as u64,
        });
    }

    /// 只在小时或配置改变时执行，排行通过外键随小时汇总一同删除。
    fn prune(&mut self, hour: u64, span: u64) -> Result<()> {
        let first = first_hour(hour, span);
        if self.cutoff != Some(first) {
            self.db
                .execute("DELETE FROM traffic_hours WHERE hour<?", [first])
                .map_err(|_| "无法保存流量统计")?;
            self.cutoff = Some(first);
        }
        Ok(())
    }

    /// 概览只汇总本机今天的小时，无需读出排行。按小时起点判断日期以兼容夏令时。
    fn today(&self, now: chrono::DateTime<chrono::Local>) -> rusqlite::Result<(u64, u64)> {
        let mut stmt = self.db.prepare_cached(
            "SELECT hour,up,down FROM traffic_hours WHERE hour<=? ORDER BY hour DESC",
        )?;
        let mut rows = stmt.query([now.timestamp()])?;
        let (mut up, mut down) = (0u64, 0u64);
        while let Some(r) = rows.next()? {
            if chrono::DateTime::from_timestamp(r.get(0)?, 0)
                .is_none_or(|t| t.with_timezone(&chrono::Local).date_naive() != now.date_naive())
            {
                break;
            }
            up = up.saturating_add(r.get(1)?);
            down = down.saturating_add(r.get(2)?);
        }
        Ok((up, down))
    }
}

/// 所有采样与统计读取共用一个连接，清空不能插入到一次采样事务中间。
fn access<T>(local: &Path, op: impl FnOnce(&mut Archive) -> Result<T>) -> Result<T> {
    let mut slot = ARCHIVE.lock().map_err(|_| "流量统计不可用")?;
    if slot.as_ref().is_none_or(|a| a.local != local) {
        *slot = Some(Archive::load(local)?);
    }
    let archive = slot.as_mut().ok_or("流量统计不可用")?;
    op(archive)
}

/// 统计页只读所选日、周或月，概览沿用相同的小时总量。
pub fn view(local: &Path, start: Option<u64>, end: Option<u64>) -> Result<Value> {
    access(local, |a| {
        let now = chrono::Local::now();
        a.prune(
            now.timestamp() as u64 / 3600 * 3600,
            crate::config::traffic_retention_hours(),
        )?;
        let (up, down) = a.today(now).map_err(|_| "无法读取流量统计")?;
        let speed = a.samples.back().copied().unwrap_or_default();
        let mut result = json!({"up":speed.up,"down":speed.down,"samples":a.samples,
            "failed":a.failed,"today":{"up":up,"down":down}});
        if let (Some(start), Some(end)) = (start, end)
            && start < end
        {
            let hours = storage::range(&a.db, start, end).map_err(|_| "无法读取流量统计")?;
            result["hours"] = json!(
                hours
                    .into_iter()
                    .map(|(time, item)| json!({"time":time,"data":item}))
                    .collect::<Vec<_>>()
            );
        }
        Ok(result)
    })
}

/// 离线清除只移除统计及其排行。运行中由采样线程在写入历史的同一事务中清除。
pub fn clear(local: &Path) -> Result<()> {
    access(local, |a| {
        a.db.execute("DELETE FROM traffic_hours", [])
            .map_err(|_| "无法保存流量统计")?;
        a.samples.clear();
        a.failed = false;
        Ok(())
    })
}

/// 清除操作与正常采样串行化，避免先前正在读取的计数晚于清除请求写回。
enum Signal {
    Stop,
    Clear(mpsc::Sender<Result<()>>),
}

/// 采样在 Rust 后台执行，最小化窗口或切换页面不会暂停统计。
pub struct Monitor {
    /// 每个转发实例单独维护最近五分钟的观测窗口，随实例释放。
    pub(super) recent: probe::Shared,
    /// 仅随当前内核实例存活，清除流量归档不影响连接数。首次采样前或采样失败时未知。
    connections: Arc<Mutex<Option<usize>>>,
    sender: mpsc::Sender<Signal>,
    thread: Option<thread::JoinHandle<()>>,
}
/// 只发送统计依赖的字段，不给界面暴露完整控制器响应。
#[cfg(windows)]
pub(super) fn reduced_connections(response: impl std::io::Read) -> Result<Value> {
    serde_json::from_reader::<_, Snapshot>(response)
        .and_then(serde_json::to_value)
        .map_err(|_| "无法同步内核状态".into())
}

impl Monitor {
    /// 只访问本应用的本机控制器。线程退出前再读取一次，保留最后一段上传下载量。
    pub fn start(
        local: PathBuf,
        hits: Arc<Index>,
        client: Client,
        base: String,
        secret: String,
    ) -> Self {
        Self::sample(local, hits, move || {
            client
                .get(format!("{base}/connections"))
                .bearer_auth(&secret)
                .timeout(Duration::from_millis(1200))
                .send()
                .and_then(|r| r.error_for_status())
                .ok()
                .and_then(|r| serde_json::from_reader::<_, Snapshot>(r).ok())
        })
    }

    /// 管道仅承载实时采样，文件读写和统计周期仍属于交互用户。
    #[cfg(windows)]
    pub fn remote(
        local: PathBuf,
        hits: Arc<Index>,
        ch: Arc<crate::platform::windows::service::Channel>,
    ) -> Self {
        Self::sample(local, hits, move || {
            // 优先取含端口、规则和时间的完整快照，接口不可用时仍可读取基本计数。
            let call = super::proxy::api::Call {
                op: "connections".into(),
                args: json!({}),
            };
            let detail = super::proxy::service_session::Request::Api { call };
            ch.call(&detail)
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
                .or_else(|| {
                    serde_json::from_value(
                        ch.call(&super::proxy::service_session::Request::Connections)
                            .ok()?,
                    )
                    .ok()
                })
        })
    }

    /// 普通代理与服务模式共用同一采样和清除逻辑。
    fn sample(
        local: PathBuf,
        hits: Arc<Index>,
        read: impl Fn() -> Option<Snapshot> + Send + 'static,
    ) -> Self {
        let (sender, rx) = mpsc::channel();
        let connections = Arc::new(Mutex::new(None));
        let current = Arc::clone(&connections);
        let recent = probe::Shared::default();
        let observations = recent.clone();
        let thread = thread::spawn(move || {
            let mut last = Instant::now();
            let mut recorder = history::Recorder::new(hits);
            recorder.observations = observations;
            loop {
                let signal = rx.recv_timeout(Duration::from_secs(1));
                let done = matches!(
                    signal,
                    Ok(Signal::Stop) | Err(mpsc::RecvTimeoutError::Disconnected)
                );
                let mut snap = read();
                if let Ok(mut count) = current.lock() {
                    *count = snap.as_ref().map(Snapshot::connection_count);
                }
                if !done {
                    super::proxy::check_background(snap.is_none());
                }
                let clearing = matches!(signal, Ok(Signal::Clear(_)));
                let result = if let Some(snapshot) = &mut snap {
                    snapshot.identify();
                    let elapsed = last.elapsed().as_secs_f64().max(0.001);
                    let result = recorder.sample(
                        &local,
                        snapshot,
                        chrono::Utc::now().timestamp_millis(),
                        elapsed,
                        clearing,
                    );
                    if result.is_ok() {
                        last = Instant::now();
                    }
                    result
                } else {
                    Err("无法读取当前流量，清除未完成".into())
                };
                if done {
                    recorder.finish(&local);
                }
                if done || result.is_err() {
                    if let Ok(mut recent) = recorder.observations.lock() {
                        recent.available = false;
                    }
                    let _ = access(&local, |a| {
                        a.samples.clear();
                        a.failed = !done || (snap.is_some() && result.is_err());
                        Ok(())
                    });
                }
                if let Ok(Signal::Clear(reply)) = signal {
                    let _ = reply.send(result);
                }
                if done {
                    break;
                }
            }
        });
        Self {
            recent,
            connections,
            sender,
            thread: Some(thread),
        }
    }
    /// 复用采样线程的连接快照，概览不另发控制器请求。
    pub(super) fn connection_count(&self) -> Option<usize> {
        *self.connections.lock().ok()?
    }

    /// 等待采样线程确认完成，不重启代理进程，也不关闭已有连接。
    pub fn clear(&self) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .send(Signal::Clear(tx))
            .map_err(|_| "流量统计不可用")?;
        rx.recv().map_err(|_| "流量统计不可用")?
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.sender.send(Signal::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests;
