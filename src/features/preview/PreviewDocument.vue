<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { refDebounced, useElementSize } from '@vueuse/core'
import { ChevronDown, ChevronUp, Search, X } from '@lucide/vue'
import { t } from '@/lib/i18n'

const props = defineProps<{
  text: string
  comparison: boolean
  changes: { path: string; before: string | null; after: string | null }[]
}>()
const query = ref('')
const needle = refDebounced(query, 120)
const search = ref<HTMLInputElement>()
const viewport = ref<HTMLElement>()
const { height } = useElementSize(viewport)
const top = ref(0)
const hit = ref(0)
const lineHeight = 24
const overscan = 10

/** YAML 仅拆分当前标签页。差异的正负行分别对应云端和合并结果，保留多行项缩进。 */
const lines = computed(() => {
  if (!props.comparison) return split(props.text)
  const rows: string[] = []
  for (const change of props.changes) {
    rows.push('@@ ' + change.path)
    if (change.before != null) for (const s of split(change.before)) rows.push('- ' + s)
    if (change.after != null) for (const s of split(change.after)) rows.push('+ ' + s)
  }
  return rows
})

/** 保留空行和原始缩进，末尾换行不再额外占据一行。 */
function split(text: string) {
  const values = text.split(/\r\n|\n|\r/)
  if (values.at(-1) === '') values.pop()
  return values
}

/** 搜索在完整文本中进行，但渲染仅限当前可见区域。匹配采用纯文本，禁止执行配置中的 HTML。 */
const matches = computed(() => {
  const term = needle.value.toLowerCase()
  const found: number[] = []
  if (term)
    lines.value.forEach((s, i) => {
      if (s.toLowerCase().includes(term)) found.push(i)
    })
  return found
})
const visible = computed(() => {
  const first = Math.max(0, Math.floor(top.value / lineHeight) - overscan)
  const end = first + Math.ceil(height.value / lineHeight) + 2 * overscan + 1
  const term = needle.value.toLowerCase()
  const rows = lines.value.slice(first, end).map((text, offset) => {
    const index = first + offset
    const pos = term ? text.toLowerCase().indexOf(term) : -1
    const style = props.comparison
      ? text.startsWith('@@ ')
        ? 'section'
        : text.startsWith('+ ')
          ? 'addition'
          : 'removal'
      : text.trimStart().startsWith('#')
        ? 'comment'
        : /^[^\s-][^:]*:/.test(text)
          ? 'property'
          : ''
    return { index, text, pos, style, active: matches.value[hit.value] === index }
  })
  return { offset: first * lineHeight, rows }
})

/** 通过索引定位，即使命中行还没有生成 DOM 也可以直接跳转。 */
function locate(direction: number) {
  const container = viewport.value
  const count = matches.value.length
  if (!container || !count) return
  hit.value = (hit.value + direction + count) % count
  container.scrollTop = Math.max(0, matches.value[hit.value] * lineHeight - container.clientHeight / 3)
  top.value = container.scrollTop
  void nextTick(() => {
    const mark = container.querySelector<HTMLElement>('.active mark')
    if (!mark) return
    const delta = mark.getBoundingClientRect().left - container.getBoundingClientRect().left
    if (delta < 70 || delta + mark.clientWidth > container.clientWidth)
      container.scrollLeft += delta - 90
    // 输入和切换预览只更新命中位置，主动跳转时才收拢高亮。
    if (direction && !matchMedia('(prefers-reduced-motion: reduce)').matches)
      highlight(container, mark)
  })
}

/** 仅覆盖可见代码区域，不复制 YAML 文本。虚拟行销毁时光带也随之移除。 */
function highlight(container: HTMLElement, mark: HTMLElement) {
  const row = mark.closest('.pv-line')
  const light = row?.querySelector<HTMLElement>('.match-light')
  const number = row?.querySelector('span')
  if (!light || !number) return
  const target = mark.getBoundingClientRect()
  const gutter = number.getBoundingClientRect().right
  const left = container.getBoundingClientRect().left
  const width = Math.max(1, container.clientWidth - (gutter - left))
  const focus = `translateX(${container.scrollLeft + target.left - left}px) scaleX(${target.width})`
  light.getAnimations().forEach(animation => animation.cancel())
  light.animate([
    { opacity: .16, transform: `translateX(${container.scrollLeft + gutter - left}px) scaleX(${width})` },
    { opacity: .3, transform: focus, offset: .8 },
    { opacity: 0, transform: focus },
  ], { duration: 380, easing: 'ease-out' })
}

/** 对话框中的 Ctrl/Cmd+F 使用当前预览全文搜索。 */
function focusSearch() {
  search.value?.focus()
  search.value?.select()
}
/** 清空查找后保持键盘焦点，方便继续输入。 */
function clearSearch() {
  query.value = ''
  focusSearch()
}
defineExpose({ focusSearch })
watch(
  matches,
  () => {
    hit.value = 0
    locate(0)
  },
  { flush: 'post' },
)
</script>

<template>
  <div class="pv-code">
    <div class="pv-search">
      <Search :size="15" />
      <input
        ref="search"
        v-model="query"
        type="text"
        spellcheck="false"
        autocomplete="off"
        :placeholder="t('查找当前内容', 'Find in this view')"
        :aria-label="t('查找当前内容', 'Find in this view')"
        @keydown.enter.prevent="locate($event.shiftKey ? -1 : 1)"
      />
      <template v-if="query">
        <small aria-live="polite">{{ matches.length ? hit + 1 : 0 }} / {{ matches.length }}</small>
        <button
          :disabled="!matches.length"
          :aria-label="t('上一处', 'Previous match')"
          @click="locate(-1)"
        >
          <ChevronUp :size="16" />
        </button>
        <button :disabled="!matches.length" :aria-label="t('下一处', 'Next match')" @click="locate(1)">
          <ChevronDown :size="16" />
        </button>
        <button :aria-label="t('清空查找', 'Clear search')" @click="clearSearch">
          <X :size="14" />
        </button>
      </template>
      <kbd v-else>Ctrl F</kbd>
    </div>
    <div
      ref="viewport"
      class="pv-scroll"
      tabindex="0"
      :aria-label="comparison ? t('差异对比', 'Configuration changes') : 'YAML'"
      @scroll="top = viewport?.scrollTop ?? 0"
    >
      <div class="pv-extent" :style="{ height: lines.length * lineHeight + 'px' }">
        <div class="pv-window" :style="{ top: visible.offset + 'px' }">
          <div
            v-for="line in visible.rows"
            :key="line.index"
            class="pv-line"
            :class="[line.style, { active: line.active }]"
            :style="{ height: lineHeight + 'px' }"
          >
            <span aria-hidden="true">{{ line.index + 1 }}</span>
            <code v-if="line.pos < 0">{{ line.text }}</code>
            <code v-else
              >{{ line.text.slice(0, line.pos)
              }}<mark>{{ line.text.slice(line.pos, line.pos + needle.length) }}</mark
              >{{ line.text.slice(line.pos + needle.length) }}</code
            >
            <i v-if="line.active" class="match-light" aria-hidden="true"></i>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.pv-code {
  display: grid;
  min-height: 0;
  grid-template-rows: auto minmax(0, 1fr);
}
.pv-search {
  display: flex;
  align-items: center;
  gap: 7px;
  min-height: 41px;
  padding: 5px 16px;
  color: var(--quiet);
  border-bottom: 1px solid var(--divider);
}
.pv-search:focus-within {
  color: var(--brand);
}
.pv-search input {
  flex: 1;
  min-width: 20px;
  height: 28px;
  color: var(--ink);
  outline: none;
  font-size: 13px;
}
.pv-search kbd,
.pv-search small {
  font:
    12px Inter,
    sans-serif;
  color: var(--quiet);
}
.pv-search kbd {
  border: 1px solid var(--line);
  padding: 1px 5px;
  border-radius: 5px;
}
.pv-search button {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border-radius: 6px;
}
.pv-search button:hover {
  background: var(--subtle);
}
.pv-search button:disabled {
  opacity: 0.4;
  cursor: default;
}
.pv-scroll {
  overflow: auto;
  min-height: 0;
  overscroll-behavior: contain;
  background: color-mix(in srgb, var(--back) 54%, var(--card));
}
.pv-scroll:focus-visible {
  outline: 1px solid var(--brand);
  outline-offset: -1px;
}
.pv-extent {
  position: relative;
  margin-block: 10px;
}
.pv-window {
  position: absolute;
  left: 0;
  width: max-content;
  min-width: 100%;
}
.pv-line {
  display: flex;
  align-items: center;
  white-space: pre;
  font:
    13px/24px Consolas,
    Menlo,
    monospace;
  color: var(--body);
  padding-right: 22px;
}
.pv-line code {
  font: inherit;
  tab-size: 2;
}
.pv-line > span {
  position: sticky;
  left: 0;
  width: 66px;
  text-align: right;
  font-size: 12px;
  padding-right: 13px;
  margin-right: 16px;
  user-select: none;
  color: var(--weak);
  border-right: 1px solid var(--line);
  background: color-mix(in srgb, var(--back) 54%, var(--card));
}
.pv-line.property {
  color: var(--brand);
  font-weight: 600;
}
.pv-line.comment {
  color: var(--quiet);
}
.pv-line.section {
  background: var(--tint);
  color: var(--brand);
  font-weight: 600;
}
.pv-line.removal {
  background: #e04d6410;
  color: var(--pv-red);
}
.pv-line.addition {
  background: #0eab7b12;
  color: var(--positive);
}
.pv-line.active {
  position: relative;
  box-shadow: inset 0 0 0 1px var(--brand);
}
.match-light {
  position: absolute;
  left: 0;
  width: 1px;
  inset-block: 0;
  background: var(--brand);
  transform-origin: left;
  opacity: 0;
  pointer-events: none;
}
.pv-line mark {
  color: #472e06;
  background: #ffe295;
  border-radius: 2px;
}
</style>
