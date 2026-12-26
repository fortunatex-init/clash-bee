import { clientError, t, type Language } from '@/lib/i18n'
import { askForService, serviceInfo, type ServiceAction, type ServiceInfo } from './tun'
import { askSystemProxy } from './systemProxy'
import { Channel, invoke, isTauri } from '@tauri-apps/api/core'
import type { PageName } from '@/app/router'
import type { Subscription, FieldId, SettingValue, NodeSort, NodeNote, DelaySettings } from '@/types/subscription'
import type { BooleanPreference, GlobalPreferences, LogPageSize, ServiceSite, UpdateSettings } from '@/types/globalConfig'

/** 启动、导入和刷新均使用后端过滤过的快照，前端不接触原始配置。 */
export interface Snapshot {
  /** 仅本次导入缺少流量入口、已保存但未切换时返回，不写入订阅偏好。 */
  importNeedsInbound?: boolean
  /** 仅桌面进程首次加载时由原生端提供，重新读取配置不会触发连接。 */
  restoreConnection?: boolean
  /** 仅在桌面进程首次加载时跳转，重载配置保持当前页面。 */
  openPage?: PageName
  /** 仅本机主窗口首次成功加载配置时触发。 */
  checkUpdates?: boolean
  settings: Partial<GlobalPreferences> & { activeProfile: string | null }
  profiles: Subscription[]
  /** 读取失败的条目只供订阅管理页恢复或删除，不参与连接和节点选择。 */
  unavailableProfiles: Pick<Subscription, 'id' | 'name' | 'source'>[]
}

export type ImportRequest =
  | { action: 'import'; address: string; name: string; route: Subscription['route'] }
  | { action: 'importFile'; content: string; name: string }

/** 编辑订阅时只发送改动项，地址变更需携带原值以识别过期编辑。 */
export interface ProfileChange {
  id: string
  route?: Subscription['route']
  name?: string
  original?: string
  address?: string
  /** 省略保留原周期，null 恢复跟随订阅，0 关闭自动更新。 */
  minutes?: number | null
}

/** 一次只提交当前用户操作，未触碰的配置由 Rust 从磁盘保留。 */
export type SelectionChange =
  | { kind: 'field'; key: FieldId; value: SettingValue }
  | { kind: 'follow'; key?: FieldId }
  | { kind: 'node'; group: string; name: string }
  | { kind: 'delay'; key: keyof DelaySettings; value?: string | number }
  | { kind: 'sort'; group: string; order: NodeSort }
  | { kind: 'favorite'; name: string; value: boolean }
  | { kind: 'nodeNote'; name: string; value: NodeNote }
  | { kind: 'homeGroups'; names: string[] }

/** 日志历史由来源、时间和游标定位，不依赖当前订阅或代理是否运行。 */
export type LogSource = 'core' | 'client'
export interface LogFilter {
  source: LogSource
  level?: string
  query: string
  start?: number
  end?: number
  english: boolean
  structured: boolean
  snapshot?: number
}

type Request =
  | { action: 'simulationApps' }
  | { action: 'ruleConflicts' | 'ruleStats'; id: string }
  | { action: 'simulateRule'; id: string; process?: string; target?: string }
  | { action: 'ruleSandbox'; id: string; revision: string; draft: {
      kind: string; pattern: string; policy: string; position: number; days: number
    } }
  | {
      action: 'connectionHistory'
      filter: {
        start?: number
        end?: number
        protocol: string
        route: string
        query: string
        aliases: string[]
        page: number
        snapshot?: number
        flow: boolean
        /** 回放只读取指定时段的连接区间，不分页、不查询流量。 */
        replay?: boolean
        replayStart?: number
        /** 只计算整个回放范围的连接数峰值，明细由播放器分段请求。 */
        replayOverview?: boolean
        /** 仅分流弹窗需要跨页汇总进程和历史出口。 */
        routing?: boolean
      }
    }
  | { action: 'historyRetention'; scope: 'connection' | 'log' | 'nodeQuality'; days: number }
  | { action: 'nodeQuality'; id: string; group?: string; name: string; days: number }
  | { action: 'clearNodeQuality'; id: string }
  | { action: 'appIcons'; ids: string[]; known?: number }
  | { action: 'logPageSize'; source: LogSource; size: LogPageSize }
  | { action: 'logHistory'; filter: LogFilter & { pageSize: LogPageSize }; before?: number; known?: number }
  | { action: 'clearLogs'; source: LogSource }
  | { action: 'exportLogs'; filter: LogFilter; before?: number }
  | { action: 'load' }
  | { action: 'updateSettings'; automatic?: boolean; channel?: UpdateSettings['channel'] }
  | { action: 'checkUpdate' }
  | { action: 'backup'; password: string }
  | { action: 'restore'; content: string; password: string; confirmation?: string }
  | { action: 'preview'; id: string; validate: boolean; reveal: boolean }
  | {
      action: 'enhancement'
      id: string
      area: 'settings' | 'collections' | 'appRoutes' | 'ruleIndex'
      /** 仅展开规则集合、子规则时指定要读取的行。 */
      detail?: [section: 'rule-providers' | 'sub-rules', id: string]
      revision?: string
      change?: unknown
    }
  | { action: 'language'; language: Language }
  | { action: 'startupPage'; value: GlobalPreferences['startupPage'] }
  | { action: 'coreStatus' | 'coreRestart' }
  | { action: 'coreApi'; call: { op: string; args: Record<string, unknown> } }
  | { action: 'serviceStatus' | ServiceAction }
  | { action: 'connection'; enabled: boolean; adopt?: boolean }
  | { action: 'traffic'; start?: number; end?: number }
  | { action: 'clearTraffic' }
  | { action: 'checkService'; site: string; instance: string }
  | { action: 'serviceIcon'; site: string; instance: string }
  /** 每个节点单独测试，不能由界面提交临时网址、代理配置或端口。 */
  | { action: 'arenaTest'; run: string; id: string; name: string; provider?: string; sites: string[] }
  | { action: 'arenaStop'; run: string }
  | { action: 'serviceSites'; sites?: ServiceSite[] }
  | {
      action: 'networkDiagnosis'
      item: 'dns' | 'ports' | 'system' | 'tun' | 'service'
      profile: string | null
      instance?: string
    }
  | { action: 'runtimeNodes'; id: string; revision?: string }
  | { action: 'delay'; id: string; names: string[]; group?: string; scopes: (string | null)[] }
  | { action: 'delayCache'; id: string; groups: Record<string, readonly string[]>
      providers: [string, string | undefined, string[]][] }
  | ImportRequest
  | ({ action: 'updateProfile' } & ProfileChange)
  | { action: 'refresh' | 'activate' | 'delete' | 'readYaml' | 'shareLink' | 'exportYaml'; id: string }
  | { action: 'saveYaml'; id: string; original: string; content: string }
  | { action: 'preference'; key: BooleanPreference; value: boolean; adopt?: boolean }
  | { action: 'trafficRetention'; days: number }
  | { action: 'selection'; id: string; change: SelectionChange }

/** 桌面走受限命令。浏览器调试只请求当前 Vite 服务，由同一套 Rust 代码处理。 */
async function send<T>(request: Request): Promise<T> {
  if (isTauri()) {
    return invoke<T>('client', { request }).catch((reason: unknown) => {
      throw new Error(typeof reason === 'string' ? clientError(reason) : t('本机操作失败'))
    })
  }
  if (!import.meta.env.DEV) throw new Error(t('请通过 Clash Bee 桌面端打开'))
  const response = await fetch('/__clash_bee/client', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
    cache: 'no-store',
  })
  if (!response.ok) throw new Error(t('无法连接本机订阅服务'))
  const result = await response.json()
  if (result.error) throw new Error(clientError(result.error))
  return result.data
}

// 普通写入保持提交顺序，网络订阅由原生端在下载完成后复核版本。
let previous = Promise.resolve()
function enqueue<T>(request: Request): Promise<T> {
  // 缓存按磁盘生效的测速设置生成标识，必须等此前的本地修改落盘；读取不阻塞后续写入。
  if (request.action === 'refresh' || request.action === 'import' || request.action === 'delayCache')
    return previous.then(() => send<T>(request))
  // 节点读取和测速独立进行，不阻塞开关、选点和订阅切换等写入操作。
  if (
    request.action === 'preview' ||
    request.action === 'checkUpdate' ||
    request.action === 'backup' ||
    request.action === 'delay' ||
    request.action === 'nodeQuality' ||
    request.action === 'checkService' ||
    request.action === 'serviceIcon' ||
    request.action === 'arenaTest' ||
    request.action === 'arenaStop' ||
    request.action === 'networkDiagnosis' ||
    request.action === 'runtimeNodes' ||
    request.action === 'traffic' ||
    request.action === 'appIcons' ||
    request.action === 'logHistory' ||
    request.action === 'connectionHistory' ||
    request.action === 'simulationApps' ||
    request.action === 'ruleSandbox' ||
    request.action === 'exportLogs' ||
    (request.action === 'coreApi' &&
      ['traffic', 'memory', 'connections'].includes(request.call.op))
  )
    return send<T>(request)
  const operation = previous.then(() => send<T>(request))
  previous = operation.then(
    () => undefined,
    () => undefined,
  )
  return operation
}

/** 应用启动和普通代理操作不会主动申请管理员权限。 */
export async function readService() {
  const info = await enqueue<ServiceInfo>({ action: 'serviceStatus' })
  serviceInfo.value = info
  return info
}

/** 同时触发的检查复用确认窗口，避免重复请求系统授权。 */
let checking: Promise<boolean> | undefined
export function ensureTunService(): Promise<boolean> {
  checking ??= readService()
    .then((info) => {
      if (!info.supported || (info.running && !info.update)) return true
      return askForService(!info.installed || info.update ? 'serviceInstall' : 'serviceRestart')
    })
    .finally(() => {
      checking = undefined
    })
  return checking
}

/** 系统代理冲突只在用户确认后重试。连接和已连接时打开系统代理共用同一选择。 */
function proxyConflict(request: Request) {
  return (
    (request.action === 'connection' && request.enabled && !request.adopt) ||
    (request.action === 'preference' &&
      request.key === 'systemProxy' &&
      request.value &&
      !request.adopt)
  )
}

/** 云端设置也可能首次启用 TUN。原生层已回滚本次修改，授权后只重试一次。 */
export async function client<T = void>(request: Request): Promise<T> {
  try {
    return await enqueue<T>(request)
  } catch (e) {
    if (
      e instanceof Error &&
      e.message === clientError('系统代理已指向该端口，请检查其他代理程序') &&
      proxyConflict(request)
    ) {
      if ((await askSystemProxy()) !== 'auto')
        throw new Error(t('请关闭其他代理程序或在系统设置中关闭系统代理，然后重试'))
      if (request.action === 'connection') return enqueue<T>({ ...request, adopt: true })
      if (request.action === 'preference') return enqueue<T>({ ...request, adopt: true })
      throw e
    }
    if (
      !(e instanceof Error) ||
      e.message !== clientError('TUN 系统服务尚未就绪') ||
      request.action.startsWith('service')
    )
      throw e
    if (!(await ensureTunService())) throw new Error(t('已取消开启 TUN'))
    return enqueue<T>(request)
  }
}

/** 安装命令仅接收用户确认的版本和本次进度通道。地址、签名和目标平台由原生端校验。 */
export async function installUpdate(tag: string, report: (progress: number) => void) {
  const progress = new Channel<number>()
  progress.onmessage = report
  try {
    return await invoke<'cancelled' | 'saved' | 'installing'>('install_update', { tag, progress })
  } catch (reason) {
    throw new Error(typeof reason === 'string' ? clientError(reason) : t('本机操作失败'))
  }
}
