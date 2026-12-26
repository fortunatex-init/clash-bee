import type { ProxyGroup } from '@/types/subscription'
import { describeNode } from './regions'

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

/** 读取首个完整 Emoji，保留变体选择符、肤色和组合序列，不误拆普通编号。 */
function leadingEmoji(text: string) {
  const first = graphemes.segment(text).containing(0)?.segment
  return first && /[\p{Extended_Pictographic}\p{Regional_Indicator}\u20e3]/u.test(first) ? first : ''
}

/** 仅使用订阅内嵌的图片。远程地址直接回退到本地标识，首次展示也不发出请求。 */
function imageSource(icon: string) {
  if (/^data:image\/[\w.+-]+[;,]/i.test(icon)) {
    // 未编码的 SVG 颜色值包含 #，需要避免被浏览器当成地址片段。
    return icon.replaceAll('#', '%23')
  }
  return undefined
}

/** 原始组名仍用于筛选、引用、选择与保存。仅在可分离出标题时去掉显示用的前缀。 */
export function describeGroup(group: ProxyGroup) {
  const name = group.name.trim()
  const prefix = leadingEmoji(name)
  const label = name.slice(prefix.length).trim()
  const icon = group.icon?.trim() ?? ''
  const emoji = icon && leadingEmoji(icon) === icon ? icon : label ? prefix : ''
  const flag = emoji && describeNode(emoji).src
  return {
    type: group.type,
    label: label || name,
    image: imageSource(icon),
    emoji,
    flag,
  }
}

export type GroupDisplay = ReturnType<typeof describeGroup>
