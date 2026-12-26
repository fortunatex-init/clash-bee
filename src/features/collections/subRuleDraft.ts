import type { CollectionItem } from '@/services/enhancements'
import { rowsFor, type CollectionRow } from './model'

/** 云端以完整原文和相同内容的出现序号定位。优先使用后端传回的 ID，不能按当前下标猜测。 */
export function subRuleRows(
  value: Record<string, unknown>,
  original?: Record<string, unknown>,
  ruleIds?: string[],
  originalRuleIds?: string[],
): CollectionRow[] {
  const active: string[] = Array.isArray(value.rules) ? value.rules : []
  // 未编辑的集合可能只传回一份生效投影，名称联动不会产生新的删除记录。
  const baseline: string[] = original !== value && Array.isArray(original?.rules) ? original.rules : []
  const known = new Set(ruleIds)
  const counts = new Map<string, number>()
  const originals = new Map<string, string>()
  const missing = new Map<string, CollectionItem[]>()
  let waiting: CollectionItem[] = []

  // 缺失的订阅规则放在原有后继之前，只有用户明确恢复后才会再次提交。
  if (ruleIds && ruleIds.length === active.length) {
    for (const [index, text] of baseline.entries()) {
      const occurrence = counts.get(text) ?? 0
      counts.set(text, occurrence + 1)
      const id = originalRuleIds?.[index] ?? 'c:' + occurrence + ':' + text
      originals.set(id, text)
      if (!known.has(id)) waiting.push({ id, value: text, original: text, source: 'deleted' })
      else if (waiting.length) {
        missing.set(id, waiting)
        waiting = []
      }
    }
  }

  const items: CollectionItem[] = []
  active.forEach((text, index) => {
    const id = ruleIds?.[index] ?? 'draft:initial:' + index
    for (const row of missing.get(id) ?? []) items.push(row)
    const cloud =
      originals.get(id) ??
      (id.startsWith('c:') ? (original === value ? text : id.slice(id.indexOf(':', 2) + 1)) : undefined)
    items.push({
      id,
      value: text,
      original: cloud,
      source: cloud === undefined ? 'local' : cloud === text ? 'cloud' : 'edited',
    })
  })
  for (const row of waiting) items.push(row)
  return rowsFor(items, 'rules')
}

/** 只更新当前行的列表摘要。编辑一个字符不应触发全部规则的语法解析。 */
export function writeExpression(row: CollectionRow, text: string, deleted = false) {
  const original = row.item.original
  const source = deleted
    ? 'deleted'
    : original === undefined
      ? 'local'
      : original === text
        ? 'cloud'
        : 'edited'
  const [next] = rowsFor([{ ...row.item, source, value: text }], 'rules')
  row.item = next.item
  row.rule = next.rule
  row.title = next.title
  row.subtitle = next.subtitle
}

/** 规则和 ID 始终逐对提交。临时行的界面标识不能成为持久化 ID。 */
export function serializeSubRules(name: string, rows: CollectionRow[]) {
  const rules: string[] = []
  const ruleIds: (string | null)[] = []
  for (const { item } of rows) {
    if (item.source === 'deleted') continue
    rules.push(String(item.value))
    ruleIds.push(item.id.startsWith('draft:') ? null : item.id)
  }
  return { name, rules, ruleIds }
}
