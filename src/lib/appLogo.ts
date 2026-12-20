import { t } from '@/lib/i18n'
import catalog from './appBrands.json'

/** 采集端和界面使用同一份应用表，助手只参与归属判断，不提供主程序图标。 */
interface Brand {
  name: string
  en?: string
  aliases?: string[]
  helpers?: string[]
  /** 共享进程只有在没有明确宿主时才使用这些通用版本名。 */
  fallback?: string[]
}

const brands = new Map<string, Brand>(Object.entries(catalog))
const aliases = new Map<string, string>()
for (const [id, brand] of brands) {
  if (brand.fallback) continue
  for (const key of [id, brand.name, ...(brand.aliases ?? []), ...(brand.helpers ?? [])]) {
    aliases.set(key.toLowerCase(), id)
  }
}

/** 未匹配本机图标时仅显示名称首字。 */
export function initial(name: string | null) {
  return name?.trim().match(/^./u)?.[0].toUpperCase() || '?'
}

/** 保留采集端确认的宿主。Windows 旧记录只有不透明标识时，用更新后的精确别名归组。 */
export function appInfo(process: string, productName?: string | null, appId?: string) {
  const stem = process.replace(/\.exe$/i, '')
  const key = stem.toLowerCase()
  const canIdentify = !appId || (/\.exe$/i.test(process) && /^(exe|product|install|process):/.test(appId))
  const brand = appId?.startsWith('brand:')
    ? appId.slice(6)
    : canIdentify ? aliases.get(key) ?? aliases.get(productName?.trim().toLowerCase() ?? '') : undefined
  const entry = brand && brands.get(brand)
  const name = entry ? t(entry.name, entry.en ?? entry.name) : productName?.trim() || stem
  const id = brand ? 'brand:' + brand : appId || (key ? 'process:' + key : '')
  return { id, brand, name, process }
}

/** 历史列表和流向图按同一组进程名检索，支持本地化展示名称。 */
export function processAliases(keyword: string) {
  if (!keyword) return []
  const query = keyword.toLowerCase()
  const matches = new Set<string>()
  for (const [key, id] of aliases) {
    const brand = brands.get(id)!
    if ([id, brand.name, brand.en].some((s) => s?.toLowerCase().includes(query))) {
      matches.add(key)
      matches.add(key + '.exe')
    }
  }
  for (const [id, entry] of brands) {
    if (entry.fallback && entry.name.toLowerCase().includes(query)) {
      matches.add(id)
      matches.add(id + '.exe')
    }
  }
  return [...matches]
}
