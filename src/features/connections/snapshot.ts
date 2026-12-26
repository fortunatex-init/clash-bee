import { t } from '@/lib/i18n'
import { bytes } from '@/features/traffic/store'
import { eventTime } from '@/features/logs/useLogHistory'
import { appInfo } from '@/lib/appLogo'

/** 仅在本页内存中保留这一份连接快照，详情按需展示，不记录原始请求和凭据。 */
export interface Connection {
  id: string
  /** 采集端按连接识别，两个相同路径的运行时仍可能属于不同宿主。 */
  appId?: string
  product?: string
  metadata: {
    host?: string
    sniffHost?: string
    destinationIP?: string
    destinationPort?: string
    sourceIP?: string
    sourcePort?: string
    network?: string
    type?: string
    process?: string
    processPath?: string
    inboundName?: string
    inboundIP?: string
    inboundPort?: string
    dnsMode?: string
    remoteDestination?: string
  }
  upload: number
  download: number
  start?: string
  chains?: string[]
  rule?: string
  rulePayload?: string
  /** 由连接所属内核的规则索引核实。没有证据时不使用当前订阅猜测。 */
  ruleHit?: { position: number; local: boolean }
}
export interface Snapshot {
  connections: Connection[] | null
  downloadTotal: number
  uploadTotal: number
  memory: number
}
export interface Row {
  /** 历史流向按完整路径聚合时包含的连接数，实时行始终代表单条连接。 */
  connections?: number
  /** 同一程序的所有连接共用展示信息，进程字段保留内核原值。 */
  app: ReturnType<typeof appInfo>
  item: Connection
  target: string
  protocol: string
  route: 'proxy' | 'direct' | 'other'
  started: number
  down?: number
  up?: number
}
export interface Frame {
  at: number
  wallTime: number
  total: Pick<Snapshot, 'downloadTotal' | 'uploadTotal' | 'memory'>
  byId: Map<string, Row>
  rows: Row[]
  down?: number
  up?: number
}

/** 格式化 IPv6 端点时加方括号，避免最后一段被误认为是端口。 */
export function endpoint(host?: string, port?: string) {
  if (!host) return '—'
  if (!port) return host
  return (host.includes(':') && !host.startsWith('[') ? '[' + host + ']' : host) + ':' + port
}

/** 与流量统计按相同的出口分类。内置拒绝策略和无出口记录不算代理。 */
export function route(item: Pick<Connection, 'chains'>): Row['route'] {
  const hop = item.chains?.[0]
  if (hop === 'DIRECT') return 'direct'
  return !hop || hop === 'PASS' || hop === 'REJECT' || hop === 'REJECT-DROP' ? 'other' : 'proxy'
}

/** 使用单调时钟和字节差值。缺少基线、计数器重置时不虚构 0 速率。 */
function rate(next: number, previous: number | undefined, ms: number) {
  return previous !== undefined && next >= previous && ms > 0
    ? ((next - previous) * 1000) / ms
    : undefined
}

/** 表头分别选择实时字节速率、单条连接的累计字节数和持续时间。 */
export type SortField = 'down' | 'up' | 'download' | 'upload' | 'duration'

/** 按快照原始数值排序。首帧缺少速率或时间无效时，升降序都排在有效值之后。 */
export function compareRows(field: SortField, descending: boolean, wallTime: number) {
  const values = {
    down: (row: Row) => row.down,
    up: (row: Row) => row.up,
    download: (row: Row) => row.item.download,
    upload: (row: Row) => row.item.upload,
    duration: (row: Row) => Math.max(0, wallTime - row.started),
  }
  const value = values[field]
  return (a: Row, b: Row) => {
    const left = value(a) ?? NaN
    const right = value(b) ?? NaN
    if (Number.isFinite(left) !== Number.isFinite(right)) return Number.isFinite(left) ? -1 : 1
    // 相同值沿用最新连接优先和 ID 顺序，避免每次轮询时同值行来回跳动。
    return (
      (descending ? right - left : left - right) ||
      (b.started || 0) - (a.started || 0) ||
      (a.item.id === b.item.id ? 0 : a.item.id < b.item.id ? -1 : 1)
    )
  }
}

/** 一次建立 ID 索引和快照列表。总量由内核累计值计算，包含采样之间已结束的连接。 */
export function project(
  data: Snapshot,
  previous?: Frame,
  at = performance.now(),
  wallTime = Date.now(),
): Frame {
  const { downloadTotal, uploadTotal, memory } = data
  const ms = previous ? at - previous.at : 0
  const byId = new Map<string, Row>()
  for (const item of data.connections ?? []) {
    if (!item.id || !item.metadata) continue
    const m = item.metadata
    const file = (m.process || m.processPath || '').split(/[\\/]/).pop() || ''
    const app = appInfo(file, item.product, item.appId)
    const prior = previous?.byId.get(item.id)?.item
    const last = prior?.start === item.start ? prior : undefined
    byId.set(item.id, {
      app,
      item,
      target: endpoint(m.host || m.sniffHost || m.destinationIP, m.destinationPort),
      protocol: m.network?.toUpperCase() ?? '',
      route: route(item),
      started: Date.parse(item.start ?? ''),
      down: rate(item.download, last?.download, ms),
      up: rate(item.upload, last?.upload, ms),
    })
  }
  return {
    at,
    wallTime,
    total: { downloadTotal, uploadTotal, memory },
    rows: [...byId.values()],
    byId,
    down: rate(downloadTotal, previous?.total.downloadTotal, ms),
    up: rate(uploadTotal, previous?.total.uploadTotal, ms),
  }
}

/** 仅输入检索词时组合字段。搜索范围覆盖全部连接，与当前分页无关。 */
export function matches(row: Row, keyword: string) {
  const c = row.item
  const m = c.metadata
  return [
    row.target,
    m.sniffHost,
    endpoint(m.sourceIP, m.sourcePort),
    endpoint(m.destinationIP, m.destinationPort),
    m.remoteDestination,
    m.network,
    m.type,
    m.inboundName,
    row.app.name,
    row.app.brand,
    m.process,
    m.processPath,
    c.rule,
    c.rulePayload,
    ...(c.chains ?? []),
    c.id,
  ]
    .join(' ')
    .toLowerCase()
    .includes(keyword)
}

export function speed(value?: number) {
  return value == null ? '—' : bytes(value) + '/s'
}

/** 连接时长跟随当前快照，暂停时停止计时。 */
export function duration(start: number, now: number) {
  if (!Number.isFinite(start)) return '—'
  const s = Math.floor(Math.max(0, now - start) / 1000)
  return [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60]
    .map((n) => String(n).padStart(2, '0'))
    .join(':')
}

/** 同一目标可能存在多条连接，确认前用进程、协议和源端点区分。 */
export function connectionLabel(row: Row) {
  const m = row.item.metadata
  return [m.process, row.protocol, endpoint(m.sourceIP, m.sourcePort) + ' → ' + row.target]
    .filter(Boolean)
    .join(' · ')
}

/** 仅展开时拼装明细。命中规则和代理链由分流说明统一展示。 */
export function details(row: Row, logOnly = false) {
  const c = row.item
  const m = c.metadata
  return [
    [t('来源地址', 'Source'), endpoint(m.sourceIP, m.sourcePort)],
    [t('目标地址', 'Destination'), endpoint(m.destinationIP, m.destinationPort)],
    // 日志只能确认接收时刻，不能将其当作内核提供的连接起点。
    [logOnly ? t('日志时间', 'Logged') : t('开始时间', 'Started'), Number.isFinite(row.started) ? eventTime(row.started) : '—'],
    [
      t('入站', 'Inbound'),
      [m.type, m.inboundName, m.inboundIP && endpoint(m.inboundIP, m.inboundPort)]
        .filter(Boolean)
        .join(' · '),
    ],
    [t('嗅探域名', 'Sniffed host'), m.sniffHost],
    [t('解析模式', 'DNS mode'), m.dnsMode],
    [t('进程', 'Process'), m.processPath || m.process],
    [t('连接 ID', 'Connection ID'), logOnly ? undefined : c.id],
  ].filter((entry): entry is [string, string] => !!entry[1])
}
