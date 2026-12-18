<script setup lang="ts">
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import { useElementSize } from '@vueuse/core'
import { Cloud, GripVertical, Search } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { sourceLabel, type CollectionRow } from './model'

const props = defineProps<{
  rows: CollectionRow[]
  current?: string
  rules: boolean
  busy: boolean
  dirty: boolean
}>()
const emit = defineEmits<{ choose: [item: CollectionRow]; move: [id: string, before: string | null] }>()
const search = ref('')
const filter = ref('')
const list = ref<HTMLElement>()
const top = ref(0)
const { height } = useElementSize(list)
const size = 58
const visible = computed(() => {
  const keyword = search.value.toLowerCase().trim()
  if (!keyword && !filter.value) return props.rows
  return props.rows.filter(
    (row) =>
      (filter.value === 'local'
        ? row.item.source !== 'cloud'
        : !filter.value || row.item.source === filter.value) &&
      (!keyword || (row.title + ' ' + row.subtitle).toLowerCase().includes(keyword)),
  )
})
const first = computed(() => Math.max(0, Math.floor(top.value / size) - 5))
const windowed = computed(() =>
  visible.value.slice(first.value, first.value + Math.ceil(height.value / size) + 10),
)
const sortable = computed(
  () => props.rules && !filter.value && !search.value && !props.busy && !props.dirty,
)
const drag = ref<{ id: string; y: number; origin: number; pointer: number; slot: number }>()
let frame = 0

/** 使用控件内部坐标换算插入点，不依赖可能被桌面文件拖放拦截的 HTML5 拖动。 */
function locate() {
  const box = list.value
  const state = drag.value
  if (!box || !state) return
  if (state.slot === -1 && Math.abs(state.y - state.origin) < 4) {
    frame = requestAnimationFrame(locate)
    return
  }
  const y = state.y - box.getBoundingClientRect().top
  const step = y < 28 ? -8 : y > box.clientHeight - 28 ? 8 : 0
  if (step) box.scrollTop += step
  state.slot = Math.min(props.rows.length, Math.max(0, Math.round((box.scrollTop + y) / size)))
  frame = requestAnimationFrame(locate)
}

/** 始终由滚动容器捕获指针，虚拟列表回收起始行后仍可继续跨屏拖动。 */
function start(event: PointerEvent, id: string) {
  if (!sortable.value || !list.value || event.button || drag.value) return
  event.preventDefault()
  list.value.setPointerCapture(event.pointerId)
  drag.value = { id, y: event.clientY, origin: event.clientY, pointer: event.pointerId, slot: -1 }
  locate()
}

/** 按松开位置选择下一条未删除规则。移动到自身两侧都不写入增强。 */
function drop(event: PointerEvent) {
  const state = drag.value
  if (!state || state.pointer !== event.pointerId) return
  state.y = event.clientY
  cancelAnimationFrame(frame)
  locate()
  cancel()
  if (!sortable.value || state.slot < 0) return
  const before = props.rows.slice(state.slot).find((row) => row.order)?.item.id ?? null
  const index = props.rows.findIndex((row) => row.item.id === state.id)
  const next = props.rows.slice(index + 1).find((row) => row.order)?.item.id ?? null
  if (before !== state.id && before !== next) emit('move', state.id, before)
}

/** 取消、切换视图或卸载时结束边缘滚动。 */
function cancel() {
  cancelAnimationFrame(frame)
  drag.value = undefined
}
onScopeDispose(cancel)
watch([search, filter], () => {
  if (list.value) list.value.scrollTop = 0
  top.value = 0
  cancel()
})

/** 保存后定位刚刚变更的条目。若它不在当前筛选中则清除筛选。 */
async function reveal(id: string) {
  await nextTick()
  if (!visible.value.some((row) => row.item.id === id)) {
    search.value = filter.value = ''
    await nextTick()
  }
  const index = visible.value.findIndex((row) => row.item.id === id)
  const box = list.value
  if (
    box &&
    index >= 0 &&
    (index * size < box.scrollTop || (index + 1) * size > box.scrollTop + box.clientHeight)
  )
    box.scrollTop = Math.max(0, index * size - box.clientHeight / 2)
}
defineExpose({ reveal })
</script>

<template>
  <div class="picker">
    <div class="ce-row filter">
      <label class="ce-grow"
        ><Search :size="14" />
        <input
          type="search"
          v-model="search"
          :placeholder="t('搜索', 'Search')"
          :aria-label="t('搜索', 'Search')"
        />
      </label>
      <select v-model="filter" :aria-label="t('筛选来源', 'Filter by source')">
        <option value="">{{ t('全部', 'All') }}</option>
        <option value="local">{{ t('本地更改', 'Local changes') }}</option>
        <option value="deleted">{{ t('已删除', 'Deleted') }}</option>
      </select>
    </div>
    <div
      class="list"
      ref="list"
      @scroll="top = list?.scrollTop ?? 0"
      @pointermove="drag && drag.pointer === $event.pointerId && (drag.y = $event.clientY)"
      @pointerup="drop"
      @pointercancel="cancel"
      @lostpointercapture="cancel"
    >
      <div :style="{ height: visible.length * size + 'px', position: 'relative' }">
        <div
          v-for="(row, i) of windowed"
          :key="row.item.id"
          class="pick ce-row"
          :class="{
            active: row.item.id === current,
            deleted: !row.order,
            dragging: drag?.id === row.item.id,
          }"
          :style="{ top: (first + i) * size + 'px', height: size + 'px' }"
        >
          <span
            v-if="rules && row.order"
            class="grip"
            :class="{ sortable }"
            aria-hidden="true"
            :title="
              sortable
                ? t('拖动排序', 'Drag to reorder')
                : t('保存并清空筛选后可拖动', 'Save and clear filters to reorder')
            "
            @pointerdown="start($event, row.item.id)"
            ><GripVertical :size="16"
          /></span>
          <button
            type="button"
            class="ce-grow"
            :disabled="busy"
            :aria-current="row.item.id === current ? 'true' : undefined"
            :title="row.title + ' · ' + row.subtitle"
            @click="emit('choose', row)"
          >
            <span class="ce-cut">{{ rules && row.order ? row.order + '. ' : '' }}{{ row.title }}</span>
            <small class="ce-row">
              <span class="ce-grow ce-cut">{{ row.subtitle }}</span>
              <Cloud v-if="row.item.source === 'cloud'" :size="13" :aria-label="sourceLabel('cloud')" />
              <b v-else>{{ sourceLabel(row.item.source) }}</b>
            </small>
          </button>
        </div>
        <div
          v-if="drag && drag.slot >= 0"
          class="marker"
          :style="{ top: Math.max(0, drag.slot * size - 2) + 'px' }"
        />
      </div>
      <p v-if="!visible.length" class="ce-muted">{{ t('没有匹配项', 'No matches') }}</p>
    </div>
  </div>
</template>

<style scoped>
.picker {
  min-height: 0;
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  gap: 10px;
}
.filter {
  padding-inline: 5px;
}
.filter label {
  position: relative;
}
.filter svg {
  position: absolute;
  left: 9px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--quiet);
}
.filter input[type='search'] {
  padding-left: 28px;
}
.filter select {
  width: 42%;
}
.list {
  position: relative;
  overflow-y: auto;
  scrollbar-width: thin;
}
.list p {
  padding: 24px;
  text-align: center;
}
.pick {
  position: absolute;
  left: 0;
  right: 4px;
  padding: 2px 6px;
  border-radius: 11px;
  gap: 0;
}
.pick:hover {
  background: var(--subtle);
}
.pick.active {
  background: var(--tint);
  color: var(--brand);
}
.pick button {
  text-align: left;
  height: 100%;
  padding-inline: 7px;
  border-radius: 8px;
}
.pick button:focus-visible {
  outline-offset: -2px;
}
.pick button > span {
  display: block;
  font-size: 13px;
  font-weight: 580;
}
.pick small {
  margin-top: 3px;
  color: var(--quiet);
  font-size: 11.5px;
}
.pick b {
  color: var(--brand);
  font-weight: 550;
}
.deleted button > span {
  text-decoration: line-through;
  color: var(--quiet);
}
.deleted b {
  color: var(--ce-danger);
}
.grip {
  touch-action: none;
  user-select: none;
  display: grid;
  align-items: center;
  height: 100%;
  color: var(--weak);
  opacity: 0.45;
}
.grip.sortable {
  opacity: 1;
  cursor: grab;
}
.dragging {
  opacity: 0.5;
}
.marker {
  position: absolute;
  inset-inline: 3px 6px;
  height: 3px;
  border-radius: 4px;
  background: var(--brand);
  pointer-events: none;
}
</style>
