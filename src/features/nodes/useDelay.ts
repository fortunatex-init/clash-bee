import { t } from '@/lib/i18n'
import { computed, onScopeDispose, reactive, ref, shallowReactive, watch } from 'vue'
import { defineStore } from 'pinia'
import { client } from '@/services/client'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { ProxyGroup } from '@/types/subscription'
import { testTargets } from './catalog'
import { useDelayCache } from './useDelayCache'
import { globalSelectionKey } from './regions'

/** 批量测速只停止尚未提交的批次，当前批次由内核正常完成。 */
interface Progress {
  group: string
  done: number
  total: number
  canStop: boolean
  stopping: boolean
}

/** 每组只保留最后点击的目标，后续点击共享已经提交的写入和内核回读。 */
interface NodeChoice {
  member: string
  saving?: Promise<boolean>
}

/** 组内按批测试，合并重复引用。不同组中同来源、同目标的节点共享最近一次结果。 */
export const useDelay = defineStore('nodeDelay', () => {
  const store = useSubscriptionStore()
  const { notice, notify } = useNotice()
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
  const cache = useDelayCache(client, t)
  const pending = reactive(new Map<string, string>())
  // 测速和切换各自显示进度。用对象引用区分连续点击同一组产生的新旧请求。
  const switching = shallowReactive(new Map<string, NodeChoice>())
  const progress = ref<Progress>()
  // 一次测速批次只触发一次详情刷新，不把运行快照轮询当成新记录。
  const qualityRevision = ref(0)
  const targets = computed(() => testTargets(groups.value, store.nodeMap))
  let generation = 0

  /** 退订或移除的成员不再标记为已选。全局模式仍可显示内核实际使用的内置出口。 */
  function chosen(group: ProxyGroup) {
    const selected = store.selected(group.name)
    if (globalMode.value && store.runtime) return selected
    return selected && group.proxies.includes(selected) ? selected : null
  }

  let feedback = { choice: '', test: '' }

  /** 选点和测速几乎同时完成时合并提示，已经消失或被替换的消息不再显示。 */
  function report(kind: 'choice' | 'test', message: string) {
    const text = () => [feedback.choice, feedback.test].filter(Boolean).join(' · ')
    if (notice.value !== text()) feedback = { choice: '', test: '' }
    feedback[kind] = message
    notify(text())
  }

  /** 同组重复点击不重复写入。改选时等正在进行的切换结束，只提交最后仍有效的目标。 */
  async function choose(group: ProxyGroup, member: string) {
    if (group.type !== 'select' || store.busy || restricted(member)) return
    if (!store.profile || !group.proxies.includes(member)) return
    const previous = switching.get(group.name)
    if ((previous?.member ?? chosen(group)) === member) return
    const choice: NodeChoice = { member, saving: previous?.saving }
    switching.set(group.name, choice)
    const current = () => switching.get(group.name) === choice
    try {
      if (choice.saving) {
        const saved = await choice.saving
        if (!current() || store.busy || restricted(member)) return
        // 等待期间提供者可能移除了目标。点回原节点时也不能把前一次写入失败报成成功。
        const latest = groups.value.find(item => item.name === group.name)
        if (latest?.type !== 'select' || !latest.proxies.includes(member)) return
        if (!saved && chosen(latest) === member) return
      }
      if (chosen(group) !== member) {
        choice.saving = store.chooseNode(group.name, member)
        if (!(await choice.saving) || !current()) return
      }
      if (store.runtime && store.selected(group.name) !== member) {
        report(
          'choice',
          t(
            '内核尚未确认该选择，请查看当前选中项。',
            'The core has not confirmed this choice. Check the current selection.',
          ),
        )
        return
      }
      report('choice', globalMode.value ? t('已保存全局节点', 'Global proxy saved.') : t('已保存该组的选择'))
      return true
    } finally {
      if (current()) switching.delete(group.name)
    }
  }

  /** 切换订阅、模式或内核后，旧请求不得继续提交排队的节点或覆盖新会话的提示。 */
  function resetChoices() {
    switching.clear()
    feedback = { choice: '', test: '' }
  }
  watch([() => store.profile, () => store.runtime?.instance, () => store.mode], resetChoices, { flush: 'sync' })
  onScopeDispose(resetChoices)

  /** 切换订阅、更新集合或销毁仓库时停止发起新批次，丢弃旧进程稍后返回的结果。 */
  function clear() {
    generation++
    pending.clear()
    progress.value = undefined
  }

  // revision 会随延迟、可用性和自动选点变化，不能把本次测速产生的变化当作集合更新。
  const membership = computed(() =>
    JSON.stringify([
      store.runningNodes?.providers,
      store.runningNodes?.additional,
      store.runningNodes?.nodes?.map((n) => [n.name, n.provider, n.protocol]),
      groups.value.map(g => [g.name, g.proxies]),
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
    () => {
      clear()
      cache.load(store.profile?.id, Object.fromEntries(groups.value.map(g => [g.name, g.proxies])), store.runningNodes)
    },
    { flush: 'sync', immediate: true },
  )
  watch(() => store.panelVisible, visible => { if (visible) cache.refresh() })
  onScopeDispose(clear)

  /** 用户取消后不再提交新请求，已经完成的数据可以继续用于本组排序。 */
  function stop() {
    if (progress.value?.canStop) progress.value.stopping = true
  }

  /** 测速与查询使用同一组标识，虚拟的「全部节点」没有真实分组。 */
  function measurementGroup(group: string) {
    return group === globalSelectionKey || store.profile?.groups.some((g) => g.name === group)
      ? group : undefined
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
    const realGroup = measurementGroup(group)
    const job = all
      ? reactive<Progress>({ group, done: 0, total: names.length, canStop: false, stopping: false })
      : undefined
    if (job) progress.value = job
    try {
      // 尚在恢复时先锁住本次请求，避免连续点击重复发起或旧样本覆盖重测。
      if (!job) names.forEach(name => pending.set(name, group))
      await cache.ready()
      if (generation !== run) return
      for (let i = 0; i < names.length; i += batchSize) {
        if (generation !== run || job?.stopping) break
        const batch = names.slice(i, i + batchSize)
        if (job) job.canStop = i + batch.length < names.length
        batch.forEach((name) => pending.set(name, group))
        const result = await client<{ tested: number; values: (number | null)[] }>({
          action: 'delay',
          id,
          names: batch,
          group: realGroup,
          scopes: batch.map(name => cache.scope(group, name)),
        })
        if (generation !== run) return
        qualityRevision.value++
        cache.save(group, batch, result.tested, result.values)
        batch.forEach(name => pending.delete(name))
        if (job) job.done += batch.length
      }
      if (job && generation === run) {
        const available = names.slice(0, job.done).filter((n) => cache.delay(group, n) != null).length
        report(
          'test',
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
    measurementGroup, qualityRevision,
    groups, globalMode, directMode, chosen, choose, switching, restricted, targets,
    delay: cache.delay, details: cache.details, pending, progress, measure, stop,
  }
})
