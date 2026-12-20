//! 应用分流和手工规则共用主规则增量、引用改名及事务校验。
use super::*;

/// 每个应用只选择一个策略，匹配进程路径，内核未返回路径时使用进程名。
#[derive(Deserialize, Serialize)]
struct Route {
    policy: String,
    targets: BTreeSet<String>,
}

/// 只返回当前可选名称，不把节点密码、提供者 URL 等详情发送到实时页面。
fn names<'a>(rows: &'a Rows, key: &str) -> Vec<&'a str> {
    rows[key]
        .iter()
        .filter(|row| row.active())
        .filter_map(|row| row.value["name"].as_str())
        .filter(|s| valid_field(s))
        .collect()
}

/// Mihomo 的进程规则以逗号分列，不将文件名中的分隔符当作额外参数。
fn valid_field(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.contains([',', '\r', '\n', '\0'])
}

/// 按归属还原面板选择。引用的节点或策略组改名时与规则编辑器显示一致。
pub(in crate::config) fn route_view(data: &Value, value: &Value) -> Result<Value> {
    let patch = parse(value)?;
    let rows = materialize(data, &patch)?;
    let aliases = aliases(&rows, false);
    let mut routes = BTreeMap::<&str, Route>::new();
    if let Some(section) = patch.get("rules") {
        for (id, app) in &section.applications {
            let mut rule = section.added.get(id).ok_or(BROKEN)?.clone();
            rewrite("rules", &mut rule, &aliases)?;
            let mut parts = rule.as_str().ok_or(BROKEN)?.split(',');
            let (Some("PROCESS-PATH" | "PROCESS-NAME"), Some(target), Some(policy), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(BROKEN.into());
            };
            let route = routes.entry(app).or_insert_with(|| Route {
                policy: policy.into(),
                targets: BTreeSet::new(),
            });
            route.targets.insert(target.into());
        }
    }
    // 冲突检查只需主规则中精确的进程名和路径。位置按实际生效顺序计，跳过已删除项。
    let mut rules = Vec::new();
    for (index, item) in rows["rules"]
        .iter()
        .filter(|item| item.active())
        .enumerate()
    {
        let Some(raw) = item.value.as_str() else {
            continue;
        };
        let kind = raw.split(',').next().unwrap_or_default().trim();
        if !kind.eq_ignore_ascii_case("PROCESS-NAME") && !kind.eq_ignore_ascii_case("PROCESS-PATH")
        {
            continue;
        }
        let mut rule = item.value.clone();
        rewrite("rules", &mut rule, &aliases)?;
        let mut parts = rule
            .as_str()
            .ok_or(BROKEN)?
            .split(',')
            .skip(1)
            .map(str::trim);
        if let (Some(target), Some(policy)) = (parts.next(), parts.next()) {
            let owner = patch
                .get("rules")
                .and_then(|section| section.applications.get(&item.id));
            rules.push(
                json!({"position":index+1, "path":kind.eq_ignore_ascii_case("PROCESS-PATH"),
                "target":target,"policy":policy,"owner":owner}),
            );
        }
    }
    Ok(
        json!({"groups":names(&rows,"proxy-groups"),"nodes":names(&rows,"proxies"),
        "routes":routes, "rules":rules}),
    )
}

/// 在内存中整组替换，外层通过一次写入和内核重载提交；失败时不会留下部分进程。
pub(super) fn replace(section: &mut Section, rows: &Rows, change: &Value) -> Result<()> {
    let app = change["appId"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(INVALID)?;
    let owned: Vec<_> = section
        .applications
        .iter()
        .filter(|(_, owner)| *owner == app)
        .map(|(id, _)| id.clone())
        .collect();
    for id in owned {
        section.clear(&id);
    }
    let value = change.get("route").ok_or(INVALID)?;
    if value.is_null() {
        return Ok(());
    }
    let Route { policy, targets } = serde_json::from_value(value.clone()).map_err(|_| INVALID)?;
    if targets.is_empty()
        || (policy != "DIRECT"
            && !["proxy-groups", "proxies"]
                .iter()
                .any(|key| names(rows, key).contains(&policy.as_str())))
    {
        return Err(INVALID.into());
    }
    let inverse = aliases(rows, true);
    let before = rows["rules"]
        .iter()
        .find(|r| r.active() && r.source != "local")
        .map(|r| r.id.clone());
    let mut positions = Vec::new();
    for target in targets {
        if !valid_field(&target) {
            return Err(INVALID.into());
        }
        let kind = if target.contains(['/', '\\']) {
            "PROCESS-PATH"
        } else {
            "PROCESS-NAME"
        };
        let mut rule = json!(format!("{kind},{target},{policy}"));
        rewrite("rules", &mut rule, &inverse)?;
        let id = format!("l:{}:", uuid::Uuid::new_v4());
        section.added.insert(id.clone(), rule);
        section.applications.insert(id.clone(), app.into());
        positions.push(Position {
            id,
            before: before.clone(),
            after: None,
        });
    }
    section.positions.splice(0..0, positions);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同一目标最后确认的应用优先，云端锚点消失也不能反转优先级，恢复后露出原规则。
    #[test]
    fn newest_route_precedes_overlapping_owners_after_refresh() {
        let raw = json!({"proxies":[{"name":"proxy","type":"ss"}],"rules":["MATCH,DIRECT"]});
        let route = |app: &str, policy: &str| {
            json!({"section":"rules","kind":"routeApp","appId":app,
            "route":{"policy":policy,"targets":["shared.exe"]}})
        };
        let one = change(&raw, &Value::Null, &route("one", "DIRECT")).unwrap();
        let both = change(&raw, &one, &route("two", "proxy")).unwrap();
        let updated = json!({"proxies":raw["proxies"],"rules":["MATCH,proxy"]});
        let info = route_view(&updated, &both).unwrap();
        assert_eq!(info["rules"][0]["owner"], "two");
        assert_eq!(info["rules"][1]["owner"], "one");
        let mut merged = updated.clone();
        apply(&mut merged, &both).unwrap();
        assert_eq!(merged["rules"][0], "PROCESS-NAME,shared.exe,proxy");
        let node = view(&updated, &both).unwrap()["proxies"][0]["id"].clone();
        let renamed = change(
            &updated,
            &both,
            &json!({"section":"proxies","kind":"edit","id":node,
            "value":{"name":"new name","type":"ss"}}),
        )
        .unwrap();
        assert_eq!(
            route_view(&updated, &renamed).unwrap()["routes"]["two"]["policy"],
            "new name"
        );
        let reset = change(
            &updated,
            &both,
            &json!({"section":"rules","kind":"routeApp","appId":"two","route":null}),
        )
        .unwrap();
        assert_eq!(reset, one);
    }

    /// 首位优先、刷新、改策略和恢复均不修改订阅或手工同名规则。
    #[test]
    fn application_rules_are_scoped_and_reversible() {
        let mut data = json!({"proxies":[{"name":"Tokyo","password":"private"}],
            "rules":["PROCESS-NAME,wx.exe,Tokyo","MATCH,DIRECT"]});
        let action = |app: &str, route: Value| json!({"section":"rules","kind":"routeApp","appId":app,"route":route});
        let manual = change(
            &data,
            &Value::Null,
            &json!({"section":"rules","kind":"add","value":"DOMAIN,test,DIRECT"}),
        )
        .unwrap();
        let route = json!({"policy":"DIRECT","targets":["wx.exe","wx.exe",r"C:\WX\Web.exe"]});
        let first = change(&data, &manual, &action("work", route.clone())).unwrap();
        data["rules"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!("DOMAIN,a,Tokyo"));
        let shown = route_view(&data, &first).unwrap();
        assert!(!shown.to_string().contains("private"));
        assert_eq!(
            shown["routes"]["work"]["targets"].as_array().unwrap().len(),
            2
        );
        let mut merged = data.clone();
        apply(&mut merged, &first).unwrap();
        assert_eq!(merged["rules"][0], r"PROCESS-PATH,C:\WX\Web.exe,DIRECT");
        assert_eq!(merged["rules"][1], "PROCESS-NAME,wx.exe,DIRECT");
        assert_eq!(merged["rules"][2], "DOMAIN,a,Tokyo");
        let next = change(
            &data,
            &first,
            &action("work", json!({"policy":"Tokyo","targets":["wx.exe"]})),
        )
        .unwrap();
        let other = change(
            &data,
            &next,
            &action("other", json!({"policy":"DIRECT","targets":["other"]})),
        )
        .unwrap();
        let reset = change(&data, &other, &action("work", Value::Null)).unwrap();
        assert_eq!(
            route_view(&data, &reset).unwrap()["routes"]["other"]["policy"],
            "DIRECT"
        );
        assert_eq!(
            change(&data, &reset, &action("other", Value::Null)).unwrap(),
            manual
        );
        for bad in [
            json!({"policy":"missing","targets":["wx.exe"]}),
            json!({"policy":"DIRECT","targets":["a","b,REJECT"]}),
        ] {
            assert!(change(&data, &first, &action("work", bad)).is_err());
        }
    }
}
