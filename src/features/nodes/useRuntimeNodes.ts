import { computed, onScopeDispose, ref, shallowRef, watch, type ComputedRef } from 'vue'
import { client } from '@/services/client'
import { t } from '@/lib/i18n'
import type { RuntimeNodes, Subscription } from '@/types/subscription'
import { useTraffic, type Runtime } from '@/features/traffic/store'
import { mergeNodes } from './catalog'

/** 仅当前在线订阅加载动态节点，界面共用同一份只读投影。上一个实例和静态订阅互不污染。 */
export function useRuntimeNodes(
  profile: ComputedRef<Subscription | undefined>,
  runtime: ComputedRef<Runtime | undefined>,
) {
  const traffic = useTraffic()
  const panelVisible = ref(false)
  const snapshot = shallowRef<RuntimeNodes>()
  const nodeError = ref('')
  const hasProviders = computed(
    () => !!(profile.value?.hasProviders || profile.value?.groups.some((g) => g.use?.length)),
  )
  // 静态订阅只在展开的列表含策略组卡片时读取探测记录，复用集合轮询和实例校验。
  const groupCardsVisible = ref(false)
  const needsSnapshot = computed(() => hasProviders.value || groupCardsVisible.value)
  let generation = 0
  let timer: number | undefined
  let disposed = false

  /** 每次仅提交上一次成功读取的版本；内核没有变化时保留已有节点及其对象引用。 */
  async function refreshNodes() {
    const id = profile.value?.id
    const token = ++generation
    window.clearTimeout(timer)
    if (disposed || !id || !traffic.on || !needsSnapshot.value || !runtime.value) return
    if (document.hidden && !panelVisible.value) return
    try {
      const result = await client<RuntimeNodes>({
        action: 'runtimeNodes',
        id,
        revision: snapshot.value?.revision,
      })
      if (token !== generation || result.id !== id || profile.value?.id !== id) return
      if (!result.online) snapshot.value = undefined
      else if (result.nodes) snapshot.value = result
      nodeError.value = ''
    } catch (error) {
      if (token === generation)
        nodeError.value =
          error instanceof Error
            ? error.message
            : t('动态节点读取失败', 'Could not load dynamic proxies.')
    } finally {
      if (token === generation) timer = window.setTimeout(refreshNodes, 6000)
    }
  }

  /** 切换、订阅刷新及断开连接时立即失效，不能把迟到的结果显示在另一个订阅上。 */
  function reset() {
    generation++
    window.clearTimeout(timer)
    nodeError.value = ''
    snapshot.value = undefined
    if (!disposed) void refreshNodes()
  }
  watch([profile, needsSnapshot, () => traffic.on, () => runtime.value?.id, () => runtime.value?.instance], reset, {
    immediate: true,
  })
  // 主窗口隐藏时，托盘面板也需要动态节点。两者共用计时器和版本。
  watch(panelVisible, () => {
    if (document.hidden) void refreshNodes()
  })
  document.addEventListener('visibilitychange', refreshNodes)
  onScopeDispose(() => {
    document.removeEventListener('visibilitychange', refreshNodes)
    disposed = true
    reset()
  })

  const live = computed(() =>
    snapshot.value?.id === profile.value?.id && runtime.value ? snapshot.value : undefined,
  )
  // 静态节点的探测信息只用于组卡片，不能因展开、收起卡片重置批量测速或手测缓存。
  const runningNodes = computed(() => hasProviders.value ? live.value : undefined)
  const nodeMap = computed(() =>
    mergeNodes(profile.value?.nodes ?? [], runningNodes.value?.nodes ?? [], profile.value?.groups ?? []),
  )
  const groupProbes = computed(() => hasProviders.value
    ? nodeMap.value
    : new Map(live.value?.nodes?.map(node => [node.name, node])))

  /** 同名节点仅信任按该组来源解析的探测。组切换早于下一次探测快照时等待新记录。 */
  function groupProbe(group: string, name: string) {
    if (live.value?.additional && Object.hasOwn(live.value.additional, name)) {
      const probe = live.value.groups?.[group]?.probe
      return probe?.name === name ? probe : undefined
    }
    return groupProbes.value.get(name)
  }
  const nodes = computed(() => [...nodeMap.value.values()])
  /** 非活动订阅没有运行时数据，只能展示自身的静态节点数。 */
  function nodeCount(item: Subscription) {
    return item.id === profile.value?.id
      ? nodeMap.value.size
      : mergeNodes(item.nodes, [], item.groups).size
  }

  /** 策略组保持订阅次序。成员以内核为准，不把其他集合或被过滤的节点附加进来。 */
  const groups = computed(() =>
    (profile.value?.groups ?? []).map((group) => {
      const real = runtime.value?.groups[group.name] ?? runningNodes.value?.groups?.[group.name]
      return { ...group, proxies: [...new Set(real?.all ?? group.proxies)] }
    }),
  )
  const globalChoices = computed(() => {
    const all = runtime.value?.groups.GLOBAL?.all ?? runningNodes.value?.groups?.GLOBAL?.all
    return all ? new Set(all) : undefined
  })

  return {
    panelVisible,
    groupCardsVisible,
    groupProbe,
    nodes,
    nodeMap,
    nodeCount,
    groups,
    globalChoices,
    hasProviders,
    runningNodes,
    nodeError,
    refreshNodes,
  }
}
