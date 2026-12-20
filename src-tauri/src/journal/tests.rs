//! 临时数据库覆盖分页、重启、过期、清除水位以及导出，不使用真实用户目录。
use super::*;

/// 在临时目录模拟独立桌面会话。
fn open(root: &Path) -> Journal {
    Journal::new(root.join("data"), root.join("settings.yml"))
}
/// 只构造合成日志，数据与代理配置完全独立。
fn entry(received: i64, message: String) -> Entry {
    Entry {
        received,
        level: "info".into(),
        message,
        english: None,
        fields: Some("[{\"test\":true}]".into()),
    }
}
/// 测试与客户端共享相同的缺省过滤参数。
fn filter(source: Source) -> Filter {
    serde_json::from_value(json!({"source":source,"structured":true})).unwrap()
}

/// 发行版设置与日志库同目录，导出不得替换已有设置。
#[test]
fn export_preserves_local_settings() {
    let root = tempfile::tempdir().unwrap();
    let settings = root.path().join("settings.yml");
    std::fs::write(&settings, b"dark: true\n").unwrap();
    let db = Journal::new(root.path().to_owned(), settings.clone());
    assert!(db.save(&filter(Source::Client), &settings).is_err());
    assert_eq!(std::fs::read(settings).unwrap(), b"dark: true\n");
}

/// 两种来源使用相同的分页规则。刚好满页时没有下一页，末页不足时不漏项。
#[test]
fn log_page_size_and_cursor_for_both_sources() {
    let root = tempfile::tempdir().unwrap();
    let db = open(root.path());
    let time = now();
    for source in [Source::Core, Source::Client] {
        let rows = (0..100)
            .map(|id| entry(time, format!("{}-{id}", source.key())))
            .collect::<Vec<_>>();
        db.append(source, &rows).unwrap();
        let mut f = filter(source);
        let first = db.scan(&f, None, None, None).unwrap();
        assert_eq!(first["rows"].as_array().unwrap().len(), 10);
        assert_eq!(first["more"], true);
        for size in [10, 20, 50, 100] {
            f.page_size = Some(size);
            let mut cursor = None;
            let mut count = 0;
            loop {
                let page = db.scan(&f, cursor, None, None).unwrap();
                let items = page["rows"].as_array().unwrap();
                assert_eq!(items.len(), usize::from(size));
                for item in items {
                    count += 1;
                    assert_eq!(item["message"], format!("{}-{}", source.key(), 100 - count));
                }
                assert_eq!(page["more"], count < 100);
                if count >= 100 {
                    break;
                }
                cursor = items.last().unwrap()["id"].as_i64();
            }
        }
        f.page_size = Some(0);
        assert!(db.scan(&f, None, None, None).is_err());
    }
}

/// 选择大页仍能固定快照，导出不受当前页面大小影响。
#[test]
fn persisted_pages_export_filters_and_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let time = now();
    let db = open(root.path());
    let rows = (0..205)
        .map(|id| entry(time, format!("Example {id}")))
        .collect::<Vec<_>>();
    db.append(Source::Core, &rows).unwrap();
    db.append(Source::Client, &[entry(time, "client-only".into())])
        .unwrap();
    drop(db);
    let db = open(root.path());
    let mut f = filter(Source::Core);
    f.page_size = Some(100);
    let head = db.scan(&f, None, None, None).unwrap();
    assert_eq!(head["more"], true);
    assert_eq!(head["rows"][0]["message"], "Example 204");
    f.snapshot = head["snapshot"].as_i64();
    db.append(Source::Core, &[entry(now(), "after".into())])
        .unwrap();
    let next = db
        .scan(&f, head["rows"][99]["id"].as_i64(), None, None)
        .unwrap();
    assert_eq!(next["rows"][0]["message"], "Example 104");
    let last = db
        .scan(&f, next["rows"][99]["id"].as_i64(), None, None)
        .unwrap();
    assert_eq!(last["more"], false);
    assert_eq!(last["rows"].as_array().unwrap().len(), 5);
    f.query = "exAMPLE".into();
    f.page_size = Some(10);
    let file = root.path().join("export.log");
    db.save(&f, &file).unwrap();
    let body = std::fs::read_to_string(&file).unwrap();
    assert_eq!(body.lines().count(), 205);
    assert!(body.contains("Example 0 ["));
    assert!(!body.contains("after") && !body.contains("client-only"));
    assert!(db.save(&f, &db.path).is_err());
    assert!(db.save(&f, &db.settings).is_err());
    f.level = Some("warning".into());
    assert_eq!(db.scan(&f, None, None, None).unwrap()["rows"], json!([]));
}

/// 查询和物理清理都使用日志窗口，修改连接窗口不影响日志。
#[test]
fn log_window_uses_saved_days() {
    let root = tempfile::tempdir().unwrap();
    let db = open(root.path());
    std::fs::write(
        &db.settings,
        b"logRetentionDays: 2\nconnectionRetentionDays: 1\n",
    )
    .unwrap();
    let at = now();
    db.append(
        Source::Core,
        &[
            entry(at - 36 * 3_600_000_000, "kept".into()),
            entry(at - 55 * 3_600_000_000, "expired".into()),
        ],
    )
    .unwrap();
    let view = db.scan(&filter(Source::Core), None, None, None).unwrap();
    assert_eq!(view["rows"].as_array().unwrap().len(), 1);
    assert_eq!(view["rows"][0]["message"], "kept");
    db.prune(at).unwrap();
    assert_eq!(
        db.write(|c| c.query_row("SELECT count(*) FROM logs", [], |row| row.get::<_, i64>(0)))
            .unwrap(),
        1
    );
}

#[test]
fn thirty_days_and_late_batch_after_clear() {
    let root = tempfile::tempdir().unwrap();
    let db = open(root.path());
    let time = now();
    assert_eq!(RETENTION, 720 * 3600 * 1_000_000);
    db.append(
        Source::Client,
        &[
            entry(time - RETENTION - 1, "expired".into()),
            entry(time, "kept".into()),
        ],
    )
    .unwrap();
    db.append(
        Source::Core,
        &[
            entry(time - RETENTION - 1, "expired".into()),
            entry(time, "old".into()),
        ],
    )
    .unwrap();
    db.prune(time).unwrap();
    assert_eq!(
        db.write(|c| c.query_row("SELECT count(*) FROM logs", [], |r| r.get::<_, i64>(0)))
            .unwrap(),
        2
    );
    db.clear(Source::Core, time).unwrap();
    db.append(
        Source::Core,
        &[entry(time, "late".into()), entry(time + 1000, "new".into())],
    )
    .unwrap();
    let mut f = filter(Source::Core);
    let page = db.scan(&f, None, None, None).unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page["rows"][0]["message"], "new");
    f.end = Some(time / 1000);
    assert_eq!(db.scan(&f, None, None, None).unwrap()["rows"], json!([]));
    let client = filter(Source::Client);
    assert_eq!(
        db.scan(&client, None, None, None).unwrap()["rows"][0]["message"],
        "kept"
    );
    db.clear(Source::Client, time).unwrap();
    assert_eq!(
        db.scan(&client, None, None, None).unwrap()["rows"],
        json!([])
    );
}
