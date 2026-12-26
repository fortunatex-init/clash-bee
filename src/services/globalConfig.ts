import { reactive, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { language, t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { useNotice } from '@/composables/useNotice'
import { client } from './client'
import {
  pageSizes,
  preferenceDefaults,
  validDays,
  type RetentionKey,
  type ServiceSite,
  type ServiceSites,
  type DesktopChange,
  type DesktopView,
  type GlobalPreferences,
  type UpdateSettings,
} from '@/types/globalConfig'

type Key = keyof GlobalPreferences
/** 保留键和值的对应关系，禁止把天数传给开关或把布尔值传给语言。 */
type PreferenceChange = {
  [K in Exclude<Key, RetentionKey>]: [key: K, value: GlobalPreferences[K]]
}[Exclude<Key, RetentionKey>]
const retentionKeys: RetentionKey[] = [
  'nodeQualityRetentionDays',
  'connectionRetentionDays',
  'trafficRetentionDays',
  'logRetentionDays',
]

/** 沿用已有的单项命令、串行队列和原生端校验，不把整个界面快照写回磁盘。 */
function persist([key, value]: PreferenceChange) {
  switch (key) {
    case 'coreLogPageSize':
    case 'clientLogPageSize':
      return client({
        action: 'logPageSize',
        source: key === 'coreLogPageSize' ? 'core' : 'client',
        size: value,
      })
    case 'language':
      return client({ action: 'language', language: value })
    case 'startupPage':
      return client({ action: 'startupPage', value })
    default:
      return client({ action: 'preference', key, value })
  }
}

/** 每个 Pinia 实例只创建一次。订阅切换和运行状态同步复用原有业务流程。 */
export function createGlobalConfig(
  activeId: Readonly<Ref<string | null>>,
  activate: (id: string) => Promise<boolean>,
) {
  const { notify } = useNotice()
  const traffic = useTraffic()
  // Vue 解包同一个语言引用，使菜单、页面和翻译函数始终读取同一份偏好。
  const current: GlobalPreferences = reactive({ ...preferenceDefaults, language })
  const saved = { ...preferenceDefaults }
  const pending = new Map<Key, symbol>()

  /** 记录最后一次成功写入的值。新操作还在排队时，旧请求不能覆盖界面。 */
  function confirm<K extends Key>(key: K, value: GlobalPreferences[K]) {
    saved[key] = value
    if (!pending.has(key)) current[key] = value
  }

  /** 启动和恢复备份时只读载入已知偏好，缺失字段不触发补写。 */
  function loadSettings(settings: Partial<GlobalPreferences>) {
    const values: GlobalPreferences = {
      ...preferenceDefaults,
      ...settings,
      language:
        settings.language === 'en' || settings.language === 'zh'
          ? settings.language
          : preferenceDefaults.language,
    }
    for (const key of retentionKeys) {
      if (!validDays(values[key])) values[key] = preferenceDefaults[key]
    }
    for (const key of ['coreLogPageSize', 'clientLogPageSize'] as const) {
      if (!pageSizes.includes(values[key])) values[key] = preferenceDefaults[key]
    }
    for (const key of Object.keys(preferenceDefaults) as Key[]) confirm(key, values[key])
  }

  /** 只写入来源页面的字段，保留流量统计原有命令和刷新行为。 */
  async function saveRetention(key: RetentionKey, days: number) {
    if (!validDays(days)) {
      throw new Error(t('保留天数需在 1 到 365 之间', 'Choose between 1 and 365 days.'))
    }
    if (days === saved[key]) return true
    if (key === 'trafficRetentionDays') {
      await client({ action: 'trafficRetention', days })
    } else {
      const scope = key === 'connectionRetentionDays' ? 'connection' :
        key === 'nodeQualityRetentionDays' ? 'nodeQuality' : 'log'
      await client({ action: 'historyRetention', scope, days })
    }
    confirm(key, days)
    if (key === 'trafficRetentionDays') await traffic.poll(true)
    return true
  }

  /** 仅本次操作仍为该字段最后一次修改时，才需要回滚或展示失败提示。 */
  async function save(change: PreferenceChange) {
    const [key, value] = change
    if (key === 'language' && value === current[key]) return true

    const token = Symbol(key)
    pending.set(key, token)
    preview(key, value)
    try {
      await persist(change)
      confirm(key, value)
      return true
    } catch (error) {
      if (pending.get(key) === token) {
        preview(key, saved[key])
        if (key === 'language') notify(t('无法保存语言设置'))
        else notify(error instanceof Error ? error.message : t('无法保存全局设置'))
      }
      return false
    } finally {
      if (pending.get(key) === token) pending.delete(key)
      // 即使系统代理提交失败，也要回读内核的真实接管状态。
      if (key === 'systemProxy' && traffic.on) await traffic.poll(true)
    }
  }

  /** 只改响应式显示值，写入失败时用同一入口恢复已确认值。 */
  function preview<K extends Key>(key: K, value: GlobalPreferences[K]) {
    current[key] = value
  }

  /** 普通偏好同步读取。desktop 和 updateSettings按需回读原生视图。 */
  function get<K extends Key>(key: K): GlobalPreferences[K]
  function get(key: 'activeProfile'): string | null
  function get(key: 'desktop'): Promise<DesktopView>
  function get(key: 'updateSettings'): Promise<UpdateSettings>
  function get(key: 'serviceSites'): Promise<ServiceSites>
  function get(key: Key | 'activeProfile' | 'desktop' | 'updateSettings' | 'serviceSites') {
    switch (key) {
      case 'activeProfile':
        return activeId.value
      case 'desktop':
        return invoke<DesktopView>('desktop_preferences')
      case 'updateSettings':
        return client<UpdateSettings>({ action: 'updateSettings' })
      case 'serviceSites':
        return client<ServiceSites>({ action: 'serviceSites' })
      default:
        return current[key]
    }
  }

  /** 普通设置返回保存结果。需系统确认的设置返回原生端视图，错误交给原页面处理。 */
  function set(...change: PreferenceChange): Promise<boolean>
  function set(key: RetentionKey, days: number): Promise<boolean>
  function set(key: 'activeProfile', id: string): Promise<boolean>
  function set(key: 'desktop', change: DesktopChange): Promise<DesktopView>
  function set(key: 'serviceSites', sites: ServiceSite[]): Promise<ServiceSites>
  function set(key: 'updateSettings', change: Partial<Pick<UpdateSettings, 'automatic' | 'channel'>>): Promise<UpdateSettings>
  function set(
    ...change:
      | PreferenceChange
      | [RetentionKey, number]
      | ['activeProfile', string]
      | ['desktop', DesktopChange]
      | ['serviceSites', ServiceSite[]]
      | ['updateSettings', Partial<Pick<UpdateSettings, 'automatic' | 'channel'>>]
  ) {
    switch (change[0]) {
      case 'nodeQualityRetentionDays':
      case 'connectionRetentionDays':
      case 'trafficRetentionDays':
      case 'logRetentionDays':
        return saveRetention(change[0], change[1])
      case 'activeProfile':
        return activate(change[1])
      case 'serviceSites':
        return client<ServiceSites>({ action: 'serviceSites', sites: change[1] })
      case 'desktop':
        return invoke<DesktopView>('desktop_update', { change: change[1] })
      case 'updateSettings':
        return client<UpdateSettings>({ action: 'updateSettings', ...change[1] })
      default:
        return save(change)
    }
  }

  return { config: { get, set }, loadSettings }
}
