//! 对拟插入的主规则做离线推演。历史只提供原出口和样本，优先级按当前合并规则重新判断。
use super::{Decision, RuleCache, Target, condition, evaluate, rule_set, target};
use crate::{
    config::{Result, Storage, begin_change, enhancements, merged_rules},
    mihomo::traffic::history::{
        self,
        sandbox::{Sample, visit},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

/// 位置从 1 开始，前端只描述临时条件，不能传入待执行的配置或缓存路径。
#[derive(Deserialize)]
pub struct Draft {
    kind: String,
    pattern: String,
    policy: String,
    position: usize,
    days: u16,
}

/// 仅解析本地已明确选择的静态策略组，动态选点和循环引用不能推断最终节点。
fn exit<'a>(data: &'a Value, choices: &'a Value, mut policy: &'a str) -> Option<&'a str> {
    let mut seen = HashSet::new();
    while seen.insert(policy) {
        if matches!(policy, "DIRECT" | "REJECT" | "REJECT-DROP") {
            return Some(policy);
        }
        if let Some(node) = data["proxies"]
            .as_array()
            .and_then(|nodes| nodes.iter().find(|p| p["name"] == policy))
        {
            return match node["type"].as_str() {
                Some("direct") => Some("DIRECT"),
                Some("reject") => Some("REJECT"),
                Some("pass") | None => None,
                _ => Some(policy),
            };
        }
        let group = data["proxy-groups"]
            .as_array()?
            .iter()
            .find(|g| g["name"] == policy)?;
        if group["type"] != "select" {
            return None;
        }
        let members = group["proxies"].as_array()?;
        let choice = choices[policy].as_str().or_else(|| {
            (members.len() == 1 && group.get("use").is_none())
                .then(|| members[0].as_str())
                .flatten()
        })?;
        if !members.iter().any(|name| name == choice) {
            return None;
        }
        policy = choice;
    }
    None
}

/// 一次推演内只读一次同名集合，连同缓存不可用的结果一起复用。
#[derive(Default)]
struct Sets {
    cache: Option<RuleCache>,
    files: HashMap<String, Option<Arc<str>>>,
}

impl Sets {
    /// 仅检查候选规则之前的部分。前置规则命中后，新增规则不会改变这一条历史连接。
    fn earlier(
        &mut self,
        rules: &[Value],
        providers: &Value,
        process: Option<&str>,
        dest: &Target,
    ) -> Option<(usize, &'static str)> {
        for (i, row) in rules.iter().enumerate() {
            let Some(raw) = row.as_str() else {
                return Some((i + 1, "runtime"));
            };
            let decision = if let Some((kind, rest)) = raw.split_once(',')
                && kind.trim().eq_ignore_ascii_case("RULE-SET")
            {
                rule_set(
                    rest,
                    providers,
                    |name, p| {
                        self.files
                            .entry(name.to_owned())
                            .or_insert_with(|| self.cache.as_ref()?.read(p).map(Into::into))
                            .clone()
                    },
                    process,
                    dest,
                )
            } else {
                evaluate(raw, process, dest)
            };
            match decision {
                Ok(false) => continue,
                Ok(true) => return Some((i + 1, "earlier")),
                Err(reason) => return Some((i + 1, reason)),
            }
        }
        None
    }
}

impl Draft {
    /// 逐字段校验，避免把无效条件误报成没有连接命中。
    fn validate(&mut self, count: usize) -> Result<()> {
        self.pattern = self.pattern.trim().to_owned();
        if self.position == 0
            || self.position > count + 1
            || self.days == 0
            || self.policy.is_empty()
            || self.pattern.is_empty()
            || self.pattern.contains([',', '\n', '\r'])
        {
            return Err("请检查待测规则和插入位置".into());
        }
        match self.kind.as_str() {
            "DOMAIN" | "DOMAIN-SUFFIX" => {
                let Some(Target::Domain(host)) = target(&self.pattern) else {
                    return Err("请输入有效域名".into());
                };
                self.pattern = host;
            }
            "DOMAIN-KEYWORD" | "PROCESS-NAME" => (),
            _ => return Err("不支持的沙盘条件".into()),
        }
        Ok(())
    }

    /// 缺失进程或目标时保留不确定性；明确不匹配的连接不参与本次汇总。
    fn matches(&self, process: Option<&str>, dest: &Target) -> Decision {
        condition(&self.kind, &self.pattern, std::iter::empty(), process, dest)
    }
}

/// 规则和设置在同一配置版本下读取，耗时的历史扫描不占用网络开关与配置写入锁。
pub(in crate::config) fn inspect(
    storage: &Storage,
    id: Uuid,
    revision: &str,
    mut draft: Draft,
) -> Result<Value> {
    let (raw, selection, retention) = {
        let _guard = begin_change()?;
        let settings = storage.read_settings()?;
        if settings.active_profile != Some(id) {
            return Err("当前订阅已切换，请重新打开规则沙盘".into());
        }
        (
            storage.raw(id)?,
            storage.overrides::<Value>(id)?,
            settings.connection_retention_days.hours() as i64,
        )
    };
    if enhancements::revision(&raw, &selection["collections"], None)? != revision {
        return Err("规则已变化，请刷新后重试".into());
    }
    let (data, _) = merged_rules(&raw, &selection)?;
    let rules = data["rules"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    draft.validate(rules.len())?;
    let hours = retention.min(i64::from(draft.days) * 24);
    let since = history::cutoff(chrono::Utc::now().timestamp_millis(), hours) / 1000;
    let mut sets = Sets {
        cache: RuleCache::open(&storage.local, id, &data),
        ..Default::default()
    };
    let destination = exit(&data, &selection["choices"], &draft.policy);
    let mut rows = Vec::new();
    let mut has_history = false;
    visit(&storage.local, id, since, |sample: Sample| {
        has_history = true;
        let process = (!sample.process.is_empty()).then_some(sample.process.as_str());
        let dest = target(&sample.host).unwrap_or(Target::Absent);
        let (reason, blocker) = match draft.matches(process, &dest) {
            Ok(false) => return,
            Err(reason) => (reason, None),
            Ok(true) => {
                if let Some((position, reason)) = sets.earlier(
                    &rules[..draft.position - 1],
                    &data["rule-providers"],
                    process,
                    &dest,
                ) {
                    (reason, Some(position))
                } else {
                    let reason = match destination {
                        None => "policy",
                        Some(_)
                            if sample.node.is_empty()
                                || (sample.route == "other"
                                    && !matches!(
                                        sample.node.as_str(),
                                        "REJECT" | "REJECT-DROP"
                                    )) =>
                        {
                            "source"
                        }
                        Some(node) if node == sample.node => "same",
                        Some(_) => "changed",
                    };
                    (reason, None)
                }
            }
        };
        rows.push(json!({"sample":sample,"reason":reason,"blocker":blocker}));
    })?;
    Ok(json!({"rows":rows,"destination":destination,"hasHistory":has_history,"days":hours/24}))
}

#[cfg(test)]
mod tests;
