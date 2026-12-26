//! 用隔离订阅和连接记录验证优先级、静态出口及配置只读约束。
use super::*;
use crate::config::execute_in;

/// 只有已确定的手动选择可以作为出口，不能把策略组本身计成代理流量。
#[test]
fn policies_follow_only_fixed_choices() {
    let config = json!({
        "proxies":[{"name":"HK","type":"ss"}],
        "proxy-groups":[
            {"name":"pick","type":"select","proxies":["HK","DIRECT"]},
            {"name":"auto","type":"url-test","proxies":["HK"]},
            {"name":"A","type":"select","proxies":["B"]},
            {"name":"B","type":"select","proxies":["A"]}
        ]
    });
    let selected = json!({"pick":"HK","auto":"HK"});
    assert_eq!(exit(&config, &selected, "pick"), Some("HK"));
    assert_eq!(exit(&config, &Value::Null, "pick"), None);
    assert_eq!(exit(&config, &selected, "auto"), None);
    assert_eq!(exit(&config, &selected, "A"), None);
    assert_eq!(
        exit(&config, &json!({"pick":"DIRECT"}), "pick"),
        Some("DIRECT")
    );
}

/// 候选之前的首条不确定规则阻止后续判断。历史缺少进程时也不能跳过集合内的进程条件。
#[test]
fn earlier_conditions_preserve_unknowns() {
    let mut sets = Sets::default();
    let dest = target("cdn.example.org").unwrap();
    let rows = json!([
        r"PROCESS-PATH,C:\private\app.exe,HK",
        "RULE-SET,local,HK",
        "MATCH,DIRECT"
    ]);
    let providers = json!({"local":{"behavior":"classical","type":"inline","payload":["PROCESS-NAME,web.exe"]}});
    let mut check = |start, process| {
        sets.earlier(
            &rows.as_array().unwrap()[start..],
            &providers,
            process,
            &dest,
        )
    };
    assert_eq!(check(0, Some("app.exe")), Some((1, "path")));
    assert_eq!(check(0, Some("web.exe")), Some((2, "earlier")));
    assert_eq!(check(1, None), Some((1, "process")));
    assert_eq!(check(0, Some("other.exe")), Some((3, "earlier")));
}

/// 复用真实配置索引版本；即使历史库不存在，也不能创建、写入或套用过期规则。
#[test]
fn sandbox_does_not_create_history_or_change_config() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage {
        settings: dir.path().join("settings.yml"),
        local: dir.path().join("data"),
    };
    let run =
        |request: Value| execute_in(&storage, serde_json::from_value(request).unwrap()).unwrap();
    let snapshot = run(
        json!({"action":"importFile","name":"Rules","content":"mixed-port: 18800\nproxies: [{name: node, type: direct}]\nrules: ['MATCH,DIRECT']\n"}),
    );
    let id = Uuid::parse_str(snapshot["profiles"][0]["id"].as_str().unwrap()).unwrap();
    let index = run(json!({"action":"enhancement","area":"ruleIndex","id":id}));
    let revision = index["view"]["revision"].as_str().unwrap();
    let draft = |position| Draft {
        kind: "DOMAIN-SUFFIX".into(),
        pattern: "example.org".into(),
        policy: "DIRECT".into(),
        position,
        days: 30,
    };
    let original = storage.override_bytes(id).unwrap();
    let estimate = inspect(&storage, id, revision, draft(1)).unwrap();
    assert_eq!(estimate["rows"], json!([]));
    assert_eq!(estimate["hasHistory"], false);
    assert_eq!(estimate["days"], 7);
    assert!(inspect(&storage, id, "outdated", draft(1)).is_err());
    assert!(inspect(&storage, id, revision, draft(3)).is_err());
    assert!(inspect(&storage, id, revision, draft(0)).is_err());
    assert!(!storage.local.join("connections.sqlite3").exists());
    assert_eq!(storage.override_bytes(id).unwrap(), original);
}
