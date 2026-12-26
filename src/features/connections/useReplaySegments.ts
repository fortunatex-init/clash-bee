import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { t } from '@/lib/i18n'
import { segmentAt, segmentSeconds, timeline, type ReplayOverview, type ReplayResult } from './replay'

/** 整段只保留峰值。明细缓存及在途请求仅属于一次查询，切换视图不重新加载。 */
export function useReplaySegments() {
  const overview = shallowRef<ReplayOverview>()
  const position = ref(0)
  const recording = shallowRef<ReplayResult>()
  const error = ref('')
  const detail = computed(() => recording.value && timeline(recording.value))
  const offset = computed(() => Math.floor(position.value / segmentSeconds))
  const waiting = computed(() => !!overview.value && !recording.value && !error.value)
  let dispose: (() => void) | undefined

  /** 取消旧查询的监听，晚到的分段不得覆盖新时间范围。 */
  function clear() {
    dispose?.()
    dispose = undefined
    overview.value = undefined
    recording.value = undefined
    error.value = ''
  }
  onScopeDispose(clear)

  /** 串行处理跳转和预取，快速拖动期间只追赶最新目标，不排队读取中间经过的所有段。 */
  function install(data: ReplayOverview, read: (start: number, end: number) => Promise<ReplayResult>) {
    clear()
    overview.value = data
    const cache = new Map<number, ReplayResult>()
    const last = Math.floor((data.end - 1 - data.start) / (segmentSeconds * 1000))
    let stale = false
    let busy = false
    let failedPrefetch = -1
    // 高倍速下提前约三秒准备下一段，跳转后最多保留相邻三段。
    const preload = computed(() => offset.value < last && position.value % segmentSeconds >= segmentSeconds - 96)

    /** 先满足当前段，预读失败不打断已经加载的回放，实际进入时重新尝试。 */
    async function pump() {
      if (busy || stale || error.value) return
      const current = offset.value
      const index = cache.has(current) ? current + 1 : current
      if (index !== current && (!preload.value || failedPrefetch === index || cache.has(index))) return
      busy = true
      try {
        const { start, end } = segmentAt(data, index * segmentSeconds)
        const result = await read(start, end)
        if (stale) return
        if (result.start !== start || result.end !== end)
          throw new Error(t('历史保留范围已变化，请刷新后重试。', 'History range changed. Refresh and retry.'))
        if (Math.abs(index - offset.value) <= 1) cache.set(index, result)
        if (index === offset.value) recording.value = result
      } catch (e) {
        if (stale) return
        if (index === offset.value)
          error.value = e instanceof Error ? e.message : t('无法读取连接历史', 'Unable to read connection history.')
        else failedPrefetch = index
      } finally {
        busy = false
        if (!stale) void pump()
      }
    }

    const stop = watch([offset, preload], ([current]) => {
      error.value = ''
      for (const key of cache.keys()) if (Math.abs(current - key) > 1) cache.delete(key)
      recording.value = cache.get(current)
      void pump()
    }, { immediate: true, flush: 'sync' })
    dispose = () => {
      stale = true
      stop()
      cache.clear()
    }
  }

  return { overview, detail, position, recording, waiting, error, clear, install }
}
