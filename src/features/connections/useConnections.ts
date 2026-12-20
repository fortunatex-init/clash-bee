import { defaultPageSize } from '@/types/globalConfig'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTraffic } from '@/features/traffic/store'
import { coreApi } from '@/features/core/tools/api'
import {
  compareRows,
  connectionLabel,
  matches,
  project,
  type Snapshot,
  type Frame,
  type Row,
  type SortField,
} from './snapshot'

/** 断开范围显式区分。空的选择或缺少连接 ID 时绝不回退为全部断开。 */
type Scope = 'selected' | 'all' | Row
type Prompt = { ask: (title: string, description: string) => Promise<boolean> }

/** 仅当前页面持有连接列表、选择和轮询；切换实例时三者同时失效。 */
export function useConnections(history = ref(false)) {
  const traffic = useTraffic()
  const subscriptions = useSubscriptionStore()
  // 订阅与进程必须同时匹配，避免选中刚切换之前的旧实例。
  const instance = computed(() =>
    traffic.on && traffic.runtime?.id === subscriptions.activeId ? traffic.runtime?.instance : undefined,
  )
  const frame = shallowRef<Frame>()
  // 连接快照的 memory 在无人订阅 /memory 时保持 0。这里单独采样，未知时不用 0 冒充占用。
  const memory = ref<number | null>(null)
  const interval = ref(1000)
  const paused = ref(false)
  const loading = ref(false)
  const error = ref('')
  const result = ref('')
  const failed = ref(false)
  const prompt = ref<Prompt>()
  const busy = ref(false)
  const blocked = computed(
    () => !instance.value || traffic.pending || subscriptions.busy || busy.value || !!error.value,
  )
  const query = ref('')
  const protocol = ref('')
  const route = ref('')
  const selected = ref(new Set<string>())
  const expanded = ref('')
  const page = ref(1)
  const list = ref<HTMLElement>()
  const size = defaultPageSize
  // 默认最新连接在前。轮询只替换数据，保留页面选中的排序和勾选的连接 ID。
  const sortField = ref<SortField>('duration')
  const descending = ref(false)

  /** 切换到另一项时先看最大值，重复点击同一项切换升降序。 */
  function sortBy(field: SortField) {
    descending.value = field === sortField.value ? !descending.value : true
    sortField.value = field
    page.value = 1
  }

  // 先筛选再对所有命中项排序，切页时不重新排列，也不就地改变原快照。
  const filtered = computed(() => {
    if (!frame.value) return []
    const keyword = query.value.trim().toLowerCase()
    const rows = frame.value.rows.filter(
      (r) =>
        (!protocol.value || r.protocol === protocol.value) &&
        (!route.value || r.route === route.value) &&
        (!keyword || matches(r, keyword)),
    )
    return rows.sort(compareRows(sortField.value, descending.value, frame.value.wallTime))
  })
  const total = computed(() => filtered.value.length)
  const last = computed(() => Math.max(1, Math.ceil(total.value / size)))
  const start = computed(() => (page.value - 1) * size)
  const rows = computed(() => filtered.value.slice(start.value, start.value + size))
  const checks = computed(() => rows.value.filter((r) => selected.value.has(r.item.id)).length)
  watch(last, (max) => {
    page.value = Math.min(max, page.value)
  })
  watch([query, protocol, route], () => {
    selected.value.clear()
    expanded.value = ''
    page.value = 1
  })
  watch(
    [query, protocol, route, page, sortField, descending],
    () => {
      if (list.value) list.value.scrollTop = 0
    },
    { flush: 'post' },
  )

  /** 全选只作用于这一页。翻页保留选择，改变筛选条件时清除不可见选择。 */
  function checkPage(checked: boolean) {
    for (const row of rows.value) {
      if (checked) selected.value.add(row.item.id)
      else selected.value.delete(row.item.id)
    }
  }

  let disposed = false
  let timer: number | undefined
  let memoryTimer: number | undefined
  let memoryRun = 0
  let memoryBusy = false
  let epoch = 0
  let session = 0
  let queued = false
  let continuous = false
  /** 中断连续采样，防止把后台、暂停或确认期间的平均值当成实时速率。 */
  function suspend() {
    epoch++
    window.clearTimeout(timer)
    queued = false
    continuous = false
  }

  /** 一次只保留一个轮询请求，失败时降低频率。隐藏页面不创建定时器。 */
  function schedule() {
    window.clearTimeout(timer)
    if (
      disposed ||
      history.value ||
      document.hidden ||
      !instance.value ||
      paused.value ||
      busy.value ||
      loading.value
    )
      return
    timer = window.setTimeout(refresh, error.value ? Math.max(interval.value, 5000) : interval.value)
  }
  /** 手动刷新与自动轮询共用单一入口。旧实例响应迟到时，合并为一次新请求。 */
  async function refresh() {
    window.clearTimeout(timer)
    const key = instance.value
    if (!key || disposed || history.value || document.hidden || busy.value) return
    if (loading.value) {
      queued = true
      return
    }
    const run = epoch
    loading.value = true
    try {
      const data = await coreApi<Snapshot>('connections', { instance: key })
      if (disposed || run !== epoch || instance.value !== key || document.hidden) return
      const next = project(data, continuous ? frame.value : undefined)
      frame.value = next
      continuous = !paused.value
      for (const id of selected.value) if (!next.byId.has(id)) selected.value.delete(id)
      if (!next.byId.has(expanded.value)) expanded.value = ''
      error.value = ''
    } catch (e) {
      if (disposed || run !== epoch) return
      continuous = false
      error.value = e instanceof Error ? e.message : t('连接刷新失败', 'Failed to refresh connections.')
    } finally {
      loading.value = false
      if (queued) {
        queued = false
        void refresh()
      } else schedule()
    }
  }

  /** 停止内存采样链。进行中的请求返回后发现代次变化，不会写回界面。 */
  function haltMemory() {
    memoryRun++
    window.clearTimeout(memoryTimer)
  }
  /** 内存流按秒推送，和连接列表错开，避免一次刷新被第二帧拖住。 */
  function armMemory(delay = 0) {
    window.clearTimeout(memoryTimer)
    if (disposed || history.value || document.hidden || paused.value || !instance.value) return
    memoryTimer = window.setTimeout(() => void readMemory(), delay)
  }
  async function readMemory() {
    const key = instance.value
    const run = memoryRun
    if (!key || disposed || history.value || document.hidden || paused.value || memoryBusy) return
    memoryBusy = true
    try {
      const sample = await coreApi<{ inuse: number }>('memory')
      if (
        run !== memoryRun ||
        instance.value !== key ||
        disposed ||
        history.value ||
        document.hidden ||
        paused.value
      )
        return
      memory.value = Number.isFinite(sample.inuse) ? sample.inuse : null
    } catch {
      if (run !== memoryRun || instance.value !== key || disposed) return
      memory.value = null
    } finally {
      memoryBusy = false
      if (run === memoryRun) armMemory(1000)
      else armMemory()
    }
  }

  /** 暂停仅冻结界面，手动刷新仍可获取一次快照。 */
  function visibility() {
    suspend()
    haltMemory()
    if (!history.value && !paused.value && !document.hidden) {
      void refresh()
      armMemory()
    }
  }
  watch([paused, history], visibility, { flush: 'sync' })
  watch(interval, schedule)
  watch(
    instance,
    () => {
      session++
      suspend()
      haltMemory()
      frame.value = undefined
      memory.value = null
      busy.value = false
      result.value = error.value = ''
      selected.value.clear()
      expanded.value = ''
      query.value = protocol.value = route.value = ''
      page.value = 1
      if (!paused.value) {
        void refresh()
        armMemory()
      }
    },
    { immediate: true, flush: 'sync' },
  )
  document.addEventListener('visibilitychange', visibility)
  onScopeDispose(() => {
    disposed = true
    suspend()
    haltMemory()
    document.removeEventListener('visibilitychange', visibility)
  })

  /** 确认期间冻结 ID 列表。每次写入均携带实例标识，由原生侧在取得操作句柄时再次校验。 */
  async function disconnect(scope: Scope) {
    const key = instance.value
    const activeSession = session
    if (!key || blocked.value || !prompt.value || !frame.value?.rows.length) return
    const all = scope === 'all'
    const ids =
      scope === 'selected' ? [...selected.value] : typeof scope === 'object' ? [scope.item.id] : []
    if (!all && (!ids.length || ids.some((id) => !id || !frame.value?.byId.has(id)))) return
    const title = all
      ? t('断开全部连接', 'Disconnect all')
      : scope === 'selected'
        ? t('断开所选连接', 'Disconnect selected')
        : t('断开连接', 'Disconnect')
    const message = all
      ? t(
          '将断开当前内核的全部连接，包括筛选外和确认期间新建的连接。正在进行的传输可能中断。',
          'This disconnects every connection on this core, including hidden and newly opened connections. Transfers may be interrupted.',
        )
      : scope === 'selected'
        ? t(
            `将断开已选的 ${ids.length} 条连接，包括其他分页的选择。正在进行的传输可能中断。`,
            `Disconnect ${ids.length} selected connections across pages? Transfers may be interrupted.`,
          )
        : t(
            `确认断开此连接？当前传输可能中断。\n${connectionLabel(scope)}`,
            `Disconnect this connection? Transfers may be interrupted.\n${connectionLabel(scope)}`,
          )
    suspend()
    busy.value = true
    result.value = ''
    let confirmed = false
    let completed = 0
    try {
      confirmed = await prompt.value.ask(title, message)
      if (!confirmed || disposed || activeSession !== session || instance.value !== key) return
      if (document.hidden || subscriptions.busy || traffic.pending)
        throw new Error(t('状态已变化，请刷新后重试。', 'State changed. Refresh and retry.'))
      if (all) await coreApi('closeConnections', { instance: key })
      else
        for (const id of ids) {
          if (disposed || activeSession !== session || instance.value !== key) return
          if (document.hidden || subscriptions.busy || traffic.pending)
            throw new Error(
              t('状态已变化，已停止断开后续连接。', 'State changed. Remaining disconnections stopped.'),
            )
          await coreApi('closeConnection', { instance: key, id })
          completed++
        }
      if (disposed || activeSession !== session || instance.value !== key) return
      failed.value = false
      result.value = all
        ? t('已请求断开全部连接。', 'Disconnect request sent for all connections.')
        : t(
            `已请求断开 ${ids.length} 条连接。`,
            ids.length === 1
              ? 'Disconnect requested.'
              : `Disconnect requested for ${ids.length} connections.`,
          )
    } catch (e) {
      if (disposed || activeSession !== session || instance.value !== key) return
      failed.value = true
      result.value =
        (completed
          ? t(`已提交 ${completed} / ${ids.length} 条。`, `Requested ${completed} of ${ids.length}. `)
          : '') + (e instanceof Error ? e.message : t('断开连接失败', 'Unable to disconnect.'))
    } finally {
      if (!disposed && activeSession === session && instance.value === key) {
        busy.value = false
        if (confirmed) void refresh()
        else schedule()
      }
    }
  }

  return {
    instance,
    frame,
    memory,
    interval,
    paused,
    loading,
    error,
    result,
    failed,
    prompt,
    busy,
    blocked,
    query,
    protocol,
    route,
    selected,
    expanded,
    page,
    list,
    total,
    last,
    start,
    rows,
    filtered,
    sortField,
    descending,
    sortBy,
    checks,
    checkPage,
    refresh,
    disconnect,
  }
}
