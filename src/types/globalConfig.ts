import type { PageName } from '@/app/router'

/** auto 跟随设备语言，设置文件只记录用户选择。 */
export type Language = 'auto' | 'zh' | 'en'

/** 服务检测条目的 ID 在改名、编辑地址和排序时保持不变。 */
export interface ServiceSite {
  id: string
  name: string
  url: string
}
/** 内置列表由原生端提供，恢复默认时不依赖前端另存的地址。 */
export interface ServiceSites {
  sites: ServiceSite[]
  defaults: ServiceSite[]
}

/** 所有分页列表共用默认条数。允许切换条数的页面共用以下选项。 */
export const pageSizes = [10, 20, 50, 100] as const
export type PageSize = (typeof pageSizes)[number]
export const defaultPageSize = pageSizes[0]
export type LogPageSize = PageSize

/** 固定启动页和最近访问页共用目标，仅记忆模式会跟随主导航更新。 */
export interface StartupPage {
  page: PageName
  remember: boolean
}

/** 启动前及旧版快照缺少字段时的前端回退值。电源偏好不代表内核正在运行。 */
export const preferenceDefaults = {
  dark: false,
  sidebarCollapsed: false,
  connectionEnabled: false,
  /** 仅在桌面端启动时尝试恢复上次退出时仍在运行的连接，旧配置默认开启。 */
  restoreConnectionOnStartup: true,
  startupPage: { page: 'overview', remember: false } as StartupPage,
  systemProxy: false,
  /** 仅手动切换节点成功后断开切换前的全部内核连接。 */
  disconnectOnSwitch: false,
  language: 'auto' as Language,
  trafficRetentionDays: 30,
  nodeQualityRetentionDays: 30,
  connectionRetentionDays: 7,
  logRetentionDays: 30,
  coreLogPageSize: defaultPageSize as LogPageSize,
  clientLogPageSize: defaultPageSize as LogPageSize,
}

/** 由默认值推导键和值，普通布尔开关沿用原有 preference 命令。 */
export type GlobalPreferences = typeof preferenceDefaults
export type BooleanPreference = {
  [K in keyof GlobalPreferences]: GlobalPreferences[K] extends boolean ? K : never
}[keyof GlobalPreferences]

/** 保留天数输入框与提交校验共用原有范围，最终以原生端校验为准。 */
export const retentionRange = { min: 1, max: 365 } as const
export type RetentionKey = 'trafficRetentionDays' | 'connectionRetentionDays' | 'logRetentionDays' | 'nodeQualityRetentionDays'

/** 前端校验与原生端一致，旧设置缺项单独回退。 */
export function validDays(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isInteger(value) &&
    value >= retentionRange.min &&
    value <= retentionRange.max
  )
}

/** 客户端版本、自动检查开关和发布渠道均从本机读取。 */
export interface UpdateSettings {
  channel: 'stable' | 'preview'
  current: string
  /** 由程序目录的便携标记决定，不能由设置界面切换。 */
  portable: boolean
  automatic: boolean
  platform: string
  arch: string
}

/** 按设置弹窗的显示顺序列出动作，只有用户已保存的组合才注册为全局快捷键。 */
export const desktopActions = ['window', 'panel', 'power', 'system', 'tun', 'nodes'] as const
export type DesktopAction = (typeof desktopActions)[number]

/** 自定义图标仅保存本机缩放后的 PNG，不传递原始图片路径。 */
export type TrayIcon =
  | { style: 'original' | 'purple' | 'gray' | 'black' | 'white' }
  | { style: 'custom'; png: string }
export type TrayIcons = Record<'running' | 'stopped', TrayIcon>

/** 桌面设置展示系统实际状态，磁盘偏好不能代替注册结果。 */
export interface DesktopView {
  tray: boolean
  trayIcons: TrayIcons
  closeToTray: boolean
  /** 系统无法查询时置空，避免用磁盘中的旧偏好误导用户。 */
  autostart: boolean | null
  /** 仅影响系统登录启动，手动打开仍显示主窗口。 */
  silentAutostart: boolean
  shortcutsAvailable: boolean
  x11Only: boolean
  shortcuts: Partial<Record<DesktopAction, string>>
  conflicts: DesktopAction[]
}

/** 每次只变更一个桌面开关或一组快捷键。 */
export type DesktopChange =
  | { kind: 'trayIcons'; icons: TrayIcons }
  | { kind: 'closeToTray' | 'autostart' | 'silentAutostart'; enabled: boolean }
  | { kind: 'shortcut'; action: DesktopAction; accelerator: string }
