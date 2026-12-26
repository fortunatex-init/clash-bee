/** 只读取还原连接路径需要的字段，时间戳为 Unix 毫秒。 */
export interface ReplayRecord {
  id: number
  started: number
  seen: number
  process: string
  product: string
  appId: string
  host: string
  node: string
  network: string
}

/** 起点包含、终点不包含。尚未创建历史库时没有可回看的窗口。 */
export interface ReplayResult {
  start?: number
  end?: number
  failed: boolean
  rows: ReplayRecord[]
}

/** 服务端只返回整段的时间边界和峰值，明细分段固定使用同一快照。 */
export interface ReplayOverview {
  start: number
  end: number
  snapshot: number
  failed: boolean
  step: number
  peaks: number[]
  firstActive: number | null
}

/** 选择器包含用户选中的结束秒，请求时转换为不含终点的区间。 */
export interface ReplayRangeValue {
  start: number
  end: number
}

/** 每次明细查询至多覆盖十分钟，与原生端的最大明细跨度一致。 */
export const segmentSeconds = 600
/** 分片以所选起点对齐，不按自然小时切分，最后一片不越过结束时刻。 */
export function segmentAt(range: ReplayRangeValue, position: number) {
  const start = range.start + Math.floor(position / segmentSeconds) * segmentSeconds * 1000
  return { start, end: Math.min(start + segmentSeconds * 1000, range.end) }
}

/** 使用本地午夜计算今天；保留期起点与原生端按 UTC 小时向前计数的方式一致。 */
export function recentRange(now: number, days: number, minutes: number) {
  const end = Math.floor(now / 1000) * 1000 + 1000
  const earliest = (Math.floor(now / 3600000) - days * 24 + 1) * 3600000
  const start = minutes ? end - minutes * 60000 : new Date(now).setHours(0, 0, 0, 0)
  return { start: Math.max(earliest, start), end, earliest }
}

/** 每秒包含与这一秒有交集的记录，保留仅被观测一次的短连接。 */
export function connectionsAt<T extends Pick<ReplayRecord, 'started' | 'seen'>>(rows: T[], second: number) {
  return rows.filter(r => r.started < second + 1000 && r.seen >= second)
}

/** 用区间差分生成连接数，避免对每秒重复扫描整个时段。 */
export function timeline(result: ReplayResult) {
  const { start, end, rows } = result
  if (start == null || end == null || start >= end) return
  const first = Math.floor(start / 1000) * 1000
  const length = Math.ceil((end - first) / 1000)
  const counts = Array<number>(length).fill(0)
  for (const row of rows) {
    const left = Math.max(0, Math.floor((row.started - first) / 1000))
    const right = Math.floor((row.seen - first) / 1000) + 1
    if (left >= right || left >= length) continue
    counts[left]++
    if (right < length) counts[right]--
  }
  for (let i = 1; i < length; i++) counts[i] += counts[i - 1]
  return { first, counts }
}
