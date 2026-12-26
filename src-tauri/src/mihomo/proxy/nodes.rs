//! 运行中的转发内核独占实际节点、动态集合及策略组。按需投影，不把控制器、订阅或代理凭据传给界面。
use super::{Engine, Result, STATE, api, check};
#[cfg(windows)]
use super::{Plan, Request, Runtime};
use crate::config::delay::Options;
use crate::mihomo::traffic::quality::{Batch, Destination};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    io::Read,
    time::Duration,
};
use uuid::Uuid;

const CHANGED: &str = "内核实例已切换，请重试";
const INVALID: &str = "请选择有效的节点";
const STALE: &str = "节点已变更，请重新选择";
const MEMBERS: &str = "代理组成员已变更，请重新选择";
const READ: &str = "无法读取代理组";
const FAILED: &str = "内核测速请求未完成";

/// 只反序列化展示和测速所需的字段。忽略地址、密钥、测速 URL 和历史明细中的其他属性。
#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    all: Option<Vec<String>>,
    now: Option<String>,
    alive: Option<bool>,
    history: Option<Vec<Sample>>,
    #[serde(rename = "provider-name")]
    provider: Option<String>,
}

#[derive(Deserialize)]
struct Sample {
    delay: u64,
    /// 内核探测的完成时间，仅用于比较最近一次探测和手动测速。
    time: Option<String>,
}

#[derive(Deserialize)]
struct Proxies {
    proxies: BTreeMap<String, Entry>,
}

/// 只读取实际的节点集合。Mihomo 按策略组自动生成的 Compatible 镜像不得再计一遍。
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Provider {
    vehicle_type: String,
    updated_at: Option<String>,
    proxies: Option<Vec<Entry>>,
}

#[derive(Deserialize, Default)]
struct Providers {
    providers: BTreeMap<String, Provider>,
}

/// 前端节点的 id 与现有选择和排序约定一致。静态节点同名时只显示一次。
#[derive(Clone, Serialize)]
struct Node {
    id: String,
    name: String,
    protocol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alive: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delay: Option<u64>,
    /// 保留失败探测的时间，避免上一次手测成功掩盖新的失败。
    #[serde(skip_serializing_if = "Option::is_none")]
    tested: Option<i64>,
}

/// 包括内核自己的 GLOBAL，原样保留可选成员顺序和当前实际选择。
#[derive(Serialize)]
struct Group {
    #[serde(rename = "type")]
    kind: String,
    all: Vec<String>,
    now: Option<String>,
    /// 多个来源共用同一节点名时，单独返回本组选中来源的记录。
    #[serde(skip_serializing_if = "Option::is_none")]
    probe: Option<Node>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    name: String,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
}

/// 同名节点在不同组里可能属于不同集合。索引只供原生侧选择单节点测试端点。
#[derive(Default)]
struct Sources {
    direct: bool,
    providers: Vec<String>,
}

#[derive(Serialize, Default)]
struct Catalog {
    nodes: Vec<Node>,
    groups: BTreeMap<String, Group>,
    providers: Vec<Summary>,
    /// 展示时同名节点只保留第一项，缓存还需区分其他组实际使用的集合。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    additional: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    sources: HashMap<String, Sources>,
}

/// 内置策略和嵌套组可以被选中，但不能冒充可单独测速的叶子节点。
fn leaf(name: &str, item: &Entry) -> bool {
    !name.is_empty()
        && item.all.is_none()
        && !matches!(
            name,
            "GLOBAL" | "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "PASS-RULE" | "COMPATIBLE"
        )
        && !matches!(
            item.kind.as_str(),
            "Selector" | "URLTest" | "Fallback" | "LoadBalance" | "Relay"
        )
}

/// 控制器给出的是显示类型名，前端沿用订阅 YAML 的组类型标识。
fn group_kind(kind: &str) -> String {
    match kind {
        "Selector" => "select",
        "URLTest" => "url-test",
        "Fallback" => "fallback",
        "LoadBalance" => "load-balance",
        "Relay" => "relay",
        other => other,
    }
    .into()
}

impl Catalog {
    /// 首个来源进入节点列表，返回同名的其他来源供组卡片消歧，同时保留全部测速入口。
    fn add(
        &mut self,
        name: &str,
        item: &Entry,
        protocol: &str,
        provider: Option<&str>,
    ) -> Option<Node> {
        if !leaf(name, item) {
            return None;
        }
        let sources = self.sources.entry(name.to_owned()).or_default();
        let seen = sources.direct || !sources.providers.is_empty();
        if let Some(provider) = provider {
            if !sources.providers.iter().any(|p| p == provider) {
                sources.providers.push(provider.to_owned());
                if seen {
                    self.additional
                        .entry(name.to_owned())
                        .or_default()
                        .push(provider.to_owned());
                }
            }
        } else {
            sources.direct = true;
        }
        let last = item.history.as_ref().and_then(|list| list.last());
        let tested = last
            .and_then(|sample| sample.time.as_deref())
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.timestamp_millis());
        let delay = last
            .map(|r| r.delay)
            .filter(|ms| *ms > 0 && item.alive != Some(false));
        let node = Node {
            id: name.to_owned(),
            name: name.to_owned(),
            protocol: protocol.to_owned(),
            provider: provider.map(str::to_owned),
            alive: item.alive,
            delay,
            tested,
        };
        if seen {
            return Some(node);
        }
        self.nodes.push(node);
        None
    }

    /// 顺序沿用订阅中声明的节点、集合和集合内的实际顺序，每次从当前内核重建，刷新后不残留旧节点。
    fn build(data: &Value, proxies: Proxies, providers: Providers) -> Self {
        let mut catalog = Self::default();
        for entry in data["proxies"].as_array().into_iter().flatten() {
            if let Some(name) = entry["name"].as_str()
                && let Some(live) = proxies.proxies.get(name)
            {
                catalog.add(
                    name,
                    live,
                    entry["type"].as_str().unwrap_or(&live.kind),
                    None,
                );
            }
        }
        for (name, item) in proxies.proxies {
            if let Some(all) = item.all {
                catalog.groups.insert(
                    name,
                    Group {
                        kind: group_kind(&item.kind),
                        all,
                        now: item.now.filter(|s| !s.is_empty()),
                        probe: None,
                    },
                );
            } else if !catalog.sources.contains_key(&name)
                && item.provider.as_deref().is_none_or(str::is_empty)
            {
                // 部分运行时节点直接由内核提供，没有静态声明。
                catalog.add(&name, &item, &item.kind, None);
            }
        }
        let mut duplicates = Vec::new();
        for (name, _) in data["proxy-providers"].as_object().into_iter().flatten() {
            let provider = providers
                .providers
                .get(name)
                .filter(|p| !p.vehicle_type.eq_ignore_ascii_case("compatible"));
            let nodes = provider
                .and_then(|p| p.proxies.as_deref())
                .unwrap_or_default();
            let mut count = 0;
            for item in nodes.iter().filter(|n| leaf(&n.name, n)) {
                if let Some(node) = catalog.add(&item.name, item, &item.kind, Some(name)) {
                    duplicates.push(node);
                }
                count += 1;
            }
            catalog.providers.push(Summary {
                name: name.clone(),
                count,
                updated_at: provider
                    .and_then(|p| p.updated_at.clone())
                    .filter(|s| !s.is_empty()),
            });
        }
        // 仅同名项需要按组消歧，复用手测的来源选择规则，不向列表添加重复节点。
        if !duplicates.is_empty() {
            let probes: HashMap<_, _> = catalog
                .nodes
                .iter()
                .chain(&duplicates)
                .map(|node| ((node.name.as_str(), node.provider.as_deref()), node))
                .collect();
            for spec in data["proxy-groups"].as_array().into_iter().flatten() {
                let Some(group) = spec["name"]
                    .as_str()
                    .and_then(|key| catalog.groups.get_mut(key))
                else {
                    continue;
                };
                let Some(name) = group
                    .now
                    .as_deref()
                    .filter(|n| catalog.additional.contains_key(*n))
                else {
                    continue;
                };
                if let Ok(provider) = catalog.sources[name].preferred(spec, name) {
                    group.probe = probes.get(&(name, provider)).copied().cloned();
                }
            }
        }
        catalog
    }

    /// 仅投影字段参与版本计算。哈希相同就不再经管道或桌面 IPC 发送完整列表。
    fn response(&self, id: Uuid, known: Option<&str>) -> Result<Value> {
        let bytes = serde_json::to_vec(self).map_err(|_| READ)?;
        let mut revision = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            let _ = write!(revision, "{byte:02x}");
        }
        let mut result = if Some(revision.as_str()) == known {
            json!({})
        } else {
            serde_json::to_value(self).map_err(|_| READ)?
        };
        result["id"] = json!(id);
        result["online"] = json!(true);
        result["revision"] = json!(revision);
        Ok(result)
    }

    /// 依据真实的 all 递归展开组，遇到循环只遍历一次，优先使用最近一层的直接成员。
    fn members<'a>(&'a self, root: &'a str) -> Result<HashMap<&'a str, &'a str>> {
        let mut result = HashMap::new();
        let mut visited = HashSet::new();
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(group) = queue.pop_front() {
            if !visited.insert(group) {
                continue;
            }
            let entry = self.groups.get(group).ok_or(MEMBERS)?;
            for target in &entry.all {
                if self.groups.contains_key(target) {
                    queue.push_back(target.as_str());
                } else if self.sources.contains_key(target) {
                    result.entry(target.as_str()).or_insert(group);
                }
            }
        }
        Ok(result)
    }

    /// 先校验整批成员，再构建测速任务，不能部分执行一次已经过期的选择。
    fn jobs(
        &self,
        data: &Value,
        names: &[String],
        group: Option<&str>,
        options: &Options,
    ) -> Result<Vec<api::Call>> {
        validate(names)?;
        // 虚拟全局列表还展示未被 GLOBAL 纳入的提供者节点，允许测试但不替内核改写成员。
        let virtual_global = group == Some("\0global");
        let group = if virtual_global {
            Some("GLOBAL")
        } else {
            group
        };
        let reachable = group
            .filter(|_| !virtual_global)
            .map(|s| self.members(s))
            .transpose()?;
        let specs: HashMap<_, _> = data["proxy-groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((entry["name"].as_str()?, entry)))
            .collect();
        let mut jobs = Vec::with_capacity(names.len());
        for name in names {
            let owners = self.sources.get(name).ok_or(STALE)?;
            let owner = match &reachable {
                Some(members) => Some(*members.get(name.as_str()).ok_or(MEMBERS)?),
                None => None,
            };
            let spec = owner
                .and_then(|s| specs.get(s).copied())
                .unwrap_or(&Value::Null);
            let provider = owners.preferred(spec, name)?;
            let target = options.resolve(data, group, provider)?;
            let mut args = json!({"name":name,"url":target.url,"timeout":target.timeout});
            let op = if let Some(provider) = provider {
                args["provider"] = json!(provider);
                "providerDelay"
            } else {
                "proxyDelay"
            };
            jobs.push(api::Call {
                op: op.into(),
                args,
            });
        }
        Ok(jobs)
    }
}

impl Sources {
    /// 同名时先看该组是否显式引用静态项，再按 use 顺序匹配集合，不能用其他集合的同名结果替代。
    fn preferred(&self, spec: &Value, name: &str) -> Result<Option<&str>> {
        if self.direct
            && spec["proxies"]
                .as_array()
                .is_some_and(|members| members.iter().any(|v| v == name))
        {
            return Ok(None);
        }
        for item in spec["use"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(provider) = self.providers.iter().find(|p| p.as_str() == item) {
                return Ok(Some(provider));
            }
        }
        // provider 更新和组成员重算不是同一个时刻。声明来源里已不存在该节点时，不可退到无关的同名项。
        let declared = spec["use"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
        let allow_static = spec["include-all"] == true || spec["include-all-proxies"] == true;
        let allow_dynamic = spec["include-all"] == true || spec["include-all-providers"] == true;
        if self.direct && (allow_static || !declared && !allow_dynamic) {
            return Ok(None);
        }
        if declared && !allow_dynamic {
            return Err(MEMBERS.into());
        }
        self.providers
            .first()
            .map(|name| Some(name.as_str()))
            .ok_or_else(|| MEMBERS.into())
    }
}

/// 根据现有成员快照建立手测索引。不访问控制器，也不让测速 URL、节点凭据进入页面或数据库。
pub(crate) fn delay_scopes(
    data: &Value,
    options: &Options,
    groups: BTreeMap<String, Vec<String>>,
    providers: Vec<(String, Option<String>, Vec<String>)>,
) -> HashMap<String, HashMap<String, Uuid>> {
    let mut catalog = Catalog::default();
    let mut identities = HashMap::new();
    for node in data["proxies"].as_array().into_iter().flatten() {
        if let Some(name) = node["name"].as_str() {
            catalog.sources.entry(name.to_owned()).or_default().direct = true;
            identities.insert(name, Sha256::digest(node.to_string()));
        }
    }
    // 集合更新后可能复用节点名，版本与集合定义均参与标识。
    let mut versions = HashMap::new();
    for (provider, version, names) in providers {
        let spec = &data["proxy-providers"][&provider];
        if spec.is_null() {
            continue;
        }
        versions.insert(
            provider.clone(),
            Sha256::digest(json!([provider, version, spec]).to_string()),
        );
        for name in names {
            catalog
                .sources
                .entry(name)
                .or_default()
                .providers
                .push(provider.clone());
        }
    }
    for (name, all) in groups {
        catalog.groups.insert(
            name,
            Group {
                kind: String::new(),
                all,
                now: None,
                probe: None,
            },
        );
    }
    let specs: HashMap<_, _> = data["proxy-groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["name"].as_str()?, s)))
        .collect();
    let mut scopes = HashMap::new();
    for group in catalog.groups.keys() {
        let real = match group.as_str() {
            "\0global" => Some("GLOBAL"),
            "" => None,
            name => Some(name),
        };
        let mut keys = HashMap::new();
        let mut targets = HashMap::new();
        // 与单节点测速共用嵌套组展开顺序和同名来源解析，目标仍由发起测速的外层组决定。
        for (name, owner) in catalog.members(group).unwrap_or_default() {
            let spec = if group == "\0global" {
                &Value::Null
            } else {
                specs.get(owner).copied().unwrap_or(&Value::Null)
            };
            let source = &catalog.sources[name];
            // 大型静态订阅无同名集合需要消歧，避免为每个节点反复扫描整组列表。
            let provider = if source.direct && source.providers.is_empty() {
                None
            } else {
                let Ok(provider) = source.preferred(spec, name) else {
                    continue;
                };
                provider
            };
            let identity = match provider {
                Some(p) => &versions[p],
                None => &identities[name],
            };
            let Some(target) = targets
                .entry(provider)
                .or_insert_with(|| options.resolve(data, real, provider).ok())
            else {
                continue;
            };
            // 固定长度摘要只用于匹配，不落盘节点名或完整目标。分组名与测速批量不影响结果。
            let hash = Sha256::new()
                .chain_update(identity)
                .chain_update(name)
                .chain_update(target.timeout.to_be_bytes())
                .chain_update(&target.url)
                .finalize();
            let mut key = [0; 16];
            key.copy_from_slice(&hash[..16]);
            keys.insert(name.to_owned(), Uuid::from_bytes(key));
        }
        scopes.insert(group.clone(), keys);
    }
    scopes
}

/// 校验在普通进程和服务端分别执行。拒绝空名、重复名和过大批次，单节点的结果按输入位置回填。
fn validate(names: &[String]) -> Result<()> {
    if names.len() > 128 {
        return Err("请一次选择不超过 128 个节点".into());
    }
    let mut keys = HashSet::new();
    if names.is_empty()
        || names
            .iter()
            .any(|name| name.trim().is_empty() || !keys.insert(name))
    {
        return Err(INVALID.into());
    }
    Ok(())
}

/// 只有当前内核所属进程持有实际访问参数。Windows 服务不把其中任何一项返回给管道客户端。
struct Controller<'a> {
    client: &'a Client,
    base: &'a str,
    secret: &'a str,
}

impl Controller<'_> {
    /// 所有查询只访问自有回环控制器。类型化读取直接略过敏感字段和无关历史信息。
    fn get<T: DeserializeOwned>(&self, path: &'static str) -> Result<T> {
        let response = self
            .client
            .get(format!("{}/{path}", self.base))
            .bearer_auth(self.secret)
            .timeout(Duration::from_secs(3))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| READ)?;
        let mut bytes = Vec::new();
        response
            .take(32 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|_| READ)?;
        serde_json::from_slice(&bytes).map_err(|_| READ.into())
    }

    /// 未使用集合的订阅只发一次请求，不读取兼容镜像。请求失败则由调用方决定如何提示。
    fn catalog(&self, data: &Value) -> Result<Catalog> {
        let proxies = self.get("proxies")?;
        let providers = if data["proxy-providers"]
            .as_object()
            .is_some_and(|p| !p.is_empty())
        {
            self.get("providers/proxies")?
        } else {
            Providers::default()
        };
        Ok(Catalog::build(data, proxies, providers))
    }

    /// 仅复用单节点接口。api::request 编码名称与 URL 查询参数，不重载配置或清除策略组的固定选择。
    fn probe(&self, call: &api::Call) -> Result<Option<u64>> {
        match api::request(self.client, self.base, self.secret, call) {
            Ok(reply) => Ok(reply["delay"].as_u64().filter(|v| *v > 0)),
            Err(e) if e == "未找到指定的内核资源" => Err(STALE.into()),
            Err(e) if e == "内核接口参数无效" => Err(e),
            Err(e) if e == "内核接口暂时不可用" => Err(FAILED.into()),
            // 目标不可达和超时属于单节点失败，不能使其他成功结果丢失。
            Err(_) => Ok(None),
        }
    }

    /// 同一批独立测量，不在等待结果时持有全局管理锁。结果依提交顺序收取，而非完成时间。
    fn measure(
        &self,
        data: &Value,
        names: &[String],
        group: Option<&str>,
        options: &Options,
    ) -> Result<Batch> {
        validate(names)?;
        let catalog = self.catalog(data)?;
        let jobs = catalog.jobs(data, names, group, options)?;
        let mut values = Vec::with_capacity(names.len());
        std::thread::scope(|scope| -> Result<()> {
            let mut workers = Vec::with_capacity(jobs.len());
            for job in &jobs {
                let worker = std::thread::Builder::new()
                    .name("bee-node-delay".into())
                    .spawn_scoped(scope, move || self.probe(job))
                    .map_err(|_| FAILED)?;
                workers.push(worker);
            }
            for worker in workers {
                values.push(worker.join().map_err(|_| FAILED)??);
            }
            Ok(())
        })?;
        // 集合更新可能复用同名节点。若测试期间集合版本或成员归属有变，拒绝把旧延迟写到新节点。
        if jobs.iter().any(|job| job.op == "providerDelay") {
            let providers = self.get("providers/proxies")?;
            catalog.verify_sources(&providers, &jobs)?;
        }
        // 从实际发出的任务取得目标。不能用组默认值替代集合自己的测速地址。
        let targets = jobs
            .iter()
            .map(|job| {
                Destination::new(
                    job.args["url"].as_str().unwrap_or_default(),
                    job.args["timeout"].as_u64().unwrap_or_default(),
                )
            })
            .collect();
        Ok(Batch {
            values: json!(values),
            targets,
        })
    }
}

impl Catalog {
    /// 只检查本次实际参与测速的集合，其他集合独立刷新不会打断当前批次。
    fn verify_sources(&self, providers: &Providers, jobs: &[api::Call]) -> Result<()> {
        for call in jobs {
            let Some(name) = call.args["provider"].as_str() else {
                continue;
            };
            let before = self
                .providers
                .iter()
                .find(|p| p.name == name)
                .ok_or(STALE)?;
            let after = providers.providers.get(name).ok_or(STALE)?;
            let node = call.args["name"].as_str().ok_or(INVALID)?;
            if before.updated_at.as_deref() != after.updated_at.as_deref().filter(|s| !s.is_empty())
                || !after
                    .proxies
                    .iter()
                    .flatten()
                    .any(|p| p.name == node && leaf(node, p))
            {
                return Err(STALE.into());
            }
        }
        Ok(())
    }
}

/// 在锁内只提取名称、协议、组声明和健康检查设置，不克隆订阅里的完整节点和集合凭据。
fn inputs(data: &Value) -> Value {
    let nodes: Vec<_> = data["proxies"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| json!({"name":n["name"],"type":n["type"]}))
        .collect();
    let mut providers = json!({});
    for (name, item) in data["proxy-providers"].as_object().into_iter().flatten() {
        providers[name] = json!({"health-check":item["health-check"]});
    }
    json!({"proxies":nodes,"proxy-groups":data["proxy-groups"],"proxy-providers":providers})
}

/// 两个入口都绑定相同订阅和实例。版本前缀使用随机会话标识，重启后即使节点同名也必须重取。
#[derive(Clone, Copy)]
enum Query<'a> {
    Load(Option<&'a str>),
    Delay(&'a [String], Option<&'a str>, &'a Options),
}

/// 获取内核句柄后先释放管理锁，切换订阅、重启或断开时丢弃上一实例迟到的结果。
fn dispatch(id: Uuid, query: Query<'_>) -> Result<Option<Reply>> {
    let (identity, prefix, task) = {
        let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
        check(&mut state);
        let Some(active) = state.active.as_ref() else {
            return Ok(None);
        };
        if active.plan.id != id {
            return match query {
                Query::Load(_) => Ok(None),
                Query::Delay(..) => Err(CHANGED.into()),
            };
        }
        let prefix = format!("{}:", active.identity);
        let known = match query {
            Query::Load(rev) => rev.and_then(|r| r.strip_prefix(&prefix)),
            Query::Delay(..) => None,
        };
        let task: Box<dyn FnOnce() -> Result<Reply> + '_> = match &active.core {
            Engine::Local(rt) => {
                let (client, base, secret) =
                    (rt.client.clone(), rt.base.clone(), rt.secret.clone());
                let data = inputs(&active.plan.data);
                Box::new(move || {
                    let core = Controller {
                        client: &client,
                        base: &base,
                        secret: &secret,
                    };
                    match query {
                        Query::Load(_) => {
                            core.catalog(&data)?.response(id, known).map(Reply::Catalog)
                        }
                        Query::Delay(names, group, options) => core
                            .measure(&data, names, group, options)
                            .map(Reply::Measured),
                    }
                })
            }
            #[cfg(windows)]
            Engine::Service(pipe) => {
                let ch = pipe.clone();
                let plan = matches!(query, Query::Delay(..)).then(|| inputs(&active.plan.data));
                Box::new(move || match query {
                    Query::Load(_) => ch
                        .call(&Request::RuntimeNodes {
                            revision: known.map(str::to_owned),
                        })
                        .map(Reply::Catalog),
                    Query::Delay(names, group, options) => Ok(Reply::Measured(Batch::service(
                        ch.node_delay(names, group, options)?,
                        plan.as_ref().ok_or(READ)?,
                        names,
                        group,
                        options,
                    ))),
                })
            }
        };
        (active.identity, prefix, task)
    };
    let mut value = task()?;
    let mut state = STATE.lock().map_err(|_| "内核管理暂时不可用")?;
    check(&mut state);
    if state
        .active
        .as_ref()
        .is_none_or(|a| a.identity != identity || a.plan.id != id)
    {
        return Err(CHANGED.into());
    }
    if let Reply::Catalog(value) = &mut value {
        if value["id"].as_str() != Some(id.to_string().as_str()) {
            return Err(CHANGED.into());
        }
        let rev = value["revision"].as_str().ok_or(READ)?;
        value["revision"] = json!(format!("{prefix}{rev}"));
    }
    Ok(Some(value))
}

/// 额外的测速目标只在客户端归档使用，原有前端与服务管道仍只传延迟数组。
enum Reply {
    Catalog(Value),
    Measured(Batch),
}

/// 无活动会话时只返回离线标记，不下载集合或在后台启动内核。
pub(crate) fn load(id: Uuid, revision: Option<&str>) -> Result<Value> {
    match dispatch(id, Query::Load(revision))? {
        Some(Reply::Catalog(value)) => Ok(value),
        None => Ok(json!({"id":id,"online":false})),
        _ => Err(READ.into()),
    }
}

/// 离线时由上层选择专用静态测速内核；在线失败不能退回旧订阅测试同名节点。
pub(crate) fn delay(
    id: Uuid,
    names: &[String],
    group: Option<&str>,
    options: &Options,
) -> Result<Option<Batch>> {
    validate(names)?;
    match dispatch(id, Query::Delay(names, group, options))? {
        Some(Reply::Measured(batch)) => Ok(Some(batch)),
        None => Ok(None),
        _ => Err(FAILED.into()),
    }
}

/// 管道端也按当前持有的计划和实际运行内核获取快照，仅返回脱敏投影。
#[cfg(windows)]
pub(super) fn service_load(plan: &Plan, rt: &Runtime, revision: Option<&str>) -> Result<Value> {
    Controller {
        client: &rt.client,
        base: &rt.base,
        secret: &rt.secret,
    }
    .catalog(&plan.data)?
    .response(plan.id, revision)
}

/// 只复制当前控制器句柄和测速所需的配置，重新核对节点、组成员和测速目标。
/// 关闭会话时可立即回收内核，旧线程无法取得新实例的控制器。
#[cfg(windows)]
pub(super) fn service_delay(
    plan: &Plan,
    rt: &Runtime,
    names: Vec<String>,
    group: Option<String>,
    options: Options,
) -> Result<std::thread::JoinHandle<Result<Value>>> {
    validate(&names)?;
    let data = inputs(&plan.data);
    let (client, base, secret) = (rt.client.clone(), rt.base.clone(), rt.secret.clone());
    std::thread::Builder::new()
        .name("bee-service-delay".into())
        .spawn(move || {
            Controller {
                client: &client,
                base: &base,
                secret: &secret,
            }
            .measure(&data, &names, group.as_deref(), &options)
            .map(|batch| batch.values)
        })
        .map_err(|_| FAILED.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 仅构造内存中的内核响应，所有候选目标都使用回环地址，不启动应用或发出网络请求。
    fn fixture() -> (Value, Catalog) {
        let data = json!({
            "proxies":[{"name":"shared","type":"ss","password":"private-secret"},{"name":"old","type":"ss"}],
            "proxy-groups":[
                {"name":"Root","use":["P"],"url":"http://127.0.0.1/root?a=1&b=2"},
                {"name":"Nested","use":["Q"]},
                {"name":"Static","proxies":["shared"],"url":"http://127.0.0.1/static"}
            ],
            "proxy-providers":{
                "P":{"url":"https://private-url.test/","health-check":{"url":"http://127.0.0.1/p","timeout":1200}},
                "Q":{"health-check":{"url":"http://127.0.0.1/q","timeout":900}}
            }
        });
        let live=serde_json::from_value(json!({"proxies":{
            "DIRECT":{"type":"Direct"},
            "PASS-RULE":{"type":"PassRule"},
            "shared":{"type":"Shadowsocks","server":"private-host","alive":true,"history":[{"delay":10},{"delay":11,"time":"2026-01-01T08:00:00.123456+08:00"}]},
            "GLOBAL":{"type":"Selector","now":"Root","all":["DIRECT","Root","shared"]},
            "Root":{"type":"Selector","now":"shared","all":["Nested","shared","P/one","DIRECT"]},
            "Nested":{"type":"URLTest","now":"Q:two","all":["Root","Q:two"]},
            "Static":{"type":"Selector","all":["shared","REJECT"]}
        }})).unwrap();
        let providers=serde_json::from_value(json!({"providers":{
            "P":{"vehicleType":"HTTP","updatedAt":"2026-01-02T03:04:05Z","url":"private-provider-url",
                "proxies":[{"name":"P/one","type":"Vmess","password":"private-node","alive":false,"history":[{"delay":89,"time":"2026-01-01T00:00:03Z"}]},
                    {"name":"shared","type":"Http","history":[{"delay":42}]}]},
            "Q":{"vehicleType":"File","proxies":[{"name":"Q:two","type":"Trojan"}]},
            "Root":{"vehicleType":"Compatible","proxies":[{"name":"duplicate","type":"Direct"}]}
        }})).unwrap();
        let data = inputs(&data);
        assert!(!data.to_string().contains("private-"));
        let catalog = Catalog::build(&data, live, providers);
        (data, catalog)
    }

    /// 同节点同目标跨组共享，地址、超时时间、节点定义和提供者版本分别参与失效判断。
    #[test]
    fn delay_scopes_follow_effective_target_and_source() {
        let mut data = json!({
            "proxies":[{"name":"shared","type":"ss","server":"one"}],
            "proxy-groups":[
                {"name":"A","proxies":["shared"],"url":"http://127.0.0.1/a"},
                {"name":"B","proxies":["shared"],"url":"http://127.0.0.1/a","timeout":5000},
                {"name":"C","proxies":["shared"],"url":"http://127.0.0.1/b"},
                {"name":"D","proxies":["shared"],"url":"http://127.0.0.1/a","timeout":1200},
                {"name":"P","use":["cloud"]},
                {"name":"Q","use":["cloud"],"url":"http://127.0.0.1/a"},
                {"name":"Nested","proxies":["P"]}
            ],
            "proxy-providers":{"cloud":{"health-check":{"url":"http://127.0.0.1/a"}}}
        });
        let index = |data: &Value, options: &Options, version: &str| {
            let mut groups: BTreeMap<_, _> = ["A", "B", "C", "D", "P", "Q"]
                .into_iter()
                .map(|g| (g.to_string(), vec!["shared".into()]))
                .collect();
            groups.insert("Nested".into(), vec!["P".into()]);
            delay_scopes(
                data,
                options,
                groups,
                vec![("cloud".into(), Some(version.into()), vec!["shared".into()])],
            )
        };
        let opts = Options::default();
        let keys = index(&data, &opts, "1");
        let a = keys["A"]["shared"];
        assert_eq!(a, keys["B"]["shared"]);
        assert_ne!(a, keys["C"]["shared"]);
        assert_ne!(a, keys["D"]["shared"]);
        let p = keys["P"]["shared"];
        assert_ne!(a, p);
        assert_eq!(p, keys["Q"]["shared"]);
        assert_eq!(p, keys["Nested"]["shared"]);
        assert_ne!(p, index(&data, &opts, "2")["P"]["shared"]);
        let local =
            serde_json::from_value(json!({"url":"http://127.0.0.1/a","timeout":5000})).unwrap();
        let overrides = index(&data, &local, "1");
        assert_eq!(a, overrides["C"]["shared"]);
        assert_eq!(a, overrides["D"]["shared"]);
        data["proxies"][0]["server"] = json!("two");
        assert_ne!(a, index(&data, &opts, "1")["A"]["shared"]);
    }

    #[test]
    fn only_projected_fields_and_real_members_are_sent() {
        let (_, mut catalog) = fixture();
        let id = Uuid::nil();
        let response = catalog.response(id, None).unwrap();
        assert_eq!(response["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(response["nodes"][0]["name"], "shared");
        assert_eq!(response["nodes"][0]["delay"], 11);
        assert_eq!(response["nodes"][0]["tested"], 1767225600123_i64);
        assert_eq!(response["additional"]["shared"], json!(["P"]));
        assert_eq!(response["nodes"][1]["provider"], "P");
        assert_eq!(response["nodes"][1]["alive"], false);
        assert!(response["nodes"][1].get("delay").is_none());
        assert_eq!(response["nodes"][1]["tested"], 1767225603000_i64);
        assert!(response["nodes"][2].get("tested").is_none());
        assert_eq!(
            response["groups"]["GLOBAL"]["all"],
            json!(["DIRECT", "Root", "shared"])
        );
        assert_eq!(response["groups"]["Root"]["now"], "shared");
        assert_eq!(response["groups"]["Root"]["probe"]["delay"], 42);
        assert_eq!(response["groups"]["Root"]["probe"]["provider"], "P");
        assert_eq!(response["groups"]["Nested"]["type"], "url-test");
        assert_eq!(response["providers"].as_array().unwrap().len(), 2);
        assert_eq!(response["providers"][0]["count"], 2);
        assert!(!response.to_string().contains("private-"));
        let revision = response["revision"].as_str();
        let same = catalog.response(id, revision).unwrap();
        assert!(same.get("nodes").is_none() && same.get("groups").is_none());
        catalog.providers[0].updated_at = Some("changed".into());
        let next = catalog.response(id, revision).unwrap();
        assert!(next["nodes"].is_array());
        assert_ne!(next["revision"], response["revision"]);
    }

    #[test]
    fn real_group_members_resolve_provider_before_testing() {
        let (data, catalog) = fixture();
        let opts = Options::default();
        let jobs = catalog
            .jobs(
                &data,
                &["shared".into(), "Q:two".into(), "P/one".into()],
                Some("Root"),
                &opts,
            )
            .unwrap();
        assert_eq!(jobs[0].op, "providerDelay");
        assert_eq!(jobs[0].args["provider"], "P");
        assert_eq!(jobs[0].args["url"], "http://127.0.0.1/root?a=1&b=2");
        assert_eq!(jobs[0].args["timeout"], 1200);
        assert_eq!(jobs[1].args["provider"], "Q");
        assert_eq!(jobs[1].args["timeout"], 900);
        // 组成员列表尚未重算，P 已不含 shared，不能继续测试同名的静态节点。
        let disappeared = Sources {
            direct: true,
            providers: vec!["Q".into()],
        };
        assert_eq!(
            disappeared
                .preferred(&data["proxy-groups"][0], "shared")
                .unwrap_err(),
            MEMBERS
        );
        let direct = catalog
            .jobs(&data, &["shared".into()], Some("Static"), &opts)
            .unwrap();
        assert_eq!(direct[0].op, "proxyDelay");
        let dynamic = catalog.jobs(&data, &["Q:two".into()], None, &opts).unwrap();
        assert_eq!(dynamic[0].args["url"], "http://127.0.0.1/q");
        assert!(
            catalog
                .jobs(&data, &["P/one".into()], Some("Static"), &opts)
                .is_err()
        );
        assert!(catalog.jobs(&data, &["old".into()], None, &opts).is_err());
        assert!(
            catalog
                .jobs(&data, &["DIRECT".into()], Some("Root"), &opts)
                .is_err()
        );
        assert!(
            catalog
                .jobs(&data, &["shared".into()], Some("missing"), &opts)
                .is_err()
        );
        assert!(
            catalog
                .jobs(&data, &["Q:two".into()], Some("\0global"), &opts)
                .is_ok()
        );
    }

    #[test]
    fn global_can_test_unlisted_nodes_without_changing_group() {
        let (mut data, mut catalog) = fixture();
        data["proxy-groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"GLOBAL","url":"http://127.0.0.1/custom"}));
        catalog.groups.get_mut("GLOBAL").unwrap().all = vec!["DIRECT".to_string()];
        let query = |name| catalog.jobs(&data, &["Q:two".into()], Some(name), &Options::default());
        let jobs = query("\0global").unwrap();
        assert_eq!(jobs[0].args["url"], "http://127.0.0.1/custom");
        assert_eq!(jobs[0].args["timeout"], 900);
        assert!(query("GLOBAL").is_err());
    }

    #[test]
    fn do_not_reuse_delay_after_provider_replacement() {
        let (data, catalog) = fixture();
        let jobs = catalog
            .jobs(&data, &["P/one".into()], None, &Options::default())
            .unwrap();
        let mut current: Providers = serde_json::from_value(json!({"providers":{"P":{
            "updatedAt":"2026-01-02T03:04:05Z","proxies":[{"name":"P/one","type":"Vmess"}]
        }}}))
        .unwrap();
        assert!(catalog.verify_sources(&current, &jobs).is_ok());
        current.providers.get_mut("P").unwrap().updated_at = Some("new".into());
        assert!(catalog.verify_sources(&current, &jobs).is_err());
        assert!(
            catalog
                .verify_sources(&Providers::default(), &jobs)
                .is_err()
        );
        assert!(validate(&[]).is_err());
        assert!(validate(&["a".into(), "a".into()]).is_err());
        assert!(validate(&(0..129).map(|i| i.to_string()).collect::<Vec<_>>()).is_err());
    }
}
