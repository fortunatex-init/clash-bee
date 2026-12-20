import { t } from '@/lib/i18n'
import { computed, onScopeDispose, reactive, ref, watch } from 'vue'
import { defineStore } from 'pinia'
import { client } from '@/services/client'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { ProxyGroup } from '@/types/subscription'
import { testTargets } from './catalog'
import { globalSelectionKey } from './regions'

/** 批量测速只停止尚未提交的批次，当前批次由内核正常完成。 */
interface Progress {
  group: string
  done: number
  total: number
  canStop: boolean
  stopping: boolean
}

/** 组内按批测试，合并重复引用。不同组的检测地址或集合可能不同，结果按组分开。 */
export const useDelay = defineStore('nodeDelay', () => {
  const store = useSubscriptionStore()
  const { notify } = useNotice()
  const globalMode = computed(() => store.mode === '全局')
  const directMode = computed(() => store.mode === '直连')

  /** 规则模式跟随订阅分组，全局模式直接列出原始节点，直连模式不需要选点。 */
  const groups = computed<readonly ProxyGroup[]>(() => {
    if (directMode.value) return []
    if (!globalMode.value && store.groups.length) return store.groups
    return [
      {
        name: globalMode.value ? globalSelectionKey : '全部节点',
        type: 'select',
        proxies: store.nodes.map((node) => node.name),
        use: [],
      },
    ]
  })

  /** GLOBAL 可能未公开 provider 成员，仍展示这些节点并允许独立测速。 */
  function restricted(name: string) {
    return (globalMode.value || !store.groups.length) && !!store.runtime && !store.globalChoices?.has(name)
  }
  const delays = reactive(new Map<string, Map<string, number | null>>())
  const pending = reactive(new Map<string, string>())
  const progress = ref<Progress>()
  const targets = computed(() => testTargets(groups.value, store.nodeMap))
  let generation = 0

  /** 退订或移除的成员不再标记为已选。全局模式仍可显示内核实际使用的内置出口。 */
  function chosen(group: ProxyGroup) {
    const selected = store.selected(group.name)
    if (globalMode.value && store.runtime) return selected
    return selected && group.proxies.includes(selected) ? selected : null
  }

  /** 当前组的手测记录优先。无手测时可显示内核汇报的最近一次真实探测。 */
  function delay(group: string, name: string) {
    const measured = delays.get(group)?.get(name)
    if (measured !== undefined) return measured
    const node = store.nodeMap.get(name)
    if (node?.alive === false) return null
    return node?.delay && node.delay > 0 ? node.delay : undefined
  }

  /** 切换订阅、更新集合或销毁仓库时停止发起新批次，丢弃旧进程稍后返回的结果。 */
  function clear() {
    generation++
    delays.clear()
    pending.clear()
    progress.value = undefined
  }

  // revision 会随延迟、可用性和自动选点变化，不能把本次测速产生的变化当作集合更新。
  const membership = computed(() =>
    JSON.stringify([
      store.runningNodes?.providers,
      store.runningNodes?.nodes?.map((n) => [n.name, n.provider, n.protocol]),
    ]),
  )
  watch(
    [
      () => store.profile,
      () => store.runtime?.instance,
      () => store.mode,
      membership,
      () => store.delaySettings.url,
      () => store.delaySettings.timeout,
      () => store.delaySettings.batchSize,
    ],
    clear,
    { flush: 'sync' },
  )
  onScopeDispose(clear)

  /** 用户取消后不再提交新请求，已经完成的数据可以继续用于本组排序。 */
  function stop() {
    if (progress.value?.canStop) progress.value.stopping = true
  }

  /** 全局视图保留虚拟标识，跟随显式 GLOBAL 测速配置，仍允许测试未列入 GLOBAL 的动态节点。 */
  async function measure(names: string[], group: string, all = false) {
    if (!names.length || progress.value || (all && pending.size) || names.some((n) => pending.has(n)))
      return
    if (!store.profile) return
    const id = store.profile.id
    const run = generation
    const size = store.delaySettings.batchSize ?? 16
    const batchSize = Number.isSafeInteger(size) && size > 0 ? size : 16
    const realGroup =
      group === globalSelectionKey || store.profile.groups.some((g) => g.name === group)
        ? group
        : undefined
    const job = all
      ? reactive<Progress>({ group, done: 0, total: names.length, canStop: false, stopping: false })
      : undefined
    if (job) progress.value = job
    try {
      for (let i = 0; i < names.length; i += batchSize) {
        if (generation !== run || job?.stopping) break
        const batch = names.slice(i, i + batchSize)
        if (job) job.canStop = i + batch.length < names.length
        batch.forEach((name) => pending.set(name, group))
        const result = await client<(number | null)[]>({
          action: 'delay',
          id,
          names: batch,
          group: realGroup,
        })
        if (generation !== run) return
        if (!delays.has(group)) delays.set(group, new Map())
        const current = delays.get(group)!
        batch.forEach((name, index) => {
          const value = result[index]
          current.set(name, typeof value === 'number' && value > 0 ? value : null)
          pending.delete(name)
        })
        if (job) job.done += batch.length
      }
      if (job && generation === run) {
        const available = names.slice(0, job.done).filter((n) => delay(group, n) != null).length
        notify(
          job.stopping
            ? t(
                `已停止测速，完成 ${job.done} / ${job.total}`,
                `Test stopped. ${job.done} of ${job.total} finished.`,
              )
            : t(
                `测速完成，${available} / ${names.length} 个节点可用`,
                `Test complete. ${available} of ${names.length} available.`,
              ),
        )
      }
    } catch (e) {
      if (generation !== run) return
      notify(e instanceof Error ? e.message : t('测速失败'))
      return false
    } finally {
      if (generation === run) {
        names.forEach((name) => pending.delete(name))
        if (job) progress.value = undefined
      }
    }
    return true
  }

  return {
    groups, globalMode, directMode, chosen, restricted, targets, delay, pending, progress, measure, stop,
  }
})
