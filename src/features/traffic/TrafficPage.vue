<script setup lang="ts">
import { computed, ref, onUnmounted, watch } from 'vue'
import {
  ChevronLeft,
  ChevronRight,
  Monitor,
  Globe2,
  Network,
  ArrowUp,
  ArrowDown,
  Trash2,
  ChartNoAxesColumn,
} from '@lucide/vue'
import { t, locale, clientError } from '@/lib/i18n'
import { appInfo } from '@/lib/appLogo'
import AppIcon from '@/components/AppIcon.vue'
import { useTraffic, bytes, type Hour } from './store'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { client } from '@/services/client'
import RetentionDialog from '@/components/RetentionDialog.vue'
import { useNotice } from '@/composables/useNotice'
import { Button } from '@/components/ui/button'

type Period = 'day' | 'week' | 'month'
const options = [
  { id: 'day', zh: '日', en: 'Day' },
  { id: 'week', zh: '周', en: 'Week' },
  { id: 'month', zh: '月', en: 'Month' },
] as const
const traffic = useTraffic()
const { config } = useSubscriptionStore()
const { notify } = useNotice()
const retentionDays = computed(() => config.get('trafficRetentionDays'))
const dialog = ref<HTMLDialogElement>()
const clearing = ref(false)
const clearError = ref('')
/** 清空范围为本机全部统计，确认前不提交命令。 */
function confirmClear() {
  clearError.value = ''
  dialog.value?.showModal()
}

/** 等待内核确认重置完成后再刷新界面，避免上一次采样结果重新填充。 */
async function clearHistory() {
  if (clearing.value) return
  clearing.value = true
  clearError.value = ''
  try {
    await client({ action: 'clearTraffic' })
    await traffic.poll(true)
    dialog.value?.close()
    notify(t('已清除流量统计', 'Traffic history cleared'))
  } catch (e) {
    clearError.value =
      e instanceof Error
        ? e.message
        : t('清除失败，请重试', 'Could not clear traffic history. Try again.')
  } finally {
    clearing.value = false
  }
}
const period = ref<Period>('day')
const offset = ref(0)
const plot = ref<HTMLElement>()
const rankings = ref<HTMLElement>()

/** 切换到另一种统计周期时回到当前日、周或月。 */
function choosePeriod(next: Period) {
  period.value = next
  offset.value = 0
}
const now = ref(Date.now())
// 当天跨过零点时自动重算日历区间。
const timer = window.setInterval(() => {
  now.value = Date.now()
}, 30000)
onUnmounted(() => {
  window.clearInterval(timer)
  traffic.show()
})

/** 周从本地周一开始，月使用自然月。按当地日期递增以兼容夏令时。 */
function dates(n: number) {
  const d = new Date(now.value)
  d.setHours(0, 0, 0, 0)
  const p = period.value
  if (p === 'month') d.setMonth(d.getMonth() + n, 1)
  else d.setDate(d.getDate() + (p === 'week' ? 7 * n - ((d.getDay() + 6) % 7) : n))
  const end = new Date(d)
  if (p === 'month') end.setMonth(d.getMonth() + 1)
  else end.setDate(d.getDate() + (p === 'week' ? 7 : 1))
  return { start: d.getTime() / 1000, end: end.getTime() / 1000 }
}
const limit = computed(
  () => (Math.floor(now.value / 3600000) - (retentionDays.value * 24 - 1)) * 3600,
)
const range = computed(() => dates(offset.value))
const back = computed(() => range.value.start > limit.value)
watch(limit, () => {
  if (range.value.start < limit.value) offset.value = 0
})
watch([() => range.value.start, () => range.value.end], () => traffic.show(range.value), {
  immediate: true,
})
const zh = computed(() => locale.value === 'zh')
/** 仅格式化界面上的自然日，不改变归档的 Unix 时间。 */
function date(s: number, options: Intl.DateTimeFormatOptions) {
  return new Date(s * 1000).toLocaleDateString(zh.value ? 'zh-CN' : 'en-US', options)
}
const title = computed(() => {
  const { start, end } = range.value
  const short = { month: 'short', day: 'numeric' } as const
  if (period.value === 'month') return date(start, { year: 'numeric', month: 'long' })
  if (period.value === 'week') return date(start, short) + ' – ' + date(end - 1, short)
  return date(start, { ...short, weekday: 'short' })
})
const current = computed(() =>
  offset.value === 0
    ? period.value === 'day'
      ? t('今天', 'Today')
      : period.value === 'week'
        ? t('本周', 'This week')
        : t('本月', 'This month')
    : period.value === 'day' && offset.value === -1
      ? t('昨天', 'Yesterday')
      : String(new Date(range.value.start * 1000).getFullYear()),
)
const error = computed(
  () =>
    traffic.failure ||
    (traffic.live?.statsError
      ? clientError(traffic.live.statsError)
      : traffic.live?.stats?.failed
        ? t('流量统计不可用')
        : ''),
)
const hours = computed(() => traffic.live?.stats?.hours ?? [])
const loading = computed(() => !traffic.live?.stats?.hours && !error.value)
const totals = computed(() => {
  const result = { up: 0, down: 0, direct: 0, proxy: 0 }
  for (const { data } of hours.value)
    for (const key of Object.keys(result) as (keyof typeof result)[]) result[key] += data[key]
  return result
})
const total = computed(() => totals.value.up + totals.value.down)
// 只消费切换时段后的第一份快照，空数据、读取失败及后续轮询均不重播。
let changedPeriod = false
watch([period, offset], () => { changedPeriod = true })
watch([() => traffic.live, () => traffic.failure], () => {
  if (!changedPeriod) return
  changedPeriod = false
  if (error.value || !total.value || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const stacks = plot.value?.querySelectorAll('.stack')
  stacks?.forEach((bar, i) => {
    bar.animate([{ transform: 'scaleY(0)' }, { transform: 'scaleY(1)' }], {
      duration: 310, delay: i * Math.min(20, 140 / stacks.length), easing: 'ease-out', fill: 'backwards',
    })
  })
  // 排行区最多高 480px，仅播放首屏的进度条，避免为大量域名创建动画。
  rankings.value?.querySelectorAll('li:nth-child(-n+10) .track i').forEach(bar => {
    bar.animate([{ transform: 'scaleX(0)' }, { transform: 'scaleX(1)' }], { duration: 410, easing: 'ease-out' })
  })
}, { flush: 'post' })
const share = computed(() => (total.value ? Math.round((totals.value.proxy / total.value) * 100) : 0))
/** 已结束但未采样到的短连接仅显示为未归类，不归入直连或代理。 */
function unknown(v: Pick<Hour, 'up' | 'down' | 'proxy' | 'direct'>) {
  return Math.max(0, v.up + v.down - v.proxy - v.direct)
}
const legend = computed(() => [
  { label: t('代理', 'Proxy'), value: totals.value.proxy, color: 'var(--brand)' },
  { label: t('直连'), value: totals.value.direct, color: 'var(--mint)' },
  ...(unknown(totals.value)
    ? [{ label: t('未归类', 'Other'), value: unknown(totals.value), color: 'var(--other)' }]
    : []),
])
const ring = computed(() => {
  const base = Math.max(total.value, 1)
  const a = (totals.value.proxy * 100) / base
  const b = a + (totals.value.direct * 100) / base
  return total.value
    ? `conic-gradient(var(--brand) 0 ${a}%,var(--mint) ${a}% ${b}%,var(--other) ${b}% 100%)`
    : 'var(--line)'
})

/** 日视图按小时，周和月按本地自然日分桶。柱体、提示和汇总使用同一份数据。 */
const bars = computed(() => {
  const { start, end } = range.value
  const day = period.value === 'day'
  const result = []
  for (let s = start; s < end;) {
    const next = new Date(s * 1000)
    if (day) next.setTime(next.getTime() + 3600000)
    else next.setDate(next.getDate() + 1)
    const until = next.getTime() / 1000
    const label = day
      ? String(new Date(s * 1000).getHours()).padStart(2, '0')
      : date(s, period.value === 'week' ? { weekday: 'short' } : { day: 'numeric' })
    const values = hours.value.filter((r) => r.time >= s && r.time < until)
    let direct = 0,
      proxy = 0,
      other = 0
    for (const { data } of values) {
      direct += data.direct
      proxy += data.proxy
      other += unknown(data)
    }
    const size = direct + proxy + other
    const tooltip = [
      day ? label + ':00' : date(s, { month: 'short', day: 'numeric' }),
      bytes(size),
      t('代理', 'Proxy') + ' ' + bytes(proxy),
      t('直连') + ' ' + bytes(direct),
    ]
    if (other) tooltip.push(t('未归类', 'Other') + ' ' + bytes(other))
    result.push({ s, label, proxy, direct, other, size, tooltip: tooltip.join(' · ') })
    s = until
  }
  return result
})
const peak = computed(() => Math.max(...bars.value.map((b) => b.size), 0))
const columns = computed(
  () =>
    [
      { key: 'apps', title: t('应用', 'Apps'), icon: Monitor },
      { key: 'hosts', title: t('域名', 'Domains'), icon: Globe2 },
      { key: 'nodes', title: t('节点', 'Nodes'), icon: Network },
    ] as const,
)
/** 应用按标识跨小时汇总。域名与节点仍按原名统计。 */
const ranks = computed(() =>
  columns.value.map((col) => {
    const totals = new Map<string, { id: string; name: string; value: number }>()
    for (const { data } of hours.value) {
      for (const [key, n] of Object.entries(data[col.key])) {
        const label = data.appLabels && Object.hasOwn(data.appLabels, key) ? data.appLabels[key] : undefined
        const app = col.key === 'apps'
          ? appInfo(label?.process ?? key, label?.name, label ? key : undefined)
          : undefined
        const id = app?.id ?? key
        const item = totals.get(id)
        if (item) item.value += n
        else totals.set(id, { id, name: app?.name || key, value: n })
      }
    }
    const items = [...totals.values()].sort((a, b) => b.value - a.value)
    return { ...col, items, top: items[0]?.value || 1 }
  }),
)
</script>
<template>
  <div class="range-tools">
    <div class="segments" role="group" :aria-label="t('统计周期', 'Period')">
      <button
        v-for="item in options"
        :key="item.id"
        :aria-pressed="period === item.id"
        @click="choosePeriod(item.id)"
      >
        {{ t(item.zh, item.en) }}
      </button>
    </div>
    <div class="history-actions">
      <RetentionDialog scope="trafficRetentionDays" />
      <button class="clear-history" @click="confirmClear" aria-haspopup="dialog">
        <Trash2 :size="15" />{{ t('清除统计', 'Clear history') }}
      </button>
    </div>
  </div>
  <dialog
    ref="dialog"
    class="confirm-clear"
    aria-labelledby="clear-title"
    aria-describedby="clear-desc"
    @cancel="clearing && $event.preventDefault()"
  >
    <h2 id="clear-title">{{ t('清除全部流量统计？', 'Clear all traffic history?') }}</h2>
    <p id="clear-desc">
      {{
        zh
          ? `将清除本机近 ${retentionDays} 天的流量记录，以及应用、域名和节点排行。此操作无法撤销，不影响当前连接和订阅。`
          : `This permanently clears the last ${retentionDays} days of traffic, app, domain and node statistics on this device. Connections and profiles stay intact.`
      }}
    </p>
    <p v-if="clearError" role="alert">{{ clearError }}</p>
    <footer>
      <Button autofocus variant="outline" :disabled="clearing" @click="dialog?.close()">{{
        t('取消', 'Cancel')
      }}</Button>
      <Button class="remove" :disabled="clearing" @click="clearHistory">{{
        clearing ? t('正在清除…', 'Clearing…') : t('确认清除', 'Clear all')
      }}</Button>
    </footer>
  </dialog>
  <p v-if="error" role="alert">{{ error }}</p>
  <section class="panel overall" :aria-busy="loading">
    <div class="summary-col">
      <div class="dates">
        <div>
          <h2>{{ current }}</h2>
          <p>{{ title }}</p>
        </div>
        <div class="step">
          <button :disabled="!back" :aria-label="t('上一时段', 'Previous period')" @click="offset--">
            <ChevronLeft :size="17" />
          </button>
          <button :disabled="offset >= 0" :aria-label="t('下一时段', 'Next period')" @click="offset++">
            <ChevronRight :size="17" />
          </button>
        </div>
      </div>
      <div class="summary-values">
        <div>
          <strong class="big">{{ loading ? '—' : bytes(total) }}</strong>
          <div class="volumes">
            <ArrowDown :size="14" />{{ bytes(totals.down) }}<ArrowUp :size="14" />{{ bytes(totals.up) }}
          </div>
        </div>
        <div class="donut" :style="{ background: ring }">
          <div>
            <b>{{ share }}%</b>{{ t('代理', 'Proxy') }}
          </div>
        </div>
      </div>
      <div class="legend">
        <div v-for="l in legend" :key="l.label">
          <span><i :style="{ background: l.color }" />{{ l.label }}</span
          ><b>{{ bytes(l.value) }}</b>
        </div>
      </div>
    </div>
    <div class="traffic-plot">
      <div class="traffic-axis">
        <span>{{ peak ? bytes(peak) : '' }}</span><span>{{ peak ? bytes(peak / 2) : '' }}</span
        ><span>0</span>
      </div>
      <div ref="plot" class="traffic-bars">
        <div v-if="!total" class="zero">
          <ChartNoAxesColumn :size="24" />{{
            loading ? t('读取中…', 'Loading…') : t('该时段暂无流量', 'No traffic in this period')
          }}
        </div>
        <div
          v-for="(bar, index) in bars"
          :key="bar.s"
          class="bar"
          :title="bar.tooltip"
          :aria-label="bar.tooltip"
        >
          <div v-if="bar.size" class="stack" :style="{ height: (100 * bar.size) / peak + '%' }">
            <i :style="{ flex: bar.other, background: 'var(--other)' }"></i>
            <i :style="{ flex: bar.direct, background: 'var(--mint)' }"></i>
            <i :style="{ flex: bar.proxy, background: 'var(--brand)' }"></i>
          </div>
          <span v-if="period === 'week' || index % (period === 'day' ? 3 : 5) === 0">{{
            bar.label
          }}</span>
        </div>
      </div>
    </div>
  </section>
  <div ref="rankings" class="ranks">
    <section v-for="col in ranks" :key="col.key" class="panel rank">
      <h2><component :is="col.icon" :size="17" />{{ col.title }}</h2>
      <div v-if="!col.items.length" class="blank">
        {{ loading ? t('读取中…', 'Loading…') : t('暂无记录', 'No records') }}
      </div>
      <ol v-else>
        <li v-for="{ id, name, value } in col.items" :key="id">
          <span v-if="col.key === 'apps'" class="avatar" aria-hidden="true">
            <AppIcon :app-id="id" :name="name" />
          </span>
          <div class="row">
            <div>
              <span :title="name">{{
                col.key === 'nodes' && name === 'DIRECT' ? t('直连') : name
              }}</span><b>{{ bytes(value) }}</b>
            </div>
            <div class="track"><i :style="{ width: (value / col.top) * 100 + '%' }" /></div>
          </div>
        </li>
      </ol>
    </section>
  </div>
  <p class="notes">
    {{
      t(
        '只统计经过 Clash Bee 的流量。短连接可能无法归类，排行榜仅显示已识别的流量。',
        'Only traffic through Clash Bee is counted. Rankings exclude unattributed traffic from short connections.',
      )
    }}
  </p>
</template>
<style scoped>
.range-tools {
  gap: 16px;
  flex-wrap: wrap;
}
.history-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-left: auto;
}
.clear-history {
  font-size: 13px;
  font-weight: 500;
  display: flex;
  align-items: center;
  gap: 7px;
  border-radius: 10px;
  padding: 8px 13px;
  background: var(--card);
  color: var(--body);
  border: 1px solid var(--line);
}
.clear-history:hover {
  color: #dc455b;
}
.confirm-clear {
  margin: auto;
  padding: 24px;
  width: min(410px, 90vw);
  border-radius: var(--r);
  border: 1px solid var(--line);
  background: var(--card);
  color: var(--ink);
  box-shadow: 0 12px 48px #13235625;
}
.confirm-clear::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
.confirm-clear p {
  font-size: 14px;
  color: var(--body);
  margin-top: 12px;
  line-height: 1.75;
}
.confirm-clear p[role='alert'] {
  color: #e15161;
}
.confirm-clear footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
  margin-top: 22px;
}
.confirm-clear .remove[data-slot='button'] {
  background: #cd354b;
  color: #fff;
}
.confirm-clear .remove[data-slot='button']:hover {
  background: #b12a40;
  color: #fff;
}
.range-tools,
.dates,
.step,
.step button,
.summary-values,
.volumes,
.legend,
.legend span,
.rank h2,
.row > div:first-child,
li {
  display: flex;
  align-items: center;
}
.range-tools,
.dates,
.summary-values,
.row > div:first-child {
  justify-content: space-between;
}
.notes,
.blank,
.zero,
.dates p,
.volumes,
.legend span,
.traffic-axis,
.bar span {
  color: var(--quiet);
  font-size: 12px;
}
.legend span {
  gap: 6px;
}
.range-tools .segments {
  width: 272px;
  background: var(--line);
}
[role='alert'] {
  color: #e15161;
}
.overall {
  --other: color-mix(in srgb, var(--quiet) 50%, var(--line));
  display: grid;
  grid-template-columns: minmax(266px, 32%) 1fr;
  gap: clamp(18px, 3vw, 48px);
  font-variant-numeric: tabular-nums;
}
.summary-col {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  gap: 20px;
}
.step {
  padding: 3px;
  gap: 2px;
  background: var(--subtle);
  border-radius: 11px;
}
.step button {
  width: 30px;
  height: 29px;
  justify-content: center;
  border-radius: 8px;
}
.step button:hover:not(:disabled) {
  background: var(--card);
  color: var(--brand);
}
.step button:disabled {
  opacity: 0.3;
  cursor: default;
}
.big {
  font-size: clamp(24px, 2.4vw, 36px);
  font-weight: 680;
  letter-spacing: -1px;
  line-height: 1.35;
}
.volumes {
  gap: 4px;
  margin-top: 3px;
}
.volumes svg:first-child {
  color: var(--brand);
}
.volumes svg:last-child {
  color: var(--mint);
  margin-left: 7px;
}
.donut {
  width: 72px;
  height: 72px;
  padding: 6px;
  border-radius: 50%;
  flex: none;
}
.donut > div {
  border-radius: 50%;
  background: var(--card);
  display: grid;
  place-content: center;
  text-align: center;
  height: 100%;
  font-size: 11px;
  color: var(--quiet);
}
.donut b {
  font-weight: 650;
  font-size: 15px;
  color: var(--ink);
}
.legend {
  gap: 8px;
}
.legend > div {
  padding: 10px;
  flex: auto;
  background: var(--subtle);
  border-radius: 12px;
}
.legend b {
  font-size: 13px;
  font-weight: 600;
  white-space: nowrap;
}
.legend i {
  width: 7px;
  height: 7px;
  border-radius: 100%;
}
.traffic-plot {
  display: flex;
  gap: 10px;
  min-height: 218px;
  padding: 11px 0 23px;
}
.traffic-axis {
  min-width: 32px;
  text-align: right;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  margin-block: -8px;
}
.traffic-axis,
.bar span {
  font-size: 11px;
}
.traffic-bars {
  position: relative;
  display: flex;
  flex: 1;
  background: repeating-linear-gradient(to bottom, var(--line) 0 1px, transparent 1px 25%);
  border-bottom: 1px solid var(--line);
}
.bar {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: flex-end;
  justify-content: center;
  position: relative;
}
.bar span {
  position: absolute;
  top: calc(100% + 7px);
  white-space: nowrap;
}
.stack {
  transform-origin: bottom;
  display: flex;
  flex-direction: column;
  width: 74%;
  max-width: 38px;
  min-height: 2px;
  border-radius: 5px 5px 2px 2px;
  overflow: hidden;
}
.bar:hover {
  background: color-mix(in srgb, var(--tint) 62%, transparent);
}
.blank,
.zero {
  display: grid;
  place-content: center;
  justify-items: center;
  gap: 8px;
}
.zero {
  position: absolute;
  inset: 0;
  pointer-events: none;
}
.ranks {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--gap);
}
.rank {
  padding: 20px;
}
.rank h2 {
  font-size: 15px;
  gap: 8px;
  margin-bottom: 8px;
}
.rank h2 svg {
  color: var(--brand);
}
.blank {
  height: 125px;
}
ol {
  max-height: clamp(208px, 35vh, 480px);
  overflow-y: auto;
  padding-right: 3px;
}
li {
  gap: 10px;
  padding-block: 12px;
}
li + li {
  border-top: 1px solid var(--divider);
}
.avatar {
  width: 30px;
  height: 30px;
  background: var(--tint);
  display: grid;
  place-content: center;
  color: var(--brand);
  border-radius: 10px;
  flex: none;
  font-weight: 600;
}
.avatar img {
  width: 20px;
  height: 20px;
  object-fit: contain;
}
.avatar:has(img) {
  background: var(--subtle);
}
.row {
  flex: 1;
  min-width: 0;
  font-size: 13px;
}
.row > div:first-child {
  gap: 8px;
}
.row span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.row b {
  font-size: 12px;
  font-weight: 550;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.track {
  margin-top: 7px;
  background: var(--line);
  height: 4px;
  border-radius: 4px;
}
.track i {
  transform-origin: left;
  display: block;
  border-radius: inherit;
  height: 100%;
  background: var(--brand);
  min-width: 2px;
}
.notes {
  text-align: center;
}
@media (max-width: 950px) {
  .overall {
    grid-template-columns: 1fr;
  }
  .ranks {
    grid-template-columns: 1fr;
  }
  .summary-col {
    gap: 12px;
  }
}
</style>
