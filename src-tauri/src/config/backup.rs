//! 备份只传递应用配置，永不包含内核运行目录、日志、流量数据库或系统服务。
//! 文件格式为 CB1. + Base64(16 字节盐 || 12 字节随机 nonce || 密文 || GCM 标签)。
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, num::NonZeroU32};
use zeroize::Zeroizing;

const MAGIC: &str = "CB1.";
const INVALID: &str = "备份格式无效或版本不受支持";
const CORRUPT: &str = "密码错误或备份已损坏";
const ENCRYPT: &str = "无法加密配置备份";

/// 只迁移与设备无关的全局偏好，保留目标机器的系统集成和更新来源。
#[derive(Serialize, Deserialize)]
struct Archive {
    created: i64,
    language: Language,
    dark: bool,
    collapsed: bool,
    active: Option<Uuid>,
    profiles: Vec<Profile>,
}

/// 订阅地址在加密容器内可迁移，还原到本机索引前重新使用当前账户保护。
#[derive(Serialize, Deserialize)]
struct Profile {
    entry: Entry,
    url: Option<String>,
    yaml: String,
    selection: Option<String>,
}

/// 每个文件独立派生密钥，迭代参数由格式版本固定，外部输入不能调大计算成本。
fn key(password: &str, salt: &[u8]) -> Result<aead::LessSafeKey> {
    if password.is_empty() {
        return Err("请输入备份密码".into());
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        bytes.as_mut(),
    );
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, bytes.as_ref()).map_err(|_| ENCRYPT)?;
    Ok(aead::LessSafeKey::new(key))
}

/// 先加密再交给文件对话框或浏览器，磁盘上不创建明文中间文件。
fn seal(archive: &Archive, password: &str) -> Result<String> {
    let mut header = [0u8; 28];
    SystemRandom::new().fill(&mut header).map_err(|_| ENCRYPT)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[16..]).map_err(|_| ENCRYPT)?;
    let mut body = Zeroizing::new(serde_json::to_vec(archive).map_err(|_| ENCRYPT)?);
    key(password, &header[..16])?
        .seal_in_place_append_tag(nonce, aead::Aad::from(MAGIC.as_bytes()), &mut *body)
        .map_err(|_| ENCRYPT)?;
    let mut data = header.to_vec();
    data.extend_from_slice(&body);
    Ok(format!("{MAGIC}{}", STANDARD.encode(data)))
}

/// 验证认证标签成功后才能解析 JSON，后续所有文件名由 UUID 生成。
fn unseal(content: &str, password: &str) -> Result<Archive> {
    let encoded = content.trim().strip_prefix(MAGIC).ok_or(INVALID)?;
    let mut data = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| INVALID)?);
    if data.len() < 44 {
        return Err(INVALID.into());
    }
    let (header, body) = data.split_at_mut(28);
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[16..]).map_err(|_| INVALID)?;
    let plain = key(password, &header[..16])?
        .open_in_place(nonce, aead::Aad::from(MAGIC.as_bytes()), body)
        .map_err(|_| CORRUPT)?;
    serde_json::from_slice(plain).map_err(|_| INVALID.into())
}

/// 从同一次磁盘快照读取原文和增强。没有增强文件时保持缺省状态。
fn capture(store: &Storage) -> Result<Archive> {
    let s = store.read_settings()?;
    let entries: Vec<Entry> = read(&store.local.join("subscriptions.yml"))?;
    let mut profiles = Vec::new();
    for mut entry in entries {
        let url = if entry.protected_url.is_empty() {
            None
        } else {
            let text = secret::transform(&entry.protected_url, false)?;
            entry.protected_url.clear();
            Some(String::from_utf8(text).map_err(|_| "无法读取订阅链接")?)
        };
        let yaml = store.yaml(entry.id)?;
        let selection = store
            .override_bytes(entry.id)?
            .map(String::from_utf8)
            .transpose()
            .map_err(|_| "无法读取本地配置")?;
        profiles.push(Profile {
            entry,
            url,
            yaml,
            selection,
        });
    }
    Ok(Archive {
        created: chrono::Utc::now().timestamp(),
        language: s.language,
        dark: s.dark,
        collapsed: s.sidebar_collapsed,
        active: s.active_profile,
        profiles,
    })
}

/// 仅抓取快照时持锁，密码派生和用户选文件时不阻塞连接开关。
pub(crate) fn export(password: String, browser: bool) -> Result<Value> {
    let password = Zeroizing::new(password);
    let store = Storage::open()?;
    let archive = {
        let _guard = begin_change()?;
        capture(&store)?
    };
    let encrypted = seal(&archive, &password)?;
    if browser {
        return Ok(Value::String(encrypted));
    }
    let name = format!(
        "Clash-Bee-{}.cbbackup",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );
    #[cfg(target_os = "linux")]
    let path = crate::platform::SaveDialog::Backup.choose(name, &archive.language)?;
    #[cfg(not(target_os = "linux"))]
    let path = rfd::FileDialog::new()
        .add_filter("Clash Bee", &["cbbackup"])
        .set_file_name(name)
        .save_file();
    let Some(path) = path else {
        return Ok(json!(false));
    };
    if path.starts_with(&store.local) || path == store.settings {
        return Err("请选择应用数据目录以外的位置".into());
    }
    replace(&path, encrypted.as_bytes())?;
    Ok(json!(true))
}

/// 所有订阅离线验证后才能发出预览，绝不访问更新服务器或启动内核。
fn prepare(store: &Storage, archive: &mut Archive) -> Result<()> {
    if chrono::DateTime::from_timestamp(archive.created, 0).is_none() {
        return Err(INVALID.into());
    }
    let mut ids = HashSet::new();
    for p in &mut archive.profiles {
        let id = p.entry.id;
        if !ids.insert(id) || !p.entry.protected_url.is_empty() {
            return Err(INVALID.into());
        }
        if let Some(address) = &p.url {
            let parsed = reqwest::Url::parse(address.trim()).map_err(|_| INVALID)?;
            if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
                return Err(INVALID.into());
            }
            p.entry.protected_url = secret::transform(address.as_bytes(), true)?;
        }
        let selection = if let Some(text) = &p.selection {
            let parsed: Selection = serde_yaml_ng::from_str(text).map_err(|_| INVALID)?;
            // 复用单项写入时的校验，避免异常的批量大小或超时绕过界面。
            let options = serde_json::to_value(parsed.delay).map_err(|_| INVALID)?;
            let mut checked = delay::Options::default();
            for (name, value) in options.as_object().ok_or(INVALID)? {
                checked.change(name, Some(value.clone()))?;
            }
            serde_yaml_ng::from_str(text).map_err(|_| INVALID)?
        } else {
            Value::Null
        };
        let raw = p.yaml.as_bytes();
        profile_view(&p.entry, raw, &selection)?;
        crate::mihomo::proxy::plan(id, raw, selection, &store.local)?;
    }
    if archive.active.is_some_and(|id| !ids.contains(&id)) {
        return Err(INVALID.into());
    }
    Ok(())
}

/// 把确认绑定到这份密文和将要覆盖的文件，自动刷新或用户编辑后需要重新核对。
fn fingerprint(paths: &[&Path], content: &str) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(Sha256::digest(content.as_bytes()));
    for path in paths {
        match fs::read(path) {
            Ok(bytes) => {
                hash.update([1]);
                hash.update(Sha256::digest(bytes));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => hash.update([0]),
            Err(_) => return Err("无法读取本地配置".into()),
        }
    }
    Ok(STANDARD.encode(hash.finalize()))
}

/// 同一 UUID 还原原文与本地选择，保留备份以外的订阅，提交失败按文件原字节恢复。
fn apply(
    store: &Storage,
    archive: Archive,
    content: &str,
    confirmation: Option<String>,
) -> Result<Value> {
    let index = store.local.join("subscriptions.yml");
    let mut entries: Vec<Entry> = read(&index)?;
    let mut settings = store.read_settings()?;
    let files: Vec<_> = archive
        .profiles
        .iter()
        .flat_map(|p| [store.profile(p.entry.id), store.selection(p.entry.id)])
        .collect();
    let mut paths = vec![store.settings.as_path(), index.as_path()];
    paths.extend(files.iter().map(PathBuf::as_path));
    let revision = fingerprint(&paths, content)?;
    let existing: HashSet<_> = entries.iter().map(|e| e.id).collect();
    let Some(expected) = confirmation else {
        let profiles: Vec<_> = archive
            .profiles
            .iter()
            .map(|p| json!({"name":p.entry.name,"replace":existing.contains(&p.entry.id)}))
            .collect();
        return Ok(json!({"profiles":profiles,"created":archive.created,"revision":revision}));
    };
    if revision != expected {
        return Err("本地配置已更新，请重新预览备份".into());
    }
    let status = crate::mihomo::proxy::status();
    if !status.is_object() || !status["ports"].is_null() {
        return Err("请先在运行概览中停止内核，再恢复备份".into());
    }
    let incoming: HashSet<_> = archive.profiles.iter().map(|p| p.entry.id).collect();
    entries.retain(|e| !incoming.contains(&e.id));
    // 备份中的 null 表示没有当前订阅，也要覆盖本机原来的选择。
    settings.active_profile = archive.active;
    settings.language = archive.language;
    settings.dark = archive.dark;
    settings.sidebar_collapsed = archive.collapsed;
    settings.connection_enabled = false;
    settings.last_connected = false;
    transaction(
        &paths,
        || {
            let mut restored = Vec::new();
            for p in archive.profiles {
                let id = p.entry.id;
                store.write_raw(id, p.yaml.as_bytes())?;
                if let Some(text) = p.selection {
                    store.write_overrides(id, text.as_bytes())?;
                } else if let Err(e) = fs::remove_file(store.selection(id))
                    && e.kind() != ErrorKind::NotFound
                {
                    return Err("保存配置失败".into());
                }
                restored.push(p.entry);
            }
            restored.append(&mut entries);
            // 列表允许隔离坏文件，恢复事务必须逐份严格校验后才能提交。
            for entry in &restored {
                store.read_profile(entry)?;
            }
            save(&index, &restored)?;
            store.save_settings(&settings)
        },
        || Ok(()),
    )?;
    Ok(json!(true))
}

/// 预览和确认都验证完整密文，避免在后端缓存已解密的订阅和密码。
pub(super) fn restore(
    content: String,
    password: String,
    confirmation: Option<String>,
) -> Result<Value> {
    let password = Zeroizing::new(password);
    let store = Storage::open()?;
    let mut archive = unseal(&content, &password)?;
    prepare(&store, &mut archive)?;
    let _guard = begin_change()?;
    apply(&store, archive, &content, confirmation)
}
#[cfg(test)]
mod tests {
    use super::*;
    /// 构造只包含一个合成订阅的可迁移快照，不访问应用目录。
    fn fixture(id: Uuid) -> Archive {
        let entry = Entry {
            id,
            name: "QA private name".into(),
            updated_at: 123,
            usage: Value::Null,
            protected_url: vec![],
            server_minutes: Some(1440),
            custom_minutes: Some(60),
            route: UpdateRoute::Bee,
        };
        let profile = Profile {
            entry,
            url: Some("https://example.invalid/qa-token".into()),
            yaml: concat!(
                "mixed-port: 38146\n",
                "proxies: [{name: demo, type: http, server: 127.0.0.1, port: 11000}]\n",
                "rules: ['MATCH,DIRECT']\n"
            )
            .into(),
            selection: Some("local:\n  mode: 直连\n".into()),
        };
        Archive {
            created: 123,
            language: Language::En,
            dark: true,
            collapsed: false,
            active: Some(id),
            profiles: vec![profile],
        }
    }
    /// 只覆盖同一份订阅，覆盖过程中失败时还原已写入的原文和增强。
    #[test]
    fn merge_and_rollback_preserve_other_profiles() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: root.path().join("settings.yml"),
            local: root.path().join("data"),
        };
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let restore = |mut archive: Archive| {
            let mut copy = fixture(archive.active.unwrap());
            prepare(&store, &mut copy)?;
            let preview = apply(&store, copy, "cipher", None)?;
            prepare(&store, &mut archive)?;
            apply(
                &store,
                archive,
                "cipher",
                Some(preview["revision"].as_str().unwrap().into()),
            )
        };
        restore(fixture(a)).unwrap();
        restore(fixture(b)).unwrap();
        let mut updated = fixture(a);
        updated.profiles[0].selection = None;
        updated.profiles[0].entry.name = "Changed A".into();
        restore(updated).unwrap();
        let result = capture(&store).unwrap();
        assert_eq!(result.profiles.len(), 2);
        assert!(result.profiles[0].selection.is_none());
        assert_eq!(result.profiles[1].entry.id, b);
        let mut invalid = fixture(a);
        invalid.profiles[0].selection = Some("delay:\n  batchSize: 0\n".into());
        assert!(prepare(&store, &mut invalid).is_err());
        let original = fs::read(store.profile(a)).unwrap();
        // 模拟未参与还原的订阅损坏，触发最终快照校验失败。
        replace(&store.profile(b), b"bad: [").unwrap();
        let mut changed = fixture(a);
        changed.profiles[0].yaml.push_str("mode: global\n");
        assert!(restore(changed).is_err());
        assert_eq!(fs::read(store.profile(a)).unwrap(), original);
        assert!(!store.selection(a).exists());
    }

    /// 密码、密文和版本任一不匹配均拒绝，不能输出可读的名称或令牌。
    #[test]
    fn backup_authenticates_all_content() {
        let archive = fixture(Uuid::new_v4());
        let sealed = seal(&archive, "QA-only").unwrap();
        assert!(!sealed.contains("QA private") && !sealed.contains("qa-token"));
        assert_eq!(unseal(&sealed, "QA-only").unwrap().active, archive.active);
        assert!(unseal(&sealed, "wrong").is_err());
        let mut bytes = STANDARD
            .decode(sealed.strip_prefix(MAGIC).unwrap())
            .unwrap();
        bytes[29] ^= 1;
        assert!(unseal(&format!("{MAGIC}{}", STANDARD.encode(bytes)), "QA-only").is_err());
        assert!(unseal("CB2.bad", "QA-only").is_err());
    }
    /// 预览不写入，期间有改动则拒绝提交；最终原文、选择及地址可以往返。
    #[test]
    fn preview_without_effects_then_restore() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: root.path().join("settings.yml"),
            local: root.path().join("data"),
        };
        let id = Uuid::new_v4();
        let sample = || {
            let mut a = fixture(id);
            prepare(&store, &mut a).unwrap();
            a
        };
        let preview = || {
            apply(&store, sample(), "cipher", None).unwrap()["revision"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let stale = preview();
        assert!(!store.local.exists());
        save(
            &store.settings,
            &Settings {
                system_proxy: true,
                ..Settings::default()
            },
        )
        .unwrap();
        assert!(apply(&store, sample(), "cipher", Some(stale)).is_err());
        assert!(!store.profile(id).exists());
        apply(&store, sample(), "cipher", Some(preview())).unwrap();
        let captured = capture(&store).unwrap();
        assert_ne!(
            fs::read(store.profile(id)).unwrap(),
            captured.profiles[0].yaml.as_bytes()
        );
        assert_ne!(
            fs::read(store.selection(id)).unwrap(),
            captured.profiles[0].selection.as_ref().unwrap().as_bytes()
        );
        assert!(read::<Settings>(&store.settings).unwrap().system_proxy);
        assert_eq!(captured.profiles[0].url, fixture(id).profiles[0].url);
        assert_eq!(captured.profiles[0].entry.route, UpdateRoute::Bee);
        assert_eq!(
            captured.profiles[0].selection,
            fixture(id).profiles[0].selection
        );
        assert_eq!(captured.profiles[0].yaml, fixture(id).profiles[0].yaml);
        let mut inactive = sample();
        inactive.active = None;
        let revision = apply(&store, sample(), "cipher", None).unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        apply(&store, inactive, "cipher", Some(revision)).unwrap();
        let restored = read::<Settings>(&store.settings).unwrap();
        assert_eq!(restored.active_profile, None);
        assert!(!restored.connection_enabled);
        assert!(!restored.last_connected);
        let mut duplicate = fixture(id);
        duplicate.profiles.extend(fixture(id).profiles);
        assert!(prepare(&store, &mut duplicate).is_err());
    }
}
