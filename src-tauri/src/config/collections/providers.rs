//! provider 和 sub-rules 在 YAML 中均为有序映射。仅在编辑视图中把键投影为 name。
use super::{INVALID, Item, Result, Value, json};
use serde_json::Map;
use std::path::{Component, Path};

/// 映射条目在编辑器中与现有节点、分组使用同一种稳定 ID，原文顺序保持不变。
pub(super) fn expand(key: &str, items: &Map<String, Value>) -> Result<Vec<Value>> {
    items
        .iter()
        .map(|(name, data)| {
            if key == "sub-rules" {
                if !data.is_array() {
                    return Err(INVALID.into());
                }
                Ok(json!({"name":name,"rules":data}))
            } else {
                let mut fields = data.as_object().cloned().ok_or(INVALID)?;
                fields.insert("name".into(), json!(name));
                Ok(Value::Object(fields))
            }
        })
        .collect()
}

/// 恢复真实 YAML 形状。订阅提供者中若已有扩展字段 name，保留其值，不用映射键替代它。
pub(super) fn insert(
    output: &mut Map<String, Value>,
    key: &str,
    source: &Value,
    mut item: Item,
) -> Result<()> {
    let extra = source.get(item.initial()).and_then(|v| v.get("name"));
    let fields = item.value.as_object_mut().ok_or(INVALID)?;
    let name = fields
        .shift_remove("name")
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or(INVALID)?;
    if output.contains_key(&name) {
        return Err("集合或子规则名称已存在".into());
    }
    let actual = if key == "sub-rules" {
        fields.shift_remove("rules").ok_or(INVALID)?
    } else {
        if let Some(value) = extra {
            fields.insert("name".into(), value.clone());
        }
        item.value
    };
    output.insert(name, actual);
    Ok(())
}

/// 仅校验本次编辑涉及的地址。错误信息不能携带令牌、请求头、路径或响应正文。
fn url(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|text| reqwest::Url::parse(text).ok())
        .is_some_and(|url| url.has_host() && matches!(url.scheme(), "http" | "https"))
}

/// 限制手工输入的文件来源和 HTTP 缓存到内核工作区内，避免覆盖内核自己的数据库。
fn valid_path(raw: &str) -> bool {
    let path = Path::new(raw);
    !raw.trim().is_empty()
        && !raw.contains(['\0', ':'])
        && !raw.starts_with(['/', '\\'])
        && !raw
            .split(['/', '\\'])
            .any(|s| s.trim_end_matches(' ') == ".." || crate::platform::device_name(s))
        && path
            .components()
            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
        && path.file_name().is_some()
        && !matches!(
            raw.replace('\\', "/")
                .trim_start_matches("./")
                .to_lowercase()
                .as_str(),
            "cache.db" | "country.mmdb" | "geoip.dat" | "geosite.dat" | "geoip.metadb" | "asn.mmdb"
        )
}

/// 延续内核的宽松读入行为，导入的历史配置只在用户实际编辑对应字段时检查。
pub(super) fn validate(key: &str, value: &Value, old: Option<&Value>) -> Result<()> {
    let new = old.is_none_or(|v| v["type"] != value["type"]);
    let changed = |k: &str| new || old.is_none_or(|v| v[k] != value[k]);
    let ty = value["type"].as_str().ok_or(INVALID)?;
    let proxy = key == "proxy-providers";
    if new && !matches!(ty, "http" | "file" | "inline") {
        return Err(INVALID.into());
    }
    if ty == "http" && changed("url") && !url(&value["url"]) {
        return Err("请填写有效的集合下载地址".into());
    }
    if changed("path")
        && (ty == "file" || ty == "http" && value.get("path").is_some_and(|s| s != ""))
        && !value["path"].as_str().is_some_and(valid_path)
    {
        return Err("请填写内核工作目录内的集合相对路径".into());
    }
    for k in ["interval", "size-limit"] {
        if changed(k) && value.get(k).is_some_and(|n| !n.is_u64()) {
            return Err("集合间隔和大小必须是非负整数".into());
        }
    }
    if changed("header")
        && let Some(headers) = value.get("header")
    {
        for (name, field) in headers.as_object().ok_or(INVALID)? {
            let valid = |v: &Value| v.as_str().is_some_and(|s| !s.contains(['\r', '\n']));
            if name.trim().is_empty()
                || name.contains(['\r', '\n'])
                || !valid(field) && field.as_array().is_none_or(|v| !v.iter().all(valid))
            {
                return Err("集合请求头格式无效".into());
            }
        }
    }
    if changed("payload") && (ty == "inline" || value.get("payload").is_some()) {
        let payload = value["payload"].as_array().ok_or("集合内容无效")?;
        if payload.iter().any(|entry| {
            if proxy {
                ["name", "type"]
                    .iter()
                    .any(|k| entry[*k].as_str().is_none_or(|s| s.trim().is_empty()))
            } else {
                entry.as_str().is_none_or(|s| s.trim().is_empty())
            }
        }) {
            return Err("集合内容无效".into());
        }
    }
    if proxy {
        if changed("health-check")
            && let Some(health) = value.get("health-check")
        {
            let fields = health.as_object().ok_or(INVALID)?;
            if ["interval", "timeout"]
                .iter()
                .any(|k| fields.get(*k).is_some_and(|v| !v.is_u64()))
                || ["enable", "lazy"]
                    .iter()
                    .any(|k| fields.get(*k).is_some_and(|v| !v.is_boolean()))
                || (health["enable"] == true || fields.get("url").is_some_and(|s| s != ""))
                    && !url(&health["url"])
            {
                return Err("请检查集合健康检查参数".into());
            }
        }
    } else if (changed("format") || changed("behavior"))
        && (!matches!(
            value["behavior"].as_str(),
            Some("domain" | "ipcidr" | "classical")
        ) || value
            .get("format")
            .is_some_and(|s| !matches!(s.as_str(), Some("yaml" | "text" | "mrs" | "")))
            || value["format"] == "mrs" && value["behavior"] == "classical")
    {
        return Err("规则集合的行为或格式不匹配".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{apply, change, view};
    use super::*;

    /// 更新原文以后只覆盖真正修改的健康检查字段，不固化地址、过滤器或未知字段。
    #[test]
    fn provider_edits_are_sparse_and_reversible() {
        let mut data = json!({"proxy-providers":{"Asia":{"type":"http","url":"https://example.test/secret","health-check":{"enable":true,"url":"https://example.test/ping","interval":500},"name":"custom","x-option":"first"}}});
        let before = view(&data, &Value::Null).unwrap();
        let row = &before["proxy-providers"][0];
        let mut value = row["value"].clone();
        value["health-check"]["interval"] = json!(300);
        let patch = change(
            &data,
            &Value::Null,
            &json!({"section":"proxy-providers","kind":"edit","id":row["id"],"value":value}),
        )
        .unwrap();
        assert!(!patch.to_string().contains("secret"));
        data["proxy-providers"]["Asia"]["health-check"]["enable"] = json!(false);
        data["proxy-providers"]["Asia"]["x-option"] = json!("second");
        apply(&mut data, &patch).unwrap();
        let provider = &data["proxy-providers"]["Asia"];
        assert_eq!(provider["name"], "custom");
        assert_eq!(provider["x-option"], "second");
        assert_eq!(provider["health-check"]["enable"], false);
        assert_eq!(provider["health-check"]["interval"], 300);
    }

    /// 非法地址、越界路径、协议不匹配和无效 payload 均在持久化前拒绝。
    #[test]
    fn validate_provider_sources() {
        for name in [
            "con",
            "NUL.yaml",
            "aUx /proxy",
            "cache/COM1.yml",
            r"rules\lpt9.txt",
            "PrN .dat",
            "COM¹",
        ] {
            assert!(!valid_path(name), "{name}");
        }
        assert!(valid_path("cache/console/com10.yaml"));
        for value in [
            json!({"type":"file","path":"../profile.yml"}),
            json!({"type":"http","url":"file:///x"}),
            json!({"type":"http","url":"https://example.test","path":"cache.db"}),
            json!({"type":"inline","payload":["bad"]}),
        ] {
            assert!(validate("proxy-providers", &value, None).is_err());
        }
        assert!(
            validate(
                "rule-providers",
                &json!({"type":"inline","behavior":"classical","format":"mrs","payload":[]}),
                None
            )
            .is_err()
        );
        assert!(validate("rule-providers",&json!({"type":"file","behavior":"domain","format":"mrs","path":"./rules/domains.mrs"}),None).is_ok());
    }
}
