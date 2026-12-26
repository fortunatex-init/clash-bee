//! 集合编辑只保存用户增删的条目、修改的属性和移动位置。每次解析都从当前订阅重新展开。
mod app_routes;
mod nested;
mod providers;
mod references;
mod routing;
use super::Result;
pub(super) use app_routes::route_view;
use references::{related, rewrite, verify};
pub(super) use routing::RuleSets;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const SECTIONS: [&str; 6] = [
    "proxies",
    "proxy-groups",
    "rules",
    "proxy-providers",
    "rule-providers",
    "sub-rules",
];
const MAPPINGS: [&str; 3] = ["proxy-providers", "rule-providers", "sub-rules"];
const INVALID: &str = "集合编辑内容无效";
const STALE: &str = "配置项已更新，请重新打开";
const DUPLICATE: &str = "节点或策略组名称已存在";
const BROKEN: &str = "无法读取本地集合修改";
const REFERENCED: &str = "请先修改引用此节点或策略组的配置";

/// 字段删除和显式 null 是不同操作。对象递归存放差异，数组是单个配置属性。
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", content = "value", rename_all = "camelCase")]
enum Delta {
    Set(Value),
    Remove,
    Fields(BTreeMap<String, Delta>),
}

impl Delta {
    /// 仅比较实际改动的分支。刷新后若云端暂时恰好等于本地值，编辑其他字段不能清除原有覆盖。
    fn edit(
        cloud: Option<&Value>,
        current: Option<&Value>,
        next: Option<&Value>,
        previous: Option<Self>,
    ) -> Option<Self> {
        if current == next {
            return previous;
        }
        // 父对象恰好等于本次云端内容时，仍须逐个检查未触碰的本地子字段。
        if cloud == next
            && !(next.is_some_and(Value::is_object) && matches!(previous, Some(Self::Fields(_))))
        {
            return None;
        }
        let Some(value) = next else {
            return Some(Self::Remove);
        };
        let Some(fields) = value.as_object() else {
            return Some(Self::Set(value.clone()));
        };
        let mut edits = match previous {
            Some(Self::Fields(old)) => old,
            _ => BTreeMap::new(),
        };
        let old = current.and_then(Value::as_object);
        if fields.is_empty() && old.is_none() {
            return Some(Self::Set(value.clone()));
        }
        let mut keys: BTreeSet<_> = fields.keys().collect();
        if let Some(old) = old {
            keys.extend(old.keys());
        }
        for key in keys {
            let change = Self::edit(
                cloud.and_then(|v| v.get(key)),
                old.and_then(|v| v.get(key)),
                fields.get(key),
                edits.remove(key),
            );
            if let Some(change) = change {
                edits.insert(key.clone(), change);
            }
        }
        (!edits.is_empty()).then_some(Self::Fields(edits))
    }

    /// 仅删除子字段时，不重新创建云端已移除的父对象。
    fn defines_value(&self) -> bool {
        match self {
            Self::Set(_) => true,
            Self::Remove => false,
            Self::Fields(edits) => edits.values().any(Self::defines_value),
        }
    }

    /// 缺失字段不会因删除操作产生 null；有值的子字段可以补在新增的云端对象上。
    fn merge(&self, value: &mut Value) {
        match self {
            Self::Set(replacement) => *value = replacement.clone(),
            Self::Fields(edits) => {
                for (key, change) in edits {
                    if matches!(change, Self::Remove) {
                        if let Some(map) = value.as_object_mut() {
                            map.shift_remove(key);
                        }
                    } else if value.get(key).is_some_and(Value::is_object) || change.defines_value()
                    {
                        if !value.is_object() {
                            *value = json!({});
                        }
                        change.merge(&mut value[key]);
                    }
                }
            }
            // 删除由所属对象处理。
            Self::Remove => (),
        }
    }
}

/// 仅记录用户移动或新增的行。优先以未移动的下一行定位；锚点消失时退到原来的上一行之后。
#[derive(Deserialize, Serialize)]
struct Position {
    id: String,
    before: Option<String>,
    after: Option<String>,
}

/// 六种集合共用同一种增量结构。用户新建的条目由本地完整持有，其他条目不备份云端原文。
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Section {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    added: BTreeMap<String, Value>,
    /// 主规则中由应用面板创建的行 ID 与应用标识。手写同名规则不受面板恢复操作影响。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    applications: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    edits: BTreeMap<String, Delta>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    deleted: BTreeSet<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    positions: Vec<Position>,
    /// 子规则和提供者的内联列表逐条保存，避免复制整组规则或节点凭据。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    nested: BTreeMap<String, Section>,
}

type Patch = BTreeMap<String, Section>;
type Rows = BTreeMap<&'static str, Vec<Item>>;

/// 界面只在主动编辑时接收配置原值。此视图不参与本地增量序列化。
#[derive(Serialize)]
struct Item {
    id: String,
    value: Value,
    source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<Value>,
    /// 独立于 value，避免在向内核提交配置时混入行号。
    #[serde(rename = "ruleIds", skip_serializing_if = "Option::is_none")]
    rule_ids: Option<Vec<String>>,
    /// 引用经过改名后，恢复值显示新名称，行的身份仍按云端原文确定。
    #[serde(rename = "originalRuleIds", skip_serializing_if = "Option::is_none")]
    original_rule_ids: Option<Vec<String>>,
    /// 已改名的内联节点仍可逐字段恢复对应的原始节点。新增的本地节点没有云端原名。
    #[serde(rename = "payloadOrigins", skip_serializing_if = "Option::is_none")]
    payload_origins: Option<Vec<Option<String>>>,
}

impl Item {
    /// 云端 ID 为类别、同名原文出现次序及原始名称。本地 ID 以 UUID 代替次序，改名后仍可反向解析。
    fn initial(&self) -> &str {
        self.id.splitn(3, ':').nth(2).unwrap_or_default()
    }
    /// 已删除行仍保留在编辑器中，运行配置跳过它。
    fn active(&self) -> bool {
        self.source != "deleted"
    }
}

/// 旧版尚未保存集合时，与恢复全部后的空映射等价。
fn parse(value: &Value) -> Result<Patch> {
    if value.is_null() {
        return Ok(Patch::new());
    }
    let patch: Patch = serde_json::from_value(value.clone()).map_err(|_| BROKEN)?;
    if patch.keys().any(|key| !SECTIONS.contains(&key.as_str())) {
        return Err(BROKEN.into());
    }
    Ok(patch)
}

/// 云端节点和组按名称定位，规则按完整原文和相同内容出现的次序定位。
fn identity<'a>(key: &str, val: &'a Value) -> Result<&'a str> {
    let s = if key == "rules" {
        val.as_str()
    } else {
        val["name"].as_str()
    };
    s.filter(|s| !s.trim().is_empty())
        .ok_or_else(|| INVALID.into())
}

impl Section {
    /// 缺失的云端行不补写陈旧内容。原来的增量保持休眠，直到订阅再次下发对应条目。
    fn rows(&self, key: &str, data: &Value) -> Result<Vec<Item>> {
        self.entries(key, data.get(key))
    }

    /// 内联列表与顶层列表复用定位和排序，不为改一个节点反复复制整个订阅。
    fn entries(&self, key: &str, list: Option<&Value>) -> Result<Vec<Item>> {
        let mut counts = HashMap::<&str, usize>::new();
        let moved: HashSet<_> = self.positions.iter().map(|pos| pos.id.as_str()).collect();
        let mut rows = Vec::new();
        let mut positioned = HashMap::new();
        let projected;
        let items = match list {
            Some(Value::Array(items)) if !MAPPINGS.contains(&key) => items.as_slice(),
            Some(Value::Object(map)) if MAPPINGS.contains(&key) => {
                projected = providers::expand(key, map)?;
                projected.as_slice()
            }
            None | Some(Value::Null) => &[],
            _ => return Err(INVALID.into()),
        };
        for raw in items {
            let text = identity(key, raw)?;
            let n = counts.entry(text).or_default();
            let id = format!("c:{n}:{text}");
            *n += 1;
            let mut value = raw.clone();
            let source = if self.deleted.contains(&id) {
                "deleted"
            } else if let Some(delta) = self.edits.get(&id) {
                delta.merge(&mut value);
                "edited"
            } else if moved.contains(id.as_str()) {
                "edited"
            } else {
                "cloud"
            };
            let mut item = Item {
                rule_ids: None,
                original_rule_ids: None,
                payload_origins: None,
                id,
                value,
                source,
                original: (source != "cloud").then(|| raw.clone()),
            };
            if item.active() {
                let nested = self.nested.get(&item.id);
                if key == "sub-rules" || nested.is_some() {
                    nested::project(key, &mut item, nested)?;
                }
            }
            if moved.contains(item.id.as_str()) && item.active() {
                positioned.insert(item.id.clone(), item);
            } else {
                rows.push(item);
            }
        }
        for (id, value) in &self.added {
            positioned.insert(
                id.clone(),
                Item {
                    id: id.clone(),
                    value: value.clone(),
                    source: "local",
                    rule_ids: None,
                    original_rule_ids: None,
                    payload_origins: None,
                    original: None,
                },
            );
        }
        for pos in &self.positions {
            let Some(item) = positioned.remove(&pos.id) else {
                continue;
            };
            let index = match &pos.before {
                None => rows.len(),
                Some(target) => rows
                    .iter()
                    .position(|row| &row.id == target)
                    .unwrap_or_else(|| {
                        pos.after
                            .as_ref()
                            .and_then(|after| rows.iter().position(|row| &row.id == after))
                            .map_or(0, |i| i + 1)
                    }),
            };
            rows.insert(index, item);
        }
        if !positioned.is_empty() {
            return Err(BROKEN.into());
        }
        // 订阅刷新可能在原锚点之前插入新规则，应用分流仍应优先，其他规则保持相对顺序。
        if !self.applications.is_empty() {
            let priority: HashMap<_, _> = self
                .positions
                .iter()
                .enumerate()
                .filter(|(_, position)| self.applications.contains_key(&position.id))
                .map(|(i, position)| (&position.id, i))
                .collect();
            rows.sort_by_key(|row| priority.get(&row.id).copied().unwrap_or(usize::MAX));
        }
        Ok(rows)
    }

    /// 将移动结果压缩成每行一个锚点。云端没有移动过的行仍按下一次下发的相对顺序排列。
    fn place(&mut self, rows: &[Item], id: &str, before: Option<&str>) -> Result<()> {
        if before == Some(id) {
            return Ok(());
        }
        let mut ids: Vec<&str> = rows
            .iter()
            .filter(|row| row.active())
            .map(|r| r.id.as_str())
            .collect();
        let old = ids.iter().position(|key| *key == id);
        if let Some(index) = old {
            ids.remove(index);
        }
        let at = match before {
            Some(target) => ids.iter().position(|s| *s == target).ok_or(STALE)?,
            None => ids.len(),
        };
        if old == Some(at) {
            return Ok(());
        }
        ids.insert(at, id);
        let mut moved: HashSet<String> = self.positions.iter().map(|p| p.id.clone()).collect();
        moved.insert(id.to_owned());
        let mut anchor = None;
        let mut positions = Vec::new();
        for (i, &key) in ids.iter().enumerate().rev() {
            if moved.remove(key) {
                positions.push(Position {
                    id: key.into(),
                    before: anchor.clone(),
                    after: i.checked_sub(1).map(|p| ids[p].to_owned()),
                });
            } else {
                anchor = Some(key.to_owned());
            }
        }
        positions.reverse();
        self.positions.retain(|p| moved.contains(&p.id));
        self.positions.extend(positions);
        Ok(())
    }

    /// 删除本地新增项即撤回新增。恢复云端项同时撤销该条的属性、顺序及删除标记。
    fn clear(&mut self, id: &str) {
        self.applications.remove(id);
        self.nested.remove(id);
        self.edits.remove(id);
        self.added.remove(id);
        self.deleted.remove(id);
        self.positions.retain(|p| p.id != id);
    }

    /// 最后一项恢复后不在本地保留空的集合记录。
    fn empty(&self) -> bool {
        self.added.is_empty()
            && self.edits.is_empty()
            && self.deleted.is_empty()
            && self.positions.is_empty()
            && self.nested.is_empty()
    }
}

/// 先形成使用原始名称的集合，再统一解析引用，避免先后编辑节点和规则时冻结已经替换的名称。
fn materialize(data: &Value, patch: &Patch) -> Result<Rows> {
    let empty = Section::default();
    SECTIONS
        .into_iter()
        .map(|key| Ok((key, patch.get(key).unwrap_or(&empty).rows(key, data)?)))
        .collect()
}

/// 仅匹配完整名称，一次替换后即停止，避免名称互换或连续改名时重复改写。
#[derive(Default)]
struct Aliases {
    policies: HashMap<String, String>,
    proxies: HashMap<String, String>,
    rules: HashMap<String, String>,
    subs: HashMap<String, String>,
}

impl Aliases {
    /// 四种名称空间彼此独立。代理集合可以与策略组或规则集合完全同名。
    fn is_empty(&self) -> bool {
        self.policies.is_empty()
            && self.proxies.is_empty()
            && self.rules.is_empty()
            && self.subs.is_empty()
    }
}

/// 正向映射用于显示和运行，反向映射用于把用户刚编辑的引用还原为原始名称。
fn aliases(rows: &Rows, inverse: bool) -> Aliases {
    let mut names = Aliases::default();
    for (&key, items) in rows {
        let target = match key {
            "proxies" | "proxy-groups" => &mut names.policies,
            "proxy-providers" => &mut names.proxies,
            "rule-providers" => &mut names.rules,
            "sub-rules" => &mut names.subs,
            _ => continue,
        };
        for row in items.iter().filter(|r| r.active()) {
            if let Some(name) = row.value["name"].as_str().filter(|s| *s != row.initial()) {
                let (from, to) = if inverse {
                    (name, row.initial())
                } else {
                    (row.initial(), name)
                };
                target.insert(from.into(), to.into());
            }
        }
    }
    names
}

/// 只向合并副本应用差异，另行返回本地新增、修改或移动的主规则下标。
/// 来源不写入内核配置，未出现的集合也不能自动补为空数组。
pub(crate) fn apply(data: &mut Value, patch: &Value) -> Result<Vec<usize>> {
    let mut local = Vec::new();
    let patch = parse(patch)?;
    if patch.is_empty() {
        return Ok(local);
    }
    let rows = materialize(data, &patch)?;
    let names = aliases(&rows, false);
    for (key, items) in rows {
        if !patch.contains_key(key) && names.is_empty() {
            continue;
        }
        let mapping = MAPPINGS.contains(&key);
        let mut list = Vec::new();
        let mut map = serde_json::Map::new();
        for mut item in items.into_iter().filter(Item::active) {
            rewrite(key, &mut item.value, &names)?;
            if mapping {
                providers::insert(&mut map, key, &data[key], item)?;
            } else {
                if key == "rules" && item.source != "cloud" {
                    local.push(list.len());
                }
                list.push(item.value);
            }
        }
        if mapping && (!map.is_empty() || data[key].is_object()) {
            data[key] = Value::Object(map);
        } else if !mapping && (!list.is_empty() || data[key].is_array()) {
            data[key] = Value::Array(list);
        }
    }
    related(data, &names)?;
    Ok(local)
}

/// 只展开需要显示的分类，改名引用仍按完整配置解析。
fn editor_rows(data: &Value, patch: &Value, sections: &[&str]) -> Result<Rows> {
    let mut rows = materialize(data, &parse(patch)?)?;
    let names = aliases(&rows, false);
    rows.retain(|key, _| sections.contains(key));
    for (key, items) in &mut rows {
        for item in items {
            if let Some(original) = &mut item.original
                && !names.is_empty()
            {
                if *key == "sub-rules" {
                    let cloud = Section::default().rows("rules", original)?;
                    item.original_rule_ids = Some(cloud.into_iter().map(|row| row.id).collect());
                }
                rewrite(key, original, &names)?;
            }
            rewrite(key, &mut item.value, &names)?;
        }
    }
    Ok(rows)
}

/// 节点编辑弹窗沿用完整视图。
pub(crate) fn view(data: &Value, patch: &Value) -> Result<Value> {
    serde_json::to_value(editor_rows(data, patch, &SECTIONS)?).map_err(|_| BROKEN.into())
}

/// 分流列表不传递节点凭据、集合地址、内联内容或子规则正文。明细按类别与稳定标识单独读取。
pub(super) fn rule_index(
    data: &Value,
    patch: &Value,
    detail: Option<(String, String)>,
) -> Result<Value> {
    if let Some((section, id)) = detail {
        if !matches!(section.as_str(), "rule-providers" | "sub-rules") {
            return Err(INVALID.into());
        }
        let rows = editor_rows(data, patch, &[&section])?;
        let item = rows[section.as_str()]
            .iter()
            .find(|item| item.id == id)
            .ok_or(STALE)?;
        return Ok(json!({"item": item}));
    }
    let rows = editor_rows(data, patch, &["rules", "rule-providers", "sub-rules"])?;
    let order = super::enhancements::rule_order(
        rows["rules"]
            .iter()
            .filter(|row| row.active())
            .map(|row| &row.value),
    );
    let mut result = json!({"rules": rows["rules"], "ruleOrder": order});
    for key in ["rule-providers", "sub-rules"] {
        let mut list = Vec::new();
        for item in &rows[key] {
            let value = &item.value;
            let mut summary = json!({"name": value["name"].as_str()});
            if key == "rule-providers" {
                summary["type"] = json!(value["type"].as_str());
                summary["behavior"] = json!(value["behavior"].as_str());
            }
            let entries = if key == "sub-rules" {
                "rules"
            } else {
                "payload"
            };
            if let Some(items) = value[entries].as_array() {
                summary["count"] = json!(items.len());
            }
            list.push(json!({"id":item.id, "source":item.source, "value":summary}));
        }
        result[key] = Value::Array(list);
    }
    Ok(result)
}

/// 只检查集合的基本形状，具体代理协议及其扩展选项仍由 Mihomo 校验。
fn input(key: &str, change: &Value, inverse: &Aliases, previous: Option<&Value>) -> Result<Value> {
    let mut value = change["value"].clone();
    let text = identity(key, &value)?;
    let valid_rule = |text: &str| {
        text.split_once(',')
            .is_some_and(|(kind, rest)| !kind.trim().is_empty() && !rest.trim().is_empty())
            && !text.trim_end().ends_with(',')
    };
    if key == "rules" {
        if !valid_rule(text) {
            return Err(INVALID.into());
        }
    } else if key == "sub-rules" {
        if value["rules"]
            .as_array()
            .is_none_or(|rows| !rows.iter().all(|v| v.as_str().is_some_and(valid_rule)))
        {
            return Err(INVALID.into());
        }
        value
            .as_object_mut()
            .ok_or(INVALID)?
            .retain(|k, _| matches!(k.as_str(), "name" | "rules"));
    } else if MAPPINGS.contains(&key) {
        providers::validate(key, &value, previous)?;
    } else {
        if value["type"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(INVALID.into());
        }
        if key == "proxy-groups" {
            for field in ["proxies", "use"] {
                if let Some(members) = value.get(field)
                    && members
                        .as_array()
                        .is_none_or(|a| !a.iter().all(Value::is_string))
                {
                    return Err(INVALID.into());
                }
            }
        }
    }
    rewrite(key, &mut value, inverse)?;
    Ok(value)
}

/// 手选、收藏、别名备注、排序和首页固定组按稳定 ID 对比前后名称，恢复云端名时也一起迁移。
pub(super) fn sync_preferences(
    data: &Value,
    before: &Value,
    after: &Value,
    selected: &mut super::Selection,
) -> Result<()> {
    if selected.choices.is_empty()
        && selected.sorts.is_empty()
        && selected.favorites.is_empty()
        && selected.node_notes.is_empty()
        && selected.home_groups.as_ref().is_none_or(Vec::is_empty)
    {
        return Ok(());
    }
    let before = parse(before)?;
    let after = parse(after)?;
    let empty = Section::default();
    let mut renamed = HashMap::<String, String>::new();
    for key in ["proxies", "proxy-groups"] {
        let mut changes = HashMap::<String, String>::new();
        let new = after.get(key).unwrap_or(&empty).rows(key, data)?;
        let names = new
            .iter()
            .filter(|row| row.active())
            .map(|row| Ok((row.id.as_str(), identity(key, &row.value)?)))
            .collect::<Result<HashMap<_, _>>>()?;
        for old in before.get(key).unwrap_or(&empty).rows(key, data)? {
            if old.active()
                && let Some(&next) = names.get(old.id.as_str())
            {
                let name = identity(key, &old.value)?;
                if name != next {
                    changes.insert(name.into(), next.into());
                }
            }
        }
        // 固定组和收藏分别跟随各自类型的改名，避免同名节点与暂时缺失的组串用偏好。
        if key == "proxy-groups"
            && let Some(groups) = &mut selected.home_groups
        {
            for name in groups {
                if let Some(next) = changes.get(name) {
                    name.clone_from(next);
                }
            }
        }
        if key == "proxies" && !changes.is_empty() {
            // 先取出全部改名项再写回，互换名称时不会覆盖另一节点的备注。
            let moved: Vec<_> = changes
                .iter()
                .filter_map(|(old, new)| {
                    selected
                        .node_notes
                        .remove(old)
                        .map(|note| (new.clone(), note))
                })
                .collect();
            selected.node_notes.extend(moved);
            selected.favorites = std::mem::take(&mut selected.favorites)
                .into_iter()
                .map(|name| changes.get(&name).cloned().unwrap_or(name))
                .collect();
        }
        renamed.extend(changes);
    }
    if !renamed.is_empty() {
        let translate = |s: String| renamed.get(&s).cloned().unwrap_or(s);
        selected.choices = std::mem::take(&mut selected.choices)
            .into_iter()
            .map(|(group, node)| (translate(group), translate(node)))
            .collect();
        selected.sorts = std::mem::take(&mut selected.sorts)
            .into_iter()
            .map(|(group, order)| (translate(group), order))
            .collect();
    }
    Ok(())
}

/// 单次动作以已经验证版本的云端原文为基准，返回新的稀疏增量；上层负责事务写入和运行时回退。
pub(crate) fn change(data: &Value, patch: &Value, change: &Value) -> Result<Value> {
    let key = change["section"]
        .as_str()
        .filter(|s| SECTIONS.contains(s))
        .ok_or(INVALID)?;
    let kind = change["kind"].as_str().ok_or(INVALID)?;
    let before = match &change["before"] {
        Value::Null => None,
        Value::String(id) => Some(id.as_str()),
        _ => return Err(INVALID.into()),
    };
    let mut patch = parse(patch)?;
    let rows = materialize(data, &patch)?;
    let items = &rows[key];
    let section = patch.entry(key.into()).or_default();
    match kind {
        "routeApp" if key == "rules" => app_routes::replace(section, &rows, change)?,
        "reset" => *section = Section::default(),
        "add" => {
            let value = input(key, change, &aliases(&rows, true), None)?;
            let origin = if key == "rules" {
                ""
            } else {
                identity(key, &value)?
            };
            let id = format!("l:{}:{origin}", uuid::Uuid::new_v4());
            section.place(items, &id, before)?;
            section.added.insert(id, value);
        }
        "edit" | "delete" | "move" | "restore" => {
            let id = change["id"].as_str().ok_or(INVALID)?;
            let item = items
                .iter()
                .find(|r| r.id == id && (r.active() || kind == "restore"))
                .ok_or(STALE)?;
            match kind {
                "restore" => section.clear(id),
                "delete" => {
                    section.clear(id);
                    if item.source != "local" {
                        section.deleted.insert(id.into());
                    }
                }
                "move" => {
                    section.place(items, id, before)?;
                    section.applications.remove(id);
                }
                _ => {
                    let mut value = input(key, change, &aliases(&rows, true), Some(&item.value))?;
                    if item.source == "local" {
                        // 在规则编辑器单独改写后，该行转为普通本地规则。
                        section.applications.remove(id);
                        section.added.insert(id.into(), value);
                    } else {
                        if MAPPINGS.contains(&key) {
                            nested::save(key, section, item, &mut value, change)?;
                        }
                        let prev = section.edits.remove(id);
                        let raw = item.original.as_ref().unwrap_or(&item.value);
                        if let Some(delta) =
                            Delta::edit(Some(raw), Some(&item.value), Some(&value), prev)
                        {
                            section.edits.insert(id.into(), delta);
                        }
                    }
                }
            }
        }
        _ => return Err(INVALID.into()),
    }
    if section.empty() {
        patch.remove(key);
    }
    verify(data, &rows, &materialize(data, &patch)?)?;
    serde_json::to_value(patch).map_err(|_| BROKEN.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 仅返回内存合并结果，不访问磁盘、真实订阅或代理端口。
    fn merged(raw: &Value, patch: &Value) -> Value {
        let mut data = raw.clone();
        apply(&mut data, patch).unwrap();
        data
    }

    #[test]
    fn only_changed_fields_override_future_cloud_values() {
        let raw = json!({"proxies":[{"name":"A","type":"ss","password":"old-private","udp":true,
            "ws-opts":{"headers":{"Host":"old","Keep":"cloud"},"path":"/old"}}]});
        let mut item = view(&raw, &Value::Null).unwrap()["proxies"][0].clone();
        item["value"]["udp"] = json!(false);
        item["value"]["ws-opts"]["headers"]["Host"] = json!("mine");
        let patch = change(
            &raw,
            &Value::Null,
            &json!({"section":"proxies","kind":"edit","id":item["id"],"value":item["value"]}),
        )
        .unwrap();
        for token in ["private", "password", "Keep", "/old"] {
            assert!(!patch.to_string().contains(token));
        }
        let fresh = json!({"proxies":[{"name":"new","type":"direct"},{"name":"A","type":"ss","password":"new-private","udp":false,
          "ws-opts":{"headers":{"Host":"new","Keep":"fresh","added":"yes"},"path":"/new"}}]});
        let mut expected = fresh.clone();
        expected["proxies"][1]["ws-opts"]["headers"]["Host"] = json!("mine");
        assert_eq!(merged(&fresh, &patch), expected);
        // 仅把 Host 编辑回已刷新的云端值，不能连带清掉原有的 udp 覆盖。
        let host_reset = change(
            &fresh,
            &patch,
            &json!({"section":"proxies","kind":"edit","id":item["id"],"value":fresh["proxies"][1]}),
        )
        .unwrap();
        assert_eq!(merged(&raw, &host_reset)["proxies"][0]["udp"], false);
        assert_eq!(
            merged(&raw, &host_reset)["proxies"][0]["ws-opts"],
            raw["proxies"][0]["ws-opts"]
        );
        // 云端 udp 暂时也为 false 时编辑另一项，原来的显式 false 不能解除。
        let mut val = expected["proxies"][1].clone();
        val["port"] = json!(9000);
        let patch = change(
            &fresh,
            &patch,
            &json!({"section":"proxies","kind":"edit","id":item["id"],"value":val}),
        )
        .unwrap();
        assert_eq!(merged(&raw, &patch)["proxies"][0]["udp"], false);
        let reset = change(
            &fresh,
            &patch,
            &json!({"section":"proxies","kind":"restore","id":item["id"]}),
        )
        .unwrap();
        assert_eq!(reset, json!({}));
        assert_eq!(merged(&fresh, &reset), fresh);
    }

    #[test]
    fn rule_index_limits_details_and_keeps_stable_positions() {
        let raw = json!({
            "proxies":[{"name":"P","type":"ss","password":"node-secret"}],
            "rules":["DOMAIN,a,P","DOMAIN,a,P","MATCH,DIRECT"],
            "rule-providers":{"ads":{"type":"http","behavior":"domain","url":"https://private.invalid","header":{"Token":["key"]}}},
            "sub-rules":{"work":["DOMAIN,intranet,P"]}
        });
        let full = view(&raw, &Value::Null).unwrap();
        let patch = change(
            &raw,
            &Value::Null,
            &json!({"section":"rules","kind":"delete","id":full["rules"][0]["id"]}),
        )
        .unwrap();
        let index = rule_index(&raw, &patch, None).unwrap();
        // 已删除行仍在编辑器中展示，但不再占用内核索引。两条相同规则只删除了第一条。
        let mut running = raw.clone();
        apply(&mut running, &patch).unwrap();
        let order = |data: &Value| {
            crate::config::enhancements::rule_order(data["rules"].as_array().unwrap().iter())
        };
        assert_eq!(index["ruleOrder"], order(&running));
        assert_ne!(index["ruleOrder"], order(&raw));
        running["rules"].as_array_mut().unwrap().reverse();
        assert_ne!(index["ruleOrder"], order(&running));
        assert_eq!(index["rules"][0]["source"], "deleted");
        assert_eq!(index["rules"][1]["id"], full["rules"][1]["id"]);
        assert_eq!(index["sub-rules"][0]["value"]["count"], 1);
        for hidden in ["node-secret", "private.invalid", "Token", "intranet"] {
            assert!(!index.to_string().contains(hidden));
        }
        let id = index["rule-providers"][0]["id"].as_str().unwrap();
        let detail = rule_index(&raw, &patch, Some(("rule-providers".into(), id.into()))).unwrap();
        assert_eq!(detail["item"], full["rule-providers"][0]);
        assert!(rule_index(&raw, &patch, Some(("proxies".into(), "c:0:P".into()))).is_err());
    }

    #[test]
    fn removed_fields_do_not_recreate_missing_containers() {
        let raw =
            json!({"proxies":[{"type":"ss","name":"A","ws-opts":{"headers":{"Host":"old"}}}]});
        let mut item = view(&raw, &Value::Null).unwrap()["proxies"][0].clone();
        item["value"]["ws-opts"]["headers"] = json!({});
        let change = change(
            &raw,
            &Value::Null,
            &json!({"section":"proxies","kind":"edit","id":item["id"],"value":item["value"]}),
        )
        .unwrap();
        assert_eq!(merged(&raw, &change)["proxies"][0], item["value"]);
        let fresh = json!({"proxies":[{"type":"ss","name":"A"}]});
        assert_eq!(merged(&fresh, &change), fresh);
    }

    #[test]
    fn renames_resolve_references_without_freezing_them() {
        let raw = json!({"proxies":[{"name":"A","type":"direct"},{"name":"B","type":"ss","dialer-proxy":"A"}],
            "proxy-groups":[{"name":"G","type":"select","proxies":["A","DIRECT"]}],
            "rules":["DOMAIN,A,G","IP-CIDR,1.2.3.4/32, A ,no-resolve","MATCH,G"],
            "sub-rules":{"G":["MATCH,A"]},"proxy-providers":{"p":{"proxy":"G"}}});
        let base = view(&raw, &Value::Null).unwrap();
        let rename = |patch: &Value, section: &str, new: &str| {
            let item = &view(&raw, patch).unwrap()[section][0];
            let mut value = item["value"].clone();
            value["name"] = json!(new);
            change(
                &raw,
                patch,
                &json!({"section":section,"kind":"edit","id":item["id"],"value":value}),
            )
            .unwrap()
        };
        let patch = rename(&Value::Null, "proxies", "A2");
        let patch = rename(&patch, "proxy-groups", "G2");
        let mut selected = super::super::Selection::default();
        selected.favorites.insert("A".into());
        selected.node_notes.insert(
            "A".into(),
            super::super::NodeNote {
                alias: "主力".into(),
                note: "晚高峰".into(),
            },
        );
        selected.home_groups = Some(vec!["G".into(), "A".into()]);
        sync_preferences(&raw, &Value::Null, &patch, &mut selected).unwrap();
        assert!(selected.favorites.contains("A2"));
        assert_eq!(selected.node_notes["A2"].alias, "主力");
        assert_eq!(json!(selected.home_groups), json!(["G2", "A"]));
        selected.choices.insert("G".into(), "A".into());
        selected.sorts.insert("G".into(), "delay".into());
        sync_preferences(&raw, &Value::Null, &patch, &mut selected).unwrap();
        assert_eq!(selected.choices["G2"], "A2");
        assert_eq!(selected.sorts["G2"], "delay");
        sync_preferences(&raw, &patch, &Value::Null, &mut selected).unwrap();
        assert_eq!(selected.choices["G"], "A");
        assert_eq!(selected.sorts["G"], "delay");
        assert!(selected.favorites.contains("A"));
        assert_eq!(selected.node_notes["A"].note, "晚高峰");
        assert!(!selected.node_notes.contains_key("A2"));
        assert_eq!(json!(selected.home_groups), json!(["G", "A"]));
        let out = merged(&raw, &patch);
        assert_eq!(out["proxy-groups"][0]["proxies"], json!(["A2", "DIRECT"]));
        assert_eq!(
            out["rules"],
            json!([
                "DOMAIN,A,G2",
                "IP-CIDR,1.2.3.4/32, A2 ,no-resolve",
                "MATCH,G2"
            ])
        );
        assert_eq!(out["proxies"][1]["dialer-proxy"], "A2");
        assert_eq!(out["sub-rules"]["G"][0], "MATCH,A2");
        assert_eq!(out["proxy-providers"]["p"]["proxy"], "G2");
        let del = json!({"section":"proxies","kind":"delete","id":base["proxies"][0]["id"]});
        assert_eq!(change(&raw, &patch, &del).unwrap_err(), REFERENCED);
        let patch=change(&raw,&patch,&json!({"section":"rules","kind":"edit","id":base["rules"][0]["id"],"value":"DOMAIN,test,G2"})).unwrap();
        let patch = change(
            &raw,
            &patch,
            &json!({"section":"proxy-groups","kind":"reset"}),
        )
        .unwrap();
        assert_eq!(merged(&raw, &patch)["rules"][0], "DOMAIN,test,G");
        assert_eq!(merged(&raw, &patch)["proxy-groups"][0]["proxies"][0], "A2");
    }

    #[test]
    fn repeated_rules_keep_their_own_ids_and_moves_are_sparse() {
        let raw = json!({"rules":["DOMAIN,a,A","DOMAIN,a,A","DOMAIN,b,B","MATCH,DIRECT"]});
        let ids = view(&raw, &Value::Null).unwrap();
        let first = &ids["rules"][0]["id"];
        let second = &ids["rules"][1]["id"];
        let third = &ids["rules"][2]["id"];
        assert_ne!(first, second);
        let mut patch = Value::Null;
        for action in [
            json!({"section":"rules","kind":"edit","id":second,"value":"DOMAIN,a,REJECT"}),
            json!({"section":"rules","kind":"delete","id":first}),
            json!({"section":"rules","kind":"move","id":third,"before":second}),
            json!({"section":"rules","kind":"add","value":"DOMAIN,local,DIRECT","before":third}),
        ] {
            patch = change(&raw, &patch, &action).unwrap();
        }
        assert!(!patch.to_string().contains("MATCH,DIRECT"));
        let fresh = json!({"rules":["DOMAIN,n,N","DOMAIN,a,A","DOMAIN,a,A","DOMAIN,b,B","DOMAIN,z,Z","MATCH,DIRECT"]});
        // 订阅更新插入新规则、删除重复项后，来源仍须对应生效列表里的准确位置。
        let local = apply(&mut fresh.clone(), &patch).unwrap();
        assert_eq!(local, [1, 2, 3]);
        assert_eq!(
            merged(&fresh, &patch)["rules"],
            json!([
                "DOMAIN,n,N",
                "DOMAIN,local,DIRECT",
                "DOMAIN,b,B",
                "DOMAIN,a,REJECT",
                "DOMAIN,z,Z",
                "MATCH,DIRECT"
            ])
        );
        let displayed = view(&fresh, &patch).unwrap();
        assert_eq!(displayed["rules"][1]["source"], "deleted");
        assert_eq!(displayed["rules"][2]["source"], "local");
        let local = &displayed["rules"][2]["id"];
        for id in [local, third, first, second] {
            patch = change(
                &fresh,
                &patch,
                &json!({"section":"rules","kind":"restore","id":id}),
            )
            .unwrap();
        }
        assert_eq!(merged(&fresh, &patch), fresh);
        assert_eq!(patch, json!({}));
    }

    #[test]
    fn disappearing_rows_are_not_replaced_by_neighbors() {
        let raw = json!({"rules":["DOMAIN,a,A","MATCH,DIRECT"]});
        let id = view(&raw, &Value::Null).unwrap()["rules"][0]["id"].clone();
        let patch = change(
            &raw,
            &Value::Null,
            &json!({"section":"rules","kind":"delete","id":id}),
        )
        .unwrap();
        let fresh = json!({"rules":["DOMAIN,b,B","MATCH,DIRECT"]});
        assert_eq!(merged(&fresh, &patch), fresh);
        assert!(
            change(
                &fresh,
                &patch,
                &json!({"section":"rules","kind":"edit","id":id,"value":"MATCH,A"})
            )
            .is_err()
        );
        let local = change(
            &raw,
            &patch,
            &json!({"section":"proxies","kind":"add","value":{"name":"x","type":"direct"}}),
        )
        .unwrap();
        let local = change(&raw, &local, &json!({"section":"rules","kind":"reset"})).unwrap();
        assert_eq!(merged(&raw, &local)["rules"], raw["rules"]);
        assert_eq!(merged(&raw, &local)["proxies"][0]["name"], "x");
    }
}
