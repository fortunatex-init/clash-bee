import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import { client } from '@/services/client'
import { clientError, t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'

/** 仅传输当前时间范围的聚合值，不向界面返回连接 ID 或凭据。 */
export interface Hour {
  up: number
  down: number
  direct: number
  proxy: number
  apps: Record<string, number>
  /** 按应用标识计量，并附带名称及代表进程文件名。 */
  appLabels?: Record<string, { name: string; process: string }>
  hosts: Record<string, number>
  nodes: Record<string, number>
}
/** 内核回报的实际状态只读展示。UUID 用于拒绝上一个订阅的迟到响应。 */
export interface Runtime {
  /** 仅在更换内核进程时变化，隔离上个实例的异步结果。 */
  instance?: string
  id: string
  mode: '规则' | '全局' | '直连'
  ipv6: boolean | null
  tun: boolean | null
  ports: Record<string, number>
  /** fixed 只表示自动组手动固定的成员，当前实际出口仍以 now 为准。 */
  groups: Record<string, { now: string | null; all: string[]; fixed?: string }>
}
/** 转发实例的运行状态。侧栏、概览、连接、日志和内核信息共用这一份快照。 */
type CoreState = 'idle' | 'running' | 'failed'
interface Live {
  /** 当前转发实例只有 TUN 入口，关闭它会同时停止内核。 */
  tunOnly?: boolean
  /** 当前转发实例是否有可供订阅下载的本机 HTTP 或混合端口。 */
  subscriptionProxyReady?: boolean
  coreState?: CoreState
  runtime?: Runtime
  /** 当前实例的活动连接数。采样尚未成功时不把未知显示为零。 */
  connectionCount?: number | null
  /** 本次会话是否仍持有系统代理，与下次启动偏好分开。 */
  systemProxy?: boolean
  /** 仅当本次接管的系统代理被外部改动时返回，不从开关偏好推断。 */
  systemProxyChanged?: boolean
  syncError?: string
  ports: Record<string, number> | null
  error: string | null
  statsError?: string
  stats?: {
    up: number
    down: number
    /** 后台按采样周期生成，独立于页面生命周期和轮询频率。 */
    samples: { up: number; down: number }[]
    failed: boolean
    /** 本机自然日内的用量，独立于订阅服务商的配额和统计页选中的日期。 */
    today: { up: number; down: number }
    hours?: { time: number; data: Hour }[]
  }
}

/** 字节和每秒速率共用单位，未采集与真实零值分开显示。 */
export function bytes(n: number) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
  const i = Math.min(units.length - 1, Math.max(0, Math.floor(Math.log2(Math.max(n, 1)) / 10)))
  const scaled = n / 1024 ** i
  return Number(scaled.toFixed(i === 0 ? 0 : scaled < 10 ? 2 : 1)) + ' ' + units[i]
}

export const useTraffic = defineStore('traffic', () => {
  const { notify } = useNotice()
  const live = ref<Live>()
  /** 记录本次请求的目标，避免轮询提前收到新状态时把启动和停止提示反过来。 */
  const connectionTarget = ref<boolean>()
  const pending = computed(() => connectionTarget.value !== undefined)
  // 速率每次采样都会变化，只有运行配置或选点改变时才更新策略组列表。
  const runtime = ref<Runtime>()
  let signature = ''
  const failure = ref('')
  const range = ref<{ start: number; end: number }>()
  let generation = 0
  let polling = false
  const on = computed(() => !!live.value?.ports)
  /** 优先使用快照里的综合状态。旧桥未返回该字段时，按监听和错误回退，避免各页自行推断。 */
  const coreState = computed<CoreState>(() => {
    const snapshot = live.value
    if (
      snapshot?.coreState === 'idle' ||
      snapshot?.coreState === 'running' ||
      snapshot?.coreState === 'failed'
    ) {
      return snapshot.coreState
    }
    if (snapshot?.ports) return snapshot.syncError && !snapshot.runtime ? 'failed' : 'running'
    if (snapshot?.error) return 'failed'
    return 'idle'
  })
  /** 首页和托盘按同一快照描述转发内核，不推断网络连通性。 */
  const coreLabel = computed(() => {
    if (coreState.value === 'failed') return t('内核异常', 'Core error')
    return coreState.value === 'running'
      ? t('内核运行中', 'Core running')
      : t('内核已停止', 'Core stopped')
  })
  /** 仅在当前实例以 TUN 为唯一入口时提示停机影响。 */
  const tunWarning = computed(() =>
    live.value?.tunOnly
      ? t('TUN 是唯一流量入口，关闭它会同时停止内核。', 'TUN is the only traffic entry point. Turning it off also stops the core.')
      : '',
  )
  /** 首页和托盘共用实际监听顺序及有效端口，快照失效时不提供旧地址。 */
  const ports = computed(() => {
    const listeners = live.value?.ports
    if (!listeners || failure.value) return []
    return ['mixed-port', 'port', 'socks-port'].flatMap(key => {
      const port = listeners[key]
      if (!Number.isInteger(port) || port <= 0 || port > 65535) return []
      const label = key === 'mixed-port' ? t('混合', 'Mixed') : key === 'port' ? 'HTTP' : 'SOCKS'
      return [{ key, label, address: '127.0.0.1:' + port }]
    })
  })
  /** 读取真实进程状态。切换时间范围和连接时丢弃此前的异步结果。 */
  async function poll(force = false) {
    if (!force && polling) return
    polling = true
    const id = ++generation
    try {
      const next = await client<Live>({ action: 'traffic', ...range.value })
      if (id !== generation) return
      if (next.error && next.error !== live.value?.error) notify(clientError(next.error))
      const version = JSON.stringify(next.runtime) ?? ''
      if (version !== signature) {
        runtime.value = next.runtime
        signature = version
      }
      live.value = next
      failure.value = ''
    } catch (e) {
      if (id === generation) {
        // 轮询失败不能证明内核已退出，保留上一次确认的实例和监听，直到收到新快照。
        failure.value = e instanceof Error ? e.message : t('流量统计不可用')
      }
    } finally {
      if (id === generation) polling = false
    }
  }
  /** 概览复用速率和今日汇总，进入统计页后才请求选定时间段的小时明细。 */
  function show(next?: { start: number; end: number }) {
    range.value = next
    if (live.value?.stats) live.value.stats.hours = undefined
    void poll(true)
  }
  /** 启动恢复明确请求开启，避免轮询时序导致反向切换。成功与否均回读真实状态。 */
  async function setConnection(enabled: boolean) {
    if (pending.value) return
    connectionTarget.value = enabled
    try {
      await client({ action: 'connection', enabled })
    } catch (e) {
      if (e instanceof Error) notify(e.message)
    } finally {
      await poll(true)
      connectionTarget.value = undefined
    }
  }
  /** 概览和快捷键以最近一次确认的真实状态决定切换方向。 */
  function toggle() {
    return setConnection(!on.value)
  }
  return {
    live, runtime, ports, on, coreState, coreLabel, tunWarning, pending, connectionTarget,
    poll, show, toggle, setConnection, failure,
  }
})
