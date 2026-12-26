//! 各订阅独立保存手动测速偏好。组和提供者的健康检查仍由内核按云端原文执行。
use super::{Deserialize, Result, Serialize, Value};
use reqwest::Url;

/// None 表示继续跟随当前订阅，尤其不能把某一组的地址复制给其他组。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Options {
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batch_size: Option<usize>,
}

/// 每个节点解析自己的测速目标，超时单位为毫秒。
pub(crate) struct Target {
    pub url: String,
    pub timeout: u64,
}

/// 避免将凭据带入控制器的查询参数，隔离调试时只允许访问本机。
fn checked_url(raw: &str, testing: bool) -> Result<String> {
    let url = Url::parse(raw.trim()).map_err(|_| "测速地址无效")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || (testing && !matches!(url.host_str(), Some("127.0.0.1" | "[::1]")))
    {
        return Err("测速地址无效".into());
    }
    Ok(url.into())
}

impl Options {
    /// 预览缓存和实际测速共用本地覆盖项，旧订阅缺少设置时继续跟随云端。
    pub(super) fn read(selection: &Value) -> Result<Self> {
        selection
            .get("delay")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|_| "无法读取本地设置".into())
    }

    /// 所有字段恢复后整个 delay 段从本地增强中消失。
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// 一次只改一个字段。单节点接口以有符号 16 位整数解析超时时间。
    pub(super) fn change(&mut self, key: &str, value: Option<Value>) -> Result<()> {
        match key {
            "url" => {
                self.url = value
                    .map(|v| checked_url(v.as_str().ok_or("测速地址无效")?, false))
                    .transpose()?
            }
            "timeout" => {
                self.timeout = value
                    .map(|v| {
                        v.as_u64()
                            .filter(|n| (1..=32767).contains(n))
                            .ok_or("测速超时时间无效")
                    })
                    .transpose()?
            }
            "batchSize" => {
                self.batch_size = value
                    .map(|v| {
                        v.as_u64()
                            .filter(|n| (1..=128).contains(n))
                            .map(|n| n as usize)
                            .ok_or("测速批量大小无效")
                    })
                    .transpose()?
            }
            _ => return Err("无效的设置项".into()),
        }
        Ok(())
    }

    /// 独立合并地址和超时时间，优先使用当前策略组，其次是该节点的提供者。
    pub(crate) fn resolve(
        &self,
        data: &Value,
        group: Option<&str>,
        provider: Option<&str>,
    ) -> Result<Target> {
        let group = group
            .and_then(|name| {
                data["proxy-groups"]
                    .as_array()?
                    .iter()
                    .find(|g| g["name"] == name)
            })
            .unwrap_or(&Value::Null);
        let health = provider
            .map(|name| &data["proxy-providers"][name]["health-check"])
            .unwrap_or(&Value::Null);
        let url = self
            .url
            .as_deref()
            .or_else(|| {
                [group, health]
                    .iter()
                    .find_map(|v| v["url"].as_str().filter(|s| !s.trim().is_empty()))
            })
            .unwrap_or("https://www.gstatic.com/generate_204");
        let timeout = self
            .timeout
            .or_else(|| {
                [group, health]
                    .iter()
                    .find_map(|v| v["timeout"].as_u64().filter(|n| *n > 0))
            })
            .unwrap_or(5000);
        if !(1..=32767).contains(&timeout) {
            return Err("测速超时时间无效".into());
        }
        let url = checked_url(url, crate::platform::allow_network_change().is_err())?;
        Ok(Target { url, timeout })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 仅指定超时时间时，订阅地址仍会随组和提供者的变化更新。
    #[test]
    fn individual_delay_overrides() {
        let data = json!({"proxy-groups":[{"name":"G","url":"http://127.0.0.1/g?a=1&b=2"}],
            "proxy-providers":{"P":{"health-check":{"url":"http://127.0.0.1/p","timeout":2300}}}});
        let mut opts = Options::default();
        let cloud = opts.resolve(&data, Some("G"), Some("P")).unwrap();
        assert_eq!(cloud.timeout, 2300);
        assert!(cloud.url.ends_with("/g?a=1&b=2"));
        opts.change("timeout", Some(json!(1800))).unwrap();
        let target = opts.resolve(&data, None, Some("P")).unwrap();
        assert_eq!(target.timeout, 1800);
        assert!(target.url.ends_with("/p"));
        opts.change("timeout", None).unwrap();
        assert!(opts.is_empty());
        assert_eq!(opts.resolve(&data, Some("G"), None).unwrap().timeout, 5000);
        assert!(opts.resolve(&data, None, None).is_err());
    }

    /// 无效协议、越界值、负数和凭据不能写入订阅偏好。
    #[test]
    fn invalid_options_do_not_mutate() {
        let mut opts = Options::default();
        for (key, value) in [
            ("url", json!("file:///private")),
            ("url", json!("http://user:pass@127.0.0.1/")),
            ("timeout", json!(32768)),
            ("timeout", json!(-1)),
            ("batchSize", json!(0)),
            ("batchSize", json!(129)),
        ] {
            assert!(opts.change(key, Some(value)).is_err());
        }
        assert!(opts.is_empty());
    }
}
