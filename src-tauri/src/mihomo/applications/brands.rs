//! 采集与界面展示共用同一份本地别名表。路径和父进程判断仍留在采集端。
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

/// 主程序别名可用于匹配系统登记项，辅助程序仅参与归属判断。
#[derive(Deserialize)]
struct Brand<'a> {
    name: &'a str,
    #[serde(default)]
    aliases: Vec<&'a str>,
    #[serde(default)]
    helpers: Vec<&'a str>,
    /// 共享进程只能在找不到宿主且产品名与通用版本信息一致时单独成组。
    fallback: Option<Vec<&'a str>>,
    en: Option<&'a str>,
}

/// 名称来自编译时嵌入的清单，不依赖外部文件和用户输入。
static BRANDS: LazyLock<HashMap<&str, Brand>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../src/lib/appBrands.json"))
        .expect("应用别名表格式错误")
});

/// 每个别名只能指向一个应用。多进程共用的文件名必须通过路径或宿主判断。
static ALIASES: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    let mut aliases = HashMap::new();
    for (&id, entry) in BRANDS.iter() {
        if entry.fallback.is_some() {
            continue;
        }
        for name in [id, entry.name]
            .into_iter()
            .chain(entry.aliases.iter().chain(&entry.helpers).copied())
        {
            let previous = aliases.insert(name.to_lowercase(), id);
            assert!(
                previous.is_none_or(|key| key == id),
                "重复的应用别名 {name}"
            );
        }
    }
    aliases
});

/// 进程名和产品名按完整名称匹配，微信的小程序子进程带有不同的版本后缀。
pub(super) fn brand(key: &str) -> Option<(&'static str, &'static str)> {
    let id = if key.starts_with("wechatappex") || key.starts_with("weixinappex") {
        "wechat"
    } else {
        *ALIASES.get(key)?
    };
    Some((id, BRANDS.get(id)?.name))
}

/// 无宿主时保留运行时自身的身份。通用版本信息不能参与其他程序的产品名匹配。
pub(super) fn standalone(key: &str, product: &str) -> Option<(&'static str, &'static str)> {
    let (id, entry) = BRANDS.get_key_value(key)?;
    let names = entry.fallback.as_ref()?;
    (product.is_empty()
        || product.eq_ignore_ascii_case(id)
        || product.eq_ignore_ascii_case(entry.name)
        || names.iter().any(|name| product.eq_ignore_ascii_case(name)))
    .then_some((*id, entry.name))
}

/// 图标仅取主程序或同组的主程序别名，不使用助手、运行时和启动器的图标。
#[cfg(windows)]
pub(super) fn main_executable(id: &str, key: &str) -> bool {
    BRANDS.get(id).is_some_and(|entry| {
        key == id
            || entry.name.eq_ignore_ascii_case(key)
            || entry
                .aliases
                .iter()
                .any(|name| name.eq_ignore_ascii_case(key))
    })
}

/// 系统登记项可能使用英文、中文或主程序名称。
pub(crate) fn icon_names(id: &str) -> Option<Vec<&'static str>> {
    let (key, entry) = BRANDS.get_key_value(id.strip_prefix("brand:")?)?;
    Some(
        [entry.name, *key]
            .into_iter()
            .chain(entry.en)
            .chain(entry.aliases.iter().copied())
            .collect(),
    )
}
