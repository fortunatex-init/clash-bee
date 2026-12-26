import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { client, type LogFilter, type LogSource } from '@/services/client'
import { locale, t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { LogPageSize } from '@/types/globalConfig'

/** 明细由 Rust 端脱敏。相同时间的事件也有独立 ID，翻页时不会相互覆盖。 */
interface LogRow {
  id: number
  at: number
  level: string
  message: string
  fields?: string | null
}
interface History {
  rows: LogRow[]
  more: boolean
  snapshot: number
  failed: boolean
}
interface Download {
  file: string
  text: string
  before?: number
  more: boolean
  snapshot: number
}

/** 日期与时间使用用户设备时区，导出与页面按同一种格式展示。 */
function pad(n: number) {
  return String(n).padStart(2, '0')
}
function dateKey(d: Date) {
  return [d.getFullYear(), pad(d.getMonth() + 1), pad(d.getDate())].join('-')
}
export function eventTime(ms: number) {
  const d = new Date(ms)
  return dateKey(d) + ' ' + [d.getHours(), d.getMinutes(), d.getSeconds()].map(pad).join(':')
}

/** 按本地自然日展示滚动时间窗口，包含首尾两个不完整的日历日期。 */
export function recentDays(now: number, retention: number) {
  const cursor = new Date(now)
  cursor.setHours(0, 0, 0, 0)
  const days = []
  while (true) {
    const end = new Date(cursor)
    end.setDate(end.getDate() + 1)
    if (end.getTime() <= now - retention * 86400000) break
    days.push({ date: dateKey(cursor), start: cursor.getTime(), end: end.getTime() })
    cursor.setDate(cursor.getDate() - 1)
  }
  return days
}

/** 桌面原生流式导出。浏览器调试用相同的后端格式逐页下载，固定快照以排除导出期间的新记录。 */
async function exportHistory(filter: LogFilter) {
  if (isTauri()) return client<boolean>({ action: 'exportLogs', filter })
  const parts: BlobPart[] = []
  let before: number | undefined
  let file = ''
  while (true) {
    const part: Download = await client<Download>({ action: 'exportLogs', filter, before })
    if (!file) file = part.file
    parts.push(part.text)
    if (!part.more) break
    if (!part.before || part.before === before) throw new Error(t('日志导出失败，请检查保存位置'))
    before = part.before
    filter.snapshot = part.snapshot
  }
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob(parts, { type: 'text/plain;charset=utf-8' }))
  link.download = file
  link.hidden = true
  document.body.append(link)
  link.click()
  link.remove()
  window.setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  return true
}

/** 来源、筛选和翻页只查询本机历史。暂停只冻结视图，不会停止内核采集。 */
export function useLogHistory() {
  const { notify } = useNotice()
  const source = ref<LogSource>('core')
  const query = ref('')
  const level = ref('')
  const structured = ref(true)
  const date = ref('')
  const clock = ref(Date.now())
  const { config } = useSubscriptionStore()
  /** 分页偏好按来源保存，切换标签时直接读出各自的选择。 */
  const pageSize = computed<LogPageSize>({
    get: () => config.get(source.value === 'core' ? 'coreLogPageSize' : 'clientLogPageSize'),
    set(size) {
      if (source.value === 'core') void config.set('coreLogPageSize', size)
      else void config.set('clientLogPageSize', size)
    },
  })
  const retention = computed(() => config.get('logRetentionDays'))
  const days = computed(() => recentDays(clock.value, retention.value))
  watch(retention, () => {
    if (date.value && !days.value.some((v) => v.date === date.value)) date.value = ''
  })
  const paused = ref(false)
  const cursors = ref<number[]>([])
  const list = ref<HTMLElement>()
  const head = shallowRef<History>()
  const loading = ref(false)
  const reading = ref(false)
  const error = ref('')
  const saving = ref(false)
  const clearing = ref(false)
  const busy = computed(() => clearing.value || saving.value)
  const clearError = ref('')
  const confirm = ref<HTMLDialogElement>()
  const rows = computed(() => head.value?.rows ?? [])
  const page = computed(() => cursors.value.length + 1)
  const current = computed(
    () => !paused.value && page.value === 1 && (!date.value || date.value === days.value[0]?.date),
  )
  const label = computed(() =>
    source.value === 'core' ? t('内核日志', 'Core logs') : t('客户端日志', 'Client logs'),
  )
  let revision = 0
  let debounce: number | undefined

  /** 当前过滤条件的普通对象副本，避免跨页或另存为期间改变导出范围。 */
  function filter(snapshot?: number): LogFilter {
    const period = days.value.find((v) => v.date === date.value)
    return {
      source: source.value,
      level: level.value || undefined,
      query: query.value.trim(),
      start: period?.start,
      end: period?.end,
      english: locale.value === 'en',
      structured: structured.value,
      snapshot,
    }
  }

  /** 同时只有最近一次请求可以更新页面。读历史不依赖内核是否打开。 */
  async function fetchPage(background = false, snapshot?: number, force = false) {
    const token = ++revision
    if (!background) loading.value = true
    reading.value = true
    try {
      const data = await client<History | { unchanged: true; failed: boolean }>({
        action: 'logHistory',
        filter: { ...filter(snapshot), pageSize: pageSize.value },
        before: cursors.value.at(-1),
        known: background && !force ? head.value?.snapshot : undefined,
      })
      if (token !== revision) return
      if ('unchanged' in data) {
        if (head.value && data.failed !== head.value.failed)
          head.value = { ...head.value, failed: data.failed }
      } else {
        head.value = data
        if (!background && list.value) list.value.scrollTop = 0
      }
      error.value = ''
    } catch (e) {
      if (token === revision)
        error.value = e instanceof Error ? e.message : t('无法读取或写入日志，请检查本机存储')
    } finally {
      if (token === revision) {
        reading.value = false
        loading.value = false
      }
    }
  }

  /** 切换条件清空游标。延迟搜索避免每个输入字符都扫描一次历史。 */
  function reset(search = false, snapshot?: number) {
    ++revision
    window.clearTimeout(debounce)
    reading.value = false
    loading.value = true
    cursors.value = []
    head.value = undefined
    error.value = ''
    if (search) debounce = window.setTimeout(() => void fetchPage(), 200)
    else return fetchPage(false, snapshot)
  }
  watch(source, () => {
    query.value = ''
    date.value = ''
    level.value = ''
    paused.value = false
  })
  watch(
    [source, locale, level, date, query, retention, pageSize],
    (values, old) => {
      const sameSource = values[0] === old[0]
      // 暂停时切换条数只重排当前快照，不让新日志挤入第一页。
      const keepSnapshot = paused.value && sameSource && values[6] !== old[6]
      reset(sameSource && values[4] !== old[4], keepSnapshot ? head.value?.snapshot : undefined)
    },
    { immediate: true },
  )
  const timer = window.setInterval(() => {
    if (document.hidden) return
    const refresh = Date.now() - clock.value > 60000
    if (refresh) {
      clock.value = Date.now()
      if (date.value && !days.value.some((v) => v.date === date.value)) {
        date.value = ''
        return
      }
    }
    if (!loading.value && !reading.value && !busy.value && current.value && !confirm.value?.open)
      void fetchPage(true, undefined, refresh)
  }, 1300)
  onScopeDispose(() => {
    ++revision
    window.clearTimeout(debounce)
    window.clearInterval(timer)
  })

  /** 翻页时保留同一批快照，返回第一页后恢复实时更新。 */
  function step(next: boolean) {
    if (loading.value || busy.value) return
    if (next) {
      const tail = rows.value.at(-1)
      if (!tail || !head.value?.more) return
      cursors.value.push(tail.id)
    } else if (cursors.value.length) cursors.value.pop()
    void fetchPage(false, current.value ? undefined : head.value?.snapshot)
  }
  /** 继续后仅向当前请求返回暂停时的快照上界，便于区分新记录和翻页带回的旧记录。 */
  async function toggle() {
    if (current.value) {
      paused.value = true
      ++revision
      reading.value = false
    } else {
      const previous = paused.value ? head.value?.snapshot : undefined
      paused.value = false
      if (date.value && date.value !== days.value[0]?.date) date.value = ''
      else {
        const request = reset()
        const token = revision
        await request
        if (token === revision && !error.value && !head.value?.failed) return previous
      }
    }
  }

  /** 输出当前来源的全部匹配项，包括未在当前页显示的记录。 */
  async function save() {
    if (busy.value || loading.value || !rows.value.length) return
    saving.value = true
    try {
      if (await exportHistory(filter(head.value?.snapshot))) notify(t('日志已导出', 'Logs exported'))
    } catch (e) {
      notify(e instanceof Error ? e.message : t('日志导出失败，请检查保存位置'))
    } finally {
      saving.value = false
    }
  }
  /** 清除整个类别前由对话框明确告知用户作用范围，操作不会重启代理。 */
  function ask() {
    if (busy.value) return
    clearError.value = ''
    confirm.value?.showModal()
  }
  async function clear() {
    if (busy.value || !confirm.value?.open) return
    clearing.value = true
    try {
      await client({ action: 'clearLogs', source: source.value })
      confirm.value.close()
      reset()
      notify(t('日志已清除', 'Logs cleared'))
    } catch (e) {
      clearError.value = e instanceof Error ? e.message : t('无法读取或写入日志，请检查本机存储')
    } finally {
      clearing.value = false
    }
  }
  return {
    source,
    query,
    level,
    structured,
    date,
    days,
    paused,
    list,
    head,
    rows,
    page,
    pageSize,
    label,
    current,
    loading,
    error,
    saving,
    clearing,
    busy,
    clearError,
    confirm,
    reset,
    step,
    toggle,
    save,
    ask,
    clear,
  }
}
