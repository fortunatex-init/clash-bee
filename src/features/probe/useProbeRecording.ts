import { computed, onScopeDispose, reactive, ref, shallowRef } from 'vue'
import { probeAction } from '@/services/probe'
import { elapsedText } from './recording'
import type { Reading, RecordedConnection } from './types'

/** 完整录制结果仅驻留探针窗口，收起时继续接收快照和日志增量。 */
export function useProbeRecording() {
  const phase = ref<'ready' | 'live' | 'stopping' | 'done'>('ready')
  const locked = computed(() => phase.value === 'live' || phase.value === 'stopping')
  const instance = ref('')
  const from = ref(0)
  const until = ref<number>()
  const elapsed = ref(0)
  const clock = computed(() => elapsedText(elapsed.value))
  const interrupted = ref(false)
  const policies = shallowRef<string[]>([])
  const events = shallowRef<RecordedConnection[]>([])
  const records = new Map<string, RecordedConnection>()
  let after = 0
  let timer: number | undefined
  let version = 0

  /** 读取完成、超时或页面卸载都释放同一轮录制，销毁窗口时还有原生兜底。 */
  function release(id: string, start: number) {
    void probeAction({ kind: 'finish', instance: id, from: start }).catch(() => {
      // 窗口已关闭或通信中断时，原生端会按实例和起点自动回收。
    })
  }

  /** 同一应用重新录制时清空上次结果，过期的出口名称请求不能更新新会话。 */
  function clear() {
    if (locked.value) release(instance.value, from.value)
    version++
    window.clearInterval(timer)
    records.clear()
    after = 0
    events.value = []
    policies.value = []
    phase.value = 'ready'
    instance.value = ''
    from.value = elapsed.value = 0
    until.value = undefined
    interrupted.value = false
  }

  /** 内核准备好日志后才展示录制中，起点和策略名称使用同一个转发实例。 */
  async function start(id: string, selected: string) {
    clear()
    const token = version
    const result = await probeAction<{ from: number; policies: string[] }>({ kind: 'begin', instance: id, selected })
    if (token !== version) return release(id, result.from)
    instance.value = id
    from.value = result.from
    policies.value = [...new Set(result.policies)]
    phase.value = 'live'
    timer = window.setInterval(updateClock, 50)
  }

  /** 截止时刻固定在点击停止时，即使下一帧稍晚返回也不能计入之后的新连接。 */
  function stop() {
    if (phase.value !== 'live') return
    until.value = Date.now()
    elapsed.value = Math.max(0, until.value - from.value)
    phase.value = 'stopping'
  }

  /** 结束后保留已有结果。异常中断时明确标注采样可能不完整。 */
  function finish(incomplete: boolean) {
    if (phase.value === 'live') stop()
    release(instance.value, from.value)
    window.clearInterval(timer)
    phase.value = 'done'
    interrupted.value ||= incomplete
  }

  /** 计时器只负责刷新文本。停止时若采样线程失联，保留已经拿到的记录。 */
  function updateClock() {
    if (until.value == null) elapsed.value = Math.max(0, Date.now() - from.value)
    else if (Date.now() - until.value > 4000) finish(true)
  }

  /** 增量游标只在收到有效响应后推进，暂时读不到采样时允许下一轮重试。 */
  function request() {
    if (!locked.value) return undefined
    return { instance: instance.value, from: from.value, until: until.value, after }
  }

  /** 不跨内核拼接。按连接编号去重，后识别的进程按实际建立时间插回原位置。 */
  function receive(reading: Reading) {
    if (!locked.value) return
    if (reading.instance !== instance.value) return finish(true)
    const batch = reading.capture
    if (!batch) {
      interrupted.value = true
      return
    }
    after = batch.cursor
    interrupted.value ||= batch.interrupted
    if (batch.events.length || batch.removed.length) {
      // 日志可能先于快照抵达，移除同一批中已由快照确认的临时记录。
      for (const key of batch.removed) records.delete(key)
      for (const event of batch.events) records.set(event.key, event)
      events.value = [...records.values()].sort((a, b) => a.started - b.started || a.key.localeCompare(b.key))
    }
    if (until.value != null && batch.sampled >= until.value) finish(false)
  }

  onScopeDispose(clear)
  return reactive({ phase, locked, clock, from, elapsed, interrupted, policies, events,
    clear, start, stop, request, receive })
}

export type ProbeRecording = ReturnType<typeof useProbeRecording>
