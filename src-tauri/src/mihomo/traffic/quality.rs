//! 节点质量只记录客户端发起且实际返回的测速，不采集轮询快照中的重复值。
use super::{
    Result,
    storage::{FILE, open},
};
use crate::config::delay::Target;
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};
use uuid::Uuid;

const ERROR: &str = "无法访问节点测速历史";
/// 卡片缓存只保留两小时，质量分析仍按用户选择的天数独立归档。
const CACHE_MS: i64 = 2 * 3_600_000;

/// 只读取当前订阅未过期的手测，旧版本仅有分组历史，不能据此推断同名节点的来源。
pub(crate) fn recent(local: &Path, id: Uuid) -> Result<HashMap<Uuid, (i64, Option<i64>)>> {
    let mut samples = HashMap::new();
    if local.join(FILE).exists() {
        let now = chrono::Utc::now().timestamp_millis();
        let db = open(local)?;
        let mut stmt = db.prepare(
            "SELECT scope,tested,delay FROM node_delay WHERE profile=? AND tested>? AND tested<=?"
        ).map_err(|_| ERROR)?;
        let mut rows = stmt
            .query(params![id.as_bytes(), now - CACHE_MS, now])
            .map_err(|_| ERROR)?;
        while let Some(row) = rows.next().map_err(|_| ERROR)? {
            let key = Uuid::from_bytes(row.get(0).map_err(|_| ERROR)?);
            samples.insert(
                key,
                (
                    row.get(1).map_err(|_| ERROR)?,
                    row.get(2).map_err(|_| ERROR)?,
                ),
            );
        }
    }
    Ok(samples)
}

/// 完整地址可能携带用户参数，仅存摘要和便于辨认的主机名。
#[derive(Clone)]
pub(crate) struct Destination {
    key: [u8; 32],
    host: String,
}

impl Destination {
    /// 不同超时时限会影响成功率，因此和目标一起区分样本。
    pub(crate) fn new(url: &str, timeout: u64) -> Self {
        let host = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        Self {
            key: Sha256::new()
                .chain_update(timeout.to_be_bytes())
                .chain_update(url)
                .finalize()
                .into(),
            host,
        }
    }
}

/// 原有 IPC 数组与同序目标，服务端不直接写用户数据库。
pub(crate) struct Batch {
    pub values: Value,
    pub targets: Vec<Destination>,
}

/// 区分真正的组、虚拟 GLOBAL 和没有组的订阅，避免明文保留节点名。
fn node_key(group: Option<&str>, name: &str) -> [u8; 32] {
    Sha256::digest(json!([group, name]).to_string()).into()
}

impl Batch {
    /// 离线一次只加载静态叶子节点，各项共用同一个测速目标。
    pub(crate) fn uniform(values: Value, target: &Target) -> Self {
        let count = values.as_array().map_or(0, Vec::len);
        Self {
            values,
            targets: vec![Destination::new(&target.url, target.timeout); count],
        }
    }

    /// 已安装的 Windows 服务只返回延迟。动态集合有多个可能目标时，不推测真实域名，
    /// 按本次健康检查配置的摘要隔离，避免改动管道或要求用户重装服务。
    #[cfg(windows)]
    pub(crate) fn service(
        values: Value,
        data: &Value,
        names: &[String],
        group: Option<&str>,
        options: &crate::config::delay::Options,
    ) -> Self {
        let group = group.map(|g| if g == "\0global" { "GLOBAL" } else { g });
        let base = options
            .resolve(data, group, None)
            .ok()
            .map(|t| Destination::new(&t.url, t.timeout));
        let mut keys = Vec::new();
        for (provider, _) in data["proxy-providers"].as_object().into_iter().flatten() {
            if let Ok(t) = options.resolve(data, group, Some(provider)) {
                keys.push((provider, Destination::new(&t.url, t.timeout).key));
            }
        }
        let dynamic = if let Some(t) = &base
            && keys.iter().all(|(_, key)| key == &t.key)
        {
            t.clone()
        } else {
            Destination {
                key: Sha256::digest(json!([base.as_ref().map(|t| t.key), keys]).to_string()).into(),
                host: String::new(),
            }
        };
        let targets = names
            .iter()
            .map(|name| {
                if let Some(t) = &base
                    && data["proxies"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|n| n["name"] == *name))
                {
                    return t.clone();
                }
                dynamic.clone()
            })
            .collect();
        Self { values, targets }
    }

    /// 整批一次提交，未发出的节点、内核请求异常和未通过实例检查的批次不记失败。
    pub(crate) fn record(
        &self,
        local: &Path,
        id: Uuid,
        group: Option<&str>,
        names: &[String],
        scopes: &[Option<Uuid>],
    ) -> Result<i64> {
        let values = self.values.as_array().ok_or(ERROR)?;
        if names.len() != values.len() || self.targets.len() != values.len() {
            return Err(ERROR.into());
        }
        let mut db = open(local)?;
        let now = chrono::Utc::now().timestamp_millis();
        let tx = db.transaction().map_err(|_| ERROR)?;
        {
            let mut stmt=tx.prepare("INSERT INTO node_quality(profile,node,target,host,tested,delay) VALUES (?,?,?,?,?,?)").map_err(|_|ERROR)?;
            // 仅缓存内核实际返回的值，重测失败也要覆盖之前的成功结果。
            let mut cache = tx.prepare(
                "INSERT INTO node_delay(profile,scope,tested,delay) VALUES(?,?,?,?)
                 ON CONFLICT(profile,scope) DO UPDATE SET tested=excluded.tested,delay=excluded.delay"
            ).map_err(|_| ERROR)?;
            for (index, ((name, target), v)) in
                names.iter().zip(&self.targets).zip(values).enumerate()
            {
                let ms = match v {
                    Value::Null => None,
                    _ => Some(v.as_i64().filter(|v| *v > 0).ok_or(ERROR)?),
                };
                stmt.execute(params![
                    id.as_bytes(),
                    node_key(group, name),
                    target.key,
                    target.host,
                    now,
                    ms
                ])
                .map_err(|_| ERROR)?;
                if let Some(Some(scope)) = scopes.get(index) {
                    cache
                        .execute(params![id.as_bytes(), scope.as_bytes(), now, ms])
                        .map_err(|_| ERROR)?;
                }
            }
        }
        tx.commit().map_err(|_| ERROR)?;
        Ok(now)
    }
}

/// 每个测速目标独立统计。时间为 UTC 毫秒，失败样本保留时间但没有延迟值。
#[derive(Serialize)]
struct Series {
    host: String,
    points: Vec<(i64, Option<i64>)>,
}

/// 最近使用的目标排在首位，多个批次在同一毫秒完成时用自增序号稳定排序。
pub(crate) fn query(
    local: &Path,
    id: Uuid,
    group: Option<&str>,
    name: &str,
    hours: u64,
) -> Result<Value> {
    let end = chrono::Utc::now().timestamp_millis();
    let start = end - hours as i64 * 3_600_000;
    let mut series = Vec::<Series>::new();
    if local.join(FILE).exists() {
        let db = open(local)?;
        let mut stmt = db
            .prepare(
                "SELECT target,host,tested,delay FROM node_quality
            WHERE profile=? AND node=? AND tested BETWEEN ? AND ? ORDER BY tested DESC,seq DESC",
            )
            .map_err(|_| ERROR)?;
        let mut indices = HashMap::new();
        let mut rows = stmt
            .query(params![id.as_bytes(), node_key(group, name), start, end])
            .map_err(|_| ERROR)?;
        while let Some(row) = rows.next().map_err(|_| ERROR)? {
            let key: [u8; 32] = row.get(0).map_err(|_| ERROR)?;
            let i = match indices.get(&key) {
                Some(&i) => i,
                None => {
                    let i = series.len();
                    indices.insert(key, i);
                    series.push(Series {
                        host: row.get(1).map_err(|_| ERROR)?,
                        points: Vec::new(),
                    });
                    i
                }
            };
            series[i].points.push((
                row.get(2).map_err(|_| ERROR)?,
                row.get(3).map_err(|_| ERROR)?,
            ));
        }
        for s in &mut series {
            s.points.reverse()
        }
    }
    Ok(json!({"start":start,"end":end,"series":series}))
}

/// 缩短保留时间和定时清理共用该入口，不改变连接、流量或图标数据。
pub(crate) fn prune(local: &Path, cutoff: i64) -> Result<()> {
    if local.join(FILE).exists() {
        let db = open(local)?;
        let now = chrono::Utc::now().timestamp_millis();
        db.execute(
            "DELETE FROM node_delay WHERE tested<=? OR tested>?",
            params![now - CACHE_MS, now],
        )
        .map_err(|_| ERROR)?;
        db.execute("DELETE FROM node_quality WHERE tested < ?", [cutoff])
            .map_err(|_| ERROR)?;
    }
    Ok(())
}

/// 手动清空只作用于当前确认的订阅，其他订阅继续保留各自的测速记录。
pub(crate) fn clear(local: &Path, id: Uuid) -> Result<()> {
    if local.join(FILE).exists() {
        open(local)?
            .execute("DELETE FROM node_quality WHERE profile=?", [id.as_bytes()])
            .map_err(|_| ERROR)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 重新打开数据库只恢复两小时内的最后一次结果。过期不影响原始手测历史。
    #[test]
    fn cache_restores_latest_result_without_copying_group_history() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let id = Uuid::new_v4();
        let key = Uuid::new_v4();
        let target = Target {
            url: "http://127.0.0.1/check".into(),
            timeout: 5000,
        };
        let write = |group, ms| {
            Batch::uniform(ms, &target)
                .record(local, id, Some(group), &["one".into()], &[Some(key)])
                .unwrap()
        };
        let tested = write("A", json!([63]));
        assert_eq!(recent(local, id).unwrap()[&key], (tested, Some(63)));
        assert!(recent(local, Uuid::new_v4()).unwrap().is_empty());
        assert_eq!(
            query(local, id, Some("B"), "one", 24).unwrap()["series"],
            json!([])
        );
        let later = write("B", json!([null]));
        assert_eq!(recent(local, id).unwrap()[&key], (later, None));
        let db = open(local).unwrap();
        db.execute("UPDATE node_delay SET tested=tested-?", [CACHE_MS])
            .unwrap();
        assert!(recent(local, id).unwrap().is_empty());
        prune(local, later - 86_400_000).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM node_delay", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            query(local, id, Some("A"), "one", 24).unwrap()["series"][0]["points"][0][1],
            63
        );
    }

    /// 组、订阅、目标和超时独立。未测试不是失败，单节点失败也不应丢弃同批的成功结果。
    #[test]
    fn history_separates_scopes_and_redacts_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let id = Uuid::new_v4();
        let names = ["a".to_owned(), "b".to_owned()];
        let target = Target {
            url: "https://test.example/check?key=private".into(),
            timeout: 5000,
        };
        let read = |profile, group, name| {
            query(local, profile, group, name, 24).unwrap()["series"].clone()
        };
        assert_eq!(read(id, None, "a"), json!([]));
        assert!(!local.join(FILE).exists());
        let batch = Batch::uniform(json!([38, null]), &target);
        batch.record(local, id, None, &names, &[]).unwrap();
        batch.record(local, id, Some("g"), &names, &[]).unwrap();
        Batch::uniform(json!([null, 44]), &target)
            .record(local, id, None, &names, &[])
            .unwrap();
        assert_eq!(read(id, None, "a")[0]["points"][0][1], 38);
        assert!(read(id, None, "a")[0]["points"][1][1].is_null());
        assert_eq!(read(id, None, "b")[0]["points"][1][1], 44);
        assert_eq!(
            read(id, Some("g"), "a")[0]["points"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(read(Uuid::new_v4(), None, "a"), json!([]));
        Batch::uniform(
            json!([57]),
            &Target {
                timeout: 1000,
                ..target
            },
        )
        .record(local, id, None, &names[..1], &[])
        .unwrap();
        let series = read(id, None, "a");
        assert_eq!(series.as_array().unwrap().len(), 2);
        assert_eq!(series[0]["host"], "test.example");
        assert_eq!(series[0]["points"][0][1], 57);
        assert!(!series.to_string().contains("private"));
        assert!(batch.record(local, id, None, &names[..1], &[]).is_err());
    }

    /// 查询立即执行窗口限制。到期和手动清除不影响其他订阅或流量表。
    #[test]
    fn retention_and_clear_are_independent() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let batch = Batch::uniform(
            json!([19]),
            &Target {
                url: "http://localhost".into(),
                timeout: 1000,
            },
        );
        for id in [a, b] {
            batch.record(local, id, None, &["one".into()], &[]).unwrap();
        }
        let db = open(local).unwrap();
        db.execute("INSERT INTO traffic_hours VALUES(1,2,3,4,5)", [])
            .unwrap();
        db.execute(
            "UPDATE node_quality SET tested=tested-172800000 WHERE profile=?",
            [a.as_bytes()],
        )
        .unwrap();
        assert_eq!(
            query(local, a, None, "one", 24).unwrap()["series"],
            json!([])
        );
        assert_eq!(
            query(local, a, None, "one", 72).unwrap()["series"][0]["points"][0][1],
            19
        );
        prune(local, chrono::Utc::now().timestamp_millis() - 86_400_000).unwrap();
        assert_eq!(
            query(local, a, None, "one", 72).unwrap()["series"],
            json!([])
        );
        batch.record(local, a, None, &["one".into()], &[]).unwrap();
        clear(local, a).unwrap();
        assert_eq!(
            query(local, a, None, "one", 72).unwrap()["series"],
            json!([])
        );
        assert_eq!(
            query(local, b, None, "one", 24).unwrap()["series"][0]["points"][0][1],
            19
        );
        assert_eq!(
            db.query_row("SELECT down FROM traffic_hours", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
    }
}
