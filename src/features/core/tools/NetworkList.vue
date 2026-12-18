<script setup lang="ts" generic="Item">
import { computed, ref, watch } from 'vue'
import ListPager from '@/components/ListPager.vue'
import { defaultPageSize } from '@/types/globalConfig'
import { Search } from '@lucide/vue'
import { t } from '@/lib/i18n'

const props = defineProps<{
  items: Item[]
  search: (item: Item) => string
  placeholder: string
  empty: string
}>()
defineSlots<{ default(props: { rows: Item[] }): unknown }>()

const query = ref('')
const page = ref(1)
const list = ref<HTMLElement>()
// 搜索整份快照，仅渲染当前页，以便容纳大型节点列表和规则库。
const size = defaultPageSize
const filtered = computed(() => {
  const keyword = query.value.trim().toLowerCase()
  return keyword
    ? props.items.filter((item) => props.search(item).toLowerCase().includes(keyword))
    : props.items
})
const total = computed(() => filtered.value.length)
const last = computed(() => Math.max(1, Math.ceil(total.value / size)))
const start = computed(() => (page.value - 1) * size)
const rows = computed(() => filtered.value.slice(start.value, start.value + size))
watch(query, () => {
  page.value = 1
})
watch(last, (max) => {
  page.value = Math.min(max, page.value)
})
watch(
  [query, page],
  () => {
    if (list.value) list.value.scrollTop = 0
  },
  { flush: 'post' },
)
</script>

<template>
  <div class="net-list">
    <div class="tool-row">
      <label class="tool-grow">
        <Search :size="15" />
        <input v-model="query" type="search" :placeholder :aria-label="placeholder" />
      </label>
      <span class="net-meta"
        >{{ total ? start + 1 + '–' + (start + rows.length) + ' / ' : '' }}{{ total }}</span
      >
      <ListPager v-if="last > 1" v-model:page="page" :last="last" compact />
    </div>
    <div v-if="total" ref="list" class="net-results"><slot :rows /></div>
    <p v-else class="tool-summary" role="status">
      {{ query.trim() ? t('没有匹配项', 'No results') : empty }}
    </p>
  </div>
</template>

<style scoped>
.net-list {
  min-width: 0;
}
label {
  position: relative;
}
label svg {
  color: var(--weak);
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
}
.net-list label input[type='search'] {
  padding-left: 35px;
  width: 100%;
}
.net-results {
  margin-top: 12px;
  max-height: clamp(240px, 92dvh - 300px, 435px);
  overflow-y: auto;
  scrollbar-width: thin;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--card);
}
.net-results > :deep(* + *) {
  border-top: 1px solid var(--divider);
}
</style>
