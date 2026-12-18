//! 从设置表单保存到实际运行配置的跨模块回归测试，不启动内核、系统代理或虚拟网卡。
use super::*;

/// 按单个字段编辑，避免在测试中绕过版本之外的类型检查、引用解析或差量逻辑。
fn set(
    data: &Value,
    patch: &Value,
    selected: &mut Selection,
    key: &str,
    value: Value,
) -> Result<Value> {
    change_settings(
        data,
        patch,
        &json!({"kind":"set","key":key,"value":value}),
        selected,
    )
}

/// 保存当前值、0、false 与空数组均为主动覆盖。新版订阅只接管未修改字段。
#[test]
fn explicit_values_survive_refresh_and_restore_one_at_a_time() {
    let mut profile = json!({"dns":{"cache-algorithm":"arc","cache-max-size":0,"fake-ip-ttl":7},
        "tun":{"dns-mode":"native","inet6-address":["fd10::1/126"],"enable":false},
        "global-ua":"old","etag-support":false,"extra":{"keep":true}});
    let mut selected = Selection::default();
    let mut patch = Value::Null;
    for (key, value) in [
        ("dns.cache-max-size", json!(0)),
        ("tun.inet6-address", json!([])),
        ("etag-support", json!(false)),
        ("inbound-mptcp", json!(true)),
        ("dns.cache-algorithm", json!("arc")),
    ] {
        patch = set(&profile, &patch, &mut selected, key, value).unwrap();
    }
    profile["dns"] = json!({"cache-algorithm":"lru","cache-max-size":260,"fake-ip-ttl":8});
    profile["tun"]["dns-mode"] = json!("disabled");
    profile["etag-support"] = json!(true);
    profile["global-ua"] = json!("new");
    let mut runtime = profile.clone();
    apply(&mut runtime, &json!({"advanced":patch})).unwrap();
    assert_eq!(
        runtime["dns"],
        json!({"cache-algorithm":"arc","cache-max-size":0,"fake-ip-ttl":8})
    );
    assert_eq!(
        runtime["tun"],
        json!({"dns-mode":"disabled","enable":false,"inet6-address":[]})
    );
    assert_eq!(runtime["global-ua"], "new");
    assert_eq!(runtime["etag-support"], false);
    assert_eq!(runtime["inbound-mptcp"], true);
    assert_eq!(runtime["extra"], profile["extra"]);
    let next = change_settings(
        &profile,
        &patch,
        &json!({"kind":"restore","key":"dns.cache-algorithm"}),
        &mut selected,
    )
    .unwrap();
    let view = settings_view(&profile, &overlay(&next).unwrap()).unwrap();
    assert_eq!(view["effective"]["dns.cache-algorithm"], "lru");
    assert_eq!(view["effective"]["dns.cache-max-size"], 0);
    assert!(next.get("dns.cache-algorithm").is_none());
}

/// 未设置 IPv4 池使用内核默认值。只有明确设空才可能同时缺少两种可用地址池。
#[test]
fn fake_ip_capacity_only_applies_in_fake_ip_mode() {
    let data = json!({"dns":{"enhanced-mode":"fake-ip"}});
    for (key, text, ok) in [
        ("dns.fake-ip-range", "198.18.0.1/29", true),
        ("dns.fake-ip-range", "198.18.0.1/30", false),
        ("dns.fake-ip-range6", "fc00::1/125", true),
        ("dns.fake-ip-range6", "fc00::1/126", false),
        ("dns.fake-ip-range", "", false),
        ("dns.fake-ip-range6", "", true),
    ] {
        let patch = set(
            &data,
            &Value::Null,
            &mut Selection::default(),
            key,
            json!(text),
        )
        .unwrap();
        let selection = json!({"advanced":patch});
        assert_eq!(
            apply(&mut data.clone(), &selection).is_ok(),
            ok,
            "{key} {text}"
        );
        let mut tun_only = json!({"dns":{"enhanced-mode":"redir-host"}});
        apply(&mut tun_only, &selection).unwrap();
        assert_eq!(lookup(&tun_only, key).unwrap(), text);
        assert!(tun_only.get("tun").is_none());
    }
}

/// 规则集合名称、原名、别名和下载地址分离。改名后再保存设置不应固定旧别名。
#[test]
fn renamed_providers_round_trip_without_private_details() {
    let data = json!({
        "rule-providers":{"net":{"type":"http","url":"https://example.test/secret","behavior":"ipcidr"},
                          "domain":{"type":"inline","behavior":"domain","payload":["+.example.test"]}},
        "dns":{"nameserver-policy":{"rule-set:net":["local"],"net":"unchanged"}},
        "tun":{"route-address-set":["net"]}});
    let raw = collections::view(&data, &Value::Null).unwrap();
    let origin = &raw["rule-providers"][0];
    let mut value = origin["value"].clone();
    value["name"] = json!("易读名称");
    let changes = collections::change(
        &data,
        &Value::Null,
        &json!({"section":"rule-providers","kind":"edit","id":origin["id"],"value":value}),
    )
    .unwrap();
    let mut selected = Selection::default();
    selected.extra.insert("collections".into(), changes.clone());
    let mut view = settings_view(&data, &Overlay::default()).unwrap();
    RuleSets::load(&data, &changes)
        .unwrap()
        .present(&mut view)
        .unwrap();
    assert_eq!(view["routeProviders"], json!(["易读名称"]));
    assert_eq!(
        view["effective"]["tun.route-address-set"],
        json!(["易读名称"])
    );
    assert_eq!(
        view["effective"]["dns.nameserver-policy"]["rule-set:易读名称"],
        json!(["local"])
    );
    assert_eq!(
        view["effective"]["dns.nameserver-policy"]["net"],
        "unchanged"
    );
    assert!(!view.to_string().contains("secret"));
    let key = "tun.route-exclude-address-set";
    for invalid in ["net", "domain", "missing"] {
        assert!(set(&data, &Value::Null, &mut selected, key, json!([invalid])).is_err());
    }
    let patch = set(&data, &Value::Null, &mut selected, key, json!(["易读名称"])).unwrap();
    assert!(!patch.to_string().contains("易读名称"));
    for (collections, expected) in [(&changes, "易读名称"), (&Value::Null, "net")] {
        let mut effective = data.clone();
        apply(
            &mut effective,
            &json!({"collections":collections,"advanced":patch}),
        )
        .unwrap();
        assert_eq!(lookup(&effective, key).unwrap(), &json!([expected]));
    }
    assert_ne!(
        revision(b"data", &patch, None).unwrap(),
        revision(b"data", &patch, changes.get("rule-providers")).unwrap()
    );
}

/// 用户明确清空路由后才可移除集合。恢复路由前必须先恢复该集合，不能产生悬空引用。
#[test]
fn protect_route_when_changing_provider_type_or_restoring() {
    let data = json!({"rule-providers":{"A":{"type":"inline","behavior":"ipcidr","payload":["192.0.2.0/24"]}},
      "tun":{"route-address-set":["A"]}});
    let key = "tun.route-address-set";
    let remove = json!({"section":"rule-providers","kind":"delete","id":"c:0:A"});
    let change_type = json!({"section":"rule-providers","kind":"edit","id":"c:0:A",
        "value":{"type":"inline","name":"A","behavior":"domain","payload":["+.test"]}});
    assert!(collections::change(&data, &Value::Null, &remove).is_err());
    assert!(collections::change(&data, &Value::Null, &change_type).is_err());
    let mut selected = Selection::default();
    let patch = set(&data, &Value::Null, &mut selected, key, json!([])).unwrap();
    let mut effective = data.clone();
    apply_fields(&mut effective, &overlay(&patch).unwrap()).unwrap();
    let deleted = collections::change(&effective, &Value::Null, &remove).unwrap();
    selected.extra.insert("collections".into(), deleted);
    let restore = json!({"kind":"restore","key":key});
    assert!(change_settings(&data, &patch, &restore, &mut selected).is_err());
    selected.extra.remove("collections");
    assert_eq!(
        change_settings(&data, &patch, &restore, &mut selected).unwrap(),
        json!({})
    );
}
