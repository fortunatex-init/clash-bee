<script setup lang="ts">
import { t, count } from '@/lib/i18n'
import { computed, nextTick, ref, shallowRef, watch } from 'vue'
import { FlaskConical, ScanLine } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { client } from '@/services/client'
import { bytes } from '@/features/traffic/store'
import RuleConflicts from './RuleConflicts.vue'
import RuleSimulation from './RuleSimulation.vue'
import ListPager from '@/components/ListPager.vue'
import { defaultPageSize, type PageSize } from '@/types/globalConfig'
import type { Rule } from '@/types/subscription'
import SearchPanel from '@/components/SearchPanel.vue'
import CollectionEditor from '@/features/collections/CollectionEditor.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'

const store = useSubscriptionStore()
const query = ref('')
const page = ref(1)
const pageSize = ref<PageSize>(defaultPageSize)
const table = ref<HTMLElement>()
const dialog = ref<'test' | 'check'>()
const located = ref(0)
const rules = computed(() => store.profile?.rules ?? [])
const keyword = computed(() => query.value.trim().toLowerCase())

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

/** 展示与检索统一使用翻译后的兜底规则名称，原配置保持不变。 */
function pattern(rule: Rule) {
  return rule.type === 'MATCH' && rule.pattern === '其余流量' ? t(rule.pattern) : rule.pattern
}

/** 搜索扫描完整订阅，保存原始下标。无搜索时直接按页读取，避免复制整份规则表。 */
const matches = computed(() => {
  const term = keyword.value
  if (!term) return null
  const indices: number[] = []
  rules.value.forEach((rule, index) => {
    if ([rule.type, pattern(rule), rule.policy].join(' ').toLowerCase().includes(term))
      indices.push(index)
  })
  return indices
})
const total = computed(() => matches.value?.length ?? rules.value.length)
// 选择更大的每页条数后，即使结果缩至一页也应能切回默认条数。
const showPagination = computed(() => total.value > defaultPageSize || pageSize.value !== defaultPageSize)
const lastPage = computed(() => Math.max(1, Math.ceil(total.value / pageSize.value)))
const start = computed(() => (page.value - 1) * pageSize.value)
const end = computed(() => Math.min(total.value, start.value + pageSize.value))
const rows = computed(() =>
  Array.from({ length: end.value - start.value }, (_, offset) => {
    const position = start.value + offset
    const index = matches.value?.[position] ?? position
    const rule = rules.value[index]
    return { ...rule, pattern: pattern(rule), position: index + 1, order: String(index + 1).padStart(2, '0'),
      usage: stats.value?.rows[index] }
  }),
)

/** 清空筛选后按当前分页大小定位原始序号，等待分页监听器完成再滚动。 */
async function locate(position: number) {
  dialog.value = undefined
  query.value = ''
  await nextTick()
  page.value = Math.ceil(position / pageSize.value)
  await nextTick()
  located.value = position
  await nextTick()
  table.value?.querySelector('.located')?.scrollIntoView({ block: 'center' })
}

watch([page, keyword, pageSize, rules], () => { located.value = 0 })
// 新搜索和新订阅从第一页开始。更新后仅在当前页超出范围时回退。
watch([keyword, pageSize, () => store.profile?.id], () => {
  page.value = 1
})
watch(lastPage, (last) => {
  page.value = Math.min(page.value, last)
})
watch(
  [page, keyword, pageSize, () => store.profile?.id],
  () => {
    if (table.value) table.value.scrollTop = 0
  },
  { flush: 'post' },
)
</script>

<template>
  <SearchPanel
    v-if="store.profile"
    class="rules-browser"
    :class="{ paged: showPagination }"
    v-model="query"
    :title="store.profile.name"
    :summary="count(rules.length, '规则')"
    :label="t('搜索规则')"
    :placeholder="t('搜索规则或策略')"
    :empty="total === 0"
  >
    <template #actions>
      <Button variant="outline" @click="dialog = 'test'">
        <FlaskConical />{{ t('模拟测试', 'Simulate') }}
      </Button>
      <Button variant="outline" @click="dialog = 'check'">
        <ScanLine />{{ t('冲突检查', 'Check conflicts') }}
      </Button>
      <CollectionEditor rules />
    </template>
    <div ref="table" class="rules" role="table" :aria-label="t('分流规则')">
      <div class="rule label" role="row">
        <span
          v-for="column in [t('顺序'), t('类型'), t('匹配内容'), t('策略'), t('来源', 'Source')]"
          :key="column"
          role="columnheader"
          >{{ column }}</span
        >
        <span role="columnheader" :title="statsTitle" class="usage">
          {{ t('命中 / 流量', 'Hits / Traffic') }}
          <small v-if="stats">{{ t('近 ' + stats.days + ' 天', 'Last ' + stats.days + ' days') }}</small>
        </span>
      </div>
      <div class="rule" v-for="rule in rows" :key="rule.order" role="row" :class="{ located: located === rule.position }">
        <span role="cell">{{ rule.order }}</span>
        <span role="cell">{{ rule.type }}</span>
        <strong role="cell">{{ rule.pattern }}</strong>
        <span role="cell" :class="['DIRECT', '直连'].includes(rule.policy) ? 'direct' : 'proxied'">{{
          rule.policy
        }}</span>
        <span role="cell" class="origin" :class="{ local: rule.local }">{{
          rule.local ? t('本地增强', 'Local override') : t('配置文件', 'Config file')
        }}</span>
        <span role="cell" class="usage" :class="{ quiet: !rule.usage?.[0] }"
          :title="rule.usage === null ? t('无法唯一确定命中规则', 'Ambiguous rule identity') : statsTitle">
          <template v-if="rule.usage">
            {{ rule.usage[0].toLocaleString() }}{{ t(' 次', '') }}
            <small>{{ bytes(rule.usage[1]) }}</small>
          </template>
          <template v-else>{{ failed ? t('读取失败', 'Unavailable') : rule.usage === null ? '—' : '…' }}</template>
        </span>
      </div>
    </div>
    <template #footer>
      <nav v-if="showPagination" class="pagination" :aria-label="t('规则分页', 'Rule pagination')">
        <span aria-live="polite">
          <template v-if="total">{{ start + 1 }}–{{ end }} / </template>{{ count(total, '规则') }}
        </span>
        <ListPager
          v-model:page="page"
          v-model:page-size="pageSize"
          :last="total ? lastPage : 0"
          :size-label="t('每页条数', 'Rules per page')"
          numbered
        />
      </nav>
    </template>
  </SearchPanel>
  <RuleSimulation v-if="dialog === 'test' && store.profile" :key="store.profile.id"
    :profile="store.profile" @close="dialog = undefined" @locate="locate" />
  <RuleConflicts v-if="dialog === 'check' && store.profile" :key="store.profile.id"
    :profile="store.profile" @close="dialog = undefined" @locate="locate" />
</template>

<style scoped>
.rules-browser :deep(.section-title) { flex-wrap: wrap; gap: 12px; }
.rules-browser :deep(.list-tools) { max-width: 100%; flex-wrap: wrap; }
.rules-browser :deep(.search) { width: clamp(150px, 16vw, 205px); }
.rules-browser .rule { grid-template-columns: 7% 21% minmax(0, 1fr) 17% minmax(86px, 12%) minmax(90px, 13%); }
.rule > :nth-child(4) { text-align: center; }
.rule .usage { text-align: right; font-variant-numeric: tabular-nums; font-size: 12px; line-height: 1.4; }
.rule .usage small { display: block; color: var(--quiet); font-size: 11px; }
.usage.quiet { color: var(--quiet); }
@media (max-width: 1080px) {
  .rules-browser .rule { padding: 0 10px; font-size: 12px; }
  .rules-browser :deep(.section-title) { margin-bottom: 14px; }
  .rules-browser :deep(.list-tools) { gap: 6px; }
}
.rule.located {
  background: var(--tint);
  box-shadow: inset 3px 0 var(--brand);
  scroll-margin-top: 44px;
}
/* 仅规则表内部滚动，翻页和搜索不随长列表滚出窗口。 */
.rules-browser.paged {
  display: flex;
  flex-direction: column;
  height: max(360px, calc(100dvh - var(--topbar-height) - var(--page-bottom)));
}
.rules {
  overflow-y: auto;
  flex: 1;
  scrollbar-width: thin;
}
.origin {
  justify-self: center;
  color: var(--quiet);
  font-size: 12px;
}
.origin.local {
  color: var(--brand);
  background: var(--tint);
  border-radius: 6px;
  padding: 3px 7px;
}
.rule.label {
  position: sticky;
  top: 0;
  z-index: 1;
}
.paged .rule:not(.label) {
  min-height: clamp(40px, 5.75vh, 56px);
}
.pagination {
  display: flex;
  align-items: center;
  margin-top: auto;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 10px;
  padding-top: 14px;
  border-top: 1px solid var(--divider);
  color: var(--quiet);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
</style>
