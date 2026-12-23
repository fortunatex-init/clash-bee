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

type RegionHint = {
  code: string
  names: readonly string[]
  codes?: readonly string[]
}

/**
 * 国家全称和常见城市。短词如「美」「港」不收录，避免误伤普通节点名。
 * 更长的名称在匹配时优先，因此「印度尼西亚」不会被「印度」抢走。
 */
const regions: readonly RegionHint[] = [
  {
    code: 'hk',
    names: ['香港', 'hong kong', 'hongkong'],
    codes: ['hk', 'hkg'],
  },
  {
    code: 'mo',
    names: ['澳门', '澳門', 'macau', 'macao'],
    codes: ['mo', 'mac'],
  },
  {
    code: 'tw',
    names: ['台湾', '台灣', '臺灣', '台北', '臺北', '新北', 'taiwan', 'taipei'],
    codes: ['tw', 'twn'],
  },
  {
    code: 'jp',
    names: ['日本', '东京', '東京', '大阪', '名古屋', 'japan', 'tokyo', 'osaka'],
    codes: ['jp', 'jpn'],
  },
  {
    code: 'kr',
    names: ['韩国', '韓國', '首尔', '首爾', 'korea', 'seoul'],
    codes: ['kr', 'kor'],
  },
  {
    code: 'sg',
    names: ['新加坡', '狮城', '獅城', 'singapore'],
    codes: ['sg', 'sgp'],
  },
  {
    code: 'cn',
    names: ['中国', '中國', '上海', '北京', '深圳', '广州', '廣州', 'china', 'shanghai', 'beijing'],
    codes: ['cn', 'chn'],
  },
  {
    code: 'us',
    names: [
      '美国',
      '美國',
      '洛杉矶',
      '洛杉磯',
      '圣何塞',
      '聖何塞',
      '硅谷',
      '矽谷',
      '西雅图',
      '西雅圖',
      '芝加哥',
      '达拉斯',
      '達拉斯',
      '纽约',
      '紐約',
      'united states',
      'america',
      'los angeles',
      'san jose',
      'silicon valley',
      'seattle',
      'chicago',
      'dallas',
      'new york',
    ],
    codes: ['us', 'usa'],
  },
  {
    code: 'gb',
    names: ['英国', '英國', '伦敦', '倫敦', 'united kingdom', 'britain', 'london'],
    codes: ['gb', 'uk', 'gbr'],
  },
  {
    code: 'de',
    names: ['德国', '德國', '法兰克福', '法蘭克福', 'germany', 'frankfurt'],
    codes: ['de', 'deu'],
  },
  {
    code: 'fr',
    names: ['法国', '法國', '巴黎', 'france', 'paris'],
    codes: ['fr', 'fra'],
  },
  {
    code: 'nl',
    names: ['荷兰', '荷蘭', '阿姆斯特丹', 'netherlands', 'amsterdam'],
    codes: ['nl', 'nld'],
  },
  {
    code: 'ie',
    names: ['爱尔兰', '愛爾蘭', '都柏林', 'ireland', 'dublin'],
    codes: ['ie', 'irl'],
  },
  {
    code: 'ch',
    names: ['瑞士', '苏黎世', '蘇黎世', 'switzerland', 'zurich'],
    codes: ['ch', 'che'],
  },
  {
    code: 'it',
    names: ['意大利', '義大利', '米兰', '米蘭', 'italy', 'milan'],
    codes: ['ita'],
  },
  {
    code: 'es',
    names: ['西班牙', '马德里', '馬德里', 'spain', 'madrid'],
    codes: ['es', 'esp'],
  },
  {
    code: 'pt',
    names: ['葡萄牙', '里斯本', 'portugal', 'lisbon'],
    codes: ['pt', 'prt'],
  },
  {
    code: 'be',
    names: ['比利时', '比利時', 'belgium'],
    codes: ['bel'],
  },
  {
    code: 'at',
    names: ['奥地利', '奧地利', '维也纳', '維也納', 'austria', 'vienna'],
    codes: ['aut'],
  },
  {
    code: 'se',
    names: ['瑞典', '斯德哥尔摩', 'sweden', 'stockholm'],
    codes: ['se', 'swe'],
  },
  {
    code: 'no',
    names: ['挪威', 'norway'],
    codes: ['nor'],
  },
  {
    code: 'dk',
    names: ['丹麦', '丹麥', 'denmark'],
    codes: ['dk', 'dnk'],
  },
  {
    code: 'fi',
    names: ['芬兰', '芬蘭', 'finland'],
    codes: ['fi', 'fin'],
  },
  {
    code: 'pl',
    names: ['波兰', '波蘭', 'poland'],
    codes: ['pl', 'pol'],
  },
  {
    code: 'cz',
    names: ['捷克', 'czech'],
    codes: ['cz', 'cze'],
  },
  {
    code: 'hu',
    names: ['匈牙利', 'hungary'],
    codes: ['hu', 'hun'],
  },
  {
    code: 'ro',
    names: ['罗马尼亚', '羅馬尼亞', 'romania'],
    codes: ['ro', 'rou'],
  },
  {
    code: 'ua',
    names: ['乌克兰', '烏克蘭', 'ukraine'],
    codes: ['ua', 'ukr'],
  },
  {
    code: 'ru',
    names: ['俄罗斯', '俄羅斯', '莫斯科', 'russia', 'moscow'],
    codes: ['ru', 'rus'],
  },
  {
    code: 'tr',
    names: ['土耳其', 'turkey', 'istanbul'],
    codes: ['tr', 'tur'],
  },
  {
    code: 'ca',
    names: ['加拿大', '多伦多', '多倫多', '温哥华', '溫哥華', 'canada', 'toronto', 'vancouver'],
    codes: ['ca', 'can'],
  },
  {
    code: 'au',
    names: ['澳大利亚', '澳洲', '悉尼', 'australia', 'sydney'],
    codes: ['au', 'aus'],
  },
  {
    code: 'nz',
    names: ['新西兰', '紐西蘭', 'new zealand'],
    codes: ['nz', 'nzl'],
  },
  {
    code: 'id',
    names: ['印度尼西亚', '印度尼西亞', '印尼', '雅加达', 'indonesia', 'jakarta'],
    codes: ['idn'],
  },
  {
    code: 'in',
    names: ['印度', '孟买', '孟買', 'india', 'mumbai'],
    codes: ['ind'],
  },
  {
    code: 'my',
    names: ['马来西亚', '馬來西亞', '马来', '馬來', '吉隆坡', 'malaysia', 'kuala lumpur'],
    codes: ['my', 'mys'],
  },
  {
    code: 'th',
    names: ['泰国', '泰國', '曼谷', 'thailand', 'bangkok'],
    codes: ['th', 'tha'],
  },
  {
    code: 'vn',
    names: ['越南', 'vietnam'],
    codes: ['vn', 'vnm'],
  },
  {
    code: 'ph',
    names: ['菲律宾', '菲律賓', 'philippines', 'manila'],
    codes: ['ph', 'phl'],
  },
  {
    code: 'br',
    names: ['巴西', 'brazil'],
    codes: ['br', 'bra'],
  },
  {
    code: 'ar',
    names: ['阿根廷', 'argentina'],
    codes: ['ar', 'arg'],
  },
  {
    code: 'mx',
    names: ['墨西哥', 'mexico'],
    codes: ['mx', 'mex'],
  },
  {
    code: 'ae',
    names: ['阿联酋', '阿聯酋', '迪拜', 'united arab emirates', 'dubai'],
    codes: ['ae', 'are'],
  },
  {
    code: 'il',
    names: ['以色列', 'israel'],
    codes: ['il', 'isr'],
  },
  {
    code: 'za',
    names: ['南非', 'south africa'],
    codes: ['za', 'zaf'],
  },
  {
    code: 'gr',
    names: ['希腊', '希臘', 'greece'],
    codes: ['gr', 'grc'],
  },
  {
    code: 'bg',
    names: ['保加利亚', '保加利亞', 'bulgaria'],
    codes: ['bg', 'bgr'],
  },
  {
    code: 'hr',
    names: ['克罗地亚', '克羅地亞', 'croatia'],
    codes: ['hr', 'hrv'],
  },
  {
    code: 'rs',
    names: ['塞尔维亚', '塞爾維亞', 'serbia'],
    codes: ['rs', 'srb'],
  },
  {
    code: 'ee',
    names: ['爱沙尼亚', '愛沙尼亞', 'estonia'],
    codes: ['ee', 'est'],
  },
  {
    code: 'lv',
    names: ['拉脱维亚', '拉脫維亞', 'latvia'],
    codes: ['lv', 'lva'],
  },
  {
    code: 'lt',
    names: ['立陶宛', 'lithuania'],
    codes: ['lt', 'ltu'],
  },
  {
    code: 'lu',
    names: ['卢森堡', '盧森堡', 'luxembourg'],
    codes: ['lu', 'lux'],
  },
  {
    code: 'cy',
    names: ['塞浦路斯', 'cyprus'],
    codes: ['cy', 'cyp'],
  },
  {
    code: 'al',
    names: ['阿尔巴尼亚', '阿爾巴尼亞', 'albania'],
    codes: ['al', 'alb'],
  },
  {
    code: 'ba',
    names: ['波斯尼亚和黑塞哥维那', '波斯尼亞和黑塞哥維那', 'bosnia'],
    codes: ['ba', 'bih'],
  },
  {
    code: 'ge',
    names: ['格鲁吉亚', '格魯吉亞', 'georgia'],
    codes: ['ge', 'geo'],
  },
  {
    code: 'ec',
    names: ['厄瓜多尔', '厄瓜多爾', 'ecuador'],
    codes: ['ec', 'ecu'],
  },
  {
    code: 'is',
    names: ['冰岛', '冰島', 'iceland'],
    codes: ['isl'],
  },
  {
    code: 'sk',
    names: ['斯洛伐克', 'slovakia'],
    codes: ['sk', 'svk'],
  },
  {
    code: 'si',
    names: ['斯洛文尼亚', '斯洛維尼亞', 'slovenia'],
    codes: ['si', 'svn'],
  },
  {
    code: 'cl',
    names: ['智利', 'chile'],
    codes: ['cl', 'chl'],
  },
  {
    code: 'co',
    names: ['哥伦比亚', '哥倫比亞', 'colombia'],
    codes: ['co', 'col'],
  },
  {
    code: 'pe',
    names: ['秘鲁', '秘魯', 'peru'],
    codes: ['pe', 'per'],
  },
]

type Matcher = { code: string; key: string; latin: boolean; token: boolean }

const matchers: Matcher[] = regions.flatMap((region) => [
  ...region.names.map((key) => ({
    code: region.code,
    key: key.toLowerCase(),
    latin: /^[\x00-\x7f]+$/.test(key),
    token: false,
  })),
  ...(region.codes ?? []).map((key) => ({
    code: region.code,
    key,
    latin: true,
    token: true,
  })),
])

function latinIndex(name: string, key: string) {
  const escaped = key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  return name.search(new RegExp(`(?<![a-z])${escaped}(?![a-z])`))
}

/** 8.08 GB 是流量单位。数字后面的 GB 不作为英国代码。 */
function followsNumber(name: string, index: number) {
  let i = index - 1
  while (i >= 0 && /\s/.test(name[i]!)) i--
  return i >= 0 && /\d/.test(name[i]!)
}

/** 名称没有旗帜时，按最左侧的国家名、城市名或独立代码猜测地区。 */
function guessRegion(name: string) {
  const lower = name.toLowerCase()
  let bestIndex = Infinity
  let bestLength = 0
  let bestCode: string | undefined
  for (const matcher of matchers) {
    const index = matcher.latin ? latinIndex(lower, matcher.key) : lower.indexOf(matcher.key)
    if (index < 0) continue
    if (matcher.token && matcher.key === 'gb' && followsNumber(name, index)) continue
    if (index < bestIndex || (index === bestIndex && matcher.key.length > bestLength)) {
      bestIndex = index
      bestLength = matcher.key.length
      bestCode = matcher.code
    }
  }
  return bestCode
}

function flagCode(name: string) {
  const match = name.match(/[\u{1F1E6}-\u{1F1FF}]{2}/u)?.[0]
  if (!match) return
  return [...match].map((c) => String.fromCharCode(c.codePointAt(0)! - 0x1f1e6 + 97)).join('')
}

/**
 * 先解码名称自带的旗帜。没有旗帜时再按国家名、城市名和独立代码猜测。
 * 流量单位 GB 和线路编号都不能作为地区依据。猜测结果只影响图标和搜索，不改原始名称。
 */
export function describeNode(name: string) {
  const flagged = flagCode(name)
  const flaggedSrc = flagged ? icons.get(flagged) : undefined
  // 旗帜优先。本地有对应 SVG 时，显示名去掉旗帜字符。
  if (flagged && flaggedSrc) {
    const region = regionNames.value.of(flagged.toUpperCase())
    const match = name.match(/[\u{1F1E6}-\u{1F1FF}]{2}/u)?.[0]
    const label = match ? name.replace(match, '').trim() || region || name : name
    return { src: flaggedSrc, region, label, code: flagged }
  }
  const guessed = flagged ? undefined : guessRegion(name)
  const src = guessed ? icons.get(guessed) : undefined
  const region = src && guessed ? regionNames.value.of(guessed.toUpperCase()) : undefined
  // 按名称猜中时保留完整显示名，避免「德国 28」被削成「28」。
  return { src, region, label: name, code: src ? guessed : flagged }
}
