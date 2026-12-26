<script setup lang="ts">
import { computed, ref } from 'vue'
import { CalendarRange, ChevronDown, Clock3, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { eventTime } from '@/features/logs/useLogHistory'
import { recentRange, type ReplayRangeValue } from './replay'

/** 只编辑回放窗口，不改变普通历史页的起止日期。 */
const props = defineProps<{ start?: number; end?: number; days: number }>()
const emit = defineEmits<{ apply: [range: ReplayRangeValue] }>()
const dialog = ref<HTMLDialogElement>()
const from = ref('')
const to = ref('')
const clock = ref(Date.now())
const preset = ref<number>()
const bounds = computed(() => recentRange(clock.value, props.days, 10))
const title = computed(() => t('回放时间范围', 'Replay range'))
const options = computed(() => [
  [10, t('最近 10 分钟', 'Last 10 min')], [30, t('30 分钟', '30 min')],
  [60, t('1 小时', '1 hour')], [360, t('6 小时', '6 hours')], [0, t('今天', 'Today')],
] as const)

/** 本地日期时间精确到秒，输入框的结束秒也纳入回放。 */
function local(ms: number) {
  return eventTime(ms).replace(' ', 'T')
}
const startMs = computed(() => new Date(from.value).getTime())
const endMs = computed(() => new Date(to.value).getTime())
const error = computed(() => {
  if (!Number.isFinite(startMs.value) || !Number.isFinite(endMs.value))
    return t('请选择开始和结束时间', 'Choose a start and end time')
  if (startMs.value > endMs.value) return t('结束时间不能早于开始时间', 'End must be at or after start')
  if (startMs.value < bounds.value.earliest || endMs.value >= bounds.value.end)
    return t('请选择历史保留期内的时间', 'Choose a time within the retention period')
  return ''
})

/** 工具栏同日省略重复日期，跨日时始终保留两端的月日。 */
const label = computed(() => {
  if (props.start == null || props.end == null) return title.value
  const a = eventTime(props.start)
  const b = eventTime(props.end - 1)
  return a.slice(5) + ' – ' + b.slice(a.slice(0, 10) === b.slice(0, 10) ? 11 : 5)
})
const duration = computed(() => {
  const total = Math.round((endMs.value - startMs.value) / 1000) + 1
  const parts = [
    [Math.floor(total / 86400), t('天', 'd')], [Math.floor(total / 3600) % 24, t('小时', 'h')],
    [Math.floor(total / 60) % 60, t('分钟', 'min')], [total % 60, t('秒', 's')],
  ] as const
  return parts.filter(([n]) => n).map(([n, unit]) => n + ' ' + unit).join(' ')
})

/** 快捷范围只更新草稿，取消时播放位置和加载缓存都不受影响。 */
function choose(minutes: number) {
  clock.value = Date.now()
  const range = recentRange(clock.value, props.days, minutes)
  from.value = local(range.start)
  to.value = local(range.end - 1)
  preset.value = minutes
}

/** 重开时回显生效范围；没有历史库时也能选择时间。 */
function open() {
  clock.value = Date.now()
  from.value = local(props.start ?? bounds.value.start)
  to.value = local((props.end ?? bounds.value.end) - 1)
  preset.value = undefined
  dialog.value?.showModal()
}

/** 按本地秒转换成服务端统一的半开区间。 */
function apply() {
  clock.value = Date.now()
  if (error.value) return
  dialog.value?.close()
  emit('apply', { start: startMs.value, end: endMs.value + 1000 })
}
</script>

<template>
  <button type="button" class="tool-button replay-date" :title="label" aria-haspopup="dialog"
    :aria-label="title" @click="open">
    <CalendarRange :size="15" /><span>{{ label }}</span><ChevronDown :size="14" />
  </button>
  <Teleport to=".shell">
    <dialog ref="dialog" :aria-label="title" class="replay-range bee-tools">
      <form @submit.prevent="apply" novalidate>
        <header>
          <CalendarRange :size="20" /><h2>{{ title }}</h2>
          <button type="button" class="iconbtn" :aria-label="t('关闭', 'Close')" @click="dialog?.close()"><X :size="17" /></button>
        </header>
        <div class="presets">
          <button v-for="[minutes, text] in options" :key="minutes" type="button"
            :aria-pressed="preset === minutes" @click="choose(minutes)">{{ text }}</button>
        </div>
        <label>{{ t('开始时间', 'Start time') }}
          <input type="datetime-local" step="1" v-model="from" required @input="preset = undefined"
            :min="local(bounds.earliest)" :max="local(clock)" @focus="clock = Date.now()" />
        </label>
        <label>{{ t('结束时间', 'End time') }}
          <input type="datetime-local" step="1" v-model="to" required @input="preset = undefined"
            :min="local(bounds.earliest)" :max="local(clock)" @focus="clock = Date.now()" />
        </label>
        <footer>
          <span v-if="error" role="alert">{{ error }}</span>
          <span v-else><Clock3 :size="15" />{{ t('共 ', 'Total ') + duration }}</span>
          <Button type="button" variant="outline" @click="dialog?.close()">{{ t('取消', 'Cancel') }}</Button>
          <Button type="submit" :disabled="!!error">{{ t('确定', 'Apply') }}</Button>
        </footer>
      </form>
    </dialog>
  </Teleport>
</template>

<style scoped>
.replay-date {
  min-width: 0;
  max-width: 100%;
  font-variant-numeric: tabular-nums;
}
.replay-date span { overflow: hidden; text-overflow: ellipsis; }
.replay-date svg { flex: none; color: var(--brand); }
.replay-range {
  margin: auto;
  width: min(475px, 94vw);
  border: 1px solid var(--line);
  padding: 21px 24px;
  color: var(--ink);
  background: var(--card);
  border-radius: var(--r);
  box-shadow: var(--shadow);
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
.replay-range::backdrop { background: #10254a50; backdrop-filter: blur(3px); }
header, footer, footer span, label, .presets {
  display: flex;
  align-items: center;
  gap: 9px;
}
header, footer span svg { color: var(--brand); }
h2 { flex: 1; color: var(--ink); font-size: 17px; font-weight: 650; }
.presets { flex-wrap: wrap; margin: 20px 0; gap: 6px; }
.presets button {
  flex: auto;
  white-space: nowrap;
  color: var(--body);
  background: var(--subtle);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 6px 9px;
}
.presets button:hover, .presets button[aria-pressed=true] {
  background: var(--tint);
  border-color: var(--brand);
  color: var(--brand);
}
label { justify-content: space-between; flex-wrap: wrap; margin-top: 12px; }
input {
  min-width: 0;
  width: min(290px, 100%);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 9px 11px;
  color: var(--ink);
  background: var(--subtle);
  font: inherit;
}
input:focus { outline: 2px solid var(--brand); outline-offset: 1px; }
footer { margin-top: 20px; padding-top: 16px; border-top: 1px solid var(--divider); }
footer span { flex: 1; color: var(--quiet); font-size: 12px; gap: 5px; }
footer [role=alert] { color: var(--tool-alert); }
footer button[type=submit] { background: var(--ocean-blue); color: white; }
</style>
