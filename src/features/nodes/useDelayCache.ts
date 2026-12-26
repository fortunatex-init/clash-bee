import { onScopeDispose, shallowReactive, shallowRef } from 'vue'
import type { client as send } from '@/services/client'
import type { t as translate } from '@/lib/i18n'
import type { RuntimeNodes } from '@/types/subscription'

const minute = 60_000
const fade = 30 * minute
const lifetime = 120 * minute
/** 时间为测试结束时的 Unix 毫秒。null 表示失败，缺少整条记录才是未测。 */
type Sample = [tested: number, delay: number | null]
interface Cache {
  scopes: Record<string, Record<string, string>>
  samples: Record<string, Sample>
}

/** 复用已有的集合成员及版本，不为读取缓存额外请求控制器。 */
function sources(runtime?: RuntimeNodes): [string, string | undefined, string[]][] {
  const members = new Map<string, string[]>()
  for (const p of runtime?.providers ?? []) members.set(p.name, [])
  for (const node of runtime?.nodes ?? []) {
    if (node.provider) members.get(node.provider)?.push(node.name)
  }
  for (const [name, others] of Object.entries(runtime?.additional ?? {})) {
    for (const provider of others) members.get(provider)?.push(name)
  }
  return (runtime?.providers ?? []).map(p => [p.name, p.updatedAt, members.get(p.name)!])
}

/** 绝对时间使用本机时区，显示到秒，跨天也能核对实际测速时间。 */
function stamp(tested: number) {
  const date = new Date(tested)
  const pad = (n: number) => String(n).padStart(2, '0')
  return [date.getFullYear(), pad(date.getMonth() + 1), pad(date.getDate())].join('-') + ' ' +
    [date.getHours(), date.getMinutes(), date.getSeconds()].map(pad).join(':')
}

/** 主窗口和托盘共享一份短期手测记录。只有可确认来源、地址和超时时间的结果才跨组复用。 */
export function useDelayCache(client: typeof send, t: typeof translate) {
  const samples = shallowReactive(new Map<string, Sample>())
  const now = shallowRef(Date.now())
  const scopes = shallowRef<Cache['scopes']>({})
  let version = 0
  let timer: number | undefined
  let loading = Promise.resolve()

  /** 在淡化或失效的边界唤醒，休眠恢复时按真实时间校正，不对节点重新测速。 */
  function refresh() {
    window.clearTimeout(timer)
    now.value = Date.now()
    let next = minute
    for (const [key, [tested]] of samples) {
      const age = now.value - tested
      if (age < 0 || age >= lifetime) samples.delete(key)
      else next = Math.min(next, (age < fade ? fade : lifetime) - age)
    }
    if (samples.size) timer = window.setTimeout(refresh, next)
  }

  /** 变更订阅或成员时先移除旧引用，晚到的读取不能覆盖新订阅的结果。 */
  function reset() {
    version++
    samples.clear()
    scopes.value = {}
    window.clearTimeout(timer)
  }
  document.addEventListener('visibilitychange', refresh)
  onScopeDispose(() => {
    reset()
    document.removeEventListener('visibilitychange', refresh)
  })

  /** 合并同一轮订阅和运行状态变更。读取失败时仍能在本组使用手测结果。 */
  function load(id: string | undefined, groups: Record<string, readonly string[]>, runtime?: RuntimeNodes) {
    reset()
    const current = version
    loading = Promise.resolve().then(async () => {
      if (!id || current !== version || !Object.keys(groups).length) return
      const result = await client<Cache>({ action: 'delayCache', id, groups, providers: sources(runtime) })
      if (current !== version || !result?.scopes) return
      scopes.value = result.scopes
      for (const [key, sample] of Object.entries(result.samples)) samples.set(key, sample)
      refresh()
    }).catch(() => { /* 缓存不可用不影响实际测速。 */ })
  }

  /** 仅返回原生端根据有效配置生成的标识，任意节点名都不能命中对象原型。 */
  function scope(group: string, name: string) {
    const key = scopes.value[group]?.[name]
    return typeof key === 'string' ? key : null
  }

  /** 无法确认来源时只在当前组的本次会话显示，避免同名节点串用。 */
  function key(group: string, name: string) {
    return scope(group, name) ?? JSON.stringify([group, name])
  }

  /** 同批数据共享原生记录时间，手动重测会覆盖旧值，不延长其他记录的有效期。 */
  function save(group: string, names: string[], tested: number, values: (number | null)[]) {
    names.forEach((name, i) => samples.set(key(group, name), [tested, values[i]]))
    refresh()
  }

  /** 排序和失败筛选直接读取同一份有效样本，不把无时间和目标信息的内核快照当作手测。 */
  function delay(group: string, name: string) {
    return samples.get(key(group, name))?.[1]
  }

  /** 提示与淡化状态同时供节点卡片和托盘使用，失败记录同样有明确的时间。 */
  function details(group: string, name: string) {
    const sample = samples.get(key(group, name))
    if (!sample) return
    const [tested, value] = sample
    const age = now.value - tested
    const minutes = Math.floor(age / minute)
    const ago = minutes < 1 ? t('刚刚', 'Just now')
      : t(minutes + ' 分钟前', minutes === 1 ? '1 minute ago' : minutes + ' minutes ago')
    const result = value === null ? t('失败') : value + ' ms'
    const time = stamp(tested)
    const title = t(`延迟：${result}\n测速时间：${time}\n距上次测速：${ago}`, `Latency: ${result}\nTested: ${time}\nLast test: ${ago}`)
    return { tested, stale: age >= fade, title }
  }
  return { load, ready: () => loading, scope, delay, details, save, refresh }
}
