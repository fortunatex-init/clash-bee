//! 对本应用持有的回环控制器维持独立日志流。页面切换、翻页与暂停不会断开采集。
use super::{Entry, STORE, Source, client, now};
use crate::mihomo::proxy::api;
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// 只限制管道中尚未交付的批次，正常采集不按条数截断历史。
const MAX_BATCH: usize = 2 * 1024 * 1024;
const MAX_LINE: usize = 128 * 1024;

/// 当前实例持有异步读取任务。丢弃时取消空闲的网络读取，无需等待下一条日志。
pub(crate) struct Stream {
    reader: Reader,
    task: tauri::async_runtime::JoinHandle<()>,
    minimum: Arc<AtomicU8>,
}

/// 用户侧和服务侧使用同一份已脱敏队列。系统服务不接受用户文件路径。
#[derive(Clone, Default)]
pub(crate) struct Reader(Arc<Mutex<Buffer>>);
#[derive(Default)]
struct Buffer {
    entries: Vec<Entry>,
    size: usize,
    lost: bool,
    disconnected: bool,
}

/// 断流提示和丢弃标志用于在客户端日志中告知采集异常。
#[derive(serde::Serialize, serde::Deserialize, Default)]
pub(crate) struct Batch {
    entries: Vec<Entry>,
    /// 仅在客户端分流临时开启的路由事件，不参与管道序列化或普通日志写入。
    #[serde(skip)]
    probe: Vec<Entry>,
    lost: bool,
    disconnected: bool,
}

impl Batch {
    /// 保留微秒接收时间用于去重，临时提高级别才得到的路由不得进入普通历史。
    pub(crate) fn routes(&self) -> impl Iterator<Item = (i64, &str, bool)> {
        self.entries
            .iter()
            .map(|e| (e, false))
            .chain(self.probe.iter().map(|e| (e, true)))
            .filter(|(e, _)| e.level == "info")
            .map(|(e, private)| (e.received, e.message.as_str(), private))
    }

    /// 管道断流或积压丢弃时，不能把空批次当作没有新连接。
    pub(crate) fn incomplete(&self) -> bool {
        self.lost || self.disconnected
    }
}

/// 恢复级别时，管道或本地队列内可能还有上一次录制的事件。按接收时间隔离到批次排空。
struct PrivateWindow {
    from: i64,
    until: i64,
    minimum: u8,
}

/// 一次取出的日志可能横跨多次录制及设置变更。普通历史只保留用户原本允许的级别。
fn isolate(windows: &mut Vec<PrivateWindow>, batch: &mut Batch, through: i64) {
    if windows.is_empty() {
        return;
    }
    let mut regular = Vec::new();
    for entry in std::mem::take(&mut batch.entries) {
        if windows
            .iter()
            .any(|w| (w.from..=w.until).contains(&entry.received) && rank(&entry.level) < w.minimum)
        {
            // warning/error 也可能因 silent 临时变为 info 而多出，探针只需要 info 路由。
            if entry.level == "info"
                && (entry.message.starts_with("[TCP] ") || entry.message.starts_with("[UDP] "))
            {
                batch.probe.push(entry);
            }
        } else {
            regular.push(entry);
        }
    }
    batch.entries = regular;
    windows.retain(|w| w.until >= through);
}

/// 尊重本次内核的日志级别，热更新无需重连已有控制器。
fn rank(level: &str) -> u8 {
    match level {
        "debug" => 0,
        "warning" | "warn" => 2,
        "error" | "fatal" | "panic" => 3,
        "silent" => 4,
        _ => 1,
    }
}

/// 只保留展示所需字段。订阅链接、控制器、认证头和凭据在进入内存队列前脱敏。
fn record(raw: &[u8], controller: &str, secret: &str, minimum: u8) -> Option<Entry> {
    let mut value: Value = serde_json::from_slice(raw).ok()?;
    let level = rank(
        value["level"]
            .as_str()
            .or_else(|| value["type"].as_str())
            .unwrap_or("info"),
    );
    if level < minimum || level > 3 {
        return None;
    }
    api::sanitize(&mut value, "logs", controller, secret);
    let message = value["message"]
        .as_str()
        .or_else(|| value["payload"].as_str())?
        .to_owned();
    let fields = value["fields"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(|_| value["fields"].to_string());
    Some(Entry {
        received: now(),
        level: ["debug", "info", "warning", "error"][level as usize].into(),
        message,
        fields,
        english: None,
    })
}

impl Reader {
    /// 每次提取后立即交换空缓冲区，序列化和写盘不持有采集锁。
    pub(crate) fn take(&self) -> Batch {
        let mut buf = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        buf.size = 0;
        Batch {
            entries: std::mem::take(&mut buf.entries),
            probe: Vec::new(),
            lost: std::mem::take(&mut buf.lost),
            disconnected: buf.disconnected,
        }
    }

    /// 单行异常或接收端过慢时不允许日志挤占代理进程内存。
    fn push(&self, item: Option<Entry>, minimum: &AtomicU8) {
        let mut buf = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        buf.disconnected = false;
        if let Some(mut item) = item {
            // 解析和脱敏期间可能已经恢复级别。在队列锁内重新确认，避免迟到的临时消息越过隔离尾批。
            item.received = now();
            if rank(&item.level) < minimum.load(Ordering::Acquire) {
                return;
            }
            let size = item.message.len() + item.fields.as_ref().map_or(0, String::len) + 160;
            if buf.size + size <= MAX_BATCH {
                buf.entries.push(item);
                buf.size += size;
                return;
            }
        }
        buf.lost = true;
    }
}

impl Stream {
    /// 仅连接内部生成的控制器。禁用系统代理和重定向，防止回环日志流进入用户的代理。
    pub(crate) fn open(base: String, controller: String, secret: String, level: &str) -> Self {
        let reader = Reader::default();
        let incoming = reader.clone();
        let minimum = Arc::new(AtomicU8::new(rank(level)));
        let threshold = minimum.clone();
        let task = tauri::async_runtime::spawn(async move {
            let url = format!("{base}/logs?level=debug&format=structured");
            loop {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(3))
                    .build();
                if let Ok(client) = client
                    && let Ok(mut response) = client
                        .get(&url)
                        .bearer_auth(&secret)
                        .send()
                        .await
                        .and_then(|r| r.error_for_status())
                {
                    let mut line = Vec::new();
                    let mut discard = false;
                    while let Ok(Some(chunk)) = response.chunk().await {
                        for part in chunk.split_inclusive(|b| *b == b'\n') {
                            if line.len() + part.len() > MAX_LINE {
                                discard = true;
                            }
                            if !discard {
                                line.extend_from_slice(part);
                            }
                            if part.last() == Some(&b'\n') {
                                if discard {
                                    incoming.push(None, &threshold);
                                } else if let Some(item) = record(
                                    &line,
                                    &controller,
                                    &secret,
                                    threshold.load(Ordering::Relaxed),
                                ) {
                                    incoming.push(Some(item), &threshold);
                                } else if let Ok(mut buf) = incoming.0.lock() {
                                    buf.disconnected = false;
                                }
                                discard = false;
                                line.clear();
                            }
                        }
                    }
                }
                if let Ok(mut buf) = incoming.0.lock() {
                    buf.disconnected = true;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        Self {
            reader,
            task,
            minimum,
        }
    }
    /// 更新最低级别，不修改配置文件或连接状态。
    pub(crate) fn set_level(&self, level: &str) {
        self.minimum.store(rank(level), Ordering::Release);
    }
    /// 获取已脱敏事件的单消费者句柄。
    pub(crate) fn reader(&self) -> Reader {
        self.reader.clone()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// 仅在用户进程做批量落盘。停止代理时最后取一次，不等待内核再产生消息。
pub(crate) struct Recorder {
    stop: mpsc::Sender<()>,
    handle: Option<thread::JoinHandle<()>>,
    /// 每个转发实例独立持有，服务和本地内核都在写盘前执行同一份过滤。
    private: Arc<Mutex<Vec<PrivateWindow>>>,
}
impl Recorder {
    /// 提升内核级别之前先建立隔离，防止第一批临时日志进入历史。
    pub(crate) fn begin_probe(&self, original: &str) {
        let mut windows = self
            .private
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        windows.push(PrivateWindow {
            from: now(),
            until: i64::MAX,
            minimum: rank(original),
        });
    }

    /// 只有内核和接收端都已恢复才结束隔离，尚未读取的尾批仍按原级别筛选。
    pub(crate) fn end_probe(&self) {
        let mut windows = self
            .private
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(window) = windows.last_mut()
            && window.until == i64::MAX
        {
            window.until = now();
        }
    }

    /// 从本机内存或服务管道立即取得一批事件，避免对窗口请求和连接统计造成长时间阻塞。
    pub(crate) fn start(
        read: impl Fn() -> Option<Batch> + Send + 'static,
        observe: impl Fn(i64, Option<Arc<Batch>>) + Send + 'static,
    ) -> Self {
        let (stop, rx) = mpsc::channel();
        let private = Arc::new(Mutex::new(Vec::new()));
        let windows = private.clone();
        let handle = thread::Builder::new()
            .name("log-writer".into())
            .spawn(move || {
                let mut offline = false;
                loop {
                    let done = !matches!(
                        rx.recv_timeout(Duration::from_millis(450)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    );
                    // 以开始读取的时刻为准，避免把管道往返期间尚未取出的日志误报为已交付。
                    let through = now();
                    let batch = read().map(|mut batch| {
                        let mut windows = windows
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        isolate(&mut windows, &mut batch, through);
                        Arc::new(batch)
                    });
                    observe(through / 1000, batch.clone());
                    let disconnected = batch.as_ref().is_none_or(|b| b.disconnected);
                    if !done && disconnected != offline {
                        if disconnected {
                            client(
                                "warning",
                                "内核日志连接中断，正在重试",
                                "Core log stream disconnected, retrying",
                            );
                        } else {
                            client("info", "内核日志连接已恢复", "Core log stream restored");
                        }
                        offline = disconnected;
                    }
                    if let Some(batch) = batch {
                        if batch.lost {
                            client(
                                "warning",
                                "内核日志过多，部分记录未保存",
                                "Some core log records were dropped due to high volume",
                            );
                        }
                        if let Some(db) = STORE.get() {
                            let _ = db.append(Source::Core, &batch.entries);
                        }
                    }
                    if done {
                        break;
                    }
                }
            })
            .ok();
        if handle.is_none() {
            client(
                "error",
                "无法启动内核日志采集",
                "Could not start core logging",
            );
        }
        Self {
            stop,
            handle,
            private,
        }
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.handle.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 仅保留允许的级别和字段，原始控制器、URL 及嵌套认证属性不进入持久化记录。
    #[test]
    fn stream_filters_and_sanitizes_before_buffering() {
        let line=br#"{"level":"info","message":"127.0.0.1:12 example.test https://sub.test/key token=qwerty {\"password\":\"with spaces\"} private_key='hidden-value'","fields":[{"password":"abc","key":"Authorization","value":"classified-pair"},{"node":"selected","secret":"local-secret"}]}"#;
        assert!(record(line, "", "", rank("warning")).is_none());
        let item = record(line, "127.0.0.1:12", "local-secret", rank("info")).unwrap();
        let serialized = serde_json::to_string(&item).unwrap();
        for token in [
            "127.0.0.1:12",
            "sub.test",
            "qwerty",
            "with spaces",
            "hidden-value",
            "abc",
            "classified-pair",
            "local-secret",
        ] {
            assert!(
                !serialized.contains(token),
                "synthetic unmasked token: {token}"
            );
        }
        assert!(serialized.contains("example.test") && serialized.contains("selected"));
        let reader = Reader::default();
        reader.push(Some(item), &AtomicU8::new(rank("info")));
        assert_eq!(reader.take().entries.len(), 1);
        assert!(reader.take().entries.is_empty());
    }

    /// 同一批跨越两轮录制，前后普通事件保持原样，临时路由不会出现在普通条目或序列化结果中。
    #[test]
    fn private_probe_tail_stays_out_of_history() {
        let mut windows = vec![
            PrivateWindow {
                from: 100,
                until: 200,
                minimum: rank("warning"),
            },
            PrivateWindow {
                from: 300,
                until: 400,
                minimum: rank("silent"),
            },
        ];
        let mut batch = Batch::default();
        for (received, level, message) in [
            (99, "info", "before"),
            (100, "info", "[TCP] only-probe"),
            (120, "warning", "kept"),
            (200, "info", "[UDP] tail"),
            (300, "error", "quiet"),
            (310, "info", "unrelated"),
            (400, "info", "[TCP] private"),
            (401, "info", "after"),
        ] {
            batch.entries.push(Entry {
                received,
                level: level.into(),
                message: message.into(),
                fields: None,
                english: None,
            });
        }
        isolate(&mut windows, &mut batch, 401);
        assert!(windows.is_empty());
        assert_eq!(
            batch.entries.iter().map(|e| e.received).collect::<Vec<_>>(),
            [99, 120, 401]
        );
        assert_eq!(
            batch.probe.iter().map(|e| e.received).collect::<Vec<_>>(),
            [100, 200, 400]
        );
        // 普通路由可以补齐五分钟窗口，临时提高级别的批次只供操作录制。
        assert_eq!(
            batch
                .routes()
                .map(|(_, line, private)| (line, private))
                .collect::<Vec<_>>(),
            [
                ("before", false),
                ("after", false),
                ("[TCP] only-probe", true),
                ("[UDP] tail", true),
                ("[TCP] private", true),
            ]
        );
        let json = serde_json::to_string(&batch).unwrap();
        assert!(!json.contains("[TCP]") && !json.contains("[UDP]") && !json.contains("quiet"));
    }

    /// 解析时仍是 info，入队前恢复到 error 时不应留下临时消息。
    #[test]
    fn recheck_threshold_after_decode() {
        let item = record(
            br#"{"level":"info","message":"[TCP] private"}"#,
            "",
            "",
            rank("info"),
        )
        .unwrap();
        let reader = Reader::default();
        reader.push(Some(item), &AtomicU8::new(rank("error")));
        assert!(reader.take().entries.is_empty());
    }
}
