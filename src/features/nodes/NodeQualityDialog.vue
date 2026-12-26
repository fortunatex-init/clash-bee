<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { ChartNoAxesCombined, Trash2, X } from '@lucide/vue'
import RetentionDialog from '@/components/RetentionDialog.vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useNotice } from '@/composables/useNotice'
import { t, locale } from '@/lib/i18n'
import { client } from '@/services/client'
import type { ProxyGroup } from '@/types/subscription'
import type { describeNode } from './regions'
import { useDelay } from './useDelay'
import { splitFavorites } from './catalog'
import NodeFavorite from './NodeFavorite.vue'
import { nodeTitle } from './useNodeSearch'

/** 每条样本只对应一次已完成的操作。空延迟是失败，没有样本才是未测速。 */
type Sample = [time: number, delay: number | null]
interface Series {
  host: string
  points: Sample[]
}
const props = defineProps<{
  id: string
  group: ProxyGroup
  initial: string
  names: readonly string[]
  identities: ReadonlyMap<string, ReturnType<typeof describeNode>>
}>()
const emit = defineEmits<{ close: []; choose: [name: string] }>()
const store = useSubscriptionStore()
const controls = useDelay()
const { notify } = useNotice()
const dialog = ref<HTMLDialogElement>()
const confirm = ref<HTMLDialogElement>()
const selected = ref(props.initial)
// 仅移动下拉选项，切换收藏不会改变正在查看的曲线。
const options = computed(() => splitFavorites(props.names, store.favorites))
const target = ref(0)
const days = ref(1)
const retention = computed(() => store.config.get('nodeQualityRetentionDays'))
// 在常用窗口外补上用户设置的完整保留期，例如 3 天或 90 天。
const ranges = computed(() => [...new Set([1, 7, 30, retention.value])].filter(n => n <= retention.value))
const series = shallowRef<Series[]>([])
const current = computed(() => series.value[target.value])
const points = computed(() => current.value?.points ?? [])
const identity = computed(() => props.identities.get(selected.value))
const canSelect = computed(() => props.group.type === 'select' &&
  props.group.proxies.includes(selected.value) && !controls.restricted(selected.value))
const chosen = computed(() => controls.chosen(props.group) === selected.value)
const clearing = ref(false)
const loading = ref(false)
// 仅切换统计时段后展开趋势，普通测速刷新保持静止。
const revealTrend = ref(false)
const error = ref('')
let revision = 0

/** 查询时只读取本地归档，快速切换节点或清空后丢弃旧响应。 */
async function refresh(animate = false) {
  const request = ++revision
  loading.value = true
  error.value = ''
  try {
    const result = await client<{ series: Series[] }>({
      action: 'nodeQuality', id: props.id, name: selected.value,
      group: controls.measurementGroup(props.group.name), days: days.value,
    })
    if (request !== revision) return
    revealTrend.value = animate
    series.value = result.series
    target.value = 0
  } catch (e) {
    if (request === revision) error.value = e instanceof Error ? e.message : t('读取失败')
  } finally {
    if (request === revision) loading.value = false
  }
}

/** 仅清空当前订阅，操作不会更改上次手动选点和节点卡片上的即时测速值。 */
async function clearHistory() {
  if (clearing.value) return
  clearing.value = true
  try {
    await client({ action: 'clearNodeQuality', id: props.id })
    confirm.value?.close()
    if (!dialog.value?.open) return
    await refresh()
    notify(t('当前订阅的测速历史已清空', 'Test history cleared for this profile.'))
  } catch (e) {
    confirm.value?.close()
    error.value = e instanceof Error ? e.message : t('操作失败，请重试')
  } finally {
    clearing.value = false
  }
}

watch(() => props.names, names => {
  if (!names.includes(selected.value)) selected.value = names[0]
})
watch(retention, value => { days.value = Math.min(days.value, value) })
watch([selected, days, retention, () => controls.qualityRevision], ([, period], previous) => {
  void refresh(previous[1] !== undefined && period !== previous[1])
}, { immediate: true })
onMounted(() => dialog.value?.showModal())
onBeforeUnmount(() => {
  revision++
  confirm.value?.close()
  dialog.value?.close()
})

/** 成功率包括失败次数，延迟和总体标准差只使用成功样本。少于两次不显示波动。 */
const summary = computed(() => {
  const list = points.value
  let count = 0, mean = 0, squares = 0, lastFailure = 0
  for (const [time, ms] of list) {
    if (ms == null) { lastFailure = time; continue }
    count++
    const diff = ms - mean
    mean += diff / count
    squares += diff * (ms - mean)
  }
  const success = list.length ? 100 * count / list.length : null
  return {
    last: list.at(-1)?.[1], mean: count ? Math.round(mean) : null,
    variation: count > 1 ? Math.round(Math.sqrt(squares / count)) : null,
    success: success == null ? null : Number(success.toFixed(1)),
    count, failures: list.length - count, lastFailure,
  }
})

/** 目标变化后分开展示，绝不把带路径、令牌或参数的完整测速链接显示在这里。 */
function targetName(item: Series) {
  return item.host || t('跟随提供者设置', 'Provider settings')
}

/** 图表用本地时间，跨天时补充日期。 */
function stamp(ms: number, full = true) {
  const date = new Date(ms)
  const time = date.toLocaleTimeString(locale.value, { hour12: false, hour: '2-digit', minute: '2-digit',
    ...(full ? { second: '2-digit' } : {}) })
  return full || days.value > 1 ? (date.getMonth() + 1) + '/' + date.getDate() + ' ' + time : time
}

/** 横轴按首尾实测时刻排布，失败位置断线，用独立标记表示，不将失败绘为 0 ms。 */
const chart = computed(() => {
  const samples = points.value
  const start = samples[0]?.[0] ?? 0
  const end = samples.at(-1)?.[0] ?? start
  const max = samples.reduce((m, [, ms]) => Math.max(m, ms ?? 0), 1)
  const step = Math.max(1, Math.ceil(max / 3 / 5) * 5)
  const marks = samples.map(([time, ms]) => ({
    x: end === start ? 295 : 54 + 480 * (time - start) / (end - start),
    y: ms == null ? 127 : 116 - ms / (3 * step) * 101,
    time, ms,
  }))
  let line = '', fill = '', first = 0
  marks.forEach(({ x, y, ms }, i) => {
    if (ms == null) return
    const begin = marks[i - 1]?.ms == null
    if (begin) first = x
    const segment = (begin ? 'M' : 'L') + x + ',' + y
    line += segment
    fill += segment
    if (marks[i + 1]?.ms == null) fill += 'V116H' + first + 'Z'
  })
  return { marks, start, end, line, fill, step }
})
const hovered = ref<number>()
const point = computed(() => hovered.value == null ? undefined : chart.value.marks[hovered.value])
watch(points, () => { hovered.value = undefined })

/** 按采样时间二分定位最近的点，避免大量样本时每次鼠标移动遍历整个窗口。 */
function inspect(event: PointerEvent) {
  const rect = (event.currentTarget as SVGElement).getBoundingClientRect()
  const x = (event.clientX - rect.left) * 548 / rect.width
  const marks = chart.value.marks
  let lo = 0, hi = marks.length - 1
  while (lo < hi) {
    const mid = (lo + hi) >>> 1
    if (marks[mid].x < x) lo = mid + 1
    else hi = mid
  }
  hovered.value = lo > 0 && x - marks[lo - 1].x < marks[lo].x - x ? lo - 1 : lo
}
</script>

<template>
  <Teleport to=".shell">
    <dialog ref="dialog" aria-labelledby="quality-heading" class="quality" @cancel.prevent="emit('close')">
      <header>
        <span class="symbol"><ChartNoAxesCombined :size="19" /></span>
        <h2 id="quality-heading">{{ t('节点质量分析', 'Node quality') }}</h2>
        <RetentionDialog scope="nodeQualityRetentionDays" />
        <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="emit('close')"><X :size="18" /></button>
      </header>
      <div class="filters">
        <div class="node">
          <img v-if="identity?.src" :src="identity.src" alt="" width="22" height="22" />
          <select v-model="selected" :aria-label="t('分析节点', 'Proxy to analyze')" :title="nodeTitle(selected, store.nodeNote(selected))">
            <optgroup v-if="options.pinned.length" :label="t('★ 已收藏', '★ Favorites')">
              <option v-for="name in options.pinned" :key="name" :value="name">{{ identities.get(name)?.label ?? name }}</option>
            </optgroup>
            <optgroup v-if="options.pinned.length && options.rest.length" :label="t('其他节点', 'Other proxies')">
              <option v-for="name in options.rest" :key="name" :value="name">{{ identities.get(name)?.label ?? name }}</option>
            </optgroup>
            <template v-else-if="!options.pinned.length">
              <option v-for="name in names" :key="name" :value="name">{{ identities.get(name)?.label ?? name }}</option>
            </template>
          </select>
          <NodeFavorite :name="selected" />
        </div>
        <div class="ranges" role="group" :aria-label="t('统计时段', 'Period')">
          <button v-for="n in ranges" :key="n" :aria-pressed="days === n" @click="days = n">
            {{ n === 1 ? t('24 小时', '24 hours') : t(n + ' 天', n + ' days') }}
          </button>
        </div>
      </div>
      <div v-if="loading" class="empty" role="status">{{ t('正在读取测速历史…', 'Loading test history…') }}</div>
      <div v-else-if="error" class="empty" role="alert">
        {{ error }} <button class="link" @click="refresh()">{{ t('重试', 'Retry') }}</button>
      </div>
      <div v-else-if="!points.length" class="empty">
        <ChartNoAxesCombined :size="32" />
        <h3>{{ t('此时段暂无测速记录', 'No tests in this period') }}</h3>
        <p>{{ t('在本组进行单次或批量测速后，可查看历史结果。', 'Run a single or batch test in this group to see results.') }}</p>
      </div>
      <template v-else>
        <dl aria-live="polite">
          <div><dt>{{ t('最近延迟', 'Last delay') }}</dt>
            <dd>{{ summary.last ?? t('失败', 'Failed') }}<small v-if="summary.last != null">ms</small></dd></div>
          <div><dt>{{ t('平均延迟', 'Average') }}</dt>
            <dd>{{ summary.mean ?? '—' }}<small v-if="summary.mean != null">ms</small></dd></div>
          <div :title="t('成功样本的延迟标准差，至少需要两次成功测速', 'Standard deviation of at least two successful tests')">
            <dt>{{ t('延迟波动', 'Std. deviation') }}</dt>
            <dd>{{ summary.variation ?? '—' }}<small v-if="summary.variation != null">ms</small></dd></div>
          <div><dt>{{ t('测速成功率', 'Success rate') }}</dt>
            <dd :class="{ all: !summary.failures, none: !summary.count }">{{ summary.success }}<small>%</small></dd></div>
        </dl>
        <div class="chart-title">
          <h3>{{ t('延迟趋势', 'Delay trend') }}</h3>
          <span v-if="summary.failures" class="fail">{{ t('失败 ' + summary.failures + ' 次', summary.failures + ' failed') }}</span>
        </div>
        <div class="quality-chart">
          <svg viewBox="0 0 548 155" role="img" :aria-label="t('延迟趋势，单位毫秒', 'Delay in milliseconds')"
            @pointermove="inspect" @pointerleave="hovered = undefined">
            <defs><linearGradient id="quality-fill" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="var(--brand)" stop-opacity=".21"/>
              <stop offset="100%" stop-color="var(--brand)" stop-opacity=".01"/>
            </linearGradient></defs>
            <g v-for="i in [0,1,2,3]" :key="i" :transform="'translate(0 ' + (116 - 101 * i / 3) + ')'">
              <text x="45" y="4" text-anchor="end">{{ i * chart.step }} ms</text>
              <path d="M54 0H534" stroke="var(--line)" stroke-dasharray="4 4"/>
            </g>
            <g :class="{ 'trend-reveal': revealTrend }">
              <path :d="chart.fill" fill="url(#quality-fill)" />
              <path :d="chart.line" stroke="var(--brand)" stroke-width="2" fill="none" stroke-linejoin="round" />
              <template v-for="(mark, i) in chart.marks" :key="i">
                <circle v-if="mark.ms == null || points.length < 45 || i === points.length - 1 ||
                  (chart.marks[i-1]?.ms == null && chart.marks[i+1]?.ms == null)" :cx="mark.x" :cy="mark.y"
                  :class="{ missed: mark.ms == null }"
                  :r="mark.ms == null ? 3.5 : 2.7" :fill="mark.ms == null ? 'var(--warning)' : 'var(--brand)'"/>
              </template>
            </g>
            <template v-if="point">
              <path :d="'M'+point.x+' 10V129'" stroke="var(--quiet)" stroke-dasharray="3 3" />
              <circle :cx="point.x" :cy="point.y" r="5" stroke="var(--card)" stroke-width="2"
                :fill="point.ms == null ? 'var(--warning)' : 'var(--brand)'"/>
            </template>
            <text v-if="chart.start === chart.end" text-anchor="middle" x="295" y="148">{{ stamp(chart.start) }}</text>
            <template v-else>
              <text x="54" y="148">{{ stamp(chart.start) }}</text>
              <text v-if="chart.end - chart.start > 120000" x="294" y="148" text-anchor="middle">{{ stamp((chart.start + chart.end) / 2, false) }}</text>
              <text x="534" y="148" text-anchor="end">{{ stamp(chart.end) }}</text>
            </template>
          </svg>
          <div v-if="point" class="tip" :style="{ left: Math.min(79, Math.max(21, point.x * 100 / 548)) + '%' }">
            {{ stamp(point.time) }} · {{ point.ms == null ? t('失败', 'Failed') : point.ms + ' ms' }}
          </div>
        </div>
        <div class="records">
          <span>{{ t('共测速 ' + points.length + ' 次 · 成功 ' + summary.count + ' 次', points.length + ' tests · ' + summary.count + ' successful') }}</span>
          <span v-if="summary.lastFailure">{{ t('最近失败', 'Last failure') }} · {{ stamp(summary.lastFailure) }}</span>
        </div>
        <div class="target">{{ t('测速目标', 'Test target') }}
          <select v-if="series.length > 1" v-model="target" :aria-label="t('测速目标', 'Test target')">
            <option v-for="(item, i) in series" :key="i" :value="i">{{ targetName(item) }} · {{ stamp(item.points.at(-1)![0]) }}</option>
          </select>
          <span v-else-if="current">{{ targetName(current) }}</span>
        </div>
      </template>
      <footer>
        <button class="clear" :disabled="clearing" @click="confirm?.showModal()"><Trash2 :size="15" />{{ t('清空测速历史', 'Clear test history') }}</button>
        <Button v-if="canSelect" class="apply-node" :disabled="chosen || store.busy" @click="emit('choose', selected)">
          {{ chosen ? t('当前已选', 'Selected') : t('使用此节点', 'Use this proxy') }}
        </Button>
        <Button v-else variant="outline" @click="emit('close')">{{ t('关闭', 'Close') }}</Button>
      </footer>
    </dialog>
    <dialog ref="confirm" class="confirm" aria-labelledby="clear-quality-title" @cancel="clearing && $event.preventDefault()">
      <h2 id="clear-quality-title">{{ t('清空测速历史？', 'Clear test history?') }}</h2>
      <p>{{ t('将删除当前订阅所有策略组和节点的测速历史，无法恢复。其他订阅、连接记录和流量统计不受影响。',
        'This permanently removes test history for every group and proxy in this profile. Other profiles, connections and traffic are unaffected.') }}</p>
      <footer>
        <Button variant="outline" autofocus :disabled="clearing" @click="confirm?.close()">{{ t('取消', 'Cancel') }}</Button>
        <Button variant="destructive" :disabled="clearing" @click="clearHistory">{{ t('确认清空', 'Clear history') }}</Button>
      </footer>
    </dialog>
  </Teleport>
</template>

<style scoped>
dialog {
  width: min(610px, 94vw);
  margin: auto;
  max-height: 92dvh;
  overflow: auto;
  background: var(--card);
  color: var(--ink);
  padding: 20px 24px;
  border-radius: var(--r);
  border: 1px solid var(--line);
  box-shadow: 0 16px 54px #10285530;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
dialog::backdrop { background: #0c193e45; backdrop-filter: blur(2px); }
header, footer, .filters, .node, .ranges, .records, .chart-title, .target, .clear, .fail {
  display: flex;
  align-items: center;
  gap: 9px;
}
.symbol { background: var(--tint); padding: 8px; border-radius: 10px; color: var(--brand); }
h2 { font-size: 17px; font-weight: 650; flex: 1; }
h3 { font-size: 14px; font-weight: 600; color: var(--ink); }
.filters, .records, .chart-title { justify-content: space-between; flex-wrap: wrap; }
.filters { margin: 17px 0; }
.node {
  min-width: 0;
  flex: 1 1 180px;
  border: 1px solid var(--line);
  padding: 0 10px;
  border-radius: 10px;
  font-weight: 550;
}
.node img { border-radius: 50%; box-shadow: 0 0 0 1px var(--line); }
select { background: var(--card); color: var(--ink); min-width: 0; text-overflow: ellipsis; cursor: pointer; }
.node select { flex: 1; height: 37px; }
.ranges { background: var(--subtle); border-radius: 10px; padding: 3px; gap: 2px; }
.ranges button { padding: 6px 12px; border-radius: 8px; color: var(--body); white-space: nowrap; }
.ranges button[aria-pressed=true] {
  background: var(--card);
  color: var(--brand);
  box-shadow: 0 2px 6px #14275418;
  font-weight: 550;
}
.link, .ranges button:hover { color: var(--brand); }
dl { display: grid; grid-template-columns: repeat(4, 1fr); background: var(--subtle); border-radius: 12px; padding: 14px 0; }
dl div { padding: 0 14px; }
dl div + div { border-left: 1px solid var(--line); }
dt, .records, .target, .fail { font-size: 12px; color: var(--quiet); }
dd { margin: 3px 0 0; font-size: 21px; font-weight: 620; }
dd small { font-size: 12px; font-weight: 450; margin-left: 3px; }
dl div:first-child dd { color: var(--brand); }
.all { color: var(--positive); }
.none, .clear:hover { color: var(--warning); }
.chart-title { margin-top: 18px; }
.fail::before { content: ''; width: 7px; height: 7px; border-radius: 50%; background: var(--warning); }
.quality-chart { position: relative; margin: 6px 0 9px; }
@media (prefers-reduced-motion: no-preference) {
  .trend-reveal { animation: reveal-history .42s ease-out; }
  .trend-reveal .missed { animation: show-miss .22s .35s ease-out backwards; }
}
@keyframes reveal-history {
  from { clip-path: inset(0 100% 0 0); }
  to { clip-path: inset(0); }
}
@keyframes show-miss {
  from { opacity: 0; }
}
.quality-chart svg { width: 100%; display: block; color: var(--quiet); fill: currentColor; font-size: 11px; }
.tip {
  pointer-events: none;
  position: absolute;
  top: 0;
  transform: translateX(-50%);
  padding: 4px 9px;
  box-shadow: 0 2px 14px #15295018;
  color: var(--body);
  font-size: 12px;
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 8px;
  white-space: nowrap;
}
.target { margin-top: 5px; }
.target span, .target select { max-width: 75%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.empty { min-height: 305px; display: grid; place-items: center; align-content: center; gap: 8px; color: var(--quiet); }
.empty svg { color: var(--brand); }
footer { margin-top: 17px; padding-top: 14px; border-top: 1px solid var(--line); justify-content: flex-end; }
.clear { margin-right: auto; color: var(--quiet); padding: 6px 0; }
.quality .apply-node[data-slot] { color: #fff; background: var(--ocean-blue); }
.quality .apply-node[data-slot]:enabled:hover { filter: brightness(1.08); }
.quality .apply-node[data-slot]:disabled { background: var(--tint); color: var(--brand); opacity: 1; }
.confirm { width: min(420px, 92vw); }
.confirm p { margin-top: 12px; color: var(--body); }
.confirm button:last-child { background: #c43940; color: white; }
@media (max-width: 540px) {
  dialog { padding: 15px; }
  header { flex-wrap: wrap; }
  dl { grid-template-columns: 1fr 1fr; row-gap: 10px; }
  dl div:nth-child(3) { border: 0; }
  .ranges { flex-wrap: wrap; }
  .ranges button { padding-inline: 8px; }
}
</style>
