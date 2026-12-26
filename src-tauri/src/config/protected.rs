//! 云端原文和每份订阅的本地覆盖使用独立保护范围。事务快照仍按磁盘原字节回滚。
use super::{Result, Selection, Storage, replace, secret};
use serde::de::DeserializeOwned;
use std::{fs, io::ErrorKind};
use uuid::Uuid;

impl Storage {
    /// 打开已有订阅，保留注释、换行和 YAML 锚点，不因读取旧格式而改写文件。
    pub(super) fn raw(&self, id: Uuid) -> Result<Vec<u8>> {
        let data = fs::read(self.profile(id)).map_err(|_| "无法读取订阅文件")?;
        secret::open(data, &format!("profile:{id}"))
    }

    /// 导出、编辑和备份读取同一份用户原文，不能把本机密文当作 YAML 分享。
    pub(super) fn yaml(&self, id: Uuid) -> Result<String> {
        String::from_utf8(self.raw(id)?).map_err(|_| "无法读取本地 YAML 文件".into())
    }

    /// 加密完成后才创建临时文件，原子替换的中间文件也只含密文。
    pub(super) fn write_raw(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        replace(
            &self.profile(id),
            &secret::seal(bytes, &format!("profile:{id}"))?,
        )
    }

    /// 仅文件缺失表示无本地设置。解密失败不能视为空设置，否则可能覆盖原有数据。
    pub(super) fn override_bytes(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        match fs::read(self.selection(id)) {
            Ok(data) => secret::open(data, &format!("overrides:{id}")).map(Some),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err("无法读取本地配置".into()),
        }
    }

    /// 各读取方按需恢复完整选择或 YAML 值，不改变缺省行为。
    pub(super) fn overrides<T: DeserializeOwned + Default>(&self, id: Uuid) -> Result<T> {
        match self.override_bytes(id)? {
            Some(data) => serde_yaml_ng::from_slice(&data).map_err(|_| "本地配置格式不正确".into()),
            None => Ok(T::default()),
        }
    }

    /// 恢复备份时保留覆盖原文，使用当前账户的密钥重新保护。
    pub(super) fn write_overrides(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        replace(
            &self.selection(id),
            &secret::seal(bytes, &format!("overrides:{id}"))?,
        )
    }

    /// 基础选择与高级增强统一加密，避免任一保存入口把其他敏感字段写回明文。
    pub(super) fn save_selection(&self, id: Uuid, value: &Selection) -> Result<()> {
        let text = serde_yaml_ng::to_string(value).map_err(|_| "无法序列化配置")?;
        self.write_overrides(id, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Request, SelectionChange, execute_in};
    use serde_json::json;

    /// 模拟旧版选点首次改写为密文，离线保存 TUN 偏好后重新读取，不能退回原节点。
    #[test]
    fn legacy_node_switch_and_tun_survive_reload() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let view = execute_in(&store, Request::ImportFile {
            name: "test".into(),
            content: "proxies: [{name: BR_2, type: ss}, {name: BR_3, type: ss}]\nproxy-groups: [{name: main, type: select, proxies: [BR_2, BR_3]}]\n".into(),
        }).unwrap();
        let id = serde_json::from_value(view["settings"]["activeProfile"].clone()).unwrap();
        replace(&store.selection(id), b"choices: {main: BR_2}\n").unwrap();
        for change in [
            SelectionChange::Node {
                group: "main".into(),
                name: "BR_3".into(),
            },
            SelectionChange::Field {
                key: "tun".into(),
                value: json!(true),
            },
        ] {
            let result = execute_in(&store, Request::Selection { id, change }).unwrap();
            assert_eq!(result["choices"]["main"], "BR_3");
            let reloaded = execute_in(&store, Request::Load).unwrap();
            assert_eq!(
                reloaded["profiles"][0]["selection"]["choices"]["main"],
                "BR_3"
            );
        }
        assert_eq!(store.overrides::<Selection>(id).unwrap().local["tun"], true);
        assert!(!String::from_utf8_lossy(&fs::read(store.selection(id)).unwrap()).contains("BR_3"));
    }

    /// 模拟旧版本的明文文件。读取和分享保持原字节，保存哪份文件才保护哪份。
    #[test]
    fn legacy_read_is_passive_and_writes_protect_only_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let original = "# note\r\nproxies: [{name: demo, type: ss, password: cloud-only}]\r\n";
        let local = b"local: {ipv6: true}\nadvanced: {authentication: {op: set, value: [user:local-only]}}\n";
        let run = |req| execute_in(&store, req);
        let snapshot = run(Request::ImportFile {
            name: "test".into(),
            content: original.into(),
        })
        .unwrap();
        let id = serde_json::from_value(snapshot["settings"]["activeProfile"].clone()).unwrap();
        let profile = store.profile(id);
        let selection = store.selection(id);
        assert!(!String::from_utf8_lossy(&fs::read(&profile).unwrap()).contains("cloud-only"));
        replace(&profile, original.as_bytes()).unwrap();
        replace(&selection, local).unwrap();
        assert_eq!(run(Request::Load).unwrap()["profiles"][0]["id"], json!(id));
        assert_eq!(run(Request::ReadYaml { id }).unwrap(), original);
        assert_eq!(fs::read(&profile).unwrap(), original.as_bytes());
        assert_eq!(fs::read(&selection).unwrap(), local);
        run(Request::Selection {
            id,
            change: SelectionChange::Favorite {
                name: "demo".into(),
                value: true,
            },
        })
        .unwrap();
        assert!(!String::from_utf8_lossy(&fs::read(&selection).unwrap()).contains("local-only"));
        assert_eq!(fs::read(&profile).unwrap(), original.as_bytes());
        let changed = format!("{original}mode: direct\r\n");
        run(Request::SaveYaml {
            id,
            original: original.into(),
            content: changed.clone(),
        })
        .unwrap();
        assert!(!String::from_utf8_lossy(&fs::read(&profile).unwrap()).contains("cloud-only"));
        assert_eq!(run(Request::ReadYaml { id }).unwrap(), changed);
        assert!(
            String::from_utf8(store.override_bytes(id).unwrap().unwrap())
                .unwrap()
                .contains("local-only")
        );
    }

    /// 密文损坏或混放时不能误作空配置，保存失败要保留原始文件供用户恢复。
    #[test]
    fn ciphertext_is_bound_to_profile_and_role() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage {
            settings: dir.path().join("settings.yml"),
            local: dir.path().join("data"),
        };
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        store.write_raw(id, b"demo").unwrap();
        let mut bytes = fs::read(store.profile(id)).unwrap();
        replace(&store.profile(other), &bytes).unwrap();
        assert!(store.raw(other).is_err());
        replace(&store.selection(id), &bytes).unwrap();
        assert!(store.overrides::<Selection>(id).is_err());
        bytes.truncate(bytes.len() / 2);
        replace(&store.profile(id), &bytes).unwrap();
        assert!(store.raw(id).is_err());
        assert_eq!(fs::read(store.profile(id)).unwrap(), bytes);
    }
}
