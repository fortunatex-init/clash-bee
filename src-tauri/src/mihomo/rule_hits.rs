//! 只对照内核已经报告的命中，不执行正则、DNS 查询或另一套规则引擎。
use crate::subscriptions::rule_target;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

/// 顺序与分流规则页一致，从 1 开始。摘要仅用于本机统计，不进入连接详情。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub(super) struct Hit {
    pub position: usize,
    pub local: bool,
    #[serde(skip)]
    pub fingerprint: [u8; 32],
}

/// 规则名、条件和首个策略三者必须一致。重复项和子规则用 None 标记为不可定位。
#[derive(Default, PartialEq)]
pub(crate) struct Index {
    pub(super) profile: Uuid,
    /// 标识构建此实例时的完整主规则顺序，独立于只统计唯一命中的索引。
    pub(super) order: String,
    hits: HashMap<Key, Option<Hit>>,
}

#[derive(Hash, Eq, PartialEq)]
struct Key {
    kind: String,
    payload: String,
    policy: String,
}

impl Key {
    /// 内核使用 ProcessName 等名称，配置使用 PROCESS-NAME。正则、Unix 路径和策略保留大小写。
    fn new(kind: &str, payload: &str, policy: &str) -> Self {
        let kind = kind.trim().replace('-', "").to_ascii_uppercase();
        let kind = match kind.as_str() {
            "IPCIDR6" => "IPCIDR".to_owned(),
            _ => kind,
        };
        let payload = match kind.as_str() {
            "MATCH" => String::new(),
            "DOMAIN" | "DOMAINSUFFIX" | "DOMAINKEYWORD" => payload.to_ascii_lowercase(),
            "PROCESSNAME" | "PROCESSPATH" if cfg!(windows) => payload.to_ascii_lowercase(),
            _ => payload.to_owned(),
        };
        Self {
            kind,
            payload,
            policy: policy.to_owned(),
        }
    }

    /// 复用分流规则页解析器，不把 no-resolve 等尾部选项当作策略。
    fn parse(rule: &Value) -> Option<Self> {
        let (kind, rest) = rule.as_str()?.split_once(',')?;
        let kind = kind.trim().to_ascii_uppercase();
        let (payload, policy) = rule_target(&kind, rest)?;
        Some(Self::new(&kind, payload.trim(), policy.trim()))
    }
}

impl Index {
    /// 保留主规则顺序。子规则不在主表中展示，和主规则相同也不能冒认其编号。
    pub(super) fn new(profile: Uuid, data: &Value, local: &[usize]) -> Self {
        let rules = data["rules"].as_array().into_iter().flatten();
        let mut index = Self {
            profile,
            order: crate::config::enhancements::rule_order(rules.clone()),
            ..Default::default()
        };
        for (i, row) in rules.enumerate() {
            if let Some(key) = Key::parse(row) {
                let local = local.binary_search(&i).is_ok();
                index
                    .hits
                    .entry(key)
                    .and_modify(|hit| *hit = None)
                    .or_insert(Some(Hit {
                        position: i + 1,
                        local,
                        // 不包含行号，插入或排序不丢失统计。策略、参数或来源改变则作为新规则。
                        fingerprint: Sha256::new()
                            .chain_update([u8::from(local)])
                            .chain_update(row.as_str().unwrap_or_default().trim().as_bytes())
                            .finalize()
                            .into(),
                    }));
            }
        }
        if let Some(groups) = data["sub-rules"].as_object() {
            for group in groups.values().filter_map(Value::as_array) {
                for key in group.iter().filter_map(Key::parse) {
                    index.hits.remove(&key);
                }
            }
        }
        index
    }

    /// Mihomo 逆序返回代理链，最后一项是规则选中的策略，第一项才是实际出口。
    pub(super) fn lookup(&self, kind: &str, payload: &str, policy: &str) -> Option<Hit> {
        if kind.is_empty()
            || policy.is_empty()
            || (payload.is_empty() && !kind.eq_ignore_ascii_case("match"))
        {
            return None;
        }
        self.hits
            .get(&Key::new(kind, payload, policy))
            .copied()
            .flatten()
    }

    /// 历史统计只关联当前仍能唯一定位的主规则，不通过旧行号猜测新归属。
    pub(super) fn unique(&self) -> impl Iterator<Item = &Hit> {
        self.hits.values().flatten()
    }

    /// 仅给当前实例的实时连接补充已核实的命中，不向页面传递规则原文。
    pub(super) fn annotate(&self, snapshot: &mut Value) {
        let Some(rows) = snapshot
            .get_mut("connections")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        for row in rows {
            let Some(object) = row.as_object_mut() else {
                continue;
            };
            object.remove("ruleHit");
            let policy = row["chains"]
                .as_array()
                .and_then(|chain| chain.last())
                .and_then(Value::as_str);
            if let Some(hit) = self.lookup(
                row["rule"].as_str().unwrap_or_default(),
                row["rulePayload"].as_str().unwrap_or_default(),
                policy.unwrap_or_default(),
            ) {
                row["ruleHit"] = json!(hit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 条件相同但策略不同可由代理链消歧，完全重复或来自子规则不能猜测。
    #[test]
    fn only_unique_matches_are_annotated() {
        let index = Index::new(
            Uuid::nil(),
            &json!({
              "rules":["PROCESS-NAME,wx.exe,Group","DOMAIN-SUFFIX,example.com,DIRECT",
                "DOMAIN-SUFFIX,example.com,Group","DOMAIN,a,DIRECT","DOMAIN,a,DIRECT",
                "DOMAIN,b,DIRECT","MATCH,DIRECT"],
              "sub-rules":{"test":["DOMAIN,b,DIRECT"]}
            }),
            &[0],
        );
        let mut snapshot = json!({"connections":[
          {"rule":"ProcessName","rulePayload":"wx.exe","chains":["Tokyo","Group"]},
          {"rule":"DomainSuffix","rulePayload":"example.com","chains":["DIRECT"]},
          {"rule":"Match","chains":["DIRECT"]},
          {"rule":"Domain","rulePayload":"a","chains":["DIRECT"],"ruleHit":{"position":99}},
          {"rule":"Domain","rulePayload":"b","chains":["DIRECT"]},
          {"rule":"ProcessName","rulePayload":"wx.exe","chains":["Group","Tokyo"]},
          {"rule":"ProcessName","chains":["Group"]},
          {"chains":["DIRECT"]}
        ]});
        index.annotate(&mut snapshot);
        let rows = snapshot["connections"].as_array().unwrap();
        assert_eq!(rows[0]["ruleHit"], json!({"position":1,"local":true}));
        assert_eq!(rows[1]["ruleHit"], json!({"position":2,"local":false}));
        assert_eq!(rows[2]["ruleHit"]["position"], 7);
        assert!(rows[3..].iter().all(|row| row.get("ruleHit").is_none()));
    }
}
