import { computed, onScopeDispose, ref, shallowRef, watch, type Ref } from 'vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { loadAppRoutes, saveAppRoute, type AppRoutes, type AppRoute } from '@/services/enhancements'
import { t } from '@/lib/i18n'
import type { Frame, Row } from './snapshot'

/** 固定点击时能确认的进程，避免用户选策略期间又加入未经查看的新目标。 */
export interface RoutingApp {
  id: string
  name: string
  targets: string[]
  /** 仅历史入口固定当次筛选的应用汇总，避免展示实时出口。 */
  historyRows?: Row[]
  /** 探针按最近五分钟聚合，不将历史出口冒充当前实时连接。 */
  observed?: { count: number; exits: string[] }
}

/** 实时与历史仅修改当前订阅的应用规则，共用冲突校验、保存与撤销。 */
export function useAppRouting(frame: Ref<Frame | undefined>) {
  const store = useSubscriptionStore()
  const profile = computed(() => store.activeId)
  const app = shallowRef<RoutingApp>()
  const view = shallowRef<AppRoutes>()
  const busy = ref(false)
  const error = ref('')
  const undo = shallowRef<{ app: RoutingApp; previous: AppRoute | null; revision: string }>()
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  /** 不跨订阅或版本复用撤销操作。重载内核造成的短暂断开不清理提示。 */
  function clearUndo() {
    clearTimeout(timer)
    undo.value = undefined
  }
  onScopeDispose(clearUndo)

  /** 与连接轮询分离，读取失败时仍能查看流向图。 */
  async function load() {
    const id = profile.value
    if (!id) return
    const seq = ++generation
    error.value = ''
    try {
      const current = await loadAppRoutes(id)
      if (seq === generation) view.value = current
    } catch (e) {
      if (seq === generation) error.value = e instanceof Error ? e.message : t('读取失败', 'Could not load rules')
    }
  }

  watch(profile, () => {
    generation++
    clearUndo()
    app.value = view.value = undefined
    error.value = ''
    if (profile.value) void load()
  }, { immediate: true })

  /** 路径优先，不按显示名称推测进程，未知进程仍只能查看高亮。 */
  function selectApp(id?: string, historyRows?: Row[]) {
    if (busy.value) return
    app.value = undefined
    error.value = ''
    if (!id || !profile.value) return
    const rows = (historyRows ?? frame.value?.rows)?.filter((row) => row.app.id === id) ?? []
    const targets = rows.map((row) => row.item.metadata.processPath || row.app.process).filter(Boolean)
    if (!rows.length || !targets.length) return
    app.value = { id, name: rows[0].app.name, targets: [...new Set(targets)].sort(),
      historyRows: historyRows ? rows : undefined }
    if (!view.value) void load()
  }

  /** 用提交返回的版本撤销，确保后续手工编辑、订阅更新不会被旧快照覆盖。 */
  async function apply(target: RoutingApp, route: AppRoute | null, revision: string, reverting = false) {
    const id = profile.value
    if (!id || busy.value) return
    const seq = ++generation
    const previous = view.value?.routes[target.id] ?? null
    clearUndo()
    busy.value = true
    error.value = ''
    try {
      const current = await saveAppRoute(id, revision, target.id, route)
      if (seq !== generation) return
      view.value = current
      app.value = undefined
      if (!reverting) {
        undo.value = { app: { ...target, historyRows: undefined }, previous, revision: current.revision }
        timer = setTimeout(clearUndo, 8000)
      }
    } catch (e) {
      if (seq !== generation) return
      error.value = e instanceof Error ? e.message : t('保存失败', 'Could not save changes')
      view.value = undefined
    } finally {
      busy.value = false
    }
  }

  /** 恢复前一次选择时不混入当前快照新增的进程。 */
  function revert() {
    const saved = undo.value
    if (saved) void apply(saved.app, saved.previous, saved.revision, true)
  }
  return { app, view, busy, error, undo, selectApp, load, apply, revert }
}
