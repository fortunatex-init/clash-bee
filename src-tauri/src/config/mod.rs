//! 用户设置与订阅文件分开存储。所有路径由应用目录和 UUID 生成，不接收前端路径。
pub(crate) mod backup;
mod collections;
mod conflicts;
pub(crate) mod delay;
mod download;
pub(crate) mod enhancements;
mod preview;
mod protected;
mod simulation;
pub(crate) mod updates;
use crate::mihomo::proxy::service_check::{self, Site};
use crate::subscriptions::{self, UpdateRoute, secret};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;

/// 客户端级偏好独立于订阅。开关只记录用户意愿，不能据此推断实际网络状态。
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    /// auto 随当前系统语言切换，手动语言独立于每份订阅。
    language: Language,
    /// 仅记录用户选择的桌面集成项，实际注册状态由系统确认。
    #[serde(default)]
    desktop: crate::desktop::Preferences,
    /// 缺省开启。关闭只影响启动检查，不影响手动检查和订阅更新。
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_check_updates: Option<bool>,
    /// 未设置时只接收正式版，用户选择预发行版后保留该偏好。
    update_channel: updates::Channel,
    /// 仅保存本机确认过的声明修订号，不随订阅或加密备份转移。
    #[serde(skip_serializing_if = "Option::is_none")]
    notice_revision: Option<u16>,
    dark: bool,
    sidebar_collapsed: bool,
    /// 保留旧版界面偏好，不能据此推断内核是否成功运行过。
    connection_enabled: bool,
    /// 退出清理前的真实连接状态。旧文件缺少此项时保持断开。
    last_connected: bool,
    /// 缺省允许启动恢复，开关不改变当前连接或退出时记录的真实状态。
    #[serde(skip_serializing_if = "Option::is_none")]
    restore_connection_on_startup: Option<bool>,
    /// 未选启动页时沿用运行概览，旧配置无需补写。
    #[serde(skip_serializing_if = "Option::is_none")]
    startup_page: Option<StartupPage>,
    /// 只有用户启动代理，或在已连接期间显式更改开关，才应用系统代理偏好。
    system_proxy: bool,
    /// 手动选点成功后断开当前内核切换前的所有连接，缺省关闭。
    disconnect_on_switch: bool,
    /// 顺序即展示顺序。缺省跟随内置列表，空列表表示用户移除了全部服务。
    #[serde(skip_serializing_if = "Option::is_none")]
    service_sites: Option<Vec<Site>>,
    /// 本机流量按小时归档的保留天数。旧设置文件没有该字段时仍为 30 天。
    traffic_retention_days: RetentionDays,
    /// 手动测速历史单独保留，不随连接或流量清理。
    node_quality_retention_days: RetentionDays,
    /// 连接明细和日志各自使用独立的滚动窗口。连接历史缺省 7 天，日志缺省 30 天。
    connection_retention_days: ConnectionRetentionDays,
    log_retention_days: RetentionDays,
    /// 两类日志各自记住分页大小，旧配置缺项时使用默认值。
    #[serde(skip_serializing_if = "Option::is_none")]
    core_log_page_size: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_log_page_size: Option<u16>,
    active_profile: Option<Uuid>,
}

/// 流量历史只属于本机。缺省与旧版固定窗口一致，不把 0 当成“未设置”。
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
struct RetentionDays(u16);

impl Default for RetentionDays {
    fn default() -> Self {
        Self(30)
    }
}

impl RetentionDays {
    const MAX: u16 = 365;

    /// 只接受用户明确输入的天数，避免空值和过大窗口无限增长归档。
    fn parse(days: u16) -> Result<Self> {
        if (1..=Self::MAX).contains(&days) {
            Ok(Self(days))
        } else {
            Err("流量保留天数需在 1 到 365 之间".into())
        }
    }

    fn hours(self) -> u64 {
        let days = if (1..=Self::MAX).contains(&self.0) {
            self.0
        } else {
            30
        };
        u64::from(days) * 24
    }
}

/// 连接历史缺省保留 7 天。旧设置没有该字段时按此窗口展示，已保存的天数保持不变。
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
struct ConnectionRetentionDays(u16);

impl Default for ConnectionRetentionDays {
    fn default() -> Self {
        Self(7)
    }
}

impl ConnectionRetentionDays {
    fn hours(self) -> u64 {
        RetentionDays(if (1..=RetentionDays::MAX).contains(&self.0) {
            self.0
        } else {
            7
        })
        .hours()
    }
}

impl From<RetentionDays> for ConnectionRetentionDays {
    fn from(days: RetentionDays) -> Self {
        Self(days.0)
    }
}

/// 各类历史独立设置与清理，流量汇总沿用单独的设置入口。
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum HistoryScope {
    Connection,
    Log,
    NodeQuality,
}

/// 采样线程每秒都会清理过期小时，用内存值避免每次都读设置文件。0 表示尚未读取。
static TRAFFIC_RETENTION_HOURS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn remember_traffic_retention(settings: &Settings) {
    TRAFFIC_RETENTION_HOURS.store(
        settings.traffic_retention_days.hours(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// 供流量归档截取滚动窗口。设置尚未载入时回退到 30 天。
pub(crate) fn traffic_retention_hours() -> u64 {
    let cached = TRAFFIC_RETENTION_HOURS.load(std::sync::atomic::Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    // 未隔离的单元测试不读取用户目录里的 settings.yml。
    if cfg!(test) && std::env::var_os("CLASH_BEE_TEST_DIR").is_none() {
        return 30 * 24;
    }
    let hours = Storage::open()
        .ok()
        .and_then(|storage| storage.read_settings().ok())
        .map(|settings| settings.traffic_retention_days.hours())
        .filter(|hours| *hours > 0)
        .unwrap_or(30 * 24);
    let _ = TRAFFIC_RETENTION_HOURS.compare_exchange(
        0,
        hours,
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
    );
    TRAFFIC_RETENTION_HOURS.load(std::sync::atomic::Ordering::Relaxed)
}

/// 只保存真实语言偏好，旧版 settings.yml 缺失该字段时默认自动。
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Auto,
    Zh,
    En,
}

/// 只允许主导航页面，不持久化路由参数、查询内容或外部地址。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Page {
    Overview,
    Nodes,
    Subscriptions,
    Rules,
    Connections,
    Traffic,
    Logs,
    Overrides,
}

/// 记忆模式下随主导航更新目标，固定模式下只在设置页修改。
#[derive(Serialize, Deserialize)]
pub struct StartupPage {
    page: Page,
    remember: bool,
}

/// 每次只修改用户操作的一项，避免旧窗口的其余偏好覆盖磁盘上的新值。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preference {
    Dark,
    SidebarCollapsed,
    ConnectionEnabled,
    RestoreConnectionOnStartup,
    DisconnectOnSwitch,
    SystemProxy,
}

/// 单项设置的内部类型。沿用已有命令协议，不允许从界面传入任意 YAML 键或文件路径。
enum GlobalChange {
    Preference(Preference, bool),
    StartupPage(StartupPage),
    Language(Language),
    TrafficRetention(u16),
    HistoryRetention(HistoryScope, u16),
    LogPageSize(crate::journal::Source, u16),
    Desktop(crate::desktop::Preferences),
    ServiceSites(Vec<Site>),
    AcceptNotice,
    /// 仅原生端根据实际转发状态更新，不能通过普通偏好命令设置。
    LastConnected(bool),
    UpdateSettings(Option<bool>, Option<updates::Channel>),
    /// 调用前已确认订阅存在，切换时仍需等待内核应用成功。
    ActiveProfile(Uuid),
}

/// 订阅记录仅在本机读写，链接字节不会随展示数据传给前端。
#[derive(Serialize, Deserialize)]
struct Entry {
    id: Uuid,
    name: String,
    updated_at: u64,
    usage: Value,
    protected_url: Vec<u8>,
    /// 服务端声明的订阅更新周期，按分钟保存。文件导入没有更新源。
    #[serde(default)]
    server_minutes: Option<u32>,
    /// 未设置时跟随服务端，零表示关闭，正数表示本地指定的分钟数。
    #[serde(default)]
    custom_minutes: Option<u32>,
    /// 仅影响订阅下载，不修改系统代理、路由规则或用户的节点选择。
    #[serde(default)]
    route: UpdateRoute,
}

impl Entry {
    /// 仅在用户保存这条订阅的设置时保护旧版明文地址，不触碰其他订阅和已有密文。
    #[cfg(not(windows))]
    fn protect_saved_address(&mut self) -> Result<()> {
        if !self.protected_url.is_empty() && std::str::from_utf8(&self.protected_url).is_ok() {
            subscriptions::parse_address(&self.address()?)?;
            self.protected_url = secret::transform(&self.protected_url, true)?;
        }
        Ok(())
    }

    /// 链接按需读取，分享、编辑和后续刷新始终指向同一份受保护的地址。
    fn address(&self) -> Result<String> {
        if self.protected_url.is_empty() {
            return Err("本地文件没有订阅链接".into());
        }
        String::from_utf8(secret::transform(&self.protected_url, false)?)
            .map_err(|_| "无法读取订阅链接".into())
    }
}

/// 区分「没有传周期」和「传了 null」。serde 会把外层 Option 的 null 直接当成缺失。
fn present_minutes<'de, D>(deserializer: D) -> std::result::Result<Option<Option<u32>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<u32>::deserialize(deserializer)?))
}

/// 前端可操作的命令固定，不允许通过命令读写任意文件。
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Request {
    Load,
    /// 仅检查已合并的主规则，不保存增强或触发内核重载。
    RuleConflicts {
        id: Uuid,
    },
    /// 按订阅与规则身份查询保留期内可明确归属的历史连接。
    RuleStats {
        id: Uuid,
    },
    /// 用本地连接记录评估一条拟插入的主规则，不提交配置。
    RuleSandbox {
        id: Uuid,
        revision: String,
        draft: simulation::sandbox::Draft,
    },
    /// 仅比较用户给出的文本，不启动内核、不访问应用路径。
    SimulateRule {
        id: Uuid,
        #[serde(default)]
        process: String,
        #[serde(default)]
        target: String,
    },
    UpdateSettings {
        automatic: Option<bool>,
        channel: Option<updates::Channel>,
    },
    CheckUpdate,
    /// 不传列表时只读取，写入时整体校验后原子替换。
    ServiceSites {
        sites: Option<Vec<Site>>,
    },
    /// 备份只接受密码，文件位置由桌面系统对话框决定。
    Backup {
        password: String,
    },
    /// 未传确认版本时只做预览。
    Restore {
        content: String,
        password: String,
        confirmation: Option<String>,
    },
    /// 预览只接收订阅 ID，按需展开敏感数据并进行离线校验。
    Preview {
        id: Uuid,
        validate: bool,
        reveal: bool,
    },
    /// 仅用户主动打开设置或集合编辑器时才读取对应详情。
    Enhancement {
        id: Uuid,
        area: String,
        /// 分流页展开侧栏时才读取对应集合或子规则的完整明细。
        detail: Option<(String, String)>,
        revision: Option<String>,
        change: Option<Value>,
    },
    Language {
        language: Language,
    },
    StartupPage {
        value: StartupPage,
    },
    /// 仅指定已导入的订阅及节点名称，控制器和测速目标由原生端管理。
    Delay {
        id: Uuid,
        names: Vec<String>,
        group: Option<String>,
        /// 同序的不透明缓存标识，不参与控制器请求或实际测速目标选择。
        scopes: Option<Vec<Option<Uuid>>>,
    },
    /// 根据当前可见的组成员和集合版本读取短期延迟，不发起网络请求。
    DelayCache {
        id: Uuid,
        groups: std::collections::BTreeMap<String, Vec<String>>,
        providers: Vec<(String, Option<String>, Vec<String>)>,
    },
    /// 只读已完成的手动测速，不请求内核或更改当前选点。
    NodeQuality {
        id: Uuid,
        group: Option<String>,
        name: String,
        days: u16,
    },
    /// 仅删除用户确认的订阅的测速记录。
    ClearNodeQuality {
        id: Uuid,
    },
    /// 前端传入上次的版本，未变更时省略节点详情。
    RuntimeNodes {
        id: Uuid,
        revision: Option<String>,
    },
    Import {
        address: String,
        name: String,
        #[serde(default)]
        route: UpdateRoute,
    },
    ImportFile {
        content: String,
        name: String,
    },
    Refresh {
        id: Uuid,
    },
    Schedule {
        id: Uuid,
        minutes: Option<u32>,
    },
    Activate {
        id: Uuid,
    },
    /// 原始链接只供主动打开的分享或修改窗口使用，不放入常规订阅快照。
    ShareLink {
        id: Uuid,
    },
    /// 仅替换指定订阅的下次更新地址，旧地址用于识别过期编辑。
    UpdateAddress {
        id: Uuid,
        original: String,
        address: String,
    },
    /// 一次保存订阅名称、更新地址或自动更新中实际改过的项。省略的字段保持原值。
    UpdateProfile {
        id: Uuid,
        /// 未提交更新方式时保留原设置。
        route: Option<UpdateRoute>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        original: Option<String>,
        #[serde(default)]
        address: Option<String>,
        /// 缺省表示不改周期。字段存在时，null 恢复跟随，0 关闭，正数是自定义分钟。
        #[serde(default, deserialize_with = "present_minutes")]
        minutes: Option<Option<u32>>,
    },
    /// 桌面端的导出目标由原生文件保存对话框提供，前端不传任意磁盘路径。
    ExportYaml {
        id: Uuid,
    },
    /// 仅在本地编辑和文件导出时读取原文，不加入常规页面快照。
    ReadYaml {
        id: Uuid,
    },
    /// 以打开时的原文检测冲突，避免覆盖编辑期间完成的订阅更新。
    SaveYaml {
        id: Uuid,
        original: String,
        content: String,
    },
    Delete {
        id: Uuid,
    },
    Preference {
        key: Preference,
        value: bool,
        /// 仅在用户确认自动处理后认领已经指向本端口的系统代理。
        #[serde(default)]
        adopt: bool,
    },
    /// 只改本机流量保留天数，不写入订阅增强，也不清掉已有统计。
    TrafficRetention {
        days: u16,
    },
    /// 每次仅提交当前页面的保留天数，避免用旧快照覆盖其他页面的配置。
    HistoryRetention {
        scope: HistoryScope,
        days: u16,
    },
    /// 仅调整当前日志来源的每页条数，不触发保留窗口清理。
    LogPageSize {
        source: crate::journal::Source,
        size: u16,
    },
    Selection {
        id: Uuid,
        change: SelectionChange,
    },
}

/// 每个请求只携带一次用户操作，避免旧快照或前一次失败的修改覆盖其他设置。
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SelectionChange {
    Delay {
        key: String,
        value: Option<Value>,
    },
    Field {
        key: String,
        value: Value,
    },
    /// 没有指定字段时只清空本地增强，保留节点和展示顺序。
    Follow {
        key: Option<String>,
    },
    Node {
        group: String,
        name: String,
    },
    Sort {
        group: String,
        order: String,
    },
    /// 收藏按当前订阅的节点原名共享，重复提交同一状态不会反转。
    Favorite {
        name: String,
        value: bool,
    },
    /// 仅修改当前订阅中一个节点的展示信息，名称仍是选点使用的原名。
    NodeNote {
        name: String,
        value: NodeNote,
    },
    /// 首页固定组按展示顺序保存，不改变实际选点。
    HomeGroups {
        names: Vec<String>,
    },
}

/// 只供界面展示和检索，不参与订阅合并与内核配置生成。
#[derive(Deserialize, Serialize)]
pub struct NodeNote {
    /// 留空时使用节点原有的显示名称。
    alias: String,
    /// 与界面按 Unicode 码点统计的 20 字上限一致。
    note: String,
}

/// 各类偏好独立读写，旧版本或其他客户端写入的扩展字段需要原样保留。
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Selection {
    #[serde(skip_serializing_if = "delay::Options::is_empty")]
    delay: delay::Options,
    choices: std::collections::BTreeMap<String, String>,
    local: std::collections::BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    sorts: std::collections::BTreeMap<String, String>,
    /// 仅保存在订阅的本地偏好中，动态节点暂时离线也保留收藏。
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    favorites: std::collections::BTreeSet<String>,
    /// 以节点完整原名为键，同一订阅的不同组共享，节点暂时离线也保留。
    #[serde(
        rename = "nodeNotes",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    node_notes: std::collections::BTreeMap<String, NodeNote>,
    /// 缺省时跟随订阅前几组，空列表表示用户主动取消了全部固定。
    #[serde(rename = "homeGroups", skip_serializing_if = "Option::is_none")]
    home_groups: Option<Vec<String>>,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, Value>,
}

/// 每次从磁盘读取同一份订阅的最新值，局部修改时不从订阅默认值或运行状态补值。
fn changed_selection(mut selected: Selection, change: SelectionChange) -> Result<Selection> {
    match change {
        SelectionChange::HomeGroups { names } => selected.home_groups = Some(names),
        SelectionChange::Delay { key, value } => selected.delay.change(&key, value)?,
        SelectionChange::Field { key, value } => {
            selected.local.insert(key, value);
        }
        SelectionChange::Follow { key: None } => selected.local.clear(),
        SelectionChange::Follow { key: Some(key) } => {
            selected.local.remove(&key);
        }
        SelectionChange::Node { group, name } => {
            selected.choices.insert(group, name);
        }
        SelectionChange::Favorite { name, value } => {
            if value {
                selected.favorites.insert(name);
            } else {
                selected.favorites.remove(&name);
            }
        }
        SelectionChange::NodeNote { name, value } => {
            let alias = value.alias.trim();
            let note = value.note.trim();
            if note.chars().count() > 20 {
                return Err("节点备注最多 20 个字".into());
            }
            if alias.is_empty() && note.is_empty() {
                selected.node_notes.remove(&name);
            } else {
                selected.node_notes.insert(
                    name,
                    NodeNote {
                        alias: alias.into(),
                        note: note.into(),
                    },
                );
            }
        }
        SelectionChange::Sort { group, order } => {
            if order == "source" {
                selected.sorts.remove(&group);
            } else {
                selected.sorts.insert(group, order);
            }
        }
    }
    Ok(selected)
}

/// 前端与原生窗口共用 Tauri 的应用标识和标准用户目录。
#[derive(Clone)]
struct Storage {
    /// 设置读写与日志导出保护共用这个路径。
    settings: PathBuf,
    local: PathBuf,
}

/// 只认 Windows 客户端同目录的便携标记，不从工作目录、命令行或标记内容读取路径。
#[cfg(windows)]
fn portable_data(executable: &Path) -> Option<PathBuf> {
    let folder = executable.parent()?;
    folder
        .join("ClashBee.portable")
        .is_file()
        .then(|| folder.join("data"))
}

/// 进程启动时固定模式，运行期间即使移动标记，存储和更新也不会切换到另一个版本。
pub(crate) fn portable_dir() -> Option<&'static Path> {
    #[cfg(windows)]
    {
        static ROOT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
            std::env::current_exe()
                .ok()
                .and_then(|path| portable_data(&path))
        });
        ROOT.as_deref()
    }
    #[cfg(not(windows))]
    None
}

/// 日志使用与应用相同的数据根目录和隔离机制，不能由界面指定保存路径。
pub(crate) fn log_paths() -> Result<(PathBuf, PathBuf)> {
    let storage = Storage::open()?;
    Ok((storage.local, storage.settings))
}

/// 日志及连接历史在查询、清理时重新读取已保存的窗口。读取失败时不删除数据。
pub(crate) fn history_hours(path: &Path) -> Result<(i64, i64)> {
    let settings: Settings = read(path)?;
    Ok((
        settings.connection_retention_days.hours() as i64,
        settings.log_retention_days.hours() as i64,
    ))
}

/// 清理任务使用磁盘中的最新设置，读取失败时保留已有记录。
pub(crate) fn quality_hours(path: &Path) -> Result<i64> {
    Ok(read::<Settings>(path)?.node_quality_retention_days.hours() as i64)
}

impl Storage {
    /// 在系统用户目录下按应用标识隔离配置，路径不依赖启动目录。
    fn open() -> Result<Self> {
        // 本机调试进程可以在临时目录做读写回归。发行版不读取测试路径，界面不能指定路径。
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("CLASH_BEE_TEST_DIR") {
            let root = PathBuf::from(dir);
            return Ok(Self {
                settings: root.join("settings.yml"),
                local: root.join("data"),
            });
        }
        // 日志和各次命令共用进程启动时确定的数据目录。
        static STORAGE: std::sync::LazyLock<Result<Storage>> =
            std::sync::LazyLock::new(Storage::system);
        STORAGE.clone()
    }

    /// 便携版与安装版使用独立目录，两者的 YAML 和 SQLite 内部结构一致。
    fn system() -> Result<Self> {
        if let Some(local) = portable_dir() {
            return Ok(Self {
                settings: local.join("settings.yml"),
                local: local.to_owned(),
            });
        }
        let app: Value = serde_json::from_str(include_str!("../../tauri.conf.json"))
            .map_err(|_| "应用标识不可用")?;
        let id = app["identifier"].as_str().ok_or("应用标识为空")?;
        let local = dirs::data_local_dir()
            .ok_or("无法定位本机应用数据目录")?
            .join(id);
        Ok(Self {
            settings: local.join("settings.yml"),
            local,
        })
    }

    /// 云端快照与本地选择使用同一 UUID 对应，不依赖可修改的订阅名称。
    fn profile(&self, id: Uuid) -> PathBuf {
        self.local.join("profiles").join(format!("{id}.yml"))
    }
    /// 节点选择和字段增强与云端原文各自保存。
    fn selection(&self, id: Uuid) -> PathBuf {
        self.local.join("overrides").join(format!("{id}.yml"))
    }

    /// 统一读取全局配置。旧版缺少的字段沿用默认值，读取失败时禁止覆盖原文件。
    fn read_settings(&self) -> Result<Settings> {
        read(&self.settings)
    }

    /// 单项保存和涉及多个文件的导入、删除、备份恢复共用原子写入入口。
    fn save_settings(&self, settings: &Settings) -> Result<()> {
        save(&self.settings, settings)
    }

    /// 在已有变更锁内修改刚读取的配置。调用方保存失败时丢弃本次快照。
    fn set_setting(&self, settings: &mut Settings, change: GlobalChange) -> Result<()> {
        match change {
            GlobalChange::Preference(key, value) => match key {
                Preference::Dark => settings.dark = value,
                Preference::SidebarCollapsed => settings.sidebar_collapsed = value,
                Preference::ConnectionEnabled => settings.connection_enabled = value,
                Preference::RestoreConnectionOnStartup => {
                    settings.restore_connection_on_startup = Some(value)
                }
                Preference::DisconnectOnSwitch => settings.disconnect_on_switch = value,
                Preference::SystemProxy => {
                    // 持久化和实际接管必须同时成功。离线只存偏好，不开启本机端口。
                    settings.system_proxy = value;
                    return transaction(
                        &[&self.settings],
                        || self.save_settings(settings),
                        || crate::mihomo::proxy::system_proxy(value, false),
                    );
                }
            },
            GlobalChange::Language(language) => settings.language = language,
            GlobalChange::StartupPage(value) => settings.startup_page = Some(value),
            GlobalChange::ServiceSites(sites) => {
                service_check::validate(&sites)?;
                settings.service_sites = (sites != service_check::defaults()).then_some(sites);
            }
            GlobalChange::LogPageSize(source, size) => {
                let size = crate::journal::page_size(Some(size))?;
                match source {
                    crate::journal::Source::Core => settings.core_log_page_size = Some(size),
                    crate::journal::Source::Client => settings.client_log_page_size = Some(size),
                }
            }
            GlobalChange::HistoryRetention(scope, days) => {
                let days = RetentionDays::parse(days).map_err(|_| "保留天数需在 1 到 365 之间")?;
                match scope {
                    HistoryScope::Connection => settings.connection_retention_days = days.into(),
                    HistoryScope::Log => settings.log_retention_days = days,
                    HistoryScope::NodeQuality => settings.node_quality_retention_days = days,
                }
            }
            GlobalChange::TrafficRetention(days) => {
                settings.traffic_retention_days = RetentionDays::parse(days)?;
                self.save_settings(settings)?;
                remember_traffic_retention(settings);
                return Ok(());
            }
            GlobalChange::Desktop(preferences) => settings.desktop = preferences,
            GlobalChange::LastConnected(connected) => {
                let connected = connected && settings.active_profile.is_some();
                if settings.last_connected == connected {
                    return Ok(());
                }
                settings.last_connected = connected;
            }
            GlobalChange::AcceptNotice => settings.notice_revision = Some(NOTICE_REVISION),
            GlobalChange::UpdateSettings(automatic, channel) => {
                if let Some(enabled) = automatic {
                    settings.auto_check_updates = Some(enabled);
                }
                if let Some(channel) = channel {
                    settings.update_channel = channel;
                }
            }
            GlobalChange::ActiveProfile(id) => {
                settings.active_profile = Some(id);
                return commit(self, true, &[&self.settings], || {
                    self.save_settings(settings)
                });
            }
        }
        self.save_settings(settings)
    }

    /// 单独校验一份订阅，切换和备份恢复仍严格检查原文和本地覆盖。
    fn read_profile(&self, entry: &Entry) -> Result<Value> {
        profile_view(entry, &self.raw(entry.id)?, &self.overrides(entry.id)?)
    }

    /// 坏文件只返回管理所需的索引字段，不能阻塞其他订阅或泄露原始解析错误。
    fn view(&self, settings: &Settings, entries: &[Entry]) -> Result<Value> {
        let mut profiles = Vec::new();
        let mut unavailable = Vec::new();
        let mut active = settings.active_profile;
        for entry in entries {
            match self.read_profile(entry) {
                Ok(profile) => profiles.push(profile),
                Err(_) => {
                    if active == Some(entry.id) {
                        // 只清空本次快照，文件修复后仍能恢复原来的选择。
                        active = None;
                    }
                    unavailable.push(json!({
                        "id":entry.id, "name":entry.name,
                        "source":if entry.protected_url.is_empty() { "file" } else { "url" }
                    }));
                }
            }
        }
        // 自定义网址和图标仅由对应的设置命令读取，避免每次订阅变更都回传图片。
        let mut view =
            json!({"settings":settings,"profiles":profiles,"unavailableProfiles":unavailable});
        view["settings"]["activeProfile"] = json!(active);
        if active.is_none() {
            view["settings"]["lastConnected"] = json!(false);
        }
        if let Some(fields) = view["settings"].as_object_mut() {
            fields.remove("serviceSites");
            if let Some(desktop) = fields.get_mut("desktop").and_then(Value::as_object_mut) {
                desktop.remove("trayIcons");
            }
        }
        Ok(view)
    }
}

/// 在内存转换已展开锚点的 YAML，任何修改都只作用于独立文档。
fn document_json(raw: &[u8]) -> Result<Value> {
    serde_json::to_value(subscriptions::document(raw)?).map_err(|_| "无法加载代理配置".into())
}

/// 规则表、模拟、冲突检查和命中统计共用合并顺序与本地来源下标。
fn merged_rules(raw: &[u8], selection: &Value) -> Result<(Value, Vec<usize>)> {
    let mut data = document_json(raw)?;
    let local = collections::apply(&mut data, &selection["collections"])?;
    Ok((data, local))
}

/// 节点详情和高级字段可能含认证信息，常规订阅快照只返回显示和选择所需的内容。
fn summary(selection: &Value) -> Value {
    if selection.is_null() {
        return Value::Null;
    }
    json!({
        "delay":selection.get("delay").cloned().unwrap_or_else(||json!({})),
        "local":selection["local"], "choices":selection["choices"],
        "sorts":selection.get("sorts").cloned().unwrap_or_else(||json!({})),
        "homeGroups":selection.get("homeGroups").and_then(Value::as_array),
        "nodeNotes":selection.get("nodeNotes").and_then(Value::as_object).cloned().unwrap_or_default(),
        "favorites":selection.get("favorites").and_then(Value::as_array).cloned().unwrap_or_default()
    })
}

/// 订阅摘要和测速使用同一份有效节点与规则。基础设置仍从订阅原文读取，供界面对照。
fn profile_view(entry: &Entry, raw: &[u8], selection: &Value) -> Result<Value> {
    let mut view = if selection["collections"].is_null() {
        subscriptions::parse(raw)?
    } else {
        let (data, local) = merged_rules(raw, selection)?;
        let mut projected = subscriptions::parse_edited(data)?;
        for index in local {
            projected["rules"][index]["local"] = Value::Bool(true);
        }
        projected
    };
    view["id"] = json!(entry.id);
    view["name"] = json!(entry.name);
    view["source"] = json!(if entry.protected_url.is_empty() {
        "file"
    } else {
        "url"
    });
    view["updatedAt"] = json!(entry.updated_at);
    view["usage"] = entry.usage.clone();
    view["serverMinutes"] = json!(entry.server_minutes);
    view["customMinutes"] = json!(entry.custom_minutes);
    view["route"] = json!(entry.route);

    view["selection"] = summary(selection);
    view["hasAdvanced"] = json!(
        selection["advanced"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
    );
    Ok(view)
}

/// 云端更新或手动编辑原文之前，先验证它与当前覆盖仍然可以合并，防止下次启动无法加载。
fn validate_edit(storage: &Storage, id: Uuid, raw: &[u8]) -> Result<()> {
    let selection: Value = storage.overrides(id)?;
    if !selection["collections"].is_null() || !selection["advanced"].is_null() {
        let mut data = document_json(raw)?;
        enhancements::apply(&mut data, &selection)?;
        subscriptions::parse_edited(data)?;
    }
    Ok(())
}

/// 仅文件不存在时使用默认值，读取失败时不覆盖用户已有内容。
fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(data) => serde_yaml_ng::from_slice(&data).map_err(|_| "本地配置格式不正确".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(_) => Err("无法读取本地配置".into()),
    }
}

/// 同目录写入临时文件再原子替换，避免下载或写入中断时截断原配置。
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("无法确定数据目录")?;
    fs::create_dir_all(dir).map_err(|_| "无法创建应用目录")?;
    let mut file = NamedTempFile::new_in(dir).map_err(|_| "无法创建临时文件")?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "写入文件失败")?;
    file.persist(path).map_err(|_| "保存配置失败")?;
    Ok(())
}

/// 应用配置与订阅索引使用 YAML，云端原文不走序列化流程。
fn save<T: Serialize>(path: &Path, data: &T) -> Result<()> {
    let text = serde_yaml_ng::to_string(data).map_err(|_| "无法序列化配置")?;
    replace(path, text.as_bytes())
}

/// 桌面窗口与开发桥共用写入顺序。电源切换和配置提交不能互相穿插。
static CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn begin_change() -> Result<std::sync::MutexGuard<'static, ()>> {
    CHANGES.lock().map_err(|_| "本地配置暂时不可用".into())
}

/// 声明内容实质变更时才提升修订号，客户端小版本升级不重复询问。
const NOTICE_REVISION: u16 = 1;

/// 先写入成功再允许加载订阅，拒绝或关闭窗口不会留下确认记录。
pub(crate) fn usage_notice(accept: bool) -> Result<bool> {
    let _guard = begin_change()?;
    let storage = Storage::open()?;
    let mut settings = storage.read_settings()?;
    if accept && settings.notice_revision != Some(NOTICE_REVISION) {
        storage.set_setting(&mut settings, GlobalChange::AcceptNotice)?;
    }
    Ok(settings.notice_revision == Some(NOTICE_REVISION))
}

/// 与订阅及全局设置共用写锁，禁止读到正在回滚的配置。
pub(crate) fn desktop_preferences() -> Result<crate::desktop::Preferences> {
    let _guard = begin_change()?;
    Ok(Storage::open()?.read_settings()?.desktop)
}

/// 只替换桌面偏好，保留其余设置和当前订阅。
pub(crate) fn save_desktop_preferences(preferences: crate::desktop::Preferences) -> Result<()> {
    let _guard = begin_change()?;
    let storage = Storage::open()?;
    let mut settings = storage.read_settings()?;
    storage.set_setting(&mut settings, GlobalChange::Desktop(preferences))
}

/// 一次变更只记住将被改写的文件。内核拒绝新配置时恢复原字节，避免磁盘、界面和生效配置分叉。
fn transaction(
    paths: &[&Path],
    write: impl FnOnce() -> Result<()>,
    apply: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut before = Vec::new();
    for path in paths {
        let original = match fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => return Err("无法读取本地配置".into()),
        };
        before.push((*path, original));
    }
    if let Err(message) = write().and_then(|_| apply()) {
        let mut failed = false;
        for (path, bytes) in before.into_iter().rev() {
            if let Some(data) = bytes {
                if fs::read(path).ok().as_deref() != Some(&data) {
                    failed |= replace(path, &data).is_err()
                }
            } else if let Err(e) = fs::remove_file(path)
                && e.kind() != ErrorKind::NotFound
            {
                failed = true;
            }
        }
        if failed {
            return Err("内核应用失败，本地配置未能完整恢复".into());
        }
        return Err(message);
    }
    Ok(())
}

/// 多文件保存始终需要回滚。单文件离线写入已有原子替换，在线时还须等待内核应用。
fn commit(
    storage: &Storage,
    affects_active: bool,
    paths: &[&Path],
    write: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use crate::mihomo::proxy;
    let apply = affects_active && proxy::status()["ports"].is_object();
    if !apply && paths.len() == 1 {
        return write();
    }
    transaction(paths, write, || {
        if !apply {
            return Ok(());
        }
        if storage.read_settings()?.active_profile.is_none() {
            return proxy::stop();
        }
        proxy::set(active_plan(storage), false)
    })
}

/// 联网操作自行分段加锁，避免下载期间阻塞代理开关和正常退出。
pub fn execute(request: Request) -> Result<Value> {
    match request {
        Request::Import {
            address,
            name,
            route,
        } => {
            return download::run(
                &Storage::open()?,
                download::Target::Import {
                    address,
                    name,
                    route,
                },
                subscriptions::download,
            );
        }
        Request::Refresh { id } => {
            return download::run(
                &Storage::open()?,
                download::Target::Refresh(id),
                subscriptions::download,
            );
        }
        Request::UpdateSettings { automatic, channel } => {
            return updates::settings(automatic, channel);
        }
        Request::CheckUpdate => return updates::check(),
        Request::RuleSandbox {
            id,
            revision,
            draft,
        } => {
            return simulation::sandbox::inspect(&Storage::open()?, id, &revision, draft);
        }
        Request::Preview {
            id,
            validate,
            reveal,
        } => return preview::inspect(&Storage::open()?, id, validate, reveal),
        Request::Backup { password } => return backup::export(password, false),
        Request::Restore {
            content,
            password,
            confirmation,
        } => return backup::restore(content, password, confirmation),
        _ => {}
    }
    let _guard = if matches!(
        &request,
        Request::Delay { .. }
            | Request::DelayCache { .. }
            | Request::NodeQuality { .. }
            | Request::RuntimeNodes { .. }
            | Request::ExportYaml { .. }
    ) {
        None
    } else {
        Some(begin_change()?)
    };
    execute_in(&Storage::open()?, request)
}

/// 从磁盘重新取得当前订阅和本地增强，前端无法向内核传递任意配置或路径。
fn active_plan(storage: &Storage) -> Result<crate::mihomo::proxy::Plan> {
    let settings = storage.read_settings()?;
    let id = settings.active_profile.ok_or("请先导入订阅")?;
    let raw = storage.raw(id)?;
    let mut plan = crate::mihomo::proxy::plan(id, &raw, storage.overrides(id)?, &storage.local)?;
    plan.system_proxy = settings.system_proxy;
    Ok(plan)
}

/// 转发状态以实际监听为准。调用方持有配置锁，无法读取内核状态时保留上次记录。
fn remember_connection(storage: &Storage, status: &Value) -> Result<()> {
    let connected = match status.get("ports") {
        Some(Value::Object(_)) => true,
        Some(Value::Null) => false,
        _ => return Ok(()),
    };
    storage.set_setting(
        &mut storage.read_settings()?,
        GlobalChange::LastConnected(connected),
    )
}

/// 真正退出时在释放端口之前回读，涵盖删除订阅、关闭最后一个入口和内核已退出等情形。
pub(crate) fn remember_before_exit() -> Result<()> {
    let _guard = begin_change()?;
    remember_connection(&Storage::open()?, &crate::mihomo::proxy::status())
}

/// 手动连接和启动恢复共用当前订阅、授权、端口检查和系统代理处理流程。
pub fn core(operation: crate::mihomo::Operation) -> Result<Value> {
    use crate::mihomo::{self, Operation, proxy};
    match operation {
        Operation::Api { call } => {
            // 流式读取和耗时测速不能独占配置写锁。
            match call.op.as_str() {
                "selectProxy" => {
                    // 内核工具的临时选点与节点页共用断开策略，仍不写入订阅。
                    let _guard = begin_change()?;
                    let settings = Storage::open()?.read_settings()?;
                    let target = settings.disconnect_on_switch.then(|| {
                        (
                            call.args["name"].as_str().unwrap_or_default().to_owned(),
                            call.args["choice"].as_str().unwrap_or_default().to_owned(),
                        )
                    });
                    proxy::tools::on_switch(target, || proxy::tools::request(call))
                }
                "reloadConfigs" | "restart" | "patchConfigs" | "debugMode" => {
                    let _guard = begin_change()?;
                    proxy::tools::configure(&call, || active_plan(&Storage::open()?))
                }
                _ => proxy::tools::request(call),
            }
        }
        Operation::ArenaStop { run } => {
            proxy::arena::stop(run);
            Ok(Value::Null)
        }
        Operation::ArenaTest {
            run,
            id,
            name,
            provider,
            sites,
        } => {
            let job = proxy::arena::Job::begin(run)?;
            let storage = Storage::open()?;
            let settings = storage.read_settings()?;
            if settings.active_profile != Some(id) {
                return Err("订阅已切换，请重新测试".into());
            }
            let saved = settings
                .service_sites
                .unwrap_or_else(service_check::defaults);
            let data = proxy::preview::merged(&storage.raw(id)?, &storage.overrides(id)?)?;
            job.test(
                &storage.local,
                id,
                &data,
                (&name, provider.as_deref()),
                &sites,
                &saved,
            )
        }
        Operation::CheckService { instance, site } => {
            // 检测请求只接受已保存的站点 ID，地址不能由本次请求临时替换。
            let sites = Storage::open()?
                .read_settings()?
                .service_sites
                .unwrap_or_else(service_check::defaults);
            let target = sites
                .into_iter()
                .find(|row| row.id == site)
                .ok_or("检测服务不存在")?;
            service_check::run(instance, target)
        }
        Operation::NetworkDiagnosis {
            item,
            profile,
            instance,
        } => proxy::diagnostics::run(item, profile, instance, || active_plan(&Storage::open()?)),
        Operation::ServiceStatus => {
            #[cfg(windows)]
            {
                crate::platform::windows::service::status()
            }
            #[cfg(not(windows))]
            {
                Ok(json!({"supported":false,"installed":false,"running":false,"update":false}))
            }
        }
        Operation::ServiceInstall | Operation::ServiceRestart | Operation::ServiceUninstall => {
            #[cfg(windows)]
            {
                use crate::platform::windows::service::{self, Action};
                let _guard = begin_change()?;
                let action = match operation {
                    Operation::ServiceInstall => Action::Install,
                    Operation::ServiceRestart => Action::Restart,
                    _ => Action::Uninstall,
                };
                let restore = proxy::using_tun();
                let info = service::manage(action)?;
                // 取消 UAC 不触碰当前连接。服务重启完成后才重建之前的 TUN 会话。
                if restore {
                    if action == Action::Uninstall {
                        proxy::stop()?;
                    } else {
                        proxy::set(active_plan(&Storage::open()?), true)?;
                    }
                }
                Ok(info)
            }
            #[cfg(not(windows))]
            {
                Err("当前系统不支持 Windows 服务".into())
            }
        }
        Operation::ClearTraffic => {
            proxy::clear_traffic(&Storage::open()?.local)?;
            Ok(Value::Null)
        }
        Operation::Traffic { start, end } => {
            let mut view = proxy::snapshot();
            if view.is_object() {
                view["coreState"] = json!(mihomo::core_state(&view));
            }
            match mihomo::traffic::view(&Storage::open()?.local, start, end) {
                Ok(stats) => view["stats"] = stats,
                Err(err) => view["statsError"] = Value::String(err),
            }
            Ok(view)
        }
        Operation::Connect { enabled, adopt } => {
            let _guard = begin_change()?;
            if enabled {
                proxy::set_adopt(active_plan(&Storage::open()?), false, adopt)?
            } else {
                proxy::stop()?
            }
            // 电源操作成功即落盘，系统关机来不及执行退出回调时仍有最近一次记录。
            let status = proxy::status();
            remember_connection(&Storage::open()?, &status)?;
            Ok(status)
        }
        Operation::Restart => {
            let _guard = begin_change()?;
            if proxy::status()["ports"].is_object() {
                proxy::set(active_plan(&Storage::open()?), true)?;
            }
            mihomo::manage(operation)
        }
        Operation::Status => mihomo::manage(operation),
    }
}

/// 允许测试使用隔离目录，避免污染真实订阅和应用设置。
fn execute_in(storage: &Storage, request: Request) -> Result<Value> {
    let index = storage.local.join("subscriptions.yml");
    let mut settings = storage.read_settings()?;
    remember_traffic_retention(&settings);
    let mut entries: Vec<Entry> = read(&index)?;
    let known = |id: Uuid| entries.iter().find(|e| e.id == id).ok_or("订阅不存在");
    match request {
        Request::ServiceSites { sites } => {
            if let Some(sites) = sites {
                storage.set_setting(&mut settings, GlobalChange::ServiceSites(sites))?;
            }
            let defaults = service_check::defaults();
            return Ok(
                json!({"sites":settings.service_sites.as_ref().unwrap_or(&defaults),"defaults":defaults}),
            );
        }
        Request::UpdateSettings { .. }
        | Request::RuleSandbox { .. }
        | Request::CheckUpdate
        | Request::Preview { .. }
        | Request::Backup { .. }
        | Request::Restore { .. } => unreachable!("独立命令已分发"),
        Request::Enhancement {
            id,
            area,
            detail,
            revision,
            change,
        } => {
            return enhancements::access(
                storage,
                known(id)?,
                settings.active_profile == Some(id),
                &area,
                detail,
                revision,
                change,
            );
        }
        Request::SimulateRule { id, .. }
        | Request::RuleConflicts { id }
        | Request::RuleStats { id } => {
            known(id)?;
            let raw = storage.raw(id)?;
            let selection: Value = storage.overrides(id)?;
            let (data, local) = merged_rules(&raw, &selection)?;
            return match request {
                Request::SimulateRule {
                    process, target, ..
                } => Ok(simulation::simulate_profile(
                    &data,
                    &storage.local,
                    id,
                    &local,
                    &process,
                    &target,
                )),
                Request::RuleConflicts { .. } => Ok(conflicts::check(&data["rules"], &local)),
                Request::RuleStats { .. } => crate::mihomo::traffic::history::rule_stats(
                    &storage.local,
                    id,
                    &data,
                    &local,
                    settings.connection_retention_days.hours() as i64,
                ),
                _ => unreachable!(),
            };
        }
        Request::Language { language } => {
            storage.set_setting(&mut settings, GlobalChange::Language(language))?;
            return Ok(Value::Null);
        }
        Request::StartupPage { value } => {
            storage.set_setting(&mut settings, GlobalChange::StartupPage(value))?;
            return Ok(Value::Null);
        }
        Request::RuntimeNodes { id, revision } => {
            known(id)?;
            return crate::mihomo::proxy::nodes::load(id, revision.as_deref());
        }
        Request::NodeQuality {
            id,
            group,
            name,
            days,
        } => {
            known(id)?;
            let hours = RetentionDays::parse(days)?
                .hours()
                .min(settings.node_quality_retention_days.hours());
            return crate::mihomo::traffic::quality::query(
                &storage.local,
                id,
                group.as_deref(),
                &name,
                hours,
            );
        }
        Request::ClearNodeQuality { id } => {
            known(id)?;
            crate::mihomo::traffic::quality::clear(&storage.local, id)?;
            return Ok(Value::Null);
        }
        Request::DelayCache {
            id,
            groups,
            providers,
        } => {
            known(id)?;
            let selection = storage.overrides(id)?;
            let options = delay::Options::read(&selection)?;
            let mut data = document_json(&storage.raw(id)?)?;
            enhancements::apply(&mut data, &selection)?;
            let scopes =
                crate::mihomo::proxy::nodes::delay_scopes(&data, &options, groups, providers);
            // 历史库暂时不可用时仍可在本次会话按正确目标共享。
            let samples =
                crate::mihomo::traffic::quality::recent(&storage.local, id).unwrap_or_default();
            return Ok(json!({"scopes":scopes, "samples":samples}));
        }
        Request::Delay {
            id,
            names,
            group,
            scopes,
        } => {
            known(id)?;
            let selection: Value = storage.overrides(id)?;
            let options = delay::Options::read(&selection)?;
            let batch = if let Some(result) =
                crate::mihomo::proxy::nodes::delay(id, &names, group.as_deref(), &options)?
            {
                result
            } else {
                // 未连接时仅把已选择的静态节点送到独立实例，不加载提供者或接管端口。
                let raw = storage.raw(id)?;
                let mut data = document_json(&raw)?;
                enhancements::apply(&mut data, &selection)?;
                let name = group
                    .as_deref()
                    .map(|g| if g == "\0global" { "GLOBAL" } else { g });
                let target = options.resolve(&data, name, None)?;
                let updated = serde_json::to_vec(&data).map_err(|_| "无法读取测速订阅")?;
                let values = crate::mihomo::delay(&updated, &names, &target)?;
                crate::mihomo::traffic::quality::Batch::uniform(values, &target)
            };
            // 测速完成后再短暂打开数据库，归档失败不能让一次成功的测速变成失败。
            let tested = batch
                .record(
                    &storage.local,
                    id,
                    group.as_deref(),
                    &names,
                    scopes.as_deref().unwrap_or_default(),
                )
                .unwrap_or_else(|_| {
                    crate::journal::client(
                        "warn",
                        "无法保存节点测速历史",
                        "Could not save node test history",
                    );
                    chrono::Utc::now().timestamp_millis()
                });
            if scopes.is_some() {
                return Ok(json!({"tested":tested,"values":batch.values}));
            }
            return Ok(batch.values);
        }
        Request::Load => {
            if !storage.settings.exists() {
                storage.save_settings(&settings)?;
            }
        }
        Request::Preference { key, value, adopt } => {
            if matches!(key, Preference::SystemProxy) && adopt {
                settings.system_proxy = value;
                transaction(
                    &[&storage.settings],
                    || storage.save_settings(&settings),
                    || crate::mihomo::proxy::system_proxy(value, true),
                )?;
            } else {
                storage.set_setting(&mut settings, GlobalChange::Preference(key, value))?;
            }
            return Ok(Value::Null);
        }
        Request::TrafficRetention { days } => {
            storage.set_setting(&mut settings, GlobalChange::TrafficRetention(days))?;
            return Ok(json!(settings.traffic_retention_days.0));
        }
        Request::LogPageSize { source, size } => {
            storage.set_setting(&mut settings, GlobalChange::LogPageSize(source, size))?;
            return Ok(Value::Null);
        }
        Request::HistoryRetention { scope, days } => {
            storage.set_setting(&mut settings, GlobalChange::HistoryRetention(scope, days))?;
            return Ok(json!(days));
        }
        Request::Schedule { id, minutes } => {
            let entry = entries
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or("订阅不存在")?;
            if entry.protected_url.is_empty() {
                return Err("文件订阅没有在线更新地址".into());
            }
            entry.custom_minutes = minutes;
            #[cfg(not(windows))]
            entry.protect_saved_address()?;
            save(&index, &entries)?;
            return Ok(Value::Null);
        }
        Request::ShareLink { id } => return Ok(Value::String(known(id)?.address()?)),
        Request::UpdateAddress {
            id,
            original,
            address,
        } => {
            let current = known(id)?.address()?;
            if current != original {
                return Err("订阅地址已变更，请重新打开后再修改".into());
            }
            let address = address.trim();
            if current == address {
                return Ok(Value::Null);
            }
            subscriptions::parse_address(address)?;
            // 与导入时按链接复用订阅的逻辑一致，不合并或覆盖另一个订阅的增强项。
            if entries
                .iter()
                .any(|e| e.id != id && e.address().is_ok_and(|url| url == address))
            {
                return Err("此地址已用于其他订阅".into());
            }
            let item = entries
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or("订阅不存在")?;
            item.protected_url = secret::transform(address.as_bytes(), true)?;
            save(&index, &entries)?;
            return Ok(Value::Null);
        }
        Request::UpdateProfile {
            id,
            route,
            name,
            original,
            address,
            minutes,
        } => {
            let (online, current_name, current_minutes, current_address) = {
                let entry = known(id)?;
                let online = !entry.protected_url.is_empty();
                let current_address = if online { Some(entry.address()?) } else { None };
                (
                    online,
                    entry.name.clone(),
                    entry.custom_minutes,
                    current_address,
                )
            };
            // 本地文件没有更新源，只允许改名。
            if !online && (address.is_some() || minutes.is_some() || route.is_some()) {
                return Err("本地文件没有订阅链接".into());
            }
            let next_name = match name {
                Some(name) => {
                    let name = name.trim();
                    if name.is_empty() {
                        return Err("请填写订阅名称".into());
                    }
                    (name != current_name).then(|| name.to_owned())
                }
                None => None,
            };
            let next_url = if let Some(address) = address {
                let current = current_address.ok_or("本地文件没有订阅链接")?;
                if current != original.unwrap_or_default() {
                    return Err("订阅地址已变更，请重新打开后再修改".into());
                }
                let address = address.trim();
                if address == current {
                    None
                } else {
                    subscriptions::parse_address(address)?;
                    if entries
                        .iter()
                        .any(|e| e.id != id && e.address().is_ok_and(|url| url == address))
                    {
                        return Err("此地址已用于其他订阅".into());
                    }
                    Some(secret::transform(address.as_bytes(), true)?)
                }
            } else {
                None
            };
            let next_minutes = match minutes {
                Some(minutes) if minutes != current_minutes => Some(minutes),
                _ => None,
            };
            let current_route = known(id)?.route;
            let next_route = route.filter(|value| *value != current_route);
            if next_name.is_none()
                && next_url.is_none()
                && next_minutes.is_none()
                && next_route.is_none()
            {
                return Ok(Value::Null);
            }
            let item = entries
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or("订阅不存在")?;
            if let Some(name) = next_name {
                item.name = name;
            }
            if let Some(url) = next_url {
                item.protected_url = url;
            }
            if let Some(minutes) = next_minutes {
                item.custom_minutes = minutes;
            }
            if let Some(route) = next_route {
                item.route = route;
            }
            #[cfg(not(windows))]
            item.protect_saved_address()?;
            save(&index, &entries)?;
            return Ok(Value::Null);
        }
        Request::ExportYaml { id } => {
            let entry = known(id)?;
            let name = entry
                .name
                .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
            #[cfg(target_os = "linux")]
            let path = crate::platform::SaveDialog::Profile
                .choose(format!("{name}.yml"), &settings.language)?;
            #[cfg(not(target_os = "linux"))]
            let path = rfd::FileDialog::new()
                .add_filter("YAML", &["yml", "yaml"])
                .set_file_name(format!("{name}.yml"))
                .save_file();
            let Some(output) = path else {
                return Ok(Value::Bool(false));
            };
            if output.starts_with(&storage.local) || output == storage.settings {
                return Err("请选择应用数据目录以外的位置".into());
            }
            let bytes = storage.raw(id)?;
            replace(&output, &bytes)?;
            return Ok(Value::Bool(true));
        }
        Request::ReadYaml { id } => {
            known(id)?;
            return Ok(Value::String(storage.yaml(id)?));
        }
        Request::SaveYaml {
            id,
            original,
            content,
        } => {
            known(id)?;
            let path = storage.profile(id);
            if storage.raw(id)? != original.as_bytes() {
                return Err("编辑期间订阅已更新，请保留你的修改并重新打开文件核对".into());
            }
            subscriptions::parse(content.as_bytes())?;
            validate_edit(storage, id, content.as_bytes())?;
            // 只修改本机副本，在线更新的时间、下载地址、使用量及独立设置都保持不变。
            commit(
                storage,
                settings.active_profile == Some(id),
                &[&path],
                || storage.write_raw(id, content.as_bytes()),
            )?;
        }
        Request::Delete { id } => {
            let at = entries
                .iter()
                .position(|row| row.id == id)
                .ok_or("订阅不存在")?;
            let removed_entry = entries.remove(at);
            let change_active = settings.active_profile == Some(id);
            if change_active {
                // 正常删除按列表顺序跳过异常项。异常当前项在界面未启用，删除时也不自动改选。
                settings.active_profile = if storage.read_profile(&removed_entry).is_ok() {
                    entries[at..]
                        .iter()
                        .chain(&entries[..at])
                        .find(|entry| storage.read_profile(entry).is_ok())
                        .map(|entry| entry.id)
                } else {
                    None
                };
                if settings.active_profile.is_none() {
                    settings.last_connected = false;
                }
            }
            let view = storage.view(&settings, &entries)?;
            // 只移动此 UUID 的两个本地文件。写索引或全局设置失败时将文件复位。
            let removed = tempfile::tempdir_in(&storage.local).map_err(|_| "无法准备删除订阅")?;
            let files = [
                (storage.profile(id), removed.path().join("profile.yml")),
                (storage.selection(id), removed.path().join("selection.yml")),
            ];
            let result = commit(
                storage,
                change_active,
                &[&index, &storage.settings],
                || -> Result<()> {
                    for (file, backup) in &files {
                        match fs::rename(file, backup) {
                            Ok(()) => (),
                            Err(e) if e.kind() == ErrorKind::NotFound => (),
                            Err(_) => return Err("订阅文件被占用，无法删除".into()),
                        }
                    }
                    save(&index, &entries)?;
                    if change_active {
                        storage.save_settings(&settings)?;
                    }
                    Ok(())
                },
            );
            if let Err(message) = result {
                let mut failed = false;
                for (file, backup) in &files {
                    if backup.exists() && fs::rename(backup, file).is_err() {
                        failed = true;
                    }
                }
                if failed {
                    let _ = removed.keep();
                    return Err("删除未完成，已在本机应用数据目录保留备份".into());
                }
                return Err(message);
            }
            crate::mihomo::proxy::forget(&storage.local, id);
            return Ok(view);
        }
        Request::Activate { id } => {
            storage.read_profile(known(id)?)?;
            storage.set_setting(&mut settings, GlobalChange::ActiveProfile(id))?;
            return Ok(Value::Null);
        }
        Request::Selection { id, change } => {
            known(id)?;
            let path = storage.selection(id);
            let affects_active = settings.active_profile == Some(id)
                && !matches!(
                    &change,
                    SelectionChange::Sort { .. }
                        | SelectionChange::Delay { .. }
                        | SelectionChange::Favorite { .. }
                        | SelectionChange::NodeNote { .. }
                        | SelectionChange::HomeGroups { .. }
                );
            let target = match &change {
                SelectionChange::Node { group, name }
                    if affects_active && settings.disconnect_on_switch =>
                {
                    let group = if group == "\0global" { "GLOBAL" } else { group };
                    Some((group.to_owned(), name.clone()))
                }
                _ => None,
            };
            let selected = changed_selection(storage.overrides(id)?, change)?;
            crate::mihomo::proxy::tools::on_switch(target, || {
                commit(storage, affects_active, &[&path], || {
                    storage.save_selection(id, &selected)
                })
            })?;
            return Ok(summary(&json!(selected)));
        }
        Request::ImportFile { content, name } => {
            subscriptions::parse(content.as_bytes())?;
            let entry = Entry {
                id: Uuid::new_v4(),
                name: if name.trim().is_empty() {
                    "本地配置".into()
                } else {
                    name.trim().to_owned()
                },
                updated_at: download::timestamp(),
                protected_url: Vec::new(),
                server_minutes: None,
                custom_minutes: None,
                route: UpdateRoute::default(),
                usage: json!({"used":null,"total":null,"expire":null}),
            };
            return download::save_profile(
                storage,
                settings,
                entries,
                entry,
                content.into_bytes(),
                true,
            );
        }
        Request::Import { .. } | Request::Refresh { .. } => unreachable!("下载已独立分发"),
    }
    storage.view(&settings, &entries)
}

#[cfg(test)]
mod profile_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// 缺少桌面配置或单独缺少关闭选项时采用新默认值，不能覆盖旧文件中保存的 false。
    #[test]
    fn desktop_defaults_preserve_saved_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.yml");
        for yaml in [
            None,
            Some("dark: true"),
            Some("desktop:\n  autostart: true"),
        ] {
            if let Some(yaml) = yaml {
                fs::write(&path, yaml).unwrap();
            }
            let desktop = serde_json::to_value(read::<Settings>(&path).unwrap().desktop).unwrap();
            assert_eq!(desktop["closeToTray"], true);
            assert_eq!(desktop["silentAutostart"], false);
        }
        fs::write(
            &path,
            "desktop:\n  closeToTray: false\n  silentAutostart: true",
        )
        .unwrap();
        let settings = read::<Settings>(&path).unwrap();
        save(&path, &settings).unwrap();
        let desktop = serde_json::to_value(read::<Settings>(&path).unwrap().desktop).unwrap();
        assert_eq!(desktop["closeToTray"], false);
        assert_eq!(desktop["silentAutostart"], true);
    }

    /// 启动页与重连开关分别保存，不能覆盖退出状态或接受任意路由。
    #[test]
    fn startup_preferences_preserve_last_connection() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        fs::write(&storage.settings, "lastConnected: true\n").unwrap();
        for enabled in [false, true] {
            let change = json!({
                "action":"preference", "key":"restoreConnectionOnStartup", "value":enabled
            });
            execute_in(&storage, serde_json::from_value(change).unwrap()).unwrap();
            let value = json!({"page":"nodes", "remember":enabled});
            let change = json!({"action":"startupPage", "value":value});
            execute_in(&storage, serde_json::from_value(change).unwrap()).unwrap();
            let view = execute_in(&storage, Request::Load).unwrap();
            assert_eq!(view["settings"]["startupPage"], value);
            assert_eq!(view["settings"]["restoreConnectionOnStartup"], enabled);
            assert!(storage.read_settings().unwrap().last_connected);
        }
        let invalid = json!({"page":"logs?filter=example", "remember":true});
        assert!(serde_json::from_value::<StartupPage>(invalid).is_err());
    }

    /// 修改一类日志的分页大小，不覆盖另一类或改变保留天数。
    #[test]
    fn log_page_sizes_persist_independently() {
        use crate::journal::Source;
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        fs::write(&storage.settings, b"logRetentionDays: 7\n").unwrap();
        let change = |source, size| execute_in(&storage, Request::LogPageSize { source, size });
        change(Source::Core, 20).unwrap();
        change(Source::Client, 50).unwrap();
        assert!(change(Source::Client, 0).is_err());
        let view = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(view["settings"]["coreLogPageSize"], 20);
        assert_eq!(view["settings"]["clientLogPageSize"], 50);
        assert_eq!(view["settings"]["logRetentionDays"], 7);
    }

    /// 自定义顺序能跨重启保留，校验失败不覆盖旧值，恢复默认后不再固化内置网址。
    #[test]
    fn service_sites_are_saved_separately_from_profile_views() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let sites = |sites| execute_in(&storage, Request::ServiceSites { sites });
        let mut edited = service_check::defaults();
        edited.reverse();
        edited[0].name = "测试".into();
        edited[0].url = "https://example.com/custom".into();
        let saved = sites(Some(edited.clone())).unwrap();
        assert_eq!(sites(None).unwrap(), saved);
        assert_eq!(saved["sites"][0]["name"], "测试");
        assert!(
            !execute_in(&storage, Request::Load)
                .unwrap()
                .to_string()
                .contains("example.com/custom")
        );
        edited[0].url = "file:///example".into();
        assert!(sites(Some(edited)).is_err());
        assert_eq!(sites(None).unwrap(), saved);
        assert_eq!(sites(Some(vec![])).unwrap()["sites"], json!([]));
        sites(Some(service_check::defaults())).unwrap();
        assert!(storage.read_settings().unwrap().service_sites.is_none());
    }

    /// 检查旧配置的读写兼容性，单项变更不能重置桌面设置、更新渠道或其他偏好。
    #[test]
    fn global_changes_preserve_yaml_keys_and_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let original = b"dark: true\nsidebarCollapsed: true\nsystemProxy: true\n";
        fs::write(&storage.settings, original).unwrap();
        let view = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(view["settings"]["language"], "auto");
        assert_eq!(view["settings"]["updateChannel"], "stable");
        assert_eq!(fs::read(&storage.settings).unwrap(), original);

        let desktop = serde_json::from_value(json!({
            "closeToTray": true,
            "shortcuts": {"window": "Ctrl+F1"}
        }))
        .unwrap();
        let mut settings = storage.read_settings().unwrap();
        storage
            .set_setting(&mut settings, GlobalChange::Desktop(desktop))
            .unwrap();
        storage
            .set_setting(
                &mut settings,
                GlobalChange::UpdateSettings(Some(false), Some(updates::Channel::Preview)),
            )
            .unwrap();
        execute_in(
            &storage,
            Request::Language {
                language: Language::Zh,
            },
        )
        .unwrap();
        execute_in(
            &storage,
            Request::Preference {
                key: Preference::Dark,
                value: false,
                adopt: false,
            },
        )
        .unwrap();

        let bytes = fs::read(&storage.settings).unwrap();
        let yaml: Value = serde_yaml_ng::from_slice(&bytes).unwrap();
        assert_eq!(
            yaml,
            json!({
                "language": "zh",
                "desktop": {
                    "closeToTray": true,
                    "autostart": false,
                    "silentAutostart": false,
                    "shortcuts": {"window": "Ctrl+F1"}
                },
                "autoCheckUpdates": false,
                "updateChannel": "preview",
                "dark": false,
                "sidebarCollapsed": true,
                "connectionEnabled": false,
                "lastConnected": false,
                "systemProxy": true,
                "disconnectOnSwitch": false,
                "trafficRetentionDays": 30,
                "nodeQualityRetentionDays": 30,
                "connectionRetentionDays": 7,
                "logRetentionDays": 30,
                "activeProfile": null
            })
        );
        let mut settings = storage.read_settings().unwrap();
        assert_eq!(settings.auto_check_updates, Some(false));
        storage
            .set_setting(
                &mut settings,
                GlobalChange::UpdateSettings(Some(true), None),
            )
            .unwrap();
        let view = execute_in(&storage, Request::Load).unwrap();
        assert!(view["settings"].get("updateRepository").is_none());
        assert_eq!(view["settings"]["autoCheckUpdates"], true);
        assert_eq!(view["settings"]["updateChannel"], "preview");
        assert!(storage.read_settings().unwrap().notice_revision.is_none());
        storage
            .set_setting(&mut settings, GlobalChange::AcceptNotice)
            .unwrap();
        let accepted = storage.read_settings().unwrap();
        assert_eq!(accepted.notice_revision, Some(NOTICE_REVISION));
        assert_eq!(accepted.update_channel, updates::Channel::Preview);
    }

    /// 用临时文件模拟转发快照，不启动内核。仅记录当前订阅的已知状态，旧开关不参与恢复。
    #[test]
    fn remember_actual_connection_without_changing_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        fs::write(
            &storage.settings,
            "connectionEnabled: true\nsystemProxy: true\n",
        )
        .unwrap();
        let connected = json!({"ports":{"mixed-port":7890}});
        remember_connection(&storage, &connected).unwrap();
        let mut settings = storage.read_settings().unwrap();
        assert!(!settings.last_connected);
        settings.active_profile = Some(Uuid::new_v4());
        storage.save_settings(&settings).unwrap();
        remember_connection(&storage, &connected).unwrap();
        remember_connection(&storage, &Value::Null).unwrap();
        let saved = storage.read_settings().unwrap();
        assert!(saved.last_connected && saved.system_proxy);
        assert_eq!(saved.active_profile, settings.active_profile);
        remember_connection(&storage, &json!({"ports":null})).unwrap();
        let stopped = storage.read_settings().unwrap();
        assert!(!stopped.last_connected && stopped.connection_enabled);
    }

    /// 格式损坏时读写都必须报错，不能用默认配置替换已保存的值。
    #[test]
    fn invalid_global_settings_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let original = b"language: [\n";
        fs::write(&storage.settings, original).unwrap();
        assert!(execute_in(&storage, Request::Load).is_err());
        assert!(execute_in(&storage, Request::TrafficRetention { days: 7 }).is_err());
        assert_eq!(fs::read(&storage.settings).unwrap(), original);
    }

    /// 各页仅更新自己的天数，保留旧版流量设置。越界时不写入任何字段。
    #[test]
    fn history_retention_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            local: dir.path().to_owned(),
            settings: dir.path().join("settings.yml"),
        };
        replace(&storage.settings, b"dark: true\ntrafficRetentionDays: 12\n").unwrap();
        let view = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(view["settings"]["trafficRetentionDays"], 12);
        assert_eq!(view["settings"]["connectionRetentionDays"], 7);
        assert_eq!(view["settings"]["logRetentionDays"], 30);
        let change = |scope, days| execute_in(&storage, Request::HistoryRetention { scope, days });
        assert_eq!(quality_hours(&storage.settings).unwrap(), 720);
        change(HistoryScope::NodeQuality, 90).unwrap();
        assert!(change(HistoryScope::NodeQuality, 0).is_err());
        assert!(change(HistoryScope::NodeQuality, 366).is_err());
        change(HistoryScope::Connection, 1).unwrap();
        assert_eq!(history_hours(&storage.settings).unwrap(), (24, 720));
        assert_eq!(
            storage.read_settings().unwrap().traffic_retention_days.0,
            12
        );
        change(HistoryScope::Log, 365).unwrap();
        assert_eq!(history_hours(&storage.settings).unwrap(), (24, 365 * 24));
        execute_in(&storage, Request::TrafficRetention { days: 14 }).unwrap();
        let saved = fs::read(&storage.settings).unwrap();
        assert!(change(HistoryScope::Log, 366).is_err());
        assert!(change(HistoryScope::Connection, 0).is_err());
        assert_eq!(quality_hours(&storage.settings).unwrap(), 90 * 24);
        assert_eq!(saved, fs::read(&storage.settings).unwrap());
        assert_eq!(history_hours(&storage.settings).unwrap(), (24, 365 * 24));
        assert_eq!(
            storage.read_settings().unwrap().traffic_retention_days.0,
            14
        );
        assert!(storage.read_settings().unwrap().dark);
    }

    /// 旧设置没有保留天数字段时按 30 天展示。非法天数不覆盖已保存的值。
    #[test]
    fn traffic_retention_defaults_and_rejects_out_of_range() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.yml");
        replace(&settings, b"dark: true\n").unwrap();
        let storage = Storage {
            settings: settings.clone(),
            local: dir.path().join("data"),
        };
        let view = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(view["settings"]["trafficRetentionDays"], 30);
        assert_eq!(view["settings"]["dark"], true);
        execute_in(&storage, Request::TrafficRetention { days: 14 }).unwrap();
        assert_eq!(
            read::<Settings>(&settings)
                .unwrap()
                .traffic_retention_days
                .0,
            14
        );
        let rejected = execute_in(&storage, Request::TrafficRetention { days: 0 }).unwrap_err();
        assert_eq!(rejected, "流量保留天数需在 1 到 365 之间");
        assert_eq!(
            read::<Settings>(&settings)
                .unwrap()
                .traffic_retention_days
                .0,
            14
        );
        assert!(execute_in(&storage, Request::TrafficRetention { days: 366 }).is_err());
    }

    /// 新旧配置写入成功但控制器拒绝加载时，原文必须逐字节复位，也不能遗留新建增强文件。
    #[test]
    fn rejected_runtime_rolls_back_exact_files() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("source.yml");
        let patch = dir.path().join("override.yml");
        let original = b"# source\nmode: rule\n";
        replace(&raw, original).unwrap();
        let result = transaction(
            &[&raw, &patch],
            || {
                replace(&raw, b"mode: direct")?;
                replace(&patch, b"local: {}")
            },
            || Err("rejected".into()),
        );
        assert_eq!(result.unwrap_err(), "rejected");
        assert_eq!(fs::read(raw).unwrap(), original);
        assert!(!patch.exists());
    }

    /// 修改地址只替换链接，保留原始配置、增强、更新时间与计划，不在订阅快照中暴露链接。
    #[test]
    fn address_edit_is_scoped_and_preserves_profile() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request| execute_in(&storage, request);
        let import = |name: &str| {
            let snapshot = run(Request::ImportFile {
                name: name.into(),
                content: "proxies: [{name: node, type: ss}]\nmode: rule\n".into(),
            })
            .unwrap();
            Uuid::parse_str(snapshot["settings"]["activeProfile"].as_str().unwrap()).unwrap()
        };
        let file = import("Local");
        let other = import("B");
        let id = import("A");
        let old = "https://example.test/a";
        let existing = "https://example.test/b";
        let new = "https://new.example.test/subscribe?token=fake%2Fvalue&x=2";
        let index = storage.local.join("subscriptions.yml");
        let mut entries: Vec<Entry> = read(&index).unwrap();
        for (key, url) in [(id, old), (other, existing)] {
            let entry = entries.iter_mut().find(|e| e.id == key).unwrap();
            entry.protected_url = secret::transform(url.as_bytes(), true).unwrap();
            entry.server_minutes = Some(60);
            entry.custom_minutes = Some(90);
        }
        save(&index, &entries).unwrap();
        run(Request::Selection {
            id,
            change: SelectionChange::Field {
                key: "mtu".into(),
                value: json!(1400),
            },
        })
        .unwrap();
        let edit = |id: Uuid, original: &str, address: &str| {
            run(serde_json::from_value(json!({
                "action":"updateAddress", "id":id, "original":original, "address":address
            }))
            .unwrap())
        };
        let view = || {
            storage
                .view(
                    &storage.read_settings().unwrap(),
                    &read::<Vec<Entry>>(&index).unwrap(),
                )
                .unwrap()
        };
        let contents = || {
            [
                storage.profile(id),
                storage.selection(id),
                storage.settings.clone(),
            ]
            .map(|p| fs::read(p).unwrap())
        };
        let before = (view(), contents());
        let untouched = fs::read(&index).unwrap();
        assert!(edit(file, "", new).is_err());
        for invalid in [
            "",
            "http://",
            "ftp://example.test",
            "https://bad host",
            existing,
        ] {
            assert!(edit(id, old, invalid).is_err());
        }
        assert_eq!(fs::read(&index).unwrap(), untouched);
        assert_eq!(edit(id, old, &format!("  {new} ")).unwrap(), Value::Null);
        assert!(edit(id, old, old).is_err());
        assert_eq!(run(Request::ShareLink { id }).unwrap(), new);
        assert_eq!(run(Request::ShareLink { id: other }).unwrap(), existing);
        assert_eq!((view(), contents()), before);
        assert!(!view().to_string().contains("example.test"));
    }

    /// 名称、地址和周期可以分别提交。无效或过期的地址不会连带改掉名称，本地文件也不能写入更新项。
    #[test]
    fn profile_settings_change_only_submitted_fields() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request| execute_in(&storage, request);
        let import = |name: &str| {
            let snapshot = run(Request::ImportFile {
                name: name.into(),
                content: "proxies: [{name: node, type: ss}]\nmode: rule\n".into(),
            })
            .unwrap();
            Uuid::parse_str(snapshot["settings"]["activeProfile"].as_str().unwrap()).unwrap()
        };
        let file = import("Local");
        let id = import("A");
        let old = "https://example.test/a";
        let index = storage.local.join("subscriptions.yml");
        let mut entries: Vec<Entry> = read(&index).unwrap();
        let entry = entries.iter_mut().find(|e| e.id == id).unwrap();
        entry.protected_url = secret::transform(old.as_bytes(), true).unwrap();
        entry.server_minutes = Some(60);
        entry.custom_minutes = Some(90);
        save(&index, &entries).unwrap();
        let profile_bytes = fs::read(storage.profile(id)).unwrap();
        let edit = |value: Value| run(serde_json::from_value(value).unwrap());
        assert!(edit(json!({"action":"updateProfile","id":file,"name":"  "})).is_err());
        assert!(edit(json!({"action":"updateProfile","id":file,"minutes":15})).is_err());
        assert!(
            edit(json!({
                "action":"updateProfile","id":id,"name":"Alpha","original":"https://stale","address":"https://other.example.test/a"
            }))
            .is_err()
        );
        let unchanged = fs::read(&index).unwrap();
        assert_eq!(
            edit(json!({"action":"updateProfile","id":id,"name":"  Alpha  "})).unwrap(),
            Value::Null
        );
        assert_eq!(run(Request::ShareLink { id }).unwrap(), old);
        let named = read::<Vec<Entry>>(&index).unwrap();
        let named = named.iter().find(|e| e.id == id).unwrap();
        assert_eq!(named.name, "Alpha");
        assert_eq!(named.custom_minutes, Some(90));
        let renamed = "https://new.example.test/subscribe?token=fake";
        assert_eq!(
            edit(json!({
                "action":"updateProfile","id":id,"original":old,"address":format!("  {renamed} "),
                "minutes":null
            }))
            .unwrap(),
            Value::Null
        );
        assert_eq!(run(Request::ShareLink { id }).unwrap(), renamed);
        let updated = read::<Vec<Entry>>(&index).unwrap();
        let updated = updated.iter().find(|e| e.id == id).unwrap();
        assert_eq!(updated.name, "Alpha");
        assert_eq!(updated.custom_minutes, None);
        assert_eq!(fs::read(storage.profile(id)).unwrap(), profile_bytes);
        assert_ne!(fs::read(&index).unwrap(), unchanged);
        assert_eq!(
            edit(json!({"action":"updateProfile","id":file,"name":"本机配置"})).unwrap(),
            Value::Null
        );
        let rows = read::<Vec<Entry>>(&index).unwrap();
        assert_eq!(rows.iter().find(|e| e.id == file).unwrap().name, "本机配置");
        assert!(
            rows.iter()
                .find(|e| e.id == file)
                .unwrap()
                .protected_url
                .is_empty()
        );
    }

    /// 编辑和删除只作用于指定订阅。无效编辑、过期编辑与删除非当前项都不影响其他配置。
    #[test]
    fn yaml_edit_and_delete_are_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request| execute_in(&storage, request);
        let original = "proxies: [{name: node, type: ss}]\nmode: rule\n";
        let import = |name: &str| {
            let snapshot = run(Request::ImportFile {
                name: name.into(),
                content: original.into(),
            })
            .unwrap();
            Uuid::parse_str(snapshot["settings"]["activeProfile"].as_str().unwrap()).unwrap()
        };
        let a = import("A");
        let b = import("B");
        let c = import("C");
        assert!(run(Request::ShareLink { id: b }).is_err());
        let edit = |text: &str| {
            run(Request::SaveYaml {
                id: b,
                original: original.into(),
                content: text.into(),
            })
        };
        assert!(edit("proxies: [").is_err());
        assert_eq!(run(Request::ReadYaml { id: b }).unwrap(), original);
        let updated = original.replace("rule", "direct");
        let result = edit(&updated).unwrap();
        assert_eq!(result["profiles"][1]["settings"]["mode"], "直连");
        assert!(edit(original).is_err());
        assert_eq!(storage.yaml(b).unwrap(), updated);
        assert_eq!(storage.yaml(a).unwrap(), original);
        run(Request::Selection {
            id: b,
            change: SelectionChange::Field {
                key: "mtu".into(),
                value: json!(1400),
            },
        })
        .unwrap();
        let deleted = run(Request::Delete { id: b }).unwrap();
        assert_eq!(deleted["settings"]["activeProfile"], json!(c));
        assert!(!storage.profile(b).exists() && !storage.selection(b).exists());
        assert!(run(Request::Delete { id: b }).is_err());
        let next = run(Request::Delete { id: c }).unwrap();
        assert_eq!(next["settings"]["activeProfile"], json!(a));
        run(Request::Delete { id: a }).unwrap();
        let empty = run(Request::Load).unwrap();
        assert!(empty["settings"]["activeProfile"].is_null());
        assert_eq!(empty["profiles"], json!([]));
    }

    /// 两份订阅来回切换并重载，验证全局开关、局部增强、原文及恢复跟随相互独立。
    #[test]
    fn local_settings_survive_switch_refresh_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        // 升级已有的 settings.yml 时不能丢失原有偏好，也不能默认打开新开关。
        fs::write(&storage.settings, "dark: true\nsidebarCollapsed: false\n").unwrap();
        let run = |req| execute_in(&storage, req).unwrap();
        let import = |name: &str| {
            let view = run(Request::ImportFile {
                content: format!(
                    "proxies: [{{name: {name}, type: ss}}]\nproxy-groups: [{{name: main, type: select, proxies: [{name}]}}]\nmode: rule\n"
                ),
                name: name.into(),
            });
            Uuid::parse_str(view["settings"]["activeProfile"].as_str().unwrap()).unwrap()
        };
        let first = import("Node-A");
        let before = run(Request::Load);
        assert_eq!(before["settings"]["language"], "auto");
        run(serde_json::from_value(json!({"action":"language","language":"en"})).unwrap());
        assert_eq!(run(Request::Load)["settings"]["language"], "en");
        assert_eq!(before["settings"]["systemProxy"], false);
        assert_eq!(before["settings"]["connectionEnabled"], false);
        assert!(!storage.selection(first).exists());
        assert_eq!(before["settings"]["disconnectOnSwitch"], false);
        for key in [
            "systemProxy",
            "connectionEnabled",
            "sidebarCollapsed",
            "disconnectOnSwitch",
        ] {
            run(
                serde_json::from_value(json!({"action":"preference","key":key,"value":true}))
                    .unwrap(),
            );
        }
        for change in [
            SelectionChange::Node {
                group: "main".into(),
                name: "Node-A".into(),
            },
            SelectionChange::Field {
                key: "mode".into(),
                value: json!("全局"),
            },
            SelectionChange::Field {
                key: "tun".into(),
                value: json!(false),
            },
        ] {
            run(Request::Selection { id: first, change });
        }
        let second = import("Node-B");
        let other = run(Request::Load);
        assert_eq!(other["settings"]["activeProfile"], json!(second));
        assert!(other["profiles"][0]["selection"].is_null());
        assert_eq!(other["profiles"][0]["settings"]["mode"], "规则");
        assert_eq!(other["settings"]["systemProxy"], true);
        assert_eq!(other["settings"]["dark"], true);
        assert_eq!(other["settings"]["sidebarCollapsed"], true);
        assert_eq!(other["settings"]["connectionEnabled"], true);
        assert_eq!(other["settings"]["disconnectOnSwitch"], true);
        run(Request::Activate { id: first });
        // 以新订阅原文替换旧文件，读取时本地项仍按 UUID 与原文关联。
        let new_raw = "proxies: [{name: Node-A, type: ss}]\nproxy-groups: [{name: main, type: select, proxies: [Node-A]}]\nmode: direct\ntun: {enable: true}\n";
        replace(&storage.profile(first), new_raw.as_bytes()).unwrap();
        let view = run(Request::Load);
        assert_eq!(view["settings"]["activeProfile"], json!(first));
        assert_eq!(view["profiles"][1]["settings"]["mode"], "直连");
        assert_eq!(view["profiles"][1]["selection"]["local"]["mode"], "全局");
        assert_eq!(view["profiles"][1]["selection"]["local"]["tun"], false);
        let partial = run(Request::Selection {
            id: first,
            change: SelectionChange::Follow {
                key: Some("mode".into()),
            },
        });
        assert_eq!(partial["local"], json!({"tun":false}));
        assert_eq!(partial["choices"]["main"], "Node-A");
        run(Request::Selection {
            id: first,
            change: SelectionChange::Follow { key: None },
        });
        let restored = run(Request::Load);
        assert_eq!(restored["profiles"][1]["selection"]["local"], json!({}));
        assert_eq!(
            restored["profiles"][1]["selection"]["choices"]["main"],
            "Node-A"
        );
        assert_eq!(fs::read_to_string(storage.profile(first)).unwrap(), new_raw);
        assert!(!storage.selection(second).exists());
    }

    /// 模拟界面保存后再次加载，确保过期草稿无法覆写新设置，凭据只在当前编辑器中返回。
    #[test]
    fn scoped_edits_reject_stale_requests_and_hide_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request: Value| execute_in(&storage, serde_json::from_value(request).unwrap());
        let content = "mixed-port: 18800\nproxies: [{name: node, type: ss, password: cloud-secret}]\nmode: rule\n";
        let snapshot =
            run(json!({"action":"importFile","name":"Example","content":content})).unwrap();
        let id = snapshot["profiles"][0]["id"].as_str().unwrap();
        let mut request = json!({"action":"enhancement","area":"settings","id":id});
        let initial = run(request.clone()).unwrap();
        request["revision"] = initial["view"]["revision"].clone();
        request["change"] =
            json!({"kind":"set","key":"authentication","value":["tester:local-secret"]});
        let saved = run(request.clone()).unwrap();
        assert_eq!(
            saved["view"]["effective"]["authentication"],
            json!(["tester:local-secret"])
        );
        assert!(!saved["profile"].to_string().contains("secret"));
        request["change"] = json!({"kind":"restore","key":"authentication"});
        assert!(run(request.clone()).is_err());
        let reloaded = run(json!({"action":"load"})).unwrap();
        assert!(!reloaded.to_string().contains("secret"));
        assert_eq!(reloaded["profiles"][0]["hasAdvanced"], true);
        request["revision"] = saved["view"]["revision"].clone();
        let reset = run(request).unwrap();
        assert_eq!(reset["view"]["overridden"], json!([]));
        assert_eq!(storage.yaml(Uuid::parse_str(id).unwrap()).unwrap(), content);
    }

    /// 标记缺失时保持安装版行为，标记中的任意内容不能把配置重定向到其他位置。
    #[cfg(windows)]
    #[test]
    fn portable_storage_uses_executable_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("clash-bee.exe");
        assert!(portable_data(&exe).is_none());
        fs::write(dir.path().join("ClashBee.portable"), "../elsewhere").unwrap();
        assert_eq!(portable_data(&exe), Some(dir.path().join("data")));
        assert!(!dir.path().join("data").exists());
    }

    /// 分流摘要、单项明细和原集合编辑器共用版本。翻页和删除后仍按稳定 ID 写入。
    #[test]
    fn rule_workspace_shares_revisions_and_restricts_detail_reads() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request: Value| execute_in(&storage, serde_json::from_value(request).unwrap());
        let content = "mixed-port: 18800\nproxies: [{name: node, type: direct}]\nrules: ['DOMAIN,a.test,node', 'MATCH,DIRECT']\nsub-rules: {work: ['DOMAIN,inner.test,DIRECT']}\n";
        let snapshot =
            run(json!({"action":"importFile","name":"Rules","content":content})).unwrap();
        let id = &snapshot["profiles"][0]["id"];
        let load = json!({"action":"enhancement","area":"ruleIndex","id":id});
        let first = run(load.clone()).unwrap();
        let original = &first["view"];
        assert!(!first.to_string().contains("inner.test"));
        let mut detail = load.clone();
        detail["detail"] = json!(["sub-rules", original["sub-rules"][0]["id"]]);
        let expanded = run(detail.clone()).unwrap();
        assert_eq!(expanded["view"]["revision"], original["revision"]);
        assert_eq!(
            expanded["view"]["item"]["value"]["rules"][0],
            "DOMAIN,inner.test,DIRECT"
        );
        let mut edit = load.clone();
        edit["revision"] = original["revision"].clone();
        edit["change"] = json!({"section":"proxies","kind":"reset"});
        assert!(run(edit.clone()).is_err());
        edit["change"] = json!({"section":"rules","kind":"delete","id":original["rules"][0]["id"]});
        let saved = run(edit.clone()).unwrap();
        assert_eq!(saved["view"]["rules"][0]["source"], "deleted");
        assert_eq!(saved["profile"]["rules"][0]["type"], "MATCH");
        assert_eq!(saved["view"], run(load).unwrap()["view"]);
        assert_ne!(
            original["revision"],
            run(detail).unwrap()["view"]["revision"]
        );
        edit["area"] = json!("collections");
        assert!(run(edit).is_err());
    }

    /// 应用面板与主规则共享持久化和版本保护，界面不接收节点密码或其他订阅规则。
    #[test]
    fn app_routes_round_trip_without_leaking_or_rewriting_profile() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let run = |request: Value| execute_in(&storage, serde_json::from_value(request).unwrap());
        let content = "mixed-port: 18800\nproxies: [{name: node, type: ss, password: cloud-secret}]\nmode: rule\nrules: ['DOMAIN,private.test,DIRECT', 'PROCESS-NAME,wx.exe,node', 'MATCH,DIRECT']\n";
        let snapshot =
            run(json!({"action":"importFile","name":"Example","content":content})).unwrap();
        let id = snapshot["profiles"][0]["id"].as_str().unwrap();
        let load = json!({"action":"enhancement","area":"appRoutes","id":id});
        let initial = run(load.clone()).unwrap();
        assert_eq!(initial["view"]["rules"][0]["position"], 2);
        assert!(!initial.to_string().contains("cloud-secret"));
        assert!(!initial.to_string().contains("private.test"));
        let mut request = load.clone();
        request["revision"] = initial["view"]["revision"].clone();
        request["change"] = json!({"kind":"routeApp","section":"rules","appId":"brand:wecom",
            "route":{"policy":"DIRECT","targets":[r"C:\Program Files\Work\wx.exe","web.exe"]}});
        let saved = run(request.clone()).unwrap();
        assert_eq!(saved["view"]["rules"][0]["owner"], "brand:wecom");
        let projected = &saved["profile"]["rules"];
        assert_eq!(projected[0]["local"], true);
        assert_eq!(projected[1]["local"], true);
        assert!(projected[2].get("local").is_none());
        assert_eq!(saved["view"]["rules"][2]["policy"], "node");
        // 测试使用叠加后的顺序。只给目标时不把应用规则当成必填条件。
        let process = run(json!({"action":"simulateRule","id":id,"process":"web.exe"})).unwrap();
        assert_eq!(process["position"], 2);
        assert_eq!(process["local"], true);
        let host = run(json!({"action":"simulateRule","id":id,"target":"private.test"})).unwrap();
        assert_eq!(host["position"], 3);
        assert_eq!(host["local"], false);
        assert!(!host.to_string().contains("cloud-secret"));
        let report = run(json!({"action":"ruleConflicts","id":id})).unwrap();
        assert_eq!(report["total"], 5);
        assert_eq!(report["issues"], json!([]));
        let stats = run(json!({"action":"ruleStats","id":id})).unwrap();
        // 规则命中沿用连接历史窗口，与节点质量和流量统计的保留时间无关。
        assert_eq!(stats["days"], 7);
        assert_eq!(stats["rows"][0], json!([0, 0]));
        assert_eq!(run(load.clone()).unwrap()["view"], saved["view"]);
        let editor = run(json!({"action":"enhancement","area":"collections","id":id})).unwrap();
        assert_eq!(
            editor["view"]["rules"][0]["value"],
            r"PROCESS-PATH,C:\Program Files\Work\wx.exe,DIRECT"
        );
        assert_eq!(editor["view"]["revision"], saved["view"]["revision"]);
        request["change"]["route"] = Value::Null;
        assert!(run(request.clone()).is_err());
        request["revision"] = saved["view"]["revision"].clone();
        assert_eq!(run(request).unwrap()["view"], initial["view"]);
        assert_eq!(storage.yaml(Uuid::parse_str(id).unwrap()).unwrap(), content);
    }

    /// 同名节点跨订阅隔离，替换原文后保留本地展示信息，超长输入不覆盖已保存内容。
    #[test]
    fn node_notes_are_local_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let raw = "proxies: [{name: node, type: ss}]";
        let import = || {
            let view = execute_in(
                &storage,
                Request::ImportFile {
                    name: "test".into(),
                    content: raw.into(),
                },
            )
            .unwrap();
            Uuid::parse_str(view["profiles"][0]["id"].as_str().unwrap()).unwrap()
        };
        let id = import();
        let edit = |alias: &str, note: &str| {
            let change = serde_json::from_value(json!({
                "kind":"nodeNote", "name":"node", "value":{"alias":alias,"note":note}
            }))
            .unwrap();
            execute_in(&storage, Request::Selection { id, change })
        };
        let limit = "中🐝".repeat(10);
        let saved = edit(" 主力 ", &limit).unwrap();
        assert_eq!(saved["nodeNotes"]["node"]["alias"], "主力");
        assert_eq!(saved["choices"], json!({}));
        assert_eq!(
            edit("其他", &format!("{limit}字")).unwrap_err(),
            "节点备注最多 20 个字"
        );
        assert_eq!(storage.yaml(id).unwrap(), raw);
        let other = import();
        assert_ne!(id, other);
        assert!(!storage.selection(other).exists());
        storage
            .write_raw(id, raw.replace("ss", "trojan").as_bytes())
            .unwrap();
        let view = execute_in(&storage, Request::Load).unwrap();
        assert!(view["profiles"][0]["selection"].is_null());
        assert_eq!(view["profiles"][1]["selection"], saved);
        assert_eq!(
            edit("", "备注").unwrap()["nodeNotes"]["node"]["note"],
            "备注"
        );
        assert_eq!(
            edit("别名", "").unwrap()["nodeNotes"]["node"]["alias"],
            "别名"
        );
        assert_eq!(edit(" ", "").unwrap()["nodeNotes"], json!({}));
        assert!(
            storage
                .overrides::<Value>(id)
                .unwrap()
                .get("nodeNotes")
                .is_none()
        );
    }

    /// 在隔离目录验证导入、还原、字段隔离和无效文件保护。
    #[test]
    fn file_import_keeps_original_and_survives_reload() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let content = "proxies: [{name: node, type: ss, password: secret}]\nmode: rule\n";
        let result = execute_in(
            &storage,
            Request::ImportFile {
                name: "文件".into(),
                content: content.into(),
            },
        )
        .unwrap();
        assert_eq!(result["profiles"][0]["source"], "file");
        assert!(!result.to_string().contains("secret"));
        let id = Uuid::parse_str(result["profiles"][0]["id"].as_str().unwrap()).unwrap();
        for change in [
            SelectionChange::Node {
                group: "group".into(),
                name: "node".into(),
            },
            SelectionChange::Sort {
                group: "group".into(),
                order: "delay".into(),
            },
            SelectionChange::Favorite {
                name: "node".into(),
                value: true,
            },
            SelectionChange::HomeGroups {
                names: vec!["group".into()],
            },
            SelectionChange::Field {
                key: "ipv6".into(),
                value: json!(false),
            },
        ] {
            execute_in(&storage, Request::Selection { id, change }).unwrap();
        }
        for key in [Preference::Dark, Preference::SidebarCollapsed] {
            execute_in(
                &storage,
                Request::Preference {
                    key,
                    value: true,
                    adopt: false,
                },
            )
            .unwrap();
        }
        assert!(
            execute_in(
                &storage,
                Request::ImportFile {
                    name: "错误".into(),
                    content: "bad".into()
                }
            )
            .is_err()
        );
        let again = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(again["settings"]["dark"], true);
        assert_eq!(again["profiles"][0]["selection"]["sorts"]["group"], "delay");
        assert_eq!(
            again["profiles"][0]["selection"]["homeGroups"],
            json!(["group"])
        );
        assert_eq!(
            again["profiles"][0]["selection"]["favorites"],
            json!(["node"])
        );
        let change =
            serde_json::from_value(json!({"kind":"favorite","name":"node","value":false})).unwrap();
        let cleared = execute_in(&storage, Request::Selection { id, change }).unwrap();
        assert_eq!(cleared["favorites"], json!([]));
        assert_eq!(cleared["homeGroups"], json!(["group"]));
        let change = serde_json::from_value(json!({"kind":"homeGroups","names":[]})).unwrap();
        execute_in(&storage, Request::Selection { id, change }).unwrap();
        let reloaded = execute_in(&storage, Request::Load).unwrap();
        assert_eq!(
            reloaded["profiles"][0]["selection"]["homeGroups"],
            json!([])
        );
        assert_eq!(
            reloaded["profiles"][0]["selection"]["choices"]["group"],
            "node"
        );
        assert_eq!(cleared["choices"]["group"], "node");
        assert!(
            storage
                .overrides::<Value>(id)
                .unwrap()
                .get("favorites")
                .is_none()
        );
        assert_eq!(again["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(again["profiles"][0]["selection"]["local"]["ipv6"], false);
        assert_eq!(storage.yaml(id).unwrap(), content);
    }
}
