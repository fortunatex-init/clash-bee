//! 仅用临时数据库和合成连接验证累计值、跨页流向、保留窗口与数据最小化。
use super::*;

/// 普通查询用例各自使用独立列表，连续翻页用例显式共享同一个 Pages。
fn query(local: &Path, filter: Filter, cutoff: i64) -> Result<Value> {
    Pages::default().query(local, filter, cutoff)
}

impl Recorder {
    /// 老用例只描述活动连接，补齐对应的全局计数，已断开的流量不从全局值扣除。
    fn record(&mut self, local: &Path, snapshot: &Snapshot, now: i64) {
        let mut data = snapshot.clone();
        data.upload_total = self.baseline.up;
        data.download_total = self.baseline.down;
        for row in data.connections.iter().flatten() {
            let raw = self
                .baseline
                .connections
                .get(&row.id)
                .map(|v| v.raw)
                .unwrap_or_default();
            data.upload_total += super::super::delta(row.upload, raw.up);
            data.download_total += super::super::delta(row.download, raw.down);
        }
        self.sample(local, &data, now, 1.0, false).unwrap();
    }
}

/// 构造真实字段格式，包含不应写入数据库的路径、URL 和凭据。
fn sample(n: usize, download: u64) -> Snapshot {
    let rows=(0..n).map(|i|json!({
        "id":format!("id-{i}"), "upload":7,"download":download,
        "metadata":{"process":r"C:\private\Weixin.exe","processPath":r"C:\private\Weixin.exe",
            "host":if i%2==0 {"a.example"}else{"b.example"},"sourceIP":"127.0.0.1",
            "sourcePort":4520,"destinationIP":"192.0.2.1","destinationPort":"443","network":"tcp",
            "user":"private-token","url":"https://private-url"},
        "rule":"ProcessPath","rulePayload":r"C:\private\Weixin.exe",
        "chains":[if i%2==0{"DIRECT"}else{"HK"},"policy"]
    })).collect::<Vec<_>>();
    let mut snapshot: Snapshot = serde_json::from_value(json!({"connections":rows})).unwrap();
    snapshot.identify();
    snapshot
}

/// 跨界连接按存续区间取交集，截止毫秒排除新连接，流量与敏感字段不进入回放。
#[test]
fn replay_overlaps_window_without_paging_or_byte_counts() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(24, 10), 100);
    recorder.record(local, &sample(24, 20), 700_000);
    recorder.record(local, &sample(26, 30), 800_000);
    let filter = || Filter {
        replay: true,
        replay_start: Some(200_000),
        query: "A.EXAMPLE".into(),
        protocol: "TCP".into(),
        route: "direct".into(),
        ..Default::default()
    };
    let first = query(local, filter(), 0).unwrap();
    assert_eq!(first["start"], 200_000);
    assert_eq!(first["end"], 800_000);
    assert_eq!(first["rows"].as_array().unwrap().len(), 12);
    let row = &first["rows"][0];
    assert_eq!(row["started"], 100);
    assert_eq!(row["seen"], 800_000);
    assert_eq!(row["node"], "DIRECT");
    assert!(row.get("download").is_none());
    assert!(!first.to_string().contains("private"));
    let last = query(
        local,
        Filter {
            replay_start: None,
            ..filter()
        },
        500_000,
    )
    .unwrap();
    assert_eq!(last["start"], 500_000);
    assert_eq!(last["end"], 800_001);
    assert_eq!(last["rows"].as_array().unwrap().len(), 13);
    let expired = query(local, filter(), 800_001).unwrap();
    assert_eq!(expired["rows"], json!([]));
}

/// 整段概览不携带明细，两段通过相同快照读取，分界秒的新连接只在后一段出现。
#[test]
fn replay_overview_and_segments_share_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(2, 1), 100);
    recorder.record(local, &sample(4, 2), 600_000);
    recorder.record(local, &sample(4, 3), 1_200_000);
    let filter = || Filter {
        replay: true,
        replay_start: Some(0),
        end: Some(1_200_000),
        route: "direct".into(),
        ..Default::default()
    };
    let overview = query(
        local,
        Filter {
            replay_overview: true,
            ..filter()
        },
        0,
    )
    .unwrap();
    assert_eq!(overview["end"], 1_200_000);
    assert_eq!(overview["step"], 10);
    assert_eq!(overview["peaks"][59], 1);
    assert_eq!(overview["peaks"][60], 2);
    assert!(overview.get("rows").is_none());
    recorder.record(local, &sample(6, 4), 1_200_100);
    let snapshot = overview["snapshot"].as_i64();
    for (offset, expected) in [(0, 1), (600_000, 2)] {
        let part = query(
            local,
            Filter {
                replay_start: Some(offset),
                snapshot,
                ..filter()
            },
            0,
        )
        .unwrap();
        assert_eq!(part["end"], offset + 600_000);
        assert_eq!(part["rows"].as_array().unwrap().len(), expected);
    }
}

/// 两种保留期独立生效，候选列表只包含应用字段，不携带目标和私有路径。
#[test]
fn simulation_uses_distinct_retained_apps() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    assert_eq!(simulation_apps(local, 0, 0).unwrap(), json!([]));
    assert!(!local.join(FILE).exists());
    Recorder::default().record(local, &sample(2, 10), 100);
    let history = simulation_apps(local, 100, 1).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["process"], "Weixin.exe");
    assert_eq!(history[0].as_object().unwrap().len(), 3);
    assert!(!history.to_string().contains("private"));
    let ranks = simulation_apps(local, 101, 0).unwrap();
    assert_eq!(ranks[0]["process"], "Weixin.exe");
    assert_eq!(simulation_apps(local, 101, 1).unwrap(), json!([]));
}

/// 同一个 ID 重复出现不累加累计值。停止采样并重开后仍可按原条件查到。
#[test]
fn persists_latest_observation_and_redacts_paths() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["total"], 0);
    assert!(!local.join(FILE).exists());
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(2, 10), 100);
    recorder.record(local, &sample(1, 22), 200);
    drop(recorder);
    let result = query(local, Filter::default(), 0).unwrap();
    assert_eq!(result["total"], 2);
    assert_eq!(result["download"], 32);
    let one = query(
        local,
        Filter {
            start: Some(200),
            end: Some(201),
            route: "direct".into(),
            protocol: "TCP".into(),
            query: "A.EXAMPLE".into(),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    let row = &one["rows"][0];
    assert_eq!(one["total"], 1);
    assert_eq!(row["started"], 100);
    assert_eq!(row["seen"], 200);
    assert_eq!(row["metadata"]["sourcePort"], "4520");
    assert_eq!(row["metadata"]["process"], "Weixin.exe");
    assert_eq!(row["chains"], json!(["DIRECT", "policy"]));
    assert!(!result.to_string().contains("private"));
    assert_eq!(query(local, Filter::default(), 200).unwrap()["total"], 1);
    prune(local, 200).unwrap();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["total"], 1);
    prune(local, 201).unwrap();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["total"], 0);
}

/// 保留建立连接时的来源和序号，隐去路径；过期后随连接删除，旧库仍能直接读取。
#[test]
fn rule_hits_follow_history_without_retaining_paths() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let index = super::super::Index::new(
        uuid::Uuid::nil(),
        &json!({"rules":["DOMAIN,a,DIRECT",r"PROCESS-PATH,C:\private\Weixin.exe,policy"]}),
        &[1],
    );
    let mut recorder = Recorder::new(index.into());
    recorder.record(local, &sample(1, 10), 100);
    drop(recorder);
    let result = query(local, Filter::default(), 0).unwrap();
    assert_eq!(
        result["rows"][0]["ruleHit"],
        json!({"position":2,"local":true})
    );
    assert!(!result.to_string().contains("private"));
    prune(local, 101).unwrap();
    let db = Connection::open(local.join(FILE)).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM connection_rule_hits", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    Recorder::default().record(local, &sample(1, 9), 200);
    db.execute_batch("DROP TABLE connection_rule_hits").unwrap();
    let old = query(local, Filter::default(), 0).unwrap();
    assert_eq!(old["total"], 1);
    assert!(old["rows"][0].get("ruleHit").is_none());
}

/// 同一连接跨小时仍只命中一次，顺序调整保留用量，切换订阅或修改策略不能串账。
#[test]
fn rule_totals_follow_identity_and_hour_window() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let id = uuid::Uuid::nil();
    let path = r"PROCESS-PATH,C:\private\Weixin.exe,policy";
    let make = |id, rules| super::super::Index::new(id, &json!({"rules":rules}), &[]);
    let original = make(id, json!([path]));
    assert_eq!(rule_totals(local, &original, 1, 0).unwrap(), [Some((0, 0))]);
    let mut recorder = Recorder::new(original.into());
    recorder.record(local, &sample(2, 10), 100);
    recorder.record(local, &sample(2, 10), 200);
    recorder.record(local, &sample(2, 25), 3_600_100);
    let moved = make(id, json!(["DOMAIN,test,DIRECT", path]));
    assert_eq!(
        rule_totals(local, &moved, 2, 0).unwrap(),
        [Some((0, 0)), Some((2, 64))]
    );
    assert_eq!(
        rule_totals(local, &moved, 2, 3600).unwrap()[1],
        Some((2, 30))
    );
    assert_eq!(
        rule_totals(local, &moved, 2, 7200).unwrap()[1],
        Some((0, 0))
    );
    for other in [
        make(uuid::Uuid::new_v4(), json!([path])),
        make(id, json!([path.replace("policy", "DIRECT")])),
    ] {
        assert_eq!(rule_totals(local, &other, 1, 0).unwrap(), [Some((0, 0))]);
    }
    assert_eq!(
        rule_totals(local, &make(id, json!([path, path])), 2, 0).unwrap(),
        [None, None]
    );
}

/// 空闲连接不每秒写库，消失和停机均回填最后一次确实看到该连接的时间。
#[test]
fn idle_rows_flush_on_disappearance_and_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(2, 10), 1000);
    recorder.record(local, &sample(2, 10), 2000);
    assert_eq!(query(local, Filter::default(), 2000).unwrap()["total"], 0);
    recorder.record(local, &sample(1, 10), 3000);
    recorder.finish(local);
    let rows = query(local, Filter::default(), 0).unwrap();
    assert_eq!(rows["rows"][0]["seen"], 2000);
    assert_eq!(rows["rows"][1]["seen"], 3000);
    assert_eq!(rows["download"], 20);
}

/// 翻页屏蔽新增记录。图表从所有命中明细聚合，计数和字节与明细汇总一致。
#[test]
fn filters_and_groups_all_pages() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(65, 13), 100);
    let first = query(local, Filter::default(), 0).unwrap();
    assert_eq!(first["pageSize"], 10);
    assert_eq!(first["rows"].as_array().unwrap().len(), 10);
    let snapshot = first["snapshot"].as_i64();
    recorder.record(local, &sample(66, 13), 101);
    let last = query(
        local,
        Filter {
            page: 7,
            snapshot,
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(last["rows"].as_array().unwrap().len(), 5);
    let flow = query(
        local,
        Filter {
            flow: true,
            snapshot,
            query: "微信".into(),
            aliases: vec!["weixin.exe".into()],
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(flow["targets"], 2);
    assert_eq!(flow["total"], 65);
    let routing = query(
        local,
        Filter {
            flow: true,
            routing: true,
            snapshot,
            ..Default::default()
        },
        0,
    )
    .unwrap();
    let apps = routing["rows"].as_array().unwrap();
    assert!(apps.iter().all(|row| row["metadata"]["host"] == ""));
    assert_eq!(
        apps.iter()
            .map(|row| row["count"].as_i64().unwrap())
            .sum::<i64>(),
        65
    );
    assert_eq!(flow["rows"].as_array().unwrap().len(), 2);
    assert_eq!(flow["download"], 65 * 13);
    assert_eq!(flow["upload"], 65 * 7);
    for row in flow["rows"].as_array().unwrap() {
        let direct = row["metadata"]["host"] == "a.example";
        assert_eq!(row["count"], if direct { 33 } else { 32 });
        assert_eq!(row["chains"][0], if direct { "DIRECT" } else { "HK" });
    }
    let empty = query(
        local,
        Filter {
            query: "' OR 1=1 --".into(),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(empty["total"], 0);
}

/// 同一毫秒建立的连接以序号稳定排序。翻页只读明细，主动刷新才重新读取新增连接和无明细流量。
#[test]
fn adjacent_pages_share_summary_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let pages = Pages::default();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(23, 10), 100);
    recorder.record(local, &sample(23, 15), 3_600_100);
    let list = |page, snapshot| Filter {
        start: Some(0),
        end: Some(7_200_000),
        page,
        snapshot,
        ..Default::default()
    };
    let first = pages.query(local, list(1, None), 0).unwrap();
    assert_eq!(first["total"], 23);
    assert_eq!(first["targets"], 2);
    assert_eq!(first["download"], 23 * 15);
    let snapshot = first["snapshot"].as_i64();
    recorder.record(local, &sample(24, 15), 3_600_200);
    open(local)
        .unwrap()
        .execute(
            "INSERT INTO history_extra(hour,down,up) VALUES(3600,101,17)
         ON CONFLICT(hour) DO UPDATE SET down=101,up=17",
            [],
        )
        .unwrap();
    for (page, lo, hi) in [(2, 3, 13), (3, 0, 3), (2, 3, 13), (1, 13, 23)] {
        let part = pages.query(local, list(page, snapshot), 0).unwrap();
        assert_eq!(part["page"], page);
        for key in [
            "snapshot",
            "total",
            "targets",
            "download",
            "upload",
            "extraDownload",
            "extraUpload",
        ] {
            assert_eq!(part[key], first[key], "{key}");
        }
        let rows = part["rows"].as_array().unwrap();
        assert_eq!(rows.len(), hi - lo);
        for (row, id) in rows.iter().zip((lo..hi).rev()) {
            assert_eq!(row["id"], format!("id-{id}"));
            assert_eq!(row["download"], 15);
            assert_eq!(row["seen"], 3_600_100);
        }
    }
    let refreshed = pages.query(local, list(1, None), 0).unwrap();
    assert_eq!(refreshed["total"], 24);
    assert_eq!(refreshed["download"], 24 * 15 + 101);
    assert_eq!(refreshed["extraUpload"], 17);
}

/// 日期、保留边界或筛选条件变化时不能沿用旧汇总。跨时连接只计窗口内的增量。
#[test]
fn paging_respects_window_filters_and_full_flow() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut recorder = Recorder::default();
    recorder.record(local, &sample(41, 10), 100);
    recorder.record(local, &sample(27, 16), 3_600_100);
    let pages = Pages::default();
    let list = || Filter {
        start: Some(0),
        end: Some(7_200_000),
        ..Default::default()
    };
    let first = pages.query(local, list(), 0).unwrap();
    let next = || Filter {
        snapshot: first["snapshot"].as_i64(),
        page: 2,
        ..list()
    };
    let recent = pages.query(local, next(), 3_600_000).unwrap();
    assert_eq!(recent["total"], 27);
    assert_eq!(recent["download"], 27 * 6);
    assert_eq!(recent["rows"][0]["download"], 6);
    let direct = pages
        .query(
            local,
            Filter {
                page: 1,
                route: "direct".into(),
                ..next()
            },
            3_600_000,
        )
        .unwrap();
    assert_eq!(direct["total"], 14);
    let old = pages
        .query(
            local,
            Filter {
                route: "direct".into(),
                end: Some(3_600_000),
                ..next()
            },
            0,
        )
        .unwrap();
    assert_eq!(old["total"], 21);
    assert_eq!(old["rows"][0]["id"], "id-20");
    assert_eq!(old["rows"][0]["download"], 10);
    let flow = pages
        .query(
            local,
            Filter {
                flow: true,
                page: 1,
                ..next()
            },
            0,
        )
        .unwrap();
    assert_eq!(flow["total"], 41);
    assert_eq!(flow["download"], 41 * 10 + 27 * 6);
    let counts: i64 = flow["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["count"].as_i64().unwrap())
        .sum();
    assert_eq!(counts, 41);
}

/// 归属变更使末页消失时重算并收回到最后一页，避免展示空页或超出范围的页码。
#[test]
fn pagination_recovers_when_matches_disappear() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    Recorder::default().record(local, &sample(21, 10), 100);
    let pages = Pages::default();
    let direct = || Filter {
        route: "direct".into(),
        ..Default::default()
    };
    let first = pages.query(local, direct(), 0).unwrap();
    assert_eq!(first["total"], 11);
    open(local)
        .unwrap()
        .execute("UPDATE connections SET route='proxy' WHERE id='id-0'", [])
        .unwrap();
    let last = pages
        .query(
            local,
            Filter {
                page: 2,
                snapshot: first["snapshot"].as_i64(),
                ..direct()
            },
            0,
        )
        .unwrap();
    assert_eq!(last["total"], 10);
    assert_eq!(last["page"], 1);
    assert_eq!(last["rows"], first["rows"]);
}

/// 旧版按文件或产品生成了不同的标识。企业微信名称搜索须覆盖旧行，不触碰个人微信数据。
#[test]
fn wecom_search_includes_legacy_ids() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut snapshot: Snapshot = serde_json::from_value(json!({"connections":[
        {"id":"main","metadata":{"process":"WXWork.exe"},"download":10},
        {"id":"web","metadata":{"process":"WXWorkWeb.exe"},"download":20},
        {"id":"personal","metadata":{"process":"WeChat.exe"},"download":50}
    ]}))
    .unwrap();
    snapshot.identify();
    Recorder::default().record(local, &snapshot, 1000);
    let db = open(local).unwrap();
    db.execute(
        "UPDATE connections SET app_id='product:old', product='WXWorkWeb' WHERE id='web'",
        [],
    )
    .unwrap();
    for flow in [false, true] {
        let rows = query(
            local,
            Filter {
                query: "企业微信".into(),
                aliases: vec!["wxwork.exe".into(), "wxworkweb.exe".into()],
                flow,
                ..Default::default()
            },
            0,
        )
        .unwrap();
        assert_eq!(rows["total"], 2);
        assert_eq!(rows["download"], 30);
    }
}

/// 同一份连接快照的实时归属和落库结果一致。同名同进程、同出口同目标的独立安装不可在 SQL 汇总时串组。
#[test]
fn identity_round_trip_and_search() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut snapshot = json!({"connections":[
        {"id":"a","metadata":{"process":"Product.exe","processPath":r"C:\Apps\Product\resources\Product.exe","host":"example.test"},"download":10},
        {"id":"b","metadata":{"process":"Product.exe","processPath":r"D:\Apps\Product\resources\Product.exe","host":"example.test"},"download":20},
        {"id":"c","metadata":{"process":"codex.exe","processPath":r"D:\ChatGPT\resources\codex.exe","host":"example.test"},"download":30},
        {"id":"d","metadata":{"process":"codex.exe","processPath":r"D:\CLI\codex.exe","host":"example.test"},"download":40}
    ]});
    let mut sample: Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    sample.identify();
    applications::attach(&mut snapshot);
    let mut recorder = Recorder::default();
    recorder.record(local, &sample, 1000);
    drop(recorder);
    let list = query(local, Filter::default(), 0).unwrap();
    for row in list["rows"].as_array().unwrap() {
        let live = snapshot["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == row["id"])
            .unwrap();
        assert_eq!(live["appId"], row["appId"]);
        assert_eq!(live["product"], row["product"]);
    }
    assert!(!list.to_string().contains("resources"));
    let flow = query(
        local,
        Filter {
            flow: true,
            ..Default::default()
        },
        0,
    )
    .unwrap();
    // 两个独立安装各占一条流向，两条同进程、同目标的 ChatGPT 连接合为一条。
    let paths = flow["rows"].as_array().unwrap();
    assert_eq!(paths.len(), 3);
    let chat_path = paths
        .iter()
        .find(|row| row["appId"] == "brand:chatgpt")
        .unwrap();
    assert_eq!(chat_path["count"], 2);
    assert_eq!(chat_path["download"], 70);
    assert_eq!(flow["download"], 100);
    let chat = query(
        local,
        Filter {
            query: "ChatGPT".into(),
            aliases: vec!["codex.exe".into()],
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(chat["total"], 2);
    assert_eq!(chat["download"], 70);
}

/// 同一条连接连续跨日，列表和流向都须拆分上传与下载，整段查询仍只算一条连接。
#[test]
fn midnight_totals_and_independent_retention() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mid = chrono::DateTime::parse_from_rfc3339("2026-12-18T00:00:00+08:00")
        .unwrap()
        .timestamp_millis();
    let mut recorder = Recorder::default();
    let mut snap = sample(1, 100);
    snap.download_total = 120;
    snap.upload_total = 10;
    recorder
        .sample(local, &snap, mid - 1000, 1.0, false)
        .unwrap();
    let row = &mut snap.connections.as_mut().unwrap()[0];
    row.download = 150;
    row.upload = 17;
    snap.download_total = 180;
    snap.upload_total = 24;
    recorder.sample(local, &snap, mid, 1.0, false).unwrap();
    recorder
        .sample(local, &snap, mid + 1000, 1.0, false)
        .unwrap();
    recorder.finish(local);
    let db = open(local).unwrap();
    for (start, down, up, known_down, known_up) in
        [(mid - 86400000, 120, 10, 100, 7), (mid, 60, 14, 50, 10)]
    {
        let end = start + 86400000;
        let hours = storage::range(&db, start as u64 / 1000, end as u64 / 1000).unwrap();
        assert_eq!(hours.len(), 1);
        let h = hours.values().next().unwrap();
        assert_eq!((h.down, h.up, h.direct), (down, up, known_up + known_down));
        for flow in [true, false] {
            let filter = || Filter {
                start: Some(start),
                end: Some(end),
                flow,
                ..Default::default()
            };
            let page = query(local, filter(), 0).unwrap();
            assert_eq!(page["total"], 1);
            assert_eq!(page["download"], down);
            assert_eq!(page["upload"], up);
            assert_eq!(page["rows"][0]["download"], known_down);
            assert_eq!(page["rows"][0]["upload"], known_up);
            assert_eq!(page["extraDownload"], down - known_down);
            assert_eq!(page["extraUpload"], up - known_up);
            let direct = query(
                local,
                Filter {
                    route: "direct".into(),
                    ..filter()
                },
                0,
            )
            .unwrap();
            assert_eq!(direct["download"], known_down);
            assert_eq!(direct["upload"], known_up);
        }
    }
    let both = query(local, Filter::default(), 0).unwrap();
    assert_eq!(both["total"], 1);
    assert_eq!(both["download"], 180);
    assert_eq!(both["rows"][0]["download"], 150);
    assert_eq!(cutoff(mid + 15123, 1), mid);
    // 定时清理尚未运行时也不能把前一天的分段带入新窗口。
    assert_eq!(
        query(local, Filter::default(), mid).unwrap()["download"],
        60
    );
    prune(local, mid).unwrap();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["download"], 60);
    assert_eq!(storage::range(&db, 0, u64::MAX).unwrap().len(), 2);
    assert_eq!(
        db.query_row("SELECT download FROM connections", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        50
    );
    super::super::clear(local).unwrap();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["upload"], 14);
    assert!(storage::range(&db, 0, u64::MAX).unwrap().is_empty());
}

/// 中途清空只重新计算之后的流量。没有活跃明细也应统计短连接，不伪造记录。
#[test]
fn clear_active_and_short_connections() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut r = Recorder::default();
    for (n, clear) in [(10, false), (15, true), (19, false)] {
        let mut s = sample(1, n);
        s.download_total = n;
        s.upload_total = 7;
        r.sample(local, &s, 1000, 1.0, clear).unwrap();
    }
    let db = open(local).unwrap();
    let h = storage::range(&db, 0, u64::MAX)
        .unwrap()
        .remove(&0)
        .unwrap();
    assert_eq!((h.up, h.down, h.direct), (0, 4, 4));
    assert_eq!(h.apps.values().sum::<u64>(), 4);
    assert_eq!(query(local, Filter::default(), 0).unwrap()["download"], 19);
    let s = Snapshot {
        download_total: 36,
        upload_total: 11,
        ..Default::default()
    };
    r.sample(local, &s, 3600000, 1.0, false).unwrap();
    let page = query(
        local,
        Filter {
            start: Some(3600000),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(page["total"], 0);
    assert_eq!(page["extraDownload"], 17);
    assert_eq!(page["upload"], 4);
    assert_eq!(storage::range(&db, 3600, 7200).unwrap()[&3600].down, 17);
}

/// 故意让汇总写入失败，连接分段和内存基线都必须回滚，下一次重试不能多算。
#[test]
fn failed_write_retries_both_views() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let db = open(local).unwrap();
    let mut r = Recorder::default();
    let mut s = sample(1, 80);
    s.upload_total = 7;
    s.download_total = 80;
    db.execute_batch(
        "CREATE TRIGGER fail BEFORE INSERT ON traffic_hours BEGIN SELECT raise(ABORT,'test'); END;",
    )
    .unwrap();
    assert!(r.sample(local, &s, 100, 1.0, false).is_err());
    assert_eq!(query(local, Filter::default(), 0).unwrap()["total"], 0);
    db.execute_batch("DROP TRIGGER fail;").unwrap();
    r.sample(local, &s, 200, 1.0, false).unwrap();
    r.sample(local, &s, 300, 1.0, false).unwrap();
    assert_eq!(query(local, Filter::default(), 0).unwrap()["download"], 80);
    assert_eq!(storage::range(&db, 0, 3600).unwrap()[&0].down, 80);
}

/// 已保存的跨小时差额按整个查询窗口相抵，未归属总量不冒充明细。
#[test]
fn saved_balances_do_not_create_connections() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let db = open(local).unwrap();
    db.execute_batch("INSERT INTO connections VALUES(1,'old',1000,3600000,'app.exe','','TCP','test','','','','','DIRECT','direct','[]','','',70,6,'');
        INSERT INTO connection_hours VALUES(1,3600,3600000,70,6);
        INSERT INTO traffic_hours VALUES(0,4,50,54,0),(3600,4,50,54,0);
        INSERT INTO history_extra VALUES(0,0,0,50,4),(3600,0,0,-20,-2);").unwrap();
    for flow in [false, true] {
        let page = query(
            local,
            Filter {
                flow,
                ..Default::default()
            },
            0,
        )
        .unwrap();
        assert_eq!(page["total"], 1);
        assert_eq!(page["download"], 100);
        assert_eq!(page["upload"], 8);
        assert_eq!(page["extraDownload"], 30);
        assert_eq!(page["rows"][0]["download"], 70);
    }
    assert_eq!(storage::range(&db, 0, 7200).unwrap().len(), 2);
    assert_eq!(
        query(
            local,
            Filter {
                query: "app.exe".into(),
                ..Default::default()
            },
            0
        )
        .unwrap()["download"],
        70
    );
}

/// 内核 DNS 单独归组。有源地址的空进程连接仍是未知，旧记录只在读取时补标识。
#[test]
fn core_dns_history_stays_apart_from_unknown_sources() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path();
    let mut snapshot: Snapshot = serde_json::from_value(json!({"connections":[
        {"id":"dns","download":10,"metadata":{"host":"1.1.1.1","sourceIP":"","sourcePort":0,"destinationPort":"443","network":"tcp"}},
        {"id":"unknown","download":4,"metadata":{"host":"1.1.1.1","sourceIP":"127.0.0.1","sourcePort":4242,"destinationPort":"443","network":"tcp"}}
    ]}))
    .unwrap();
    snapshot.identify();
    Recorder::default().record(local, &snapshot, 1000);
    let list = query(local, Filter::default(), 0).unwrap();
    let rows = list["rows"].as_array().unwrap();
    let dns = rows.iter().find(|row| row["id"] == "dns").unwrap();
    let unknown = rows.iter().find(|row| row["id"] == "unknown").unwrap();
    assert_eq!(dns["appId"], "core:dns");
    assert_eq!(dns["product"], "内核 DNS");
    assert_eq!(unknown["appId"], "");
    assert_eq!(unknown["product"], "");
    let flow = query(
        local,
        Filter {
            flow: true,
            ..Default::default()
        },
        0,
    )
    .unwrap();
    let paths = flow["rows"].as_array().unwrap();
    assert_eq!(paths.len(), 2);
    assert!(
        paths
            .iter()
            .any(|row| row["appId"] == "core:dns" && row["download"] == 10)
    );
    let found = query(
        local,
        Filter {
            query: "Core DNS".into(),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    assert_eq!(found["total"], 1);
    assert_eq!(found["rows"][0]["id"], "dns");

    let db = open(local).unwrap();
    db.execute(
        "UPDATE connections SET app_id='', product='' WHERE id='dns'",
        [],
    )
    .unwrap();
    let restored = query(local, Filter::default(), 0).unwrap();
    let old = restored["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "dns")
        .unwrap();
    assert_eq!(old["appId"], "core:dns");
    assert_eq!(old["product"], "内核 DNS");
    let stored: (String, String) = db
        .query_row(
            "SELECT app_id, product FROM connections WHERE id='dns'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (String::new(), String::new()));
}
