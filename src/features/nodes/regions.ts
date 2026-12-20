import { computed } from 'vue'
import { locale } from '@/lib/i18n'

/** 全局出口和排序使用独立键，避免与云端名为“全部节点”的分组重名。 */
export const globalSelectionKey = '\u0000global'

/** 只引用随应用一起打包的 SVG，避免通过图标请求把节点信息发到第三方。 */
const flags = import.meta.glob<string>('/node_modules/flag-icons/flags/1x1/*.svg', {
  eager: true,
  import: 'default',
  query: '?url&no-inline',
})
const icons = new Map(
  Object.entries(flags).map(([path, url]) => [path.split('/').pop()!.slice(0, -4), url]),
)
const regionNames = computed(() => new Intl.DisplayNames([locale.value], { type: 'region' }))

/** 仅解码名称自带的旗帜。流量单位 GB 和线路编号都不能作为地区依据。 */
export function describeNode(name: string) {
  const match = name.match(/[\u{1F1E6}-\u{1F1FF}]{2}/u)?.[0]
  const code =
    match && [...match].map((c) => String.fromCharCode(c.codePointAt(0)! - 0x1f1e6 + 97)).join('')
  const src = code ? icons.get(code) : undefined
  const region = src && code ? regionNames.value.of(code.toUpperCase()) : undefined
  // 仅在本地资源存在时替换名称中的旗帜。原始名称仍用于搜索和保存组内选择。
  const label = match && src ? name.replace(match, '').trim() || region || name : name
  return { src, region, label, code }
}
