/** 界面只接收节点名称和协议，不传递连接地址和密码。 */
export interface ProxyNode {
  id: string
  name: string
  protocol: string
  /** 内核返回的来源和最近一次探测结果，不包含节点凭据。 */
  provider?: string
  alive?: boolean
  delay?: number
}

/** 仅保存主动修改过的测速参数，超时时间以毫秒计。 */
export interface DelaySettings {
  url: string
  timeout: number
  batchSize: number
}

/** 版本未变化时只返回状态和版本号，避免反复传输完整节点列表。 */
export interface RuntimeNodes {
  id: string
  online: boolean
  revision?: string
  nodes?: ProxyNode[]
  groups?: Record<string, { now: string | null; all: string[]; type: string }>
  providers?: { name: string; count: number; updatedAt?: string }[]
}

/** 成员名可能指向另一组、内置策略或节点，保留原始次序。 */
export interface ProxyGroup {
  name: string
  type: string
  /** 订阅声明的可选图标，显示失败时按原始组名回退。 */
  icon?: string
  proxies: readonly string[]
  use: readonly string[]
}

/** 筛选保留云端顺序和策略名称。 */
export interface Rule {
  /** 仅本地新增、修改或移动过的生效规则带此标记。 */
  local?: boolean
  type: string
  pattern: string
  policy: string
}

/** 缺少偏好时保留 YAML 原始顺序，不写入新的覆盖项。 */
export type NodeSort = 'source' | 'name' | 'delay'
export type FieldId = 'mode' | 'port' | 'tun' | 'mtu' | 'ipv6' | 'stack'
export type SettingValue = string | number | boolean
export type Settings = Record<FieldId, SettingValue | null>

/** 订阅用量单位为字节，到期时间及更新时间均使用 Unix 秒。 */
export interface Subscription {
  /** 常规快照只给出是否有高级覆盖，不携带凭据或订阅原文。 */
  hasAdvanced?: boolean
  /** 含有动态代理提供者时才需要读取运行时节点。 */
  hasProviders?: boolean
  id: string
  name: string
  updatedAt: number
  source: 'url' | 'file'
  /** 服务商响应头换算成分钟。自定义值为 null 时跟随服务端，0 时关闭。 */
  serverMinutes: number | null
  customMinutes: number | null
  usage: { used: number | null; total: number | null; expire: number | null }
  settings: Readonly<Settings>
  nodes: readonly ProxyNode[]
  rules: readonly Rule[]
  groups: readonly ProxyGroup[]
  /** 本地选择不写回订阅原文，只有用户明确操作后才保存。 */
  selection: {
    choices: Record<string, string>
    local: Partial<Settings>
    sorts?: Record<string, NodeSort>
    delay?: Partial<DelaySettings>
  } | null
}
