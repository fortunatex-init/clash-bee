import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'
import type { Subscription } from '@/types/subscription'

/** 键为允许修改的 YAML 字段路径。缺省字段和显式 false、0、空列表分别保留。 */
export interface SettingsView {
  revision: string
  cloud: Record<string, unknown>
  effective: Record<string, unknown>
  overridden: string[]
  /** 已应用集合改名的 ipcidr 规则集合，不传输集合地址或正文。 */
  routeProviders: string[]
}
export type Section =
  'proxies' | 'proxy-groups' | 'rules' | 'proxy-providers' | 'rule-providers' | 'sub-rules'
/** 编辑窗口内的完整值不能进入普通订阅快照。 */
export interface CollectionItem {
  id: string
  value: string | Record<string, unknown>
  source: 'cloud' | 'local' | 'edited' | 'deleted'
  original?: string | Record<string, unknown>
  /** 子规则内的稳定标识与当前生效的规则逐条对应，重复表达式也可独立编辑。 */
  ruleIds?: string[]
  /** 当引用对象改过名时，原始行标识和供用户恢复的表达式分别传递。 */
  originalRuleIds?: string[]
  /** 已更名内联节点对应的原名，供字段恢复使用。 */
  payloadOrigins?: (string | null)[]
}
export type CollectionView = Record<Section, CollectionItem[]> & { revision: string }
export interface CollectionChange {
  section: Section
  kind: 'add' | 'edit' | 'delete' | 'move' | 'restore' | 'reset'
  id?: string
  value?: string | Record<string, unknown>
  before?: string | null
  /** 内联节点在已确认版本中的行号。新行使用 null，避免改名时复制旧的密码和其他参数。 */
  payloadIndices?: (number | null)[]
}

/** 仅当前编辑器读取详细配置。版本随原文和本类增强而变，旧窗口不得覆盖新修改。 */
async function access<T>(
  id: string,
  area: 'settings' | 'collections' | 'appRoutes' | 'ruleIndex',
  revision?: string,
  change?: unknown,
  detail?: ['rule-providers' | 'sub-rules', string],
): Promise<T> {
  const store = useSubscriptionStore()
  if (id !== store.activeId) throw new Error(t('配置项已更新，请重新打开'))
  const result = await client<{ view: T; profile?: Subscription }>({
    action: 'enhancement',
    id,
    area,
    detail,
    revision,
    change,
  })
  if (result.profile) await store.acceptEnhancement(result.profile)
  if (id !== store.activeId) throw new Error(t('配置项已更新，请重新打开'))
  return result.view
}

/** 高级设置仅在用户进入相应页面时读取。 */
export function loadSettings(id: string) {
  return access<SettingsView>(id, 'settings')
}
/** 每次只传递一个配置项，原生端计算其叶子字段增量。 */
export function saveSetting(id: string, revision: string, key: string, value: unknown) {
  return access<SettingsView>(id, 'settings', revision, { kind: 'set', key, value })
}
/** 全部恢复只影响设置。调用方复用单项恢复的 TUN 确认，节点、排序和规则编辑保持不变。 */
export function restoreSetting(id: string, revision: string, key?: string) {
  return access<SettingsView>(id, 'settings', revision, { kind: 'restore', key })
}
/** 用户打开集合编辑器时才请求节点的详细参数。 */
export function loadCollections(id: string) {
  return access<CollectionView>(id, 'collections')
}
/** 提交后使用经校验的最新集合和过滤后的订阅投影。 */
export function saveCollection(id: string, revision: string, change: CollectionChange) {
  return access<CollectionView>(id, 'collections', revision, change)
}

/** 分流工作区与节点弹窗共用版本和提交逻辑，列表不接收节点与提供者的敏感字段。 */
export type RuleIndex = Pick<CollectionView, 'rules' | 'sub-rules' | 'rule-providers' | 'revision'> & {
  /** 仅包含生效主规则的顺序摘要，用于核对运行实例。 */
  ruleOrder: string
}
/** 首次打开只读列表，保存后返回新版本的同一份列表。 */
export function ruleIndex(id: string, revision?: string, change?: CollectionChange) {
  return access<RuleIndex>(id, 'ruleIndex', revision, change)
}

/** 明细版本必须和打开时的列表一致，不能用已更新的明细覆盖旧草稿。 */
export async function ruleDetail(id: string, section: 'rule-providers' | 'sub-rules', key: string, revision: string) {
  const result = await access<{ revision: string; item: CollectionItem }>(
    id, 'ruleIndex', undefined, undefined, [section, key],
  )
  if (result.revision !== revision || result.item.id !== key) throw new Error(t('配置项已更新，请重新打开'))
  return result.item
}

/** 面板只读取策略名称和自己管理的进程匹配项，不加载节点凭据。 */
export interface AppRoute {
  policy: string
  targets: string[]
}
export interface AppRoutes {
  revision: string
  groups: string[]
  nodes: string[]
  routes: Record<string, AppRoute>
  /** 仅包含已生效的精确进程规则，位置对应主规则列表。 */
  rules: Array<{ position: number; path: boolean; target: string; policy: string; owner: string | null }>
}

/** 当前订阅的应用分流与规则编辑器共享同一版本，防止互相覆盖。 */
export function loadAppRoutes(id: string) {
  return access<AppRoutes>(id, 'appRoutes')
}

/** 一次提交所有进程，传入 null 仅撤下该应用的面板规则。 */
export function saveAppRoute(id: string, revision: string, appId: string, route: AppRoute | null) {
  return access<AppRoutes>(id, 'appRoutes', revision, { section: 'rules', kind: 'routeApp', appId, route })
}
