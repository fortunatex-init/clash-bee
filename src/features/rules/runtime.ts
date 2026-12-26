import type { CollectionRow } from '../collections/model'

/** 索引和本次命中次数均由内核提供，不使用列表编号或历史连接数替代。 */
export interface RunningRule {
  index: number
  type: string
  payload: string
  proxy: string
  extra?: { disabled?: boolean; hitCount?: number }
}

/** 仅详情栏保留当前集合的运行数据。更新目标取自内核字典的键。 */
export interface RunningProvider {
  name: string
  vehicleType?: string
  ruleCount?: number
}

/** 规则和顺序摘要来自同一次内核查询，不能跨实例复用。 */
export interface RuleSnapshot {
  ruleOrder: string
  rules: RunningRule[]
}

/** 按内核索引对齐未删除的原始序列。整表核对可区分重复条目，也不依赖内核重写后的逻辑表达式。 */
export function bindRunningRules(rows: CollectionRow[], order: string, snapshot: RuleSnapshot) {
  if (!order || snapshot.ruleOrder !== order || !Array.isArray(snapshot.rules)) return
  const active = rows.filter(row => row.order)
  if (active.length !== snapshot.rules.length) return
  const result = new Map<string, RunningRule>()
  for (const rule of snapshot.rules) {
    const row = active[rule.index]
    if (!Number.isInteger(rule.index) || !row || result.has(row.item.id)) return
    result.set(row.item.id, rule)
  }
  return result
}
