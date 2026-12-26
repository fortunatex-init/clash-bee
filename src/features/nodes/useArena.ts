import { computed, onMounted, onScopeDispose, ref, shallowReactive, shallowRef, watch } from 'vue'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { serviceLabels } from '@/features/overview/serviceSites'
import type { ServiceSites } from '@/types/globalConfig'
import { rank, score, type Attempt, type Score } from './arena'
import { resolveGroupExit } from './catalog'
import { useDelay } from './useDelay'

/** 仅在竞技场页面保存选择与本轮数据，不触发普通测速或改变策略组。 */
export function useArena() {
  const store = useSubscriptionStore()
  const controls = useDelay()
  const list = shallowRef<ServiceSites>()
  const failure = ref('')
  const nodes = ref<string[]>([])
  const sites = ref<string[]>([])
  const services = computed(() => new Map(serviceLabels(list.value)))
  const tested = shallowReactive(new Map<string, Score>())
  const active = ref('')
  const finished = ref('')
  const column = ref(-1)
  let request = ''
  let generation = 0

  /** 当前标识使用实际选择的叶子节点，自动分组未确认时不推断。 */
  const selected = computed(() => {
    const current = new Set<string>()
    const groups = new Map(controls.groups.map(group => [group.name, group]))
    for (const group of groups.values()) {
      const match = resolveGroupExit(group.name, groups, controls.chosen)
      if (match) current.add(match.name)
    }
    return current
  })

  /** 打开页面只取首页的配置，内置和用户编辑的服务均按已保存顺序列出。 */
  async function load() {
    failure.value = ''
    try {
      list.value = await store.config.get('serviceSites')
    } catch (e) {
      failure.value = e instanceof Error ? e.message : t('无法读取设置')
    }
  }
  onMounted(load)

  /** 取消已派发的任务并忽略迟到的结果，任何时候都不向运行实例发送操作。 */
  function stop() {
    generation++
    if (request) void client({ action: 'arenaStop', run: request }).catch(() => {})
    request = ''
    active.value = ''
  }
  onScopeDispose(stop)

  /** 选项或订阅内容发生改变时丢弃旧成绩，避免将原节点的成绩显示在同名节点上。 */
  function reset() {
    stop()
    tested.clear()
    finished.value = ''
    column.value = -1
  }
  watch([nodes, sites], reset, { flush: 'sync' })
  watch([() => store.profile, () => store.runtime?.instance,
    () => JSON.stringify(store.runningNodes?.providers)], () => {
    reset()
    nodes.value = nodes.value.filter(name => store.nodeMap.has(name))
  })

  /** 整轮结束前保持所选顺序，单个节点不可用不影响剩余候选。 */
  async function start() {
    const profile = store.profile
    if (!profile || !nodes.value.length || !sites.value.length || active.value) return
    reset()
    const token = generation
    const ids = [...sites.value]
    for (const name of nodes.value) {
      if (token !== generation) return
      active.value = name
      const node = store.nodeMap.get(name)
      if (!node) {
        tested.set(name, score(name, [], t('当前节点已不可用', 'Proxy unavailable')))
        continue
      }
      request = crypto.randomUUID()
      try {
        const rounds = await client<Attempt[][]>({
          action: 'arenaTest', run: request, id: profile.id, name, provider: node.provider, sites: ids,
        })
        if (token !== generation) return
        tested.set(name, score(name, rounds))
      } catch (e) {
        if (token !== generation) return
        tested.set(name, score(name, [], e instanceof Error ? e.message : t('检测失败', 'Test failed')))
      }
    }
    if (token !== generation) return
    request = active.value = ''
    finished.value = new Date().toLocaleTimeString([], { hour12: false })
  }

  const rows = computed(() => {
    const all = nodes.value.map(name => tested.get(name) ?? score(name))
    return finished.value ? rank(all, column.value) : all
  })
  const fastest = computed(() => sites.value.map((_, i) =>
    rows.value.reduce((best, row) => Math.min(row.cells[i]?.ms ?? Infinity, best), Infinity)))
  const winner = computed(() => {
    if (!finished.value) return
    const best = rows.value[0]
    const ms = column.value < 0 ? best?.average : best?.cells[column.value]?.ms
    if (best && ms != null) return { ...best, ms }
  })
  return { list, services, failure, nodes, sites, selected, active, finished, tested, rows,
    column, fastest, winner, load, start, stop }
}
