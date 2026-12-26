import type { RecordedConnection } from './types'

/** 仅生成精确域名规则。IP、通配符、控制字符和规则分隔符不能成为 DOMAIN 的参数。 */
export function ruleDomain(host: string) {
  const name = host.replace(/\.$/, '')
  if (!name || /[^\p{L}\p{M}\p{N}._-]/u.test(name)) return ''
  try {
    const domain = new URL('https://' + name).hostname
    if (/^[\d.]+$/.test(domain) || domain.length > 253 ||
      domain.split('.').some(label => !/^(?!-)[a-z0-9_-]{1,63}(?<!-)$/.test(label))) return ''
    return domain
  } catch {
    return ''
  }
}

/** 两种视图都保留每条连接的完整路径和规则，只在生成草稿时按规范化域名去重。 */
export interface RecordingRow {
  key: string
  host: string
  domain: string
  events: RecordedConnection[]
  exits: Set<string>
}

/** 同一域名的不同出口不能相互覆盖。时间视图中重复域名共享勾选状态。 */
export function recordingRows(events: RecordedConnection[], grouped: boolean) {
  const rows = new Map<string, RecordingRow>()
  for (const event of events) {
    const domain = ruleDomain(event.host)
    const key = grouped ? domain || event.host : event.key
    let row = rows.get(key)
    if (!row) {
      row = { key, host: event.host, domain, events: [], exits: new Set() }
      rows.set(key, row)
    }
    row.events.push(event)
    row.exits.add(event.chains[0] ?? '')
  }
  return [...rows.values()]
}

/** 主计时与迷你状态均显示到百分之一秒，停止时固定在用户点击时刻。 */
export function elapsedText(ms: number) {
  const minutes = Math.floor(ms / 60000)
  const seconds = Math.floor(ms / 1000) % 60
  const fraction = Math.floor(ms / 10) % 100
  return [minutes, seconds].map(n => String(n).padStart(2, '0')).join(':') + '.' + String(fraction).padStart(2, '0')
}
