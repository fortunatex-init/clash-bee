import { computed, ref, shallowRef, watch } from 'vue'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'

/** 仅规则页启动历史统计轮询，表格与当前编辑行共用一次查询。 */
export function useRuleStats() {
  const store = useSubscriptionStore()
  const rules = computed(() => store.profile?.rules ?? [])
  /** 保留期内命中的连接数和上下行总字节。null 表示无法唯一定位，不等同于零次。 */
  interface RuleStats {
    days: number
    rows: ([hits: number, traffic: number] | null)[]
  }
  const stats = shallowRef<RuleStats>()
  const failed = ref(false)
  const statsTitle = computed(() => failed.value ? t('暂时无法读取连接历史', 'Connection history unavailable')
    : stats.value ? t('近 ' + stats.value.days + ' 天，每条已识别的连接计一次，流量为上传与下载之和。',
      'Last ' + stats.value.days + ' days. Each attributed connection counts once. Traffic includes upload and download.')
      : t('正在读取连接历史…', 'Reading connection history…'))

  /** 离开页面或切换订阅时丢弃旧结果。只在页面可见且当前订阅正在运行时定期更新。 */
  watch([rules, () => store.profile?.id, () => store.runtime?.instance], ([current, id, instance], _, cleanup) => {
    stats.value = undefined
    failed.value = false
    if (!id || !current.length) return
    let stale = false
    let loading = false
    let timer: number | undefined
    async function refresh() {
      window.clearTimeout(timer)
      if (stale || loading || document.hidden || !id) return
      loading = true
      try {
        const data = await client<RuleStats>({ action: 'ruleStats', id })
        if (stale) return
        failed.value = data.rows.length !== current.length
        stats.value = failed.value ? undefined : data
      } catch {
        if (!stale) {
          failed.value = true
          stats.value = undefined
        }
      } finally {
        loading = false
        if (!stale && instance && !document.hidden) timer = window.setTimeout(refresh, 15000)
      }
    }
    cleanup(() => {
      stale = true
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', refresh)
    })
    document.addEventListener('visibilitychange', refresh)
    void refresh()
  }, { immediate: true })

  return { stats, failed, statsTitle }
}
