//! 子规则和内联规则按原文及出现次数定位，内联节点按原始名称定位。
use super::{Delta, INVALID, Item, Position, Result, STALE, Section, Value};
use std::collections::{HashMap, HashSet, VecDeque};

/// 子规则和两类内联集合分别对应的 YAML 属性与行类型。
fn spec(key: &str) -> (&'static str, &'static str) {
    match key {
        "sub-rules" => ("rules", "rules"),
        "proxy-providers" => ("payload", "proxies"),
        _ => ("payload", "rules"),
    }
}

/// 展开有效行并保留独立的标识列表，避免在交给 Mihomo 的数组中混入 UI 元数据。
pub(super) fn project(key: &str, item: &mut Item, nested: Option<&Section>) -> Result<()> {
    let (field, kind) = spec(key);
    let empty = Section::default();
    let rules = nested
        .unwrap_or(&empty)
        .entries(kind, item.value.get(field))?;
    let mut ids = Vec::new();
    let mut origins = Vec::new();
    let mut lines = Vec::new();
    for row in rules.into_iter().filter(Item::active) {
        if kind == "proxies" {
            origins.push((row.source != "local").then(|| row.initial().to_owned()));
        } else if field == "rules" {
            ids.push(row.id);
        }
        lines.push(row.value);
    }
    if kind == "proxies" {
        item.payload_origins = Some(origins);
    }
    if nested.is_some() && item.source == "cloud" {
        item.original = Some(item.value.clone());
        item.source = "edited";
    }
    if !lines.is_empty() || item.value.get(field).is_some() {
        item.value[field] = Value::Array(lines);
    }
    if field == "rules" {
        item.rule_ids = Some(ids);
    }
    Ok(())
}

/// 直接调用接口时也允许只提交规则数组。优先匹配同文行，再将剩余的新项视作新增。
fn infer(kind: &str, lines: &[Value], current: &[Item]) -> Vec<Option<String>> {
    let mut lookup = HashMap::<&str, VecDeque<&String>>::new();
    for row in current.iter().filter(|r| r.active()) {
        if let Ok(text) = super::identity(kind, &row.value) {
            lookup.entry(text).or_default().push_back(&row.id);
        }
    }
    lines
        .iter()
        .map(|line| {
            lookup
                .get_mut(super::identity(kind, line).ok()?)?
                .pop_front()
                .cloned()
        })
        .collect()
}

/// 最长递增子序列中的云端条目无需固定顺序。其余行只写入前后锚点，保留未来新增的云端规则。
fn anchors(ids: &[String], origin: &HashMap<&str, usize>) -> HashSet<usize> {
    let mut tails = Vec::<(usize, usize)>::new();
    let mut prev = vec![None; ids.len()];
    for (i, key) in ids.iter().enumerate() {
        let Some(&rank) = origin.get(key.as_str()) else {
            continue;
        };
        let j = tails.partition_point(|(n, _)| *n < rank);
        prev[i] = j.checked_sub(1).map(|p| tails[p].1);
        if j == tails.len() {
            tails.push((rank, i));
        } else {
            tails[j] = (rank, i);
        }
    }
    let mut cursor = tails.last().map(|p| p.1);
    let mut result = HashSet::new();
    while let Some(i) = cursor {
        result.insert(i);
        cursor = prev[i];
    }
    result
}

/// 已通过原文及本地增量的版本检查。即使在窗口里改了节点名称，也按打开时的行号定位。
fn proxy_ids(order: &Value, rows: &[Item]) -> Result<Vec<Option<String>>> {
    let indices: Vec<Option<usize>> = serde_json::from_value(order.clone()).map_err(|_| INVALID)?;
    let active: Vec<_> = rows.iter().filter(|row| row.active()).collect();
    indices
        .into_iter()
        .map(|index| {
            index
                .map(|i| {
                    active
                        .get(i)
                        .map(|row| row.id.clone())
                        .ok_or_else(|| STALE.to_owned())
                })
                .transpose()
        })
        .collect()
}

/// 只接受当前组内的稳定 ID。跨组 ID、重复 ID 和过期 ID 一律拒绝。
pub(super) fn save(
    key: &str,
    section: &mut Section,
    item: &Item,
    value: &mut Value,
    change: &Value,
) -> Result<()> {
    let (field, kind) = spec(key);
    let original = item.original.as_ref().unwrap_or(&item.value);
    if field == "payload" {
        if item.value.get(field) == value.get(field) {
            return Ok(());
        }
        // 恢复原列表时清除行差量，不能把改过名的节点重新当成本地新建节点。
        // 删除整个备用列表或新增原本不存在的字段时，直接记录该字段。
        if value.get(field) == original.get(field)
            || !value[field].is_array()
            || !item.value[field].is_array()
            || !original[field].is_array()
        {
            section.nested.remove(&item.id);
            return Ok(());
        }
    }
    let base = Section::default().entries(kind, original.get(field))?;
    let current = section.nested.entry(item.id.clone()).or_default();
    let rows = current.entries(kind, original.get(field))?;
    let lines = value[field].as_array().ok_or(INVALID)?;
    let provided = &change["value"]["ruleIds"];
    let requested: Vec<Option<String>> = if field == "rules" && !provided.is_null() {
        serde_json::from_value(provided.clone()).map_err(|_| INVALID)?
    } else if kind == "proxies" && !change["payloadIndices"].is_null() {
        proxy_ids(&change["payloadIndices"], &rows)?
    } else {
        infer(kind, lines, &rows)
    };
    if requested.len() != lines.len() {
        return Err(INVALID.into());
    }
    let lookup: HashMap<_, _> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut order = Vec::with_capacity(lines.len());
    let mut seen = HashSet::new();
    for (line, id) in lines.iter().zip(requested) {
        let id = match id {
            Some(id) => {
                let old = lookup.get(id.as_str()).ok_or(STALE)?;
                if old.source == "local" {
                    current.added.insert(id.clone(), line.clone());
                } else {
                    current.deleted.remove(&id);
                    let raw = old.original.as_ref().unwrap_or(&old.value);
                    let prev = current.edits.remove(&id);
                    if let Some(delta) = Delta::edit(Some(raw), Some(&old.value), Some(line), prev)
                    {
                        current.edits.insert(id.clone(), delta);
                    }
                }
                id
            }
            None => {
                let id = format!("l:{}:", uuid::Uuid::new_v4());
                current.added.insert(id.clone(), line.clone());
                id
            }
        };
        if !seen.insert(id.clone()) {
            return Err(STALE.into());
        }
        order.push(id);
    }
    for old in &rows {
        if old.active() && !seen.contains(&old.id) {
            current.added.remove(&old.id);
            current.edits.remove(&old.id);
            if old.source != "local" {
                current.deleted.insert(old.id.clone());
            }
        }
    }
    let old_order = rows.iter().filter(|r| r.active()).map(|r| &r.id);
    if !old_order.eq(order.iter()) {
        // 已从上游消失的云端行暂时不参与排序，保留它以前的局部偏好。
        current
            .positions
            .retain(|p| !lookup.contains_key(p.id.as_str()));
        let ranks = base
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect();
        let fixed = anchors(&order, &ranks);
        let mut positions = Vec::new();
        let mut before = None;
        for (i, id) in order.iter().enumerate().rev() {
            if fixed.contains(&i) {
                before = Some(id.clone());
            } else {
                positions.push(Position {
                    id: id.clone(),
                    before: before.clone(),
                    after: i.checked_sub(1).map(|j| order[j].clone()),
                });
            }
        }
        current.positions.extend(positions.into_iter().rev());
    }
    if current.empty() {
        section.nested.remove(&item.id);
    }
    // 内部条目已单独记录，外层 Delta 只保存集合参数。
    value[field] = item.value[field].clone();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{apply, change, view};
    use super::*;
    use serde_json::json;

    /// 内联节点改名及参数调整必须跟随原节点，其他凭据不能出现在本地增量里。
    #[test]
    fn inline_entries_follow_cloud() {
        let mut data = json!({
            "proxy-providers":{"p":{"type":"inline","payload":[
                {"name":"one","type":"ss","password":"old-secret","port":8080},
                {"name":"two","type":"direct"}]}},
            "rule-providers":{"r":{"type":"inline","behavior":"domain","payload":["a.test","b.test"]}}
        });
        let initial = view(&data, &Value::Null).unwrap();
        let proxy = &initial["proxy-providers"][0];
        let mut next = proxy["value"].clone();
        next["payload"][0]["port"] = json!(9000);
        next["payload"][0]["name"] = json!("new");
        let patch = change(&data,&Value::Null,&json!({
            "section":"proxy-providers","kind":"edit","id":proxy["id"],"value":next,"payloadIndices":[0,1]
        })).unwrap();
        assert!(!patch.to_string().contains("secret"));
        let edited = view(&data, &patch).unwrap();
        assert_eq!(
            edited["proxy-providers"][0]["payloadOrigins"],
            json!(["one", "two"])
        );
        let cleared = change(
            &data,
            &patch,
            &json!({
                "section":"proxy-providers","kind":"edit","id":proxy["id"],"value":proxy["value"]
            }),
        )
        .unwrap();
        assert_eq!(cleared, json!({}));
        let rule = &initial["rule-providers"][0];
        let mut next = rule["value"].clone();
        next["payload"] = json!(["c.test", "b.test"]);
        let patch = change(
            &data,
            &patch,
            &json!({
                "section":"rule-providers","kind":"edit","id":rule["id"],"value":next
            }),
        )
        .unwrap();
        data["proxy-providers"]["p"]["payload"][0]["password"] = json!("fresh");
        data["proxy-providers"]["p"]["payload"][1]["udp"] = json!(true);
        data["rule-providers"]["r"]["payload"] = json!(["a.test", "b.test", "d.test"]);
        apply(&mut data, &patch).unwrap();
        let nodes = &data["proxy-providers"]["p"]["payload"];
        assert_eq!(
            nodes[0],
            json!({"name":"new","type":"ss","password":"fresh","port":9000})
        );
        assert_eq!(nodes[1]["udp"], true);
        assert_eq!(
            data["rule-providers"]["r"]["payload"],
            json!(["c.test", "b.test", "d.test"])
        );
    }

    /// 恢复值应使用编辑器中看得见的集合名称，行号仍绑定原始云端表达式。
    #[test]
    fn alias_and_identity_are_independent() {
        let data = json!({"rule-providers":{"r":{"type":"inline","behavior":"domain","payload":["x"]}},
            "sub-rules":{"work":["RULE-SET,r,DIRECT","MATCH,DIRECT"]}});
        let patch = change(
            &data,
            &Value::Null,
            &json!({
                "section":"rule-providers","kind":"edit","id":"c:0:r",
                "value":{"name":"new","type":"inline","behavior":"domain","payload":["x"]}
            }),
        )
        .unwrap();
        let patch = change(
            &data,
            &patch,
            &json!({
                "section":"sub-rules","kind":"edit","id":"c:0:work",
                "value":{"name":"other","rules":["RULE-SET,new,DIRECT","MATCH,DIRECT"]}
            }),
        )
        .unwrap();
        let display = view(&data, &patch).unwrap();
        let row = &display["sub-rules"][0];
        assert_eq!(row["original"]["rules"][0], "RULE-SET,new,DIRECT");
        assert_eq!(row["originalRuleIds"][0], "c:0:RULE-SET,r,DIRECT");
        assert_eq!(row["ruleIds"], row["originalRuleIds"]);
    }

    /// 重排、重复规则、编辑和删除分别跟踪，云端新规则和未改动的规则仍会更新。
    #[test]
    fn sparse_edits_survive_new_cloud_rules() {
        let data = json!({"sub-rules":{"work":["DOMAIN,a,DIRECT","DOMAIN,a,DIRECT","DOMAIN,b,DIRECT","MATCH,DIRECT"]}});
        let snapshot = view(&data, &Value::Null).unwrap();
        let row = &snapshot["sub-rules"][0];
        let ids = &row["ruleIds"];
        let patch=change(&data,&Value::Null,&json!({"section":"sub-rules","kind":"edit","id":row["id"],
            "value":{"name":"work","ruleIds":[ids[2],ids[1],null,ids[3]],"rules":["DOMAIN,b,DIRECT","DOMAIN,a,REJECT","DOMAIN,x,DIRECT","MATCH,DIRECT"]}})).unwrap();
        assert!(!patch.to_string().contains("\"rules\":{\"op\":\"set\""));
        let mut result = data.clone();
        apply(&mut result, &patch).unwrap();
        assert_eq!(
            result["sub-rules"]["work"],
            json!([
                "DOMAIN,b,DIRECT",
                "DOMAIN,a,REJECT",
                "DOMAIN,x,DIRECT",
                "MATCH,DIRECT"
            ])
        );
        let mut later = data.clone();
        later["sub-rules"]["work"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!("DOMAIN,new,DIRECT"));
        apply(&mut later, &patch).unwrap();
        assert_eq!(later["sub-rules"]["work"].as_array().unwrap().len(), 5);
        assert!(
            later["sub-rules"]["work"]
                .as_array()
                .unwrap()
                .contains(&json!("DOMAIN,new,DIRECT"))
        );
        let restored=change(&data,&patch,&json!({"section":"sub-rules","kind":"edit","id":row["id"],"value":{"name":"work","rules":data["sub-rules"]["work"],"ruleIds":ids}})).unwrap();
        assert_eq!(restored, json!({}));
    }

    /// 未经服务器签发的行号不能替换别的子规则。
    #[test]
    fn unknown_rule_id_rejected() {
        let data = json!({"sub-rules":{"work":["MATCH,DIRECT"]}});
        assert!(
            change(
                &data,
                &Value::Null,
                &json!({"section":"sub-rules","kind":"edit","id":"c:0:work",
            "value":{"name":"work","rules":["MATCH,REJECT"],"ruleIds":["l:other:"]}})
            )
            .is_err()
        );
    }
}
