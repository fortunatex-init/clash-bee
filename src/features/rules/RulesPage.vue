<script setup lang="ts">
import { t, count } from '@/lib/i18n'
import { computed, ref, watch } from 'vue'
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
const rules = computed(() => store.profile?.rules ?? [])
const keyword = computed(() => query.value.trim().toLowerCase())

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
    return { ...rule, pattern: pattern(rule), order: String(index + 1).padStart(2, '0') }
  }),
)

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
    <template #actions><CollectionEditor rules /></template>
    <div ref="table" class="rules" role="table" :aria-label="t('分流规则')">
      <div class="rule label" role="row">
        <span
          v-for="column in [t('顺序'), t('类型'), t('匹配内容'), t('策略'), t('来源', 'Source')]"
          :key="column"
          role="columnheader"
          >{{ column }}</span
        >
      </div>
      <div class="rule" v-for="rule in rows" :key="rule.order" role="row">
        <span role="cell">{{ rule.order }}</span>
        <span role="cell">{{ rule.type }}</span>
        <strong role="cell">{{ rule.pattern }}</strong>
        <span role="cell" :class="['DIRECT', '直连'].includes(rule.policy) ? 'direct' : 'proxied'">{{
          rule.policy
        }}</span>
        <span role="cell" class="origin" :class="{ local: rule.local }">{{
          rule.local ? t('本地增强', 'Local override') : t('配置文件', 'Config file')
        }}</span>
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
</template>

<style scoped>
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
