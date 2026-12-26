<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ArrowLeft, ChevronDown, CircleCheck, CircleDot, GitFork, Info, Radio, RotateCcw } from '@lucide/vue'
import { count, locale, t } from '@/lib/i18n'
import type { ProbeRecording } from './useProbeRecording'
import type { RecordedConnection } from './types'
import { recordingRows, type RecordingRow } from './recording'

const props = defineProps<{
  recording: ProbeRecording
  available: boolean
  offline: boolean
  failed: boolean
}>()
defineEmits<{ toggle: [] }>()
const grouped = ref(false)
const expanded = ref<string>()
const hover = ref<RecordingRow>()
const checked = ref(new Set<string>())
const editing = ref(false)
const policy = ref('')
const done = computed(() => props.recording.phase === 'done')
const rows = computed(() => recordingRows(props.recording.events, grouped.value))
const domains = computed(() => new Set(rows.value.map(r => r.domain).filter(Boolean)))
const exits = computed(() => [...new Set(props.recording.events.map(e => e.chains[0]).filter(Boolean))])
const choices = computed(() => [...new Set([...props.recording.policies, 'DIRECT', 'REJECT'])])
/** 草稿仅供预览和复制，域名使用精确匹配，保留出口原名。 */
const draft = computed(() => [...checked.value].map(host => ['DOMAIN', host, policy.value].join(',')).join('\n'))

/** 每批增量只计算一次出口配色，时间轴和明细共用。 */
const palette = computed(() => {
  const colors = new Map<string, string>()
  let index = 0
  for (const exit of exits.value) {
    if (exit === 'DIRECT') colors.set(exit, 'var(--positive)')
    else if (['REJECT', 'REJECT-DROP'].includes(exit)) colors.set(exit, 'var(--record-red)')
    else colors.set(exit, index++ % 2 ? 'var(--record-violet)' : 'var(--brand)')
  }
  return colors
})

/** 未知出口保留中性色。 */
function tone(exit: string) {
  return palette.value.get(exit) ?? 'var(--quiet)'
}

/** 只翻译内置策略，用户命名的节点和组按原名显示。 */
function label(exit?: string) {
  if (exit === 'DIRECT') return t('直连', 'Direct')
  if (exit === 'REJECT') return t('拒绝', 'Reject')
  return exit || t('未知', 'Unknown')
}

/** 分组包含多个出口时不以首条记录代替整个域名的路径。 */
function routeLabel(row: RecordingRow) {
  return row.exits.size > 1 ? t(row.exits.size + ' 个出口', row.exits.size + ' routes') : label(row.events[0].chains[0])
}

/** 录制相对时间来自真实建立时间，不使用列表刷新的时刻。 */
function relative(event: RecordedConnection) {
  return '+' + ((event.started - props.recording.from) / 1000).toFixed(2) + 's'
}

/** 时间轴只绘制观测到的连接，横坐标与首次录制时刻对齐，纵向错开相邻标记。 */
const markers = computed(() => props.recording.events.map((event, i) => ({
  key: event.key, offset: event.started - props.recording.from, color: tone(event.chains[0]),
  y: i % 2 ? 18 : 8, label: relative(event) + ' · ' + event.host + ' · ' + label(event.chains[0]),
})))
const highlighted = computed(() => new Set(hover.value?.events.map(event => event.key)))
const span = computed(() => Math.max(1, props.recording.elapsed))
const status = computed(() => {
  if (props.failed) return t('读取失败，正在重试', 'Read failed. Retrying…')
  if (props.recording.interrupted) return t('采样中断，录制结果可能不完整。', 'Sampling interrupted. Results may be incomplete.')
  if (props.offline) return t('内核未运行', 'Core is stopped')
  if (!props.available && !props.recording.locked && !done.value)
    return t('正在等待连接采样…', 'Waiting for samples…')
  return ''
})

/** 新一轮录制清除旧草稿。结束时默认按域名汇总，方便一次勾选多个目标。 */
watch(() => props.recording.phase, phase => {
  if (phase === 'live') {
    checked.value.clear()
    editing.value = false
    grouped.value = false
    expanded.value = undefined
    hover.value = undefined
  } else if (phase === 'done') grouped.value = true
})
watch(grouped, () => { expanded.value = undefined; hover.value = undefined })

/** 全选只包括可用于 DOMAIN 的名称，IP 和未知目标仍然保留在列表里。 */
function selectAll() {
  checked.value = checked.value.size === domains.value.size ? new Set() : new Set(domains.value)
}

/** 优先选用已观测且可直接引用的出口；不把提供者内的临时节点写成规则目标。 */
function openDraft() {
  policy.value = exits.value.find(name => choices.value.includes(name)) ?? choices.value[0]
  editing.value = true
}
</script>

<template>
  <div class="recorder">
    <template v-if="!editing">
      <section class="summary">
        <div class="controls">
          <span v-if="recording.locked" class="live" role="status"><i />{{ recording.phase === 'stopping' ? t('正在停止', 'Stopping') : t('录制中', 'Recording') }}</span>
          <span v-else-if="done" class="done"><CircleCheck />{{ t('已停止', 'Stopped') }}</span>
          <span v-else><CircleDot />{{ t('待录制', 'Ready') }}</span>
          <strong>{{ recording.clock }}</strong>
          <button :disabled="recording.phase === 'stopping' || (!recording.locked && !available)"
            :class="{ stop: recording.locked, start: !recording.locked && !done }" @click="$emit('toggle')">
            <template v-if="recording.locked"><i />{{ t('停止录制', 'Stop') }}</template>
            <template v-else-if="done"><RotateCcw />{{ t('重新录制', 'Record again') }}</template>
            <template v-else><i />{{ t('开始录制', 'Start') }}</template>
          </button>
        </div>
        <div class="timeline" :aria-label="t('新增连接时间分布', 'Connection timeline')">
          <svg width="100%" height="34" v-memo="[markers, highlighted, Math.floor(span / 200), done]">
            <g v-for="marker in markers" :key="marker.key" :style="{ color: marker.color }"
              :class="{ highlight: highlighted.has(marker.key) }">
              <title>{{ marker.label }}</title>
              <svg :x="Math.min(100, marker.offset / span * 100) + '%'" overflow="visible">
                <path :d="'M0 33 V' + marker.y" stroke="currentColor" stroke-width="2.5" />
                <circle :cy="marker.y" r="3.5" fill="currentColor" />
              </svg>
            </g>
          </svg>
        </div>
        <div class="meta">
          <span>{{ count(recording.events.length, '连接') }}</span>
          <span>{{ t(domains.size + ' 个域名', domains.size + ' domains') }}</span>
          <span>{{ t(exits.length + ' 个出口', exits.length + ' routes') }}</span>
        </div>
      </section>
      <small v-if="status" role="status">{{ status }}</small>
      <div class="heading">
        <b>{{ t('新增连接', 'New connections') }}</b>
        <div v-if="rows.length" class="switch">
          <button :aria-pressed="!grouped" @click="grouped = false">{{ t('按时间', 'By time') }}</button>
          <button :aria-pressed="grouped" @click="grouped = true">{{ t('按域名', 'By host') }}</button>
        </div>
      </div>
      <div v-if="!rows.length" class="empty">
        <Radio :size="28" />
        <b>{{ done ? t('没有观测到新连接', 'No new connections observed') : recording.locked ?
          t('正在等待新连接', 'Waiting for new connections') : t('准备录制', 'Ready to record') }}</b>
        <p>{{ done ? t('应用可能复用了原有连接。', 'The app may have reused existing connections.') :
          t('开始录制后，回到所选应用执行要排查的操作。', 'Start recording, then perform the action in the selected app.') }}</p>
      </div>
      <div v-else class="events" :key="String(grouped)" @mouseleave="hover = undefined"
        v-memo="[rows, expanded, done, checked, locale]">
        <div v-for="row in rows" :key="row.key" class="entry" @mouseenter="hover = row">
          <div class="line">
            <input v-if="done" v-model="checked" type="checkbox" :value="row.domain" :disabled="!row.domain"
              :aria-label="t('选择域名 ', 'Select domain ') + row.host" :title="row.domain || t('仅域名可生成规则', 'Only domains can be selected')" />
            <button :aria-expanded="expanded === row.key" @click="expanded = expanded === row.key ? undefined : row.key">
              <span v-if="!grouped" class="stamp">{{ relative(row.events[0]) }}</span>
              <span class="host truncate" :title="row.host" :class="{ checked: checked.has(row.domain) }">{{ row.host || t('未知目标', 'Unknown host') }}</span>
              <span v-if="grouped" class="stamp">{{ t(row.events.length + ' 条', '× ' + row.events.length) }}</span>
              <span class="exit truncate" :title="routeLabel(row)" :style="{ color: row.exits.size > 1 ? 'var(--record-violet)' : tone(row.events[0].chains[0]) }">{{ routeLabel(row) }}</span>
              <ChevronDown :size="14" />
            </button>
          </div>
          <div v-if="expanded === row.key" class="details">
            <b>{{ row.host || '—' }}</b>
            <div v-for="event in row.events" :key="event.key">
              <div>{{ relative(event) }} · {{ [event.network, event.port].filter(Boolean).join(' · ') }}
                <span :style="{ color: tone(event.chains[0]) }">{{ label(event.chains[0]) }}</span>
              </div>
              <p>{{ t('命中规则', 'Matched rule') }}　{{ [event.rule, event.payload].filter(Boolean).join(', ') || '—' }}</p>
              <p>{{ t('分流路径', 'Route') }}　{{ [...event.chains].reverse().join(' → ') || '—' }}</p>
            </div>
          </div>
        </div>
      </div>
      <footer v-if="done && rows.length">
        <label><input type="checkbox" :checked="!!domains.size && checked.size === domains.size"
          :indeterminate="!!checked.size && checked.size < domains.size" :disabled="!domains.size" @change="selectAll" />
          {{ t('全选', 'All') }}</label>
        <span>{{ t('已选 ' + checked.size + ' 个域名', checked.size + ' selected') }}</span>
        <button :disabled="!checked.size" @click="openDraft"><GitFork :size="15" />{{ t('生成分流草稿', 'Draft rules') }}</button>
      </footer>
      <p class="hint"><Info :size="14" />{{ t('只记录新连接，结合内核日志补采短连接，不采集请求内容。', 'New connections only. Core logs help capture brief connections. No request contents.') }}</p>
    </template>
    <template v-else>
      <button class="back" @click="editing = false"><ArrowLeft :size="16" />{{ t('返回录制结果', 'Back to results') }}</button>
      <div class="heading"><b>{{ t('分流规则草稿', 'Rule draft') }}</b><span>{{ t('未应用', 'Not applied') }}</span></div>
      <label class="policy">{{ t('路由出口', 'Route') }}
        <select v-model="policy">
          <option v-for="name in choices" :key="name" :value="name">{{ label(name) }}</option>
        </select>
      </label>
      <textarea readonly spellcheck="false" :aria-label="t('分流规则草稿', 'Rule draft')" :value="draft"
        @focus="($event.target as HTMLTextAreaElement).select()" />
      <p class="hint"><Info :size="14" />{{ t('仅生成草稿。应用这些规则后，所有应用访问所选域名的新连接都会受影响。',
        'Draft only. If applied, these exact domains will match new connections from all apps.') }}</p>
    </template>
  </div>
</template>

<style scoped src="./recorder.css"></style>
