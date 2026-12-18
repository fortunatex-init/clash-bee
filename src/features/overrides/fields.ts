import { t } from '@/lib/i18n'
import { Cable, Network, Route, Ruler, Globe2, Server } from '@lucide/vue'
import type { FieldId, SettingValue } from '@/types/subscription'

/** 界面快捷选项。云端提供的其他值仍按原值展示。 */
export const fields = {
  mode: { name: '代理模式', yaml: 'mode', icon: Route, options: ['规则', '全局', '直连'] },
  port: { name: '混合端口', yaml: 'mixed-port', icon: Cable, options: [7890, 7891, 8888] },
  tun: { name: 'TUN 模式', yaml: 'tun.enable', icon: Network, options: [true, false] },
  mtu: { name: 'MTU', yaml: 'tun.mtu', icon: Ruler, options: [1280, 1380, 1400, 1500] },
  ipv6: { name: 'IPv6', yaml: 'ipv6', icon: Globe2, options: [true, false] },
  stack: {
    name: '协议栈',
    yaml: 'tun.stack',
    icon: Server,
    options: ['Mixed', 'System', 'gVisor', 'Mips'],
  },
} satisfies Record<FieldId, { name: string; yaml: string; icon: typeof Route; options: SettingValue[] }>

/** 仅翻译已知的展示值，模式和开关始终使用原始数据保存。 */
export function displayValue(value: SettingValue | null) {
  if (value === null) return t('未指定')
  if (typeof value === 'boolean') return t(value ? '开启' : '关闭')
  if (value === '全局' || value === '规则' || value === '直连') return t(value)
  return String(value)
}
