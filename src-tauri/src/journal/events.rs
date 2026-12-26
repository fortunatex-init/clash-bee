//! 固定动作名称只描述操作结果，不序列化请求内容。常规状态轮询不会反复写入数据库。
use super::client;
use crate::{
    Command,
    config::{Preference, Request as C, SelectionChange as S},
    mihomo::Operation as M,
};
use serde_json::Value;

pub(crate) type Event = (&'static str, &'static str);
/// 在请求完成后再依据返回值区分离线测速内核与转发内核。
const RESTART: Event = ("重启内核", "Restart core");

impl Command {
    /// 仅用户操作、订阅任务和维护动作生成事件。客户端无需读取原始订阅地址或节点凭据。
    pub(crate) fn event(&self) -> Option<Event> {
        Some(match self {
            Self::History(_) => return None,
            Self::Config(request) => match request {
                C::Load
                | C::StartupPage { .. }
                | C::SimulateRule { .. }
                | C::RuleSandbox { .. }
                | C::RuleConflicts { .. }
                | C::RuleStats { .. }
                | C::UpdateSettings { .. }
                | C::CheckUpdate
                | C::ServiceSites { .. }
                | C::Preview { .. }
                | C::ShareLink { .. }
                | C::ReadYaml { .. }
                | C::Enhancement { change: None, .. } => return None,
                C::Backup { .. } => ("导出加密备份", "Export encrypted backup"),
                C::Restore {
                    confirmation: None, ..
                } => return None,
                C::Restore { .. } => ("恢复配置备份", "Restore configuration"),
                C::Import { .. } => ("导入远程订阅", "Import remote profile"),
                C::ImportFile { .. } => ("导入本地订阅", "Import local profile"),
                C::SaveYaml { .. } => ("保存订阅 YAML", "Save profile YAML"),
                C::ExportYaml { .. } => ("导出订阅文件", "Export profile"),
                C::Refresh { .. } => ("更新订阅", "Update profile"),
                C::UpdateAddress { .. } => ("修改订阅地址", "Change subscription URL"),
                C::UpdateProfile { .. } => ("修改订阅设置", "Change profile settings"),
                C::Schedule { .. } => ("修改订阅更新周期", "Change profile update interval"),
                C::Activate { .. } => ("切换订阅", "Switch profile"),
                C::Delete { .. } => ("删除订阅", "Delete profile"),
                C::Language { .. } => ("切换界面语言", "Change interface language"),
                C::Preference {
                    key: Preference::SystemProxy,
                    value: true,
                    ..
                } => ("开启系统代理设置", "Enable system proxy preference"),
                C::Preference {
                    key: Preference::SystemProxy,
                    value: false,
                    ..
                } => ("关闭系统代理设置", "Disable system proxy preference"),
                C::Preference { .. } | C::LogPageSize { .. } => return None,
                C::TrafficRetention { .. } => ("修改流量保留天数", "Change traffic retention"),
                C::HistoryRetention { .. } => ("修改历史保留天数", "Change history retention"),
                C::NodeQuality { .. } => return None,
                C::ClearNodeQuality { .. } => {
                    ("清空当前订阅测速历史", "Clear profile delay history")
                }
                C::Enhancement {
                    area,
                    change: Some(change),
                    ..
                } if matches!(area.as_str(), "collections" | "appRoutes" | "ruleIndex") => {
                    match change["section"].as_str() {
                        Some("rules" | "rule-providers" | "sub-rules") => {
                            ("编辑分流规则", "Edit routing rules")
                        }
                        Some("proxy-groups") => ("编辑策略组", "Edit proxy groups"),
                        _ => ("编辑代理节点", "Edit proxies"),
                    }
                }
                C::Enhancement {
                    change: Some(change),
                    ..
                } if change["kind"] == "restore" => ("恢复订阅设置", "Restore profile settings"),
                C::Enhancement { .. } => ("保存高级设置", "Save advanced settings"),
                C::Selection { change, .. } => match change {
                    S::Delay { .. } => ("修改测速设置", "Change delay settings"),
                    S::Node { .. } => ("切换代理节点", "Switch proxy"),
                    S::Follow { .. } => ("恢复跟随订阅", "Restore profile setting"),
                    S::Sort { .. } => ("修改节点排序", "Change proxy order"),
                    S::NodeNote { .. } => ("编辑节点别名与备注", "Edit proxy alias and note"),
                    S::HomeGroups { .. } => ("修改首页固定组", "Change pinned overview groups"),
                    S::Favorite { value: true, .. } => ("收藏节点", "Add proxy to favorites"),
                    S::Favorite { value: false, .. } => {
                        ("取消收藏节点", "Remove proxy from favorites")
                    }
                    S::Field { key, .. } => match key.as_str() {
                        "mode" => ("切换代理模式", "Change proxy mode"),
                        "tun" => ("修改 TUN 模式", "Change TUN mode"),
                        "port" => ("修改混合端口", "Change mixed port"),
                        _ => ("保存代理设置", "Save proxy settings"),
                    },
                },
                C::Delay { .. } | C::DelayCache { .. } | C::RuntimeNodes { .. } => return None,
            },
            Self::Core(operation) => match operation {
                M::Connect { enabled: true, .. } => ("启动内核", "Start core"),
                M::Connect { enabled: false, .. } => ("停止内核", "Stop core"),
                M::Restart => RESTART,
                M::ServiceInstall => ("安装 TUN 服务", "Install TUN service"),
                M::ServiceRestart => ("重启 TUN 服务", "Restart TUN service"),
                M::ServiceUninstall => ("卸载 TUN 服务", "Uninstall TUN service"),
                M::ClearTraffic => ("清除流量统计", "Clear traffic history"),
                M::Api { call } => match call.op.as_str() {
                    "restart" => ("重启内核", "Restart core"),
                    "patchConfigs" | "debugMode" => {
                        ("调整内核运行参数", "Change running core settings")
                    }
                    "reloadConfigs" => ("重新加载内核配置", "Reload core configuration"),
                    "flushDns" | "flushFakeip" => ("清理内核缓存", "Flush core cache"),
                    "configsGeo" | "upgradeGeo" => ("更新地理数据", "Update geographic data"),
                    "closeConnection" | "closeConnections" => {
                        ("断开代理连接", "Close proxy connections")
                    }
                    _ => return None,
                },
                _ => return None,
            },
        })
    }
}

/// 不记录任意错误文本。可识别的原因用固定文案提示，防止上游响应包含链接或密钥。
pub(crate) fn finish(event: Option<Event>, result: &Result<Value, String>) {
    let Some((zh, en)) = event else { return };
    match result {
        Ok(Value::Bool(false)) => {}
        Ok(data) if (zh, en) == RESTART && data["probeOnly"] == true => {
            client(
                "info",
                "测速内核已就绪，转发内核未启动。",
                "Test core ready. The forwarding core is stopped.",
            );
        }
        Ok(_) => client("info", &format!("{zh}成功"), &format!("{en} succeeded")),
        Err(error) => {
            let (reason, english) = failure_reason(error);
            client(
                "error",
                &format!("{zh}失败{reason}"),
                &format!("{en} failed{english}"),
            );
        }
    }
}

/// 加密错误本身也包含“订阅”，须优先识别，避免误报为订阅内容异常。
fn failure_reason(error: &str) -> Event {
    if error == crate::subscriptions::secret::FAILED {
        (
            "，无法加密或解密本地订阅，请检查系统账户和密钥存储",
            " (cannot protect or unlock this profile, check your system account and key store)",
        )
    } else if error.contains("CAP_NET_ADMIN") {
        (
            "，Mihomo 缺少 CAP_NET_ADMIN 权限",
            " (Mihomo lacks CAP_NET_ADMIN)",
        )
    } else if error.contains("已被占用") {
        ("，端口已被占用", " (port in use)")
    } else if error.contains("服务尚未就绪") {
        ("，TUN 服务尚未就绪", " (TUN service is not ready)")
    } else if error.contains("解析") || error.contains("格式") {
        ("，配置格式无效", " (invalid configuration)")
    } else if error.contains("已更新") {
        ("，配置已更新", " (configuration changed)")
    } else if error.contains("下载") || error.contains("订阅服务") || error.contains("请求超时")
    {
        ("，无法获取远程数据", " (remote data unavailable)")
    } else if error.contains("订阅") {
        ("，请检查订阅", " (check the profile)")
    } else {
        ("", "")
    }
}

/// 确认加密原因与界面一致，其他订阅错误仍不得带出原始内容。
#[test]
fn encryption_failure_is_not_a_profile_error() {
    let message = crate::subscriptions::secret::FAILED;
    let (zh, en) = failure_reason(message);
    assert_eq!(zh.strip_prefix('，'), Some(message));
    assert!(en.contains("key store"));
    assert_eq!(failure_reason("订阅失败 sensitive").0, "，请检查订阅");
}
