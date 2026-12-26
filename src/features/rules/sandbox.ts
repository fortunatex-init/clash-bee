import { appInfo } from '@/lib/appLogo'
import { t } from '@/lib/i18n'

/** 仅传输同一订阅、窗口内去重后的历史明细。旧命中序号无权定位当前配置。 */
interface Sample {
  appId: string
  product: string
  process: string
  host: string
  node: string
  route: 'proxy' | 'direct' | 'other'
  position: number
  rule: string
  payload: string
  count: number
  bytes: number
}

/** 未知条件保留阻挡判断的首个位置，便于区分草稿和前置规则。 */
interface Decision {
  sample: Sample
  blocker: number | null
  reason:
    | 'changed'
    | 'same'
    | 'earlier'
    | 'policy'
    | 'source'
    | 'process'
    | 'path'
    | 'dns'
    | 'target'
    | 'cache'
    | 'runtime'
}

/** 只有能解析到具体节点或内置出口时才返回 destination。 */
export interface Estimate {
  rows: Decision[]
  destination: string | null
  hasHistory: boolean
  days: number
}

export type Category = 'changed' | 'same' | 'unknown'
export type SandboxRow = Decision & { app: ReturnType<typeof appInfo>; to?: string }

/** 按真实来源和推演出口计算差额。代理之间切换计为改道，但不会节省代理流量。 */
export function summarize(data: Estimate) {
  const groups: Record<Category, SandboxRow[]> = { changed: [], same: [], unknown: [] }
  const counts = { changed: 0, same: 0, unknown: 0 }
  const apps = new Set<string>()
  let delta = 0
  for (const row of data.rows) {
    const { sample, reason } = row
    const app = appInfo(sample.process, sample.product, sample.appId)
    const category =
      reason === 'changed' ? 'changed' : reason === 'same' || reason === 'earlier' ? 'same' : 'unknown'
    const to = category === 'changed' ? data.destination ?? undefined : category === 'same' ? sample.node : undefined
    groups[category].push({ ...row, app, to })
    counts[category] += sample.count
    if (category !== 'changed' || !to) continue
    if (app.id) apps.add(app.id)
    const proxy = !['DIRECT', 'REJECT', 'REJECT-DROP'].includes(to)
    delta += sample.bytes * (Number(proxy) - Number(sample.route === 'proxy'))
  }
  return { groups, counts, apps: apps.size, delta, total: counts.changed + counts.same + counts.unknown }
}

/** 原出口与目标的比较基于历史样本，未决记录不推测节点或节省量。 */
export function explain(row: SandboxRow) {
  const prefix = row.blocker ? '#' + row.blocker + ' · ' : ''
  switch (row.reason) {
    case 'changed':
      return t('待测规则先命中，将改变出口。', 'The proposed rule matches first and changes the exit.')
    case 'same':
      return t('待测规则与历史出口相同。', 'The proposed rule uses the same exit.')
    case 'earlier':
      return (
        prefix + t('前置规则已命中，新增规则不会生效。', 'An earlier rule matches before the proposed rule.')
      )
    case 'policy':
      return t('目标策略没有可确定的固定出口。', 'The policy has no known fixed exit.')
    case 'source':
      return t('历史记录缺少可比较的原出口。', 'The original exit is unknown.')
    case 'process':
      return prefix + t('历史记录缺少进程名。', 'Process name unavailable.')
    case 'path':
      return (
        prefix +
        t(
          '需要完整进程路径，历史记录仅保留进程名。',
          'A full process path is required. History only stores file names.',
        )
      )
    case 'target':
      return prefix + t('历史目标信息不足。', 'Destination unavailable.')
    case 'cache':
      return prefix + t('没有可用的本地规则集缓存。', 'No usable local rule set cache.')
    case 'dns':
      return prefix + t('需要 DNS 解析结果。', 'DNS resolution required.')
    default:
      return prefix + t('这条规则需要内核运行时判断。', 'This rule requires runtime evaluation.')
  }
}
