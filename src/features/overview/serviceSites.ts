import type { ServiceSites } from '@/types/globalConfig'
import { t } from '@/lib/i18n'

/** 首页与竞技场保留同一份图标来源，仅翻译名称没有被修改的内置项。 */
export function serviceItems(list?: ServiceSites) {
  const labels = new Map([
    ['bilibili', t('哔哩哔哩大陆', 'Bilibili Mainland')],
    ['bilibiliHmt', t('哔哩哔哩港澳台', 'Bilibili HK/MO/TW')],
    ['google', t('Google 搜索', 'Google Search')],
  ])
  return (list?.sites ?? []).map(({ id, name, url }) => {
    const original = list?.defaults.find(site => site.id === id)
    return { id, url, name: original?.name === name ? labels.get(id) ?? name : name }
  })
}
