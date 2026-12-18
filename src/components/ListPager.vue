<script setup lang="ts">
import { computed } from 'vue'
import { ChevronDown, ChevronLeft, ChevronRight } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { pageSizes, type PageSize } from '@/types/globalConfig'

/** 只管理翻页交互。已知总页数的列表传 last，游标查询由后端告知能否继续。 */
const props = defineProps<{
  page: number
  last?: number
  more?: boolean
  disabled?: boolean
  sizeDisabled?: boolean
  numbered?: boolean
  compact?: boolean
  sizeLabel?: string
}>()
const emit = defineEmits<{ 'update:page': [page: number] }>()
const pageSize = defineModel<PageSize>('pageSize')

/** 直达页码最多占七个位置，首尾页始终可见。 */
const numbers = computed(() => {
  const { page, last = 1 } = props
  if (last <= 7) return Array.from({ length: last }, (_, i) => i + 1)
  if (page <= 4) return [1, 2, 3, 4, 5, null, last]
  if (page >= last - 3) return [1, null, last - 4, last - 3, last - 2, last - 1, last]
  return [1, null, page - 1, page, page + 1, null, last]
})
</script>

<template>
  <div class="pager">
    <label v-if="pageSize != null" class="page-size">
      <select
        v-model.number="pageSize"
        :disabled="sizeDisabled"
        :aria-label="sizeLabel ?? t('每页条数', 'Items per page')"
      >
        <option v-for="size in pageSizes" :key="size" :value="size">
          {{ t('每页 ' + size + ' 条', size + ' per page') }}
        </option>
      </select>
      <ChevronDown :size="14" aria-hidden="true" />
    </label>
    <div v-if="last !== 0" class="page-buttons">
      <button
        type="button"
        :disabled="disabled || page <= 1"
        :aria-label="t('上一页', 'Previous page')"
        @click="emit('update:page', page - 1)"
      >
        <ChevronLeft :size="16" />
      </button>
      <template v-if="numbered">
        <template v-for="(n, i) in numbers" :key="n ?? 'gap-' + i">
          <span v-if="n === null" aria-hidden="true">…</span>
          <button
            v-else
            type="button"
            :disabled="disabled"
            :aria-label="t('第 ' + n + ' 页', 'Page ' + n)"
            :aria-current="page === n ? 'page' : undefined"
            @click="emit('update:page', n)"
          >
            {{ n }}
          </button>
        </template>
      </template>
      <span v-else-if="!compact" aria-live="polite">
        {{ last == null ? t('第 ' + page + ' 页', 'Page ' + page) : page + ' / ' + last }}
      </span>
      <button
        type="button"
        :disabled="disabled || (last == null ? !more : page >= last)"
        :aria-label="t('下一页', 'Next page')"
        @click="emit('update:page', page + 1)"
      >
        <ChevronRight :size="16" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.pager,
.page-buttons {
  display: flex;
  align-items: center;
  gap: 4px;
}
.pager {
  gap: 10px;
  color: var(--quiet);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.page-size {
  position: relative;
}
.page-size select {
  appearance: none;
  padding: 0 28px 0 10px;
  background: var(--card);
  border: 1px solid var(--line);
  cursor: pointer;
  height: 30px;
  border-radius: 8px;
  color: var(--body);
}
.page-size svg {
  position: absolute;
  right: 8px;
  top: 50%;
  transform: translateY(-50%);
  pointer-events: none;
}
.page-buttons button,
.page-buttons span {
  display: grid;
  place-items: center;
  height: 30px;
  min-width: 30px;
  padding-inline: 5px;
  border-radius: 8px;
}
.page-buttons button {
  color: var(--body);
  font-size: 13px;
}
.page-buttons button:enabled:hover {
  background: var(--subtle);
  color: var(--brand);
}
.page-buttons button[aria-current='page'] {
  background: var(--tint);
  color: var(--brand);
  font-weight: 650;
}
.page-buttons button:disabled {
  opacity: 0.38;
  cursor: default;
}
</style>
