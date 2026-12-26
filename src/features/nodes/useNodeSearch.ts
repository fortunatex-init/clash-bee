import { computed, ref } from 'vue'
import { t } from '@/lib/i18n'
import type { NodeNote, ProxyNode } from '@/types/subscription'
import { builtins } from './catalog'
import { describeNode } from './regions'

/** 真实节点带协议，嵌套组和内置策略只按名称与类型匹配。 */
type SearchMember = Pick<ProxyNode, 'name'> & Partial<Pick<ProxyNode, 'protocol' | 'provider'>> & {
  /** 独立托盘窗口随当前组快照接收备注，主窗口按原名读取本地偏好。 */
  annotation?: NodeNote
}

/** 显示名省略时仍能核对完整原名和备注，未设置时沿用原有提示。 */
export function nodeTitle(name: string, value?: NodeNote) {
  if (!value) return name
  return [value.alias, t('节点原名') + ' · ' + name, value.note && t('备注') + ' · ' + value.note]
    .filter(Boolean).join('\n')
}

/** 仅对展示字段做大小写无关的匹配，不用别名反查节点。 */
export function matchesNodeText(name: string, value: NodeNote | undefined, keyword: string) {
  return name.toLowerCase().includes(keyword) || !!value && (
    value.alias.toLowerCase().includes(keyword) || value.note.toLowerCase().includes(keyword)
  )
}

/** 节点页与托盘共用同一套名称、协议、来源和地区匹配规则，输入内容各自独立。 */
export function useNodeSearch(
  members: () => readonly SearchMember[],
  groups: () => readonly { name: string }[],
  getNote?: (name: string) => NodeNote | undefined,
) {
  const query = ref('')
  const keyword = computed(() => query.value.trim().toLowerCase())
  const groupNames = computed(() => new Set(groups().map(group => group.name)))
  // 同名节点只识别一次地区，输入关键词时不重复解析旗帜和城市名。
  const nodes = computed(() => new Map(members().filter(node => node.protocol != null).map(node => [node.name, node])))
  const regions = computed(() => new Map(Array.from(nodes.value.keys(), name => [name, describeNode(name)])))
  // 地区和旗帜始终按照原名推断，编辑显示文字无需重新识别地区。
  const identities = computed(() => new Map(Array.from(regions.value, ([name, region]) => {
    const annotation = getNote ? getNote(name) : nodes.value.get(name)?.annotation
    return [name, { ...region, label: annotation?.alias || region.label, annotation }] as const
  })))

  /** 备注紧跟协议，避免长来源名称挤掉备注。搜索和提示仍可单独读取原有类型描述。 */
  function kind(name: string, note?: string) {
    const node = nodes.value.get(name)
    if (node?.protocol != null) return [node.protocol, note, node.provider].filter(Boolean).join(' · ')
    return t(groupNames.value.has(name) ? '代理组' : Object.hasOwn(builtins, name) ? builtins[name] : '策略')
  }

  /** 匹配到组名时显示整组成员，空关键词恢复原列表。 */
  function matchesGroup(name: string) {
    return name.toLowerCase().includes(keyword.value)
  }

  /** 原名、别名和备注独立匹配，保留协议、来源和地区检索。 */
  function matchesMember(name: string) {
    const identity = identities.value.get(name)
    const text = [name, kind(name), identity?.region, identity?.code].join(' ')
    return matchesNodeText(text, identity?.annotation, keyword.value)
  }

  return { query, keyword, identities, kind, matchesGroup, matchesMember }
}
