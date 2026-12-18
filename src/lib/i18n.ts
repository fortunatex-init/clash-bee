import { computed, onScopeDispose, ref, watchEffect } from 'vue'
import { preferenceDefaults, type Language } from '@/types/globalConfig'
import { english } from './messages'

export type { Language } from '@/types/globalConfig'

/** 磁盘中记录用户的选择。自动模式不把本次探测出的语言写回设置。 */
export const language = ref<Language>(preferenceDefaults.language)

/** 设备可能报告地区或脚本，例如 zh-Hant-TW。其他未支持的语言使用英文。 */
export function resolveLanguage(device: string) {
  return /^zh(?:[-_]|$)/i.test(device) ? 'zh' : 'en'
}

const device = ref(resolveLanguage(navigator.language))
export const locale = computed(() => (language.value === 'auto' ? device.value : language.value))

/** 保持界面、浏览器辅助功能和语言切换同步。显式语言不受设备变更影响。 */
export function useDeviceLanguage() {
  const update = () => {
    device.value = resolveLanguage(navigator.language)
  }
  update()
  window.addEventListener('languagechange', update)
  onScopeDispose(() => window.removeEventListener('languagechange', update))
  watchEffect(() => {
    document.documentElement.lang = locale.value === 'zh' ? 'zh-Hans' : 'en'
  })
}

/** 仅传入应用文案。订阅中的原始名称、规则、协议及存储键不参与翻译。 */
export function t(zh: string, en?: string): string {
  if (locale.value === 'zh') return zh
  return en ?? (Object.hasOwn(english, zh) ? english[zh] : zh)
}

/** 数量仅用于页面显示。英文单复数由原始数字决定。 */
export function count(n: number, unit: '节点' | '代理组' | '规则' | '订阅' | '项' | '组' | '连接') {
  const chinese = {
    节点: '个节点',
    代理组: '个代理组',
    规则: '条规则',
    订阅: '个订阅',
    连接: '个连接',
    项: '项',
    组: '组',
  }
  const nouns = {
    节点: 'node',
    代理组: 'group',
    规则: 'rule',
    订阅: 'subscription',
    连接: 'connection',
    项: 'item',
    组: 'group',
  }
  return n + ' ' + t(chinese[unit], nouns[unit] + (n === 1 ? '' : 's'))
}

/** 原生层的错误可能带有动态行列号或 HTTP 状态码。保留定位信息，不拼接订阅地址。 */
export function clientError(message: string) {
  if (locale.value === 'zh') return message
  const port = /^端口 (\d+) 已被占用，请在设置中更换端口$/.exec(message)
  if (port) return `Port ${port[1]} is in use. Choose another port in Settings.`
  const position = /^无法解析配置，请检查第 (\d+) 行第 (\d+) 列附近的 YAML 内容$/.exec(message)
  if (position) return `Invalid YAML near line ${position[1]}, column ${position[2]}.`
  return t(message).replace(/^订阅服务返回 HTTP (\d+)$/, 'The subscription server returned HTTP $1.')
}
