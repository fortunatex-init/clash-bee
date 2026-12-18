//! 配置预览读取一份一致的订阅与覆盖快照，不保存配置，不打开正在运行的控制器。
use super::{Result, Storage, begin_change, document_json};
use crate::mihomo::proxy::preview as core;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::ErrorKind,
};
use uuid::Uuid;

const MASK: &str = "••••";
const ERROR: &str = "无法生成配置预览";

/// 对节点、认证、请求头、私钥和路径做整项遮挡，防止别名展开后在另一条路径泄露。
fn private(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace('_', "-");
    let field = key.rsplit('.').next().unwrap_or(&key);
    matches!(
        field,
        "server"
            | "sni"
            | "servername"
            | "host"
            | "path"
            | "psk"
            | "auth"
            | "user"
            | "username"
            | "uuid"
            | "uid"
            | "id"
            | "cert"
            | "geox-url"
            | "external-ui"
            | "external-controller"
            | "client-id"
            | "cookie"
            | "credentials"
            | "before"
            | "after"
            | "reserved"
            | "uri"
    ) || [
        "password",
        "passwd",
        "secret",
        "token",
        "key",
        "header",
        "authentication",
        "authorization",
        "certificate",
        "private",
        "url",
        "api-key",
        "access-id",
        "auth-str",
        "obfs-password",
        "session-id",
        "account",
    ]
    .iter()
    .any(|needle| field.contains(needle))
}

/// 用户提供的 URL、PEM、带口令地址、原始行 ID 不应作为裸字符串或映射键返回。
fn opaque(text: &str) -> bool {
    text.contains("://")
        || text.contains('@')
        || text.contains("-----BEGIN")
        || text.starts_with("c:")
        || text.starts_with("l:")
        || text.contains("Bearer ")
        || text.contains("token=")
        || text.contains("password=")
}

/// 遮挡在 Rust 侧完成。对未知文本保守处理，避免靠前端 CSS 隐藏真实值。
fn redact(value: &mut Value, key: &str) {
    if private(key) {
        *value = json!(MASK);
        return;
    }
    match value {
        Value::Array(values) => {
            for v in values {
                redact(v, key);
            }
        }
        Value::Object(fields) => {
            let rebuild = fields.keys().any(|key| opaque(key));
            if rebuild {
                for (i, (name, mut item)) in std::mem::take(fields).into_iter().enumerate() {
                    let new_name = if opaque(&name) {
                        format!("{MASK} #{}", i + 1)
                    } else {
                        name
                    };
                    redact(&mut item, &new_name);
                    fields.insert(new_name, item);
                }
            } else {
                for (name, item) in fields {
                    // 编辑记录的 value 与对应字段使用同一种遮挡规则。
                    redact(item, if name == "value" { key } else { name });
                }
            }
        }
        Value::String(s) => {
            let leaf = key.rsplit('.').next().unwrap_or(key);
            if opaque(s)
                || !matches!(
                    leaf,
                    "mode"
                        | "name"
                        | "type"
                        | "op"
                        | "stack"
                        | "device"
                        | "network"
                        | "cipher"
                        | "flow"
                        | "protocol"
                        | "log-level"
                        | "find-process-mode"
                        | "enhanced-mode"
                        | "cache-algorithm"
                        | "fake-ip-filter-mode"
                        | "dns-mode"
                        | "congestion-controller"
                        | "fake-ip-range"
                        | "fake-ip-range6"
                        | "inet6-address"
                        | "listen"
                        | "bind-address"
                        | "behavior"
                        | "format"
                        | "rules"
                        | "proxies"
                        | "use"
                        | "proxy"
                        | "dialer-proxy"
                        | "fallback"
                        | "nameserver"
                        | "default-nameserver"
                        | "direct-nameserver"
                        | "proxy-server-nameserver"
                        | "route-address-set"
                        | "route-exclude-address-set"
                        | "route-address"
                        | "route-exclude-address"
                        | "dns-hijack"
                        | "loopback-address"
                        | "interface-name"
                        | "geodata-loader"
                        | "geosite-matcher"
                        | "fake-ip-filter"
                        | "empty-fallback"
                        | "strategy"
                        | "global-ua"
                )
            {
                *s = MASK.into();
            }
        }
        _ => (),
    }
}

/// 仅在明确查看原文时保留注释、锚点和原始排版。默认由已遮挡的内存值重新生成 YAML。
fn yaml(value: &Value, key: &str, reveal: bool) -> Result<String> {
    if reveal {
        return serde_yaml_ng::to_string(value).map_err(|_| ERROR.into());
    }
    let mut safe = value.clone();
    redact(&mut safe, key);
    serde_yaml_ng::to_string(&safe).map_err(|_| ERROR.into())
}

/// 按名称或完整规则原文对齐。重复值依出现顺序匹配，插入一条不会令后续所有规则都标成修改。
fn anchors(left: &[Value], right: &[Value]) -> Vec<(usize, usize)> {
    fn identity(row: &Value) -> Option<&str> {
        row.as_str().or_else(|| row.get("name")?.as_str())
    }
    let mut positions = HashMap::<&str, VecDeque<usize>>::new();
    for (i, row) in left.iter().enumerate() {
        if let Some(name) = identity(row) {
            positions.entry(name).or_default().push_back(i);
        }
    }
    // 在原文序号上求最长递增子序列，避免对大型规则表构造二维比较矩阵。
    let mut pairs = Vec::<(usize, usize, Option<usize>)>::new();
    let mut tails = Vec::<usize>::new();
    for (j, row) in right.iter().enumerate() {
        let Some(i) = identity(row)
            .and_then(|n| positions.get_mut(n))
            .and_then(VecDeque::pop_front)
        else {
            continue;
        };
        let at = tails.partition_point(|n| pairs[*n].0 < i);
        let prev = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(pairs.len());
        } else {
            tails[at] = pairs.len();
        }
        pairs.push((i, j, prev));
    }
    let mut result = Vec::with_capacity(tails.len() + 1);
    let mut cursor = tails.last().copied();
    while let Some(p) = cursor {
        let (i, j, prev) = pairs[p];
        result.push((i, j));
        cursor = prev;
    }
    result.reverse();
    result.push((left.len(), right.len()));
    result
}

/// 先比较真实值再分别遮挡，凭据变更即使两侧都显示掩码，也不会从变更列表消失。
fn compare(
    path: &str,
    field: &str,
    left: Option<&Value>,
    right: Option<&Value>,
    reveal: bool,
    rows: &mut Vec<Value>,
) -> Result<()> {
    if left == right {
        return Ok(());
    }
    if reveal || !private(field) {
        match (left, right) {
            (Some(Value::Object(a)), Some(Value::Object(b))) => {
                for name in a.keys().chain(b.keys().filter(|n| !a.contains_key(*n))) {
                    let label = if !reveal && opaque(name) { MASK } else { name };
                    let next = if path.is_empty() {
                        label.to_owned()
                    } else {
                        format!("{path}.{label}")
                    };
                    compare(&next, name, a.get(name), b.get(name), reveal, rows)?;
                }
                return Ok(());
            }
            (Some(Value::Array(a)), Some(Value::Array(b))) => {
                let (mut l, mut r) = (0, 0);
                for (i, j) in anchors(a, b) {
                    for k in 0..(i - l).max(j - r) {
                        let index = if r + k < j { r + k } else { l + k };
                        compare(
                            &format!("{path}[{}]", index + 1),
                            field,
                            a[l..i].get(k),
                            b[r..j].get(k),
                            reveal,
                            rows,
                        )?;
                    }
                    if j < b.len() {
                        compare(
                            &format!("{path}[{}]", j + 1),
                            field,
                            a.get(i),
                            b.get(j),
                            reveal,
                            rows,
                        )?;
                    }
                    (l, r) = (i + 1, j + 1);
                }
                return Ok(());
            }
            _ => (),
        }
    }
    let show = |v: &Value| yaml(v, field, reveal);
    let before = left.map(show).transpose()?;
    let after = right.map(show).transpose()?;
    rows.push(json!({"path":path,"before":before,"after":after}));
    Ok(())
}

/// 配置损坏时仍可查看能读取的部分。解析错误只取行列号，不复制 YAML 报错中的原始片段。
fn invalid(target: &str, bytes: &[u8], reveal: bool, message: &str) -> Value {
    let location = serde_yaml_ng::from_slice::<Value>(bytes)
        .err()
        .and_then(|e| e.location());
    let mut result = json!({"cloud":"","local":"","merged":"","changes":[],"check":{
        "status":"failed","tab":target,"message":message,
        "line":location.as_ref().map(|p|p.line()),"column":location.as_ref().map(|p|p.column()),
    }});
    if reveal {
        result[target] = json!(String::from_utf8_lossy(bytes));
    }
    result
}

/// 与写入操作互斥的范围只覆盖两次文件读取，耗时的比对和离线内核校验均不占写锁。
pub(super) fn inspect(storage: &Storage, id: Uuid, validate: bool, reveal: bool) -> Result<Value> {
    let (raw, local) = {
        let _guard = begin_change()?;
        let raw = fs::read(storage.profile(id)).map_err(|_| "无法读取订阅文件")?;
        let local = match fs::read(storage.selection(id)) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => vec![],
            Err(_) => return Err("无法读取本地配置".into()),
        };
        (raw, local)
    };
    let cloud = match document_json(&raw) {
        Ok(data) => data,
        Err(message) => return Ok(invalid("cloud", &raw, reveal, &message)),
    };
    let original = if reveal {
        String::from_utf8_lossy(&raw).into_owned()
    } else {
        yaml(&cloud, "", false)?
    };
    let selection: Value = if local.is_empty() {
        Value::Null
    } else {
        match serde_yaml_ng::from_slice(&local) {
            Ok(v) => v,
            Err(_) => {
                let mut failed = invalid("local", &local, reveal, "本地配置格式不正确");
                failed["cloud"] = Value::String(original);
                return Ok(failed);
            }
        }
    };
    // 界面排序、测速偏好与运行时选点不属于合并配置，不能误报为用户修改的 YAML 字段。
    let mut edits = json!({});
    for key in ["local", "advanced", "collections"] {
        if let Some(values) = selection
            .get(key)
            .filter(|v| !v.is_null() && !v.as_object().is_some_and(|m| m.is_empty()))
        {
            edits[key] = values.clone();
        }
    }
    let local = if edits.as_object().is_some_and(|m| m.is_empty()) {
        String::new()
    } else {
        yaml(&edits, "", reveal)?
    };
    let merged = match core::merged(&raw, &selection) {
        Ok(value) => value,
        Err(message) => {
            return Ok(
                json!({"cloud":original,"local":local,"merged":"","changes":[],"check":{"status":"failed","tab":"local","message":message}}),
            );
        }
    };
    let mut changes = vec![];
    compare("", "", Some(&cloud), Some(&merged), reveal, &mut changes)?;
    let check = if validate {
        core::validate(&merged)
    } else {
        Value::Null
    };
    let merged = yaml(&merged, "", reveal)?;
    let mut result = json!({"check":check});
    result["cloud"] = Value::String(original);
    result["local"] = Value::String(local);
    result["merged"] = Value::String(merged);
    result["changes"] = Value::Array(changes);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 合成订阅覆盖凭据、注释和 YAML 锚点；预览不得改动原文或落盘写入合并结果。
    #[test]
    fn read_only_merge_and_mask() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage {
            settings: temp.path().join("settings.yml"),
            local: temp.path().to_owned(),
        };
        let id = Uuid::new_v4();
        let raw = "# private-note\r\nmode: rule\r\nsecret: hidden-token\r\nproxies: [{name: node, type: ss, password: &pw private-pw, server: example.test}]\r\nextension: *pw\r\n";
        let local = "local: {mode: 全局, ipv6: false, port: 0}\nadvanced:\n  authentication: {op: set, value: ['user:private-login']}\n";
        super::super::replace(&storage.profile(id), raw.as_bytes()).unwrap();
        super::super::replace(&storage.selection(id), local.as_bytes()).unwrap();
        let hidden = inspect(&storage, id, false, false).unwrap();
        let text = hidden.to_string();
        for secret in [
            "private-note",
            "hidden-token",
            "private-pw",
            "example.test",
            "private-login",
        ] {
            assert!(!text.contains(secret));
        }
        assert!(hidden["merged"].as_str().unwrap().contains("mode: global"));
        assert_eq!(hidden["changes"].as_array().unwrap().len(), 4);
        let shown = inspect(&storage, id, false, true).unwrap();
        assert_eq!(shown["cloud"], raw);
        assert!(shown["merged"].as_str().unwrap().contains("private-login"));
        assert_eq!(fs::read(storage.profile(id)).unwrap(), raw.as_bytes());
        assert_eq!(fs::read(storage.selection(id)).unwrap(), local.as_bytes());
        assert!(!storage.settings.exists());
    }

    /// 插入、删除和移动采用有序匹配；同名节点修改密码仍记录为一项变更且不泄露前后值。
    #[test]
    fn sparse_differences() {
        let a = json!({"rules":["a","b","b","c"],"proxies":[{"name":"n","password":"old"}]});
        let b = json!({"rules":["x","a","b","b","c"],"proxies":[{"name":"n","password":"new"}]});
        let mut rows = Vec::new();
        compare("", "", Some(&a), Some(&b), false, &mut rows).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "rules[1]");
        assert_eq!(rows[1]["path"], "proxies[1].password");
        assert_eq!(rows[1]["before"], rows[1]["after"]);
    }

    /// 脱敏预览不通过异常详情把损坏的原文传回界面。
    #[test]
    fn parse_error_location() {
        let report = invalid("cloud", b"mode: [private\n", false, "bad yaml");
        assert!(report["check"]["line"].is_number());
        assert!(!report.to_string().contains("private"));
    }
}
