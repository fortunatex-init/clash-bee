import type { CollectionItem, CollectionView, Section } from '@/services/enhancements'
import { t } from '@/lib/i18n'

/** 内置策略和真实名称共用原始值，供规则和组成员选择。 */
export function policyNames(view: CollectionView) {
  const values = [...view['proxy-groups'], ...view.proxies]
    .filter((row) => row.source !== 'deleted')
    .map((row) => (typeof row.value === 'object' ? String(row.value.name ?? '') : ''))
  return withBuiltinPolicies(values)
}

/** 列表与编辑弹窗提供相同的内置策略，保留用户策略原名和顺序。 */
export function withBuiltinPolicies(values: string[]) {
  return [...new Set(['DIRECT', 'REJECT', 'REJECT-DROP', 'PASS', 'COMPATIBLE', ...values.filter(Boolean)])]
}

/** 不翻译订阅名称和匹配式，只翻译本地界面状态。 */
export function sourceLabel(source: CollectionItem['source']) {
  return {
    cloud: t('跟随订阅', 'Subscription'),
    local: t('本地新增', 'Added'),
    edited: t('已修改', 'Modified'),
    deleted: t('已删除', 'Deleted'),
  }[source]
}

/** 拆分顶层逗号，保留逻辑条件、正则分组、量词和转义字符中的逗号。 */
export function parseRule(raw: string) {
  const parts: string[] = []
  const closing: string[] = []
  let start = 0
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i]
    if (ch === '\\') {
      i++
      continue
    }
    if (ch === closing.at(-1)) closing.pop()
    else if (closing.at(-1) === ']') continue
    else if (ch === '(') closing.push(')')
    else if (ch === '[') closing.push(']')
    else if (ch === '{') closing.push('}')
    else if (ch === ',' && !closing.length) {
      parts.push(raw.slice(start, i))
      start = i + 1
    }
  }
  parts.push(raw.slice(start))
  const type = parts.shift() ?? ''
  const match = type.trim().toUpperCase() === 'MATCH'
  // 与原生端 rule_target 一致，正则内部可以含未转义的逗号，策略位于尾部选项之前。
  if (/^(DOMAIN|PROCESS-NAME|PROCESS-PATH)-REGEX$/i.test(type.trim()) && parts.length > 2) {
    let target = parts.length - 1
    while (target > 1 && /^(no-resolve|src)$/i.test(parts[target].trim())) target--
    return {
      type, match, pattern: parts.slice(0, target).join(','),
      policy: parts[target], options: parts.slice(target + 1).join(','),
    }
  }
  const pattern = match ? '' : (parts.shift() ?? '')
  const policy = parts.shift() ?? ''
  return { type, pattern, policy, options: parts.join(','), match }
}

/** 列表不显示地址、密钥或高级字段。逻辑序号只统计生效的规则。 */
export function rowsFor(items: CollectionItem[], section: Section) {
  let position = 0
  return items.map((item) => {
    const value = item.source === 'deleted' ? (item.original ?? item.value) : item.value
    const order = item.source === 'deleted' ? 0 : ++position
    if (typeof value === 'string') {
      const rule = parseRule(value)
      return {
        item,
        order,
        rule,
        title: rule.pattern || rule.type,
        subtitle: [rule.type, rule.policy].join(' → '),
      }
    }
    if (section === 'sub-rules') {
      const n = Array.isArray(value.rules) ? value.rules.length : Number(value.count ?? 0)
      return {
        item,
        order,
        title: String(value.name ?? ''),
        subtitle: n + t(' 条规则', n === 1 ? ' rule' : ' rules'),
      }
    }
    if (section === 'proxy-providers' || section === 'rule-providers') {
      const labels = [String(value.type ?? '').toUpperCase()]
      if (section === 'rule-providers' && typeof value.behavior === 'string') labels.push(value.behavior)
      if (Array.isArray(value.payload) && value.type === 'inline')
        labels.push(String(value.payload.length))
      else if (value.type === 'inline' && typeof value.count === 'number') labels.push(String(value.count))
      return { item, order, title: String(value.name ?? ''), subtitle: labels.join(' · ') }
    }
    const size =
      section === 'proxy-groups' && Array.isArray(value.proxies) ? ' · ' + value.proxies.length : ''
    return { item, order, title: String(value.name ?? ''), subtitle: String(value.type ?? '') + size }
  })
}
export type CollectionRow = ReturnType<typeof rowsFor>[number]
