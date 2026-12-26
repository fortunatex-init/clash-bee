import { computed, onScopeDispose, ref, shallowRef, watch, type Ref } from 'vue'
import { t } from '@/lib/i18n'
import { coreApi } from '@/features/core/tools/api'
import { canUpdateProvider } from '@/features/core/tools/providers'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { CollectionRow } from '@/features/collections/model'
import type { Section } from '@/services/enhancements'
import { bindRunningRules, type RuleSnapshot, type RunningProvider, type RunningRule } from './runtime'

/** 详情栏和列表共用当前分类的快照。临时操作不触发表单提交或覆盖编辑草稿。 */
export function useRuleRuntime(
  section: Ref<Section>,
  rows: Ref<CollectionRow[]>,
  selected: Ref<CollectionRow | undefined>,
  order: Ref<string | undefined>,
) {
  const store = useSubscriptionStore()
  // 选点等变化也会替换运行快照。仅实例标识改变时才需要重读整表。
  const activeInstance = computed(() => store.runtime?.instance)
  const rules = shallowRef(new Map<string, RunningRule>())
  const provider = shallowRef<RunningProvider>()
  const pending = ref(false)
  const error = ref('')
  const notice = ref('')
  // 主规则用于整表状态，集合只在选中后读取。切换分类、实例、配置或集合时使旧响应失效。
  const context = computed(() => {
    const instance = activeInstance.value
    if (!instance || !order.value) return
    if (section.value === 'rules') return { instance, order: order.value, rows: rows.value }
    if (section.value === 'rule-providers' && selected.value?.order)
      return { instance, provider: selected.value.title }
  })
  const rule = computed(() => selected.value && rules.value.get(selected.value.item.id))
  const panel = computed(() => ({
    online: !!activeInstance.value,
    rule: rule.value,
    provider: provider.value,
    pending: pending.value,
    error: error.value,
    notice: notice.value,
  }))
  let disposed = false
  onScopeDispose(() => { disposed = true })

  /** 写入只使用读取时绑定的实例、索引或集合名。回读确认后才更新列表标记和操作反馈。 */
  async function run(apply = false) {
    const target = context.value
    if (!target || pending.value || disposed) return
    const current = () => !disposed && target === context.value
    const { instance } = target
    const id = selected.value?.item.id
    const before = rule.value
    pending.value = true
    error.value = notice.value = ''
    try {
      if (target.rows) {
        if (apply) {
          if (!before) return
          await coreApi('disableRules', { instance, disabled: { [before.index]: !before.extra?.disabled } })
          if (!current()) return
        }
        const data = await coreApi<RuleSnapshot>('rules', { instance })
        if (!current()) return
        const mapped = bindRunningRules(target.rows, target.order, data)
        if (!mapped)
          throw new Error(t('运行规则与当前配置不一致，请重新读取。', 'Running rules differ from this configuration. Reload the page.'))
        rules.value = mapped
        if (apply && id && id === selected.value?.item.id && !!mapped.get(id)?.extra?.disabled === !!before?.extra?.disabled)
          error.value = t('内核未确认规则状态变更。', 'The core did not confirm the rule change.')
      } else {
        if (apply) {
          if (!canUpdateProvider(provider.value?.vehicleType)) return
          await coreApi('updateRuleProvider', { instance, provider: target.provider })
          if (!current()) return
        }
        const data = await coreApi<{ providers: Record<string, RunningProvider> }>('ruleProviders', { instance })
        if (!current()) return
        if (!Object.hasOwn(data.providers, target.provider))
          throw new Error(t('当前内核未加载此规则集合。', 'This provider is not loaded by the current core.'))
        provider.value = { ...data.providers[target.provider], name: target.provider }
        if (apply) notice.value = t('规则集合已更新', 'Rule provider updated.')
      }
    } catch (reason) {
      if (!current()) return
      rules.value = new Map()
      provider.value = undefined
      error.value = reason instanceof Error ? reason.message : t('内核请求失败', 'Core request failed.')
    } finally {
      if (current()) pending.value = false
    }
  }
  watch(context, () => {
    rules.value = new Map()
    provider.value = undefined
    pending.value = false
    error.value = notice.value = ''
    void run()
  }, { immediate: true })
  return { rules, panel, run }
}

/** 只读展示值不包含可写的配置表单。 */
export type RuntimePanel = ReturnType<typeof useRuleRuntime>['panel']['value']
