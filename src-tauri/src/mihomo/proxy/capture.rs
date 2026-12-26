//! 探针临时提高当前转发实例的日志详细程度，不改 Plan、订阅或增强设置。
use super::*;
use std::time::Instant;

/// 起点也是录制标识。迟到的停止请求不能关闭同一实例上的下一轮录制。
pub(super) struct Recording {
    from: i64,
    last_poll: Instant,
    /// 仅在本次录制实际接管级别时保存，被用户手动修改后立即放弃恢复权。
    original: Option<String>,
    /// 恢复失败时保持日志隔离，交给后台采样线程继续重试。
    restoring: bool,
}

impl Engine {
    /// 由本地进程或服务端的同一白名单校验单字段热更新。
    pub(super) fn patch(&self, key: &str, value: &Value) -> Result<()> {
        match self {
            Self::Local(rt) => patch_setting(rt, key, value),
            #[cfg(windows)]
            Self::Service(ch) => ch
                .call(&Request::Patch {
                    key: key.into(),
                    value: value.clone(),
                })
                .map(|_| ()),
        }
    }

    /// 读取运行时实际级别，避免把调试模式或临时调整误恢复为订阅默认值。
    fn log_level(&self) -> Result<String> {
        let call = api::Call {
            op: "configs".into(),
            args: json!({}),
        };
        let config = match self {
            Self::Local(rt) => api::request(&rt.client, &rt.base, &rt.secret, &call)?,
            #[cfg(windows)]
            Self::Service(ch) => ch.call(&Request::Api { call })?,
        };
        config["log-level"]
            .as_str()
            .filter(|_| hot_value("log-level", &config["log-level"]))
            .map(str::to_owned)
            .ok_or_else(|| "无法读取内核日志级别".into())
    }
}

impl Active {
    /// 恢复成功或用户手动切换后停止隔离，已有尾批仍由日志线程按接收时间过滤。
    pub(super) fn release_override(&mut self) {
        if let Some(recording) = &mut self.recording
            && recording.original.take().is_some()
        {
            recording.restoring = false;
            self.logs.end_probe();
        }
    }

    /// 先停止临时日志，再等待探针读完最后一批。失败时保留原级别供下次重试。
    pub(super) fn restore_logs(&mut self) -> Result<()> {
        if let Some(recording) = &mut self.recording
            && let Some(original) = &recording.original
        {
            recording.restoring = true;
            self.core.patch("log-level", &json!(original))?;
            self.release_override();
        }
        Ok(())
    }

    /// 关窗或失联时不再需要保留待确认的连接。
    fn close_capture(&mut self) -> Result<()> {
        self.restore_logs()?;
        self.recording = None;
        if let Ok(mut recent) = self.monitor.recent.lock() {
            recent.end_capture();
        }
        Ok(())
    }

    /// 正常轮询间隔为 800 ms。即使 WebView 崩溃且没有销毁事件也要释放临时级别。
    pub(super) fn expire_recording(&mut self) {
        if let Some(recording) = &self.recording {
            if recording.last_poll.elapsed() >= Duration::from_secs(8) {
                let _ = self.close_capture();
            } else if recording.restoring {
                let _ = self.restore_logs();
            }
        }
    }
}

/// 先设定写盘过滤，再热更新内核，成功后才让窗口显示录制中。
pub(crate) fn begin_recording(instance: uuid::Uuid, selected: &str) -> Result<i64> {
    let mut state = STATE.lock().map_err(|_| "unavailable")?;
    let active = state
        .active
        .as_mut()
        .filter(|a| a.identity == instance)
        .ok_or("changed")?;
    if selected.is_empty() || selected == super::super::applications::CORE_DNS {
        return Err("unavailable".into());
    }
    active.close_capture()?;
    let level = active.core.log_level()?;
    let temporary = !matches!(level.as_str(), "debug" | "info");
    if temporary {
        active.logs.begin_probe(&level);
    }
    active.recording = Some(Recording {
        from: 0,
        last_poll: Instant::now(),
        original: temporary.then_some(level),
        restoring: false,
    });
    if temporary && let Err(error) = active.core.patch("log-level", &json!("info")) {
        // 超时不代表内核未执行，仍需按原级别回滚。
        let _ = active.close_capture();
        return Err(error);
    }
    let mut recent = active.monitor.recent.lock().map_err(|_| "unavailable")?;
    let from = chrono::Utc::now().timestamp_millis();
    if let Some(recording) = &mut active.recording {
        recording.from = from;
    }
    recent.begin_capture(selected, from);
    Ok(from)
}

/// 首个携带截止时间的请求即恢复级别，其后的轮询只用于读完已接收的批次。
pub(crate) fn poll_recording(instance: uuid::Uuid, from: i64, stopping: bool) -> Result<bool> {
    let mut state = STATE.lock().map_err(|_| "unavailable")?;
    let Some(active) = state.active.as_mut().filter(|a| a.identity == instance) else {
        return Ok(false);
    };
    let Some(recording) = active.recording.as_mut().filter(|r| r.from == from) else {
        return Ok(false);
    };
    recording.last_poll = Instant::now();
    if stopping {
        active.restore_logs()?;
    }
    Ok(true)
}

/// 只清理指定实例的指定录制，旧窗口的异步销毁回调不能干扰新录制。
pub(crate) fn close_recording(instance: uuid::Uuid, from: i64) {
    if let Ok(mut state) = STATE.lock()
        && let Some(active) = state.active.as_mut()
        && active.identity == instance
        && active.recording.as_ref().is_some_and(|r| r.from == from)
    {
        let _ = active.close_capture();
    }
}
