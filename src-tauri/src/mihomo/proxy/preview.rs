//! 预览沿用转发实例的合并逻辑。校验只执行随包内核的 -t，不启动转发实例，不接触在线控制器。
use super::{Result, build_plan, merge};
use crate::mihomo::{Probe, executable};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// 返回保护性隔离前的合并结果。客户端接管的控制器、端口和选点不写回订阅。
pub(crate) fn merged(raw: &[u8], selection: &Value) -> Result<Value> {
    merge(raw, selection)
}

/// 校验副本经过与连接前相同的入站检查，然后去掉所有监听与自动更新。
/// -t 只解析定义，规则解析却可能自动拉取缺失 GEO 数据，故所有下载目标都使用不可访问的协议。
fn offline(data: &Value) -> Result<Value> {
    let mut copy = build_plan(Uuid::nil(), data.clone(), Value::Null, Path::new(""))?.data;
    copy["geo-auto-update"] = json!(false);
    copy["geodata-mode"] = json!(false);
    copy["geox-url"] =
        json!({"geoip":"offline:","geosite":"offline:","asn":"offline:","mmdb":"offline:"});
    if copy["ntp"].is_object() {
        copy["ntp"]["enable"] = json!(false);
    }
    if copy["tun"].is_object() {
        copy["tun"]["auto-redirect"] = json!(false);
    }
    for section in ["proxy-providers", "rule-providers"] {
        if let Some(items) = copy.get_mut(section).and_then(Value::as_object_mut) {
            for provider in items.values_mut() {
                if provider["type"] == "http" {
                    provider["url"] = json!("offline:");
                }
                if provider["health-check"].is_object() {
                    provider["health-check"]["enable"] = json!(false);
                    provider["health-check"]["url"] = json!("offline:");
                }
            }
        }
    }
    Ok(copy)
}

/// 内核原始错误可能直接包含整条规则、路径、订阅 URL 或密码。只返回受控的字段和数字位置。
fn diagnosis(output: &str, yaml: &str) -> Value {
    // 忽略启动信息里的 GeoSite、GeoIP 等字样，以免把后续不相关的错误定位到 GEO 设置。
    let all = output.to_ascii_lowercase();
    let log = all
        .lines()
        .rev()
        .find(|line| line.contains("level=error") || line.contains("level=fatal"))
        .unwrap_or(&all);
    let mut field = [
        ("proxy group", "proxy-groups"),
        ("proxy provider", "proxy-providers"),
        ("rule provider", "rule-providers"),
        ("sub-rule", "sub-rules"),
        ("nameserver", "dns"),
        ("dns", "dns"),
        ("fake-ip", "dns"),
        ("sniffer", "sniffer"),
        ("geoip", "geox-url"),
        ("geosite", "geox-url"),
        ("tunnel", "tunnels"),
        ("tun.", "tun"),
        ("hosts", "hosts"),
        ("proxy ", "proxies"),
        ("rule", "rules"),
    ]
    .into_iter()
    .find_map(|(marker, field)| log.contains(marker).then_some(field))
    .unwrap_or("");
    let mut item = None;
    if let Ok(re) = regex::Regex::new(r"\b(proxy group|proxy|rules)\s*\[?(\d+)[\]:]")
        && let Some(parts) = re.captures(log)
    {
        field = match &parts[1] {
            "proxy group" => "proxy-groups",
            "proxy" => "proxies",
            _ => "rules",
        };
        item = parts[2]
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_add(1));
    } else if let Ok(re) = regex::Regex::new(r"\bline (\d+):")
        && let Some(parts) = re.captures(log)
        && let Ok(line) = parts[1].parse::<usize>()
        && let Some(name) = yaml
            .lines()
            .take(line)
            .filter(|s| !s.starts_with([' ', '-']))
            .filter_map(|s| s.split_once(':').map(|(key, _)| key))
            .last()
        && matches!(
            name,
            "mode"
                | "ipv6"
                | "proxies"
                | "proxy-groups"
                | "proxy-providers"
                | "rule-providers"
                | "rules"
                | "sub-rules"
                | "hosts"
                | "dns"
                | "tun"
                | "sniffer"
                | "profile"
                | "ntp"
                | "log-level"
                | "find-process-mode"
                | "authentication"
                | "geodata-loader"
                | "geosite-matcher"
                | "tcp-concurrent"
                | "unified-delay"
                | "keep-alive-idle"
                | "keep-alive-interval"
        )
    {
        field = name;
    }
    let reason = if log.contains("offline:") || log.contains("download") || log.contains("mmdb") {
        "resource"
    } else if log.contains("duplicate") {
        "duplicate"
    } else if log.contains("not found") || log.contains("does not exist") {
        "missing"
    } else if log.contains("loop") || log.contains("cycle") {
        "cycle"
    } else if log.contains("unmarshal") {
        "type"
    } else {
        "invalid"
    };
    json!({"status":"failed","reason":reason,"key":field,"item":item})
}

/// 并行排空管道，只保留末尾诊断。日志不落盘且不会因大量输出阻塞内核退出。
fn tail(mut stream: impl Read) -> Vec<u8> {
    let mut log = Vec::new();
    let mut buffer = [0; 8192];
    while let Ok(n) = stream.read(&mut buffer) {
        if n == 0 {
            break;
        }
        log.extend_from_slice(&buffer[..n]);
        if log.len() > 65536 {
            log.drain(..32768);
        }
    }
    log
}

/// 使用一次性目录与只读的内置 GEO 副本。通过标准输入提交配置，路径和命令行不包含账户信息。
fn run(copy: Value) -> Result<Value> {
    const FAIL: &str = "无法执行内核校验";
    let dir = tempfile::tempdir().map_err(|_| FAIL)?;
    for (name, bytes) in [
        (
            "country.mmdb",
            include_bytes!("../../../target/country.mmdb").as_slice(),
        ),
        (
            "geosite.dat",
            include_bytes!("../../../target/geosite.dat").as_slice(),
        ),
    ] {
        fs::write(dir.path().join(name), bytes).map_err(|_| FAIL)?;
    }
    let yaml = serde_yaml_ng::to_string(&copy).map_err(|_| FAIL)?;
    let (binary, _copy) = executable()?;
    let mut cmd = Command::new(binary);
    cmd.current_dir(dir.path())
        .env_clear()
        .env("TMPDIR", dir.path())
        .env("TEMP", dir.path())
        .env("TMP", dir.path())
        .env("SKIP_SYSTEM_IPV6_CHECK", "1")
        .arg("-t")
        .arg("-d")
        .arg(dir.path())
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
    }
    let mut process = Probe(
        cmd.spawn().map_err(|_| FAIL)?,
        #[cfg(any(windows, target_os = "linux"))]
        None,
    );
    let mut input = process.0.stdin.take().ok_or(FAIL)?;
    let out = process.0.stdout.take().ok_or(FAIL)?;
    let err = process.0.stderr.take().ok_or(FAIL)?;
    let stdout = thread::spawn(move || tail(out));
    let stderr = thread::spawn(move || tail(err));
    let writer = thread::spawn(move || {
        let sent = input.write_all(yaml.as_bytes()).is_ok();
        (sent, yaml)
    });
    let started = Instant::now();
    loop {
        if let Some(status) = process.0.try_wait().map_err(|_| FAIL)? {
            let (sent, yaml) = writer.join().map_err(|_| FAIL)?;
            let mut log = stdout.join().map_err(|_| FAIL)?;
            log.push(b'\n');
            log.extend(stderr.join().map_err(|_| FAIL)?);
            if !sent {
                return Err(FAIL.into());
            }
            if status.success() {
                return Ok(json!({"status":"passed"}));
            }
            return Ok(diagnosis(&String::from_utf8_lossy(&log), &yaml));
        }
        if started.elapsed() > Duration::from_secs(15) {
            // Probe 的 Drop 仅停止并等待本次校验进程，三个匿名管道随之关闭。
            return Ok(json!({"status":"failed","reason":"timeout"}));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// 连接前的端口及入站配置错误在构建方案时直接返回，不探测也不占用真实端口。
pub(crate) fn validate(data: &Value) -> Value {
    let copy = match offline(data) {
        Ok(copy) => copy,
        Err(message) => {
            let key = match message.as_str() {
                "代理端口无效或重复" => "mixed-port / port / socks-port",
                "请通过 TUN 模式管理虚拟网卡" | "监听地址、类型或端口无效" => {
                    "listeners"
                }
                _ => "",
            };
            return json!({"status":"failed","key":key,"message":message});
        }
    };
    run(copy).unwrap_or_else(|message| json!({"status":"failed","reason":"core","message":message}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 校验仅处理副本，不把监听或远程下载地址交给候选实例。
    #[test]
    fn offline_copy_is_inert() {
        let raw = json!({
            "external-controller":"127.0.0.1:7777","secret":"controller",
            "mixed-port":7899,"port":1111,"allow-lan":true,"listeners":[],"tunnels":[],
            "dns":{"listen":"127.0.0.1:5353"},"tun":{"enable":true,"auto-redirect":true},
            "ntp":{"enable":true,"write-to-system":true},"geox-url":{"geoip":"https://example.test/geo"},
            "proxy-providers":{"p":{"type":"http","url":"https://example.test/token","health-check":{"enable":true}}},
            "rule-providers":{"r":{"type":"http","url":"https://example.test/rules"}}
        });
        let result = offline(&raw).unwrap();
        for key in [
            "external-controller",
            "secret",
            "mixed-port",
            "port",
            "listeners",
            "tunnels",
        ] {
            assert!(result.get(key).is_none());
        }
        assert_eq!(result["tun"]["enable"], false);
        assert_eq!(result["ntp"]["enable"], false);
        assert_eq!(result["dns"]["listen"], "");
        assert!(!result.to_string().contains("example.test"));
        assert_eq!(raw["tun"]["enable"], true);
        assert_eq!(raw["mixed-port"], 7899);
    }

    /// 仅过滤 classical 中内核本来就跳过的规则，不能静默改变主规则或域名集合。
    #[test]
    fn classical_url_regex_is_omitted_only_in_core_copy() {
        let data = json!({
            "rules":["RULE-SET,ads,REJECT","MATCH,DIRECT"],
            "rule-providers":{
                "ads":{"type":"inline","behavior":"classical","payload":[
                    "URL-REGEX,^https://example.test/","DOMAIN,example.test",
                    " url-regex ,x","DOMAIN-KEYWORD,URL-REGEX"
                ]},
                "names":{"type":"inline","behavior":"domain","payload":["url-regex.test"]}
            }
        });
        let copy = offline(&data).unwrap();
        assert_eq!(copy["rules"], data["rules"]);
        assert_eq!(
            copy["rule-providers"]["names"],
            data["rule-providers"]["names"]
        );
        assert_eq!(
            copy["rule-providers"]["ads"]["payload"],
            json!(["DOMAIN,example.test", "DOMAIN-KEYWORD,URL-REGEX"])
        );
        assert_eq!(
            data["rule-providers"]["ads"]["payload"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
    }

    /// 错误仅包含结构化位置，不让内核日志把规则明文或凭据带回 WebView。
    #[test]
    fn safe_location() {
        let diagnostic = diagnosis(
            "level=info msg=Geosite\nlevel=error msg=sniffer: invalid config\nconfiguration test failed",
            "",
        );
        assert_eq!(diagnostic["key"], "sniffer");
        let report = diagnosis(
            "rules[27] [DOMAIN,secret,DIRECT] error: proxy [private] not found",
            "",
        );
        assert_eq!(report["item"], 28);
        assert_eq!(report["key"], "rules");
        assert_eq!(report["reason"], "missing");
        assert!(!report.to_string().contains("private"));
        assert_eq!(diagnosis("proxy group[0]: missing secret", "")["item"], 1);
        assert_eq!(
            diagnosis(
                "line 3: cannot unmarshal detail",
                "mode: rule\ndns:\n  enable: []"
            )["key"],
            "dns"
        );
    }
}
