<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { Cloud, GripVertical, Laptop, ListFilter, Plus, Search, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import ListPager from '@/components/ListPager.vue'
import { count, t } from '@/lib/i18n'
import { defaultPageSize, type PageSize } from '@/types/globalConfig'
import type { Section } from '@/services/enhancements'
import { sourceLabel, type CollectionRow } from '@/features/collections/model'
import { useRuleDrag } from '@/features/collections/useRuleDrag'
import { bytes } from '@/features/traffic/store'
import { useRuleStats } from './useRuleStats'
import type { RunningRule } from './runtime'

const props = defineProps<{
  section: Section
  rows: CollectionRow[]
  /** 以稳定行标识读取本次运行状态，筛选和翻页不改变关联。 */
  runningRules: ReadonlyMap<string, RunningRule>
  current: string
  dirty: boolean
  busy: boolean
  compact: boolean
}>()
const emit = defineEmits<{ add: []; choose: [row: CollectionRow]; move: [id: string, before: string | null] }>()
const { stats, failed, statsTitle } = useRuleStats()
const main = computed(() => props.section === 'rules')
const query = ref('')
const filter = ref('')
const page = ref(1)
const pageSize = ref<PageSize>(defaultPageSize)
const list = ref<HTMLElement>()
const input = ref<HTMLInputElement>()
const keyword = computed(() => query.value.trim().toLowerCase())
const addTitle = computed(() => main.value ? t('新增规则', 'Add rule')
  : props.section === 'rule-providers' ? t('新增规则集合', 'Add provider') : t('新增子规则', 'Add sub-rule'))

/** 已删除的行只在本地更改或已删除中展示，不占匹配序号、命中统计和排序位置。 */
const visible = computed(() => props.rows.filter(row => {
  const match = filter.value === 'deleted' ? !row.order : filter.value === 'local'
    ? row.item.source !== 'cloud' : !!row.order
  if (!match || !keyword.value) return match
  const fields = row.rule
    ? [row.rule.type, row.rule.match ? t('其余流量') : row.rule.pattern, row.rule.policy, props.runningRules.get(row.item.id)?.index]
    : [row.title, row.subtitle]
  return fields.join(' ').toLowerCase().includes(keyword.value)
}))
const total = computed(() => visible.value.length)
const last = computed(() => Math.max(1, Math.ceil(total.value / pageSize.value)))
const start = computed(() => (page.value - 1) * pageSize.value)
const end = computed(() => Math.min(total.value, start.value + pageSize.value))
const entries = computed(() => visible.value.slice(start.value, end.value).map(row => {
  const { rule } = row
  return {
    row,
    running: props.runningRules.get(row.item.id),
    title: rule?.match ? t('其余流量') : row.title,
    type: rule?.type.trim(),
    policy: rule?.policy.trim(),
    source: row.item.source === 'cloud' ? t('配置文件', 'Config file') : sourceLabel(row.item.source),
    stat: row.order ? stats.value?.rows[row.order - 1] : undefined,
  }
}))
const sortable = computed(() => main.value && !props.dirty && !props.busy && !filter.value && !keyword.value)
/** 行高跟随窗口变化，拖动命中与插入线始终使用同一尺寸。 */
const rowHeight = () => list.value?.querySelector('.record')?.getBoundingClientRect().height || 46
const { drag, start: beginDrag, drop, cancel } = useRuleDrag(
  list, visible, sortable, rowHeight, (id, before) => emit('move', id, before),
  () => ({ start: start.value, end: end.value }),
  async direction => {
    page.value += direction
    await nextTick()
    if (list.value) list.value.scrollTop = direction === 1 ? 0 : list.value.scrollHeight
  },
)

/** 分页和筛选只更改视图，不修改实际规则顺序。 */
function clear() {
  filter.value = query.value = ''
  input.value?.focus()
}
watch(() => props.section, () => { filter.value = query.value = '' })
watch([keyword, filter, pageSize, () => props.section], () => { page.value = 1; cancel() })
watch(last, n => { page.value = Math.min(page.value, n) })
watch([page, keyword, filter, pageSize, () => props.rows], () => {
  if (list.value) list.value.scrollTop = 0
}, { flush: 'post' })
watch(() => props.rows, cancel)

/** 按稳定 ID 翻页，仅从模拟或冲突检查主动定位时点亮目标行。 */
async function reveal(id: string, highlight = false, keepFilters = false) {
  await nextTick()
  if (!visible.value.some(row => row.item.id === id)) {
    // 保存后不再匹配当前筛选条件时，保持用户的检索范围。
    if (keepFilters) return
    filter.value = query.value = ''
    await nextTick()
  }
  const i = visible.value.findIndex(row => row.item.id === id)
  if (i < 0) return
  page.value = Math.floor(i / pageSize.value) + 1
  await nextTick()
  const row = list.value?.children[i - start.value]
  if (!row) return
  row.scrollIntoView({ block: 'nearest' })
  if (highlight && props.current === id && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
    row.animate([
      { backgroundColor: 'color-mix(in srgb, var(--brand) 24%, var(--card))', boxShadow: 'inset 6px 0 var(--brand)' },
      { backgroundColor: 'var(--tint)', boxShadow: 'inset 3px 0 var(--brand)' },
    ], { duration: 650, easing: 'ease-out' })
  }
}

/** 区分没有命中、未能确定归属和读取失败。 */
function usage(order: number) {
  const snapshot = stats.value
  const value = snapshot?.rows[order - 1]
  if (value === null) return t('历史命中无法归到单条规则', 'Past hits cannot be attributed to a single rule.')
  if (!snapshot || !value) return failed.value ? t('历史统计读取失败', 'History unavailable') : t('正在读取历史统计…', 'Loading history…')
  return t('近 ' + snapshot.days + ' 天', 'Last ' + snapshot.days + ' days') +
    '　' + value[0].toLocaleString() + t(' 次', ' hits') + ' · ' + bytes(value[1])
}
defineExpose({ reveal, usage })
</script>

<template>
  <div class="rule-library" :class="{ compact, objects: !main }">
    <div class="tools">
      <div class="search" role="search">
        <Search :size="15" />
        <input ref="input" v-model="query" type="text" :aria-label="t('搜索规则')"
          :placeholder="main ? t('搜索规则或策略') : t('搜索名称', 'Search by name')"
          @keydown.esc.stop="query = ''" />
        <button v-if="query" :aria-label="t('清空搜索')" @click="query = ''; input?.focus()"><X :size="14" /></button>
      </div>
      <select v-model="filter" :aria-label="t('筛选来源', 'Filter by source')">
        <option value="">{{ t('全部来源', 'All sources') }}</option>
        <option value="local">{{ t('本地更改', 'Local changes') }}</option>
        <option value="deleted">{{ t('已删除', 'Deleted') }}</option>
      </select>
      <Button :disabled="busy" :aria-haspopup="main ? 'dialog' : undefined" :title="addTitle" :aria-label="addTitle" @click="emit('add')"><Plus /><span>{{ addTitle }}</span></Button>
    </div>
    <div class="grid-row columns">
      <span>{{ t('顺序') }}</span>
      <span v-if="main" class="kind">{{ t('类型') }}</span>
      <span>{{ main ? t('匹配内容') : t('名称', 'Name') }}</span>
      <span>{{ main ? t('策略') : section === 'rule-providers' ? t('来源与类型', 'Source / type') : t('规则数量', 'Rules') }}</span>
      <span class="source">{{ t('来源', 'Source') }}</span>
      <span v-if="main" class="hits" :title="statsTitle">{{ t('命中 / 流量', 'Hits / Traffic') }}
        <small v-if="stats">{{ t('近 ' + stats.days + ' 天', 'Last ' + stats.days + ' days') }}</small>
      </span>
    </div>
    <div class="records" ref="list" @pointermove="drag && drag.pointer === $event.pointerId && (drag.y = $event.clientY)"
      @pointerup="drop" @pointercancel="cancel" @lostpointercapture="cancel">
      <div v-for="{ row, title, type, policy, source, stat, running } in entries" :key="row.item.id"
        class="record" :class="{ chosen: current === row.item.id, deleted: !row.order, paused: running?.extra?.disabled, dragging: drag?.id === row.item.id }">
        <span v-if="main && row.order" class="grip" :class="{ sortable }" aria-hidden="true"
          :title="sortable ? t('拖动排序', 'Drag to reorder') : t('保存并清空筛选后可拖动', 'Save and clear filters to reorder')"
          @pointerdown="beginDrag($event, row.item.id)"><GripVertical :size="15" /></span>
        <button class="grid-row" type="button" :disabled="busy" :aria-current="row.item.id === current || undefined"
          :aria-haspopup="main ? 'dialog' : undefined"
          :title="title + ' · ' + row.subtitle + ' · ' + source" @click="emit('choose', row)">
          <span class="order">
            <i v-if="running" :title="running.extra?.disabled ? t('已临时禁用', 'Temporarily disabled') : t('已启用', 'Enabled')" />
            {{ row.order ? String(row.order).padStart(2, '0') : '—' }}
          </span>
          <span v-if="main" class="kind">{{ type }}</span>
          <span>
            <strong>{{ title }}</strong>
            <small v-if="running?.extra?.disabled" class="paused-text">
              {{ t('已临时禁用', 'Temporarily disabled') }}<span> · {{ type }}</span>
            </small>
            <small v-else class="secondary">{{ type }}{{ type ? ' · ' : '' }}{{ source }}</small>
          </span>
          <span v-if="main" class="policy" :class="{ bypass: policy === 'DIRECT', reject: policy?.startsWith('REJECT') }">{{ policy }}</span>
          <span v-else>{{ row.subtitle }}</span>
          <span class="source" :class="{ local: row.item.source !== 'cloud' }">
            <Cloud v-if="row.item.source === 'cloud'" :size="14" /><Laptop v-else :size="14" />{{ source }}
          </span>
          <span v-if="main" class="hits" :title="stat === null ? usage(row.order) : statsTitle">
            <template v-if="stat">{{ stat[0].toLocaleString() }}{{ t(' 次', '') }}<small>{{ bytes(stat[1]) }}</small></template>
            <template v-else>{{ !row.order || stat === null ? '—' : failed ? t('读取失败', 'Unavailable') : '…' }}</template>
          </span>
        </button>
      </div>
      <div v-if="drag && drag.slot >= 0" class="marker" :style="{ top: Math.max(0, (drag.slot - start) * rowHeight() - 3) + 'px' }" />
      <div v-if="!total" class="empty">
        <ListFilter /><span role="status">{{ t('没有匹配项') }}</span>
        <Button v-if="query || filter" variant="outline" @click="clear">{{ t('清空筛选', 'Clear filters') }}</Button>
      </div>
    </div>
    <nav v-if="total > defaultPageSize || pageSize !== defaultPageSize" class="rule-pager" :aria-label="t('规则分页', 'Rule pagination')">
      <span aria-live="polite">{{ total ? start + 1 + '–' + end + ' / ' : '' }}{{ count(total, main ? '规则' : '项') }}</span>
      <ListPager v-model:page="page" v-model:page-size="pageSize" :last="total ? last : 0"
        :size-label="t('每页条数', 'Rules per page')" numbered />
    </nav>
  </div>
</template>
