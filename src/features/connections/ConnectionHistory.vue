<script setup lang="ts">
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ArrowDown,
  ArrowUp,
  AppWindow,
  Cable,
  ChevronDown,
  Globe2,
  History,
  LoaderCircle,
  Network,
  RefreshCw,
  Search,
  Waypoints,
  X,
} from '@lucide/vue'
import { defaultPageSize, preferenceDefaults } from '@/types/globalConfig'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { bytes } from '@/features/traffic/store'
import { eventTime } from '@/features/logs/useLogHistory'
import { appInfo, processAliases } from '@/lib/appLogo'
import { details, duration, endpoint, route as classify, type Connection, type Row } from './snapshot'
import ListPager from '@/components/ListPager.vue'
import AppIcon from '@/components/AppIcon.vue'
import ConnectionFlow from './ConnectionFlow.vue'
import ReplayPlayer from './ReplayPlayer.vue'
import ReplayRange from './ReplayRange.vue'
import { connectionsAt, type ReplayResult, type ReplayOverview, type ReplayRangeValue } from './replay'
import { useReplaySegments } from './useReplaySegments'
import RuleExplanation from './RuleExplanation.vue'
import type { AppRoute } from '@/services/enhancements'
import type { Direction } from './flow'

/** 明细返回单条连接，图表返回同一进程、出口和目标的汇总。 */
interface RecordItem extends Connection {
  product: string
  count: number
  /** 只有日志的连接数。整组均未采样时不显示为实测零字节。 */
  logOnly: number
  started?: number
  seen?: number
}
interface Result {
  total: number
  targets: number
  download: number
  upload: number
  /** 计入总量但缺少可筛选连接明细的流量。 */
  extraDownload?: number
  extraUpload?: number
  page?: number
  pageSize?: number
  snapshot: number
  rows: RecordItem[]
  failed: boolean
}
const props = defineProps<{
  flow: boolean
  routing?: string
  routes?: Record<string, AppRoute>
  saving: boolean
}>()
const emit = defineEmits<{ route: [id: string | undefined, rows: Row[]] }>()
const preparing = ref(false)
const direction = defineModel<Direction>('direction', { required: true })
const store = useSubscriptionStore()
const { config } = store
const retention = computed(() => config.get('connectionRetentionDays'))
/** 历史页默认只看最近七天。用户改过起止日期后，刷新不再把窗口推到当天。 */
const defaultRangeDays = preferenceDefaults.connectionRetentionDays
const clock = ref(Date.now())
const from = ref('')
const until = ref('')
const followDefault = ref(true)
const query = ref('')
const protocol = ref('')
const route = ref('')
const expanded = ref('')
const list = ref<HTMLElement>()
const data = shallowRef<Result>()
/** 回放与普通历史分开存放，保留退出时要恢复的原始日期范围。 */
const replay = ref(false)
const segments = useReplaySegments()
const { overview: track, position, recording, detail, waiting, error: segmentError } = segments
const replayStart = ref<number>()
/** 筛选固定整个范围，明细分段的起止时间由播放位置决定。 */
const replayEnd = ref<number>()
const customRange = ref(false)
const speed = ref(4)
const replayPage = ref(1)
/** 按秒定位后再识别应用，避免为窗口内所有连接预先构建视图对象。 */
const activeRows = computed(() => {
  const second = (track.value?.start ?? 0) + position.value * 1000
  const matches = connectionsAt(recording.value?.rows ?? [], second)
  return matches.map(r => ({
    app: appInfo(r.process, r.product, r.appId),
    item: {
      id: String(r.id), metadata: { host: r.host, process: r.process, network: r.network },
      chains: [r.node], download: 0, upload: 0,
    },
    target: r.host,
    protocol: r.network,
    route: classify({ chains: [r.node] }),
    started: r.started,
    seen: r.seen,
    connections: 1,
  } satisfies Row & { seen: number }))
})
/** 顶部汇总与流向图采用相同的应用、出口、目标标识，始终包含列表的所有页。 */
const replayStats = computed(() => {
  const all = activeRows.value
  return [
    { icon: Cable, text: t('当时连接', 'Connections'), value: all.length },
    { icon: AppWindow, text: t('应用', 'Apps'), value: new Set(all.map(r => r.app.id)).size },
    { icon: Network, text: t('路由出口', 'Routes'), value: new Set(all.map(r => r.item.chains[0])).size },
    { icon: Globe2, text: t('目标域名 / IP', 'Hosts / IPs'), value: new Set(all.map(r => r.target)).size },
  ]
})
const replayPages = computed(() => Math.ceil(activeRows.value.length / defaultPageSize))
const replayRows = computed(() => activeRows.value.slice(
  (replayPage.value - 1) * defaultPageSize, replayPage.value * defaultPageSize,
))
watch(replayPages, n => { replayPage.value = Math.max(1, Math.min(n, replayPage.value)) })
watch(replayPage, () => { if (list.value) list.value.scrollTop = 0 })
const error = ref('')
const loading = ref(false)
const filtered = computed(
  () => !!(query.value.trim() || protocol.value || route.value || !followDefault.value),
)
const rangeStart = computed(() => dateKey(clock.value - retention.value * 86400000))
const rangeEnd = computed(() => dateKey(clock.value))
const rangeLabel = computed(() =>
  followDefault.value
    ? t(
        '近 ' + Math.min(defaultRangeDays, retention.value) + ' 天',
        'Last ' + Math.min(defaultRangeDays, retention.value) + ' days',
      )
    : from.value + ' – ' + until.value,
)
const page = ref(1)
const pageSize = computed(() => data.value?.pageSize ?? defaultPageSize)
const pages = computed(() => Math.ceil((data.value?.total ?? 0) / pageSize.value))
const start = computed(() => (page.value - 1) * pageSize.value)
let snapshot: number | undefined
let version = 0
let timer: number | undefined

/** 未知流量不参与流向图的权重，混合分组仅累计实测字节。 */
function project(records: RecordItem[]) {
  return records.map((value, index) => {
    const { metadata: m, started, seen, product } = value
    const unsampled = value.logOnly === value.count
    const item: Connection = {
      ...value,
      id: value.id ?? String(index),
      start: started != null ? new Date(started).toISOString() : undefined,
    }
    return {
      item,
      target: endpoint(m.host, m.destinationPort),
      app: appInfo(m.process ?? '', product, value.appId),
      started: started ?? 0,
      seen: seen ?? 0,
      connections: value.count,
      protocol: m.network ?? '',
      route: classify(item),
      down: unsampled ? undefined : value.download,
      up: unsampled ? undefined : value.upload,
    } satisfies Row & { seen: number }
  })
}
const rows = computed(() => project(data.value?.rows ?? []))
const observed = computed(() => t('最后观测', 'Last observed'))

/** 日期输入按本地日历读写，查询覆盖所选日期的完整一天。 */
function pad(n: number) {
  return String(n).padStart(2, '0')
}
function dateKey(ms: number) {
  const d = new Date(ms)
  return [d.getFullYear(), pad(d.getMonth() + 1), pad(d.getDate())].join('-')
}
function dayStart(value: string) {
  const [year, month, day] = value.split('-').map(Number)
  if (!year || !month || !day) return undefined
  return new Date(year, month - 1, day).getTime()
}
function nextDay(value: string) {
  const start = dayStart(value)
  if (start == null) return undefined
  const next = new Date(start)
  next.setDate(next.getDate() + 1)
  return next.getTime()
}
function shiftDate(value: string, days: number) {
  const start = dayStart(value)
  if (start == null) return value
  const next = new Date(start)
  next.setDate(next.getDate() + days)
  return dateKey(next.getTime())
}

/** 把查询窗口限制在保留期内，并保证开始日期不晚于结束日期。 */
function clampRange(now = clock.value) {
  const earliest = dateKey(now - retention.value * 86400000)
  const latest = dateKey(now)
  let start = from.value || shiftDate(latest, 1 - defaultRangeDays)
  let end = until.value || latest
  if (start < earliest) start = earliest
  if (start > latest) start = latest
  if (end < earliest) end = earliest
  if (end > latest) end = latest
  if (start > end) start = end
  from.value = start
  until.value = end
}

/** 默认窗口跟随当天滚动，覆盖最近七个自然日，且不超过当前保留期。 */
function applyDefaultRange(now = Date.now()) {
  clock.value = now
  followDefault.value = true
  until.value = dateKey(now)
  from.value = shiftDate(until.value, 1 - Math.min(defaultRangeDays, retention.value))
  clampRange(now)
}

/** 用户改过起止日期后固定该窗口，只在超出保留期时收回边界。 */
function editRange() {
  followDefault.value = false
  clock.value = Date.now()
  clampRange()
  refresh()
}

/** 清除手动定位和进度，下次查询由后端寻找最近有数据的时段。 */
function resetWindow() {
  segments.clear()
  replayStart.value = undefined
  replayEnd.value = undefined
  customRange.value = false
  position.value = 0
}

/** 清空搜索和协议、出口筛选，回放中保留所选范围，普通历史恢复默认日期。 */
function clearFilters() {
  query.value = ''
  protocol.value = ''
  route.value = ''
  if (!replay.value) applyDefaultRange()
  refresh()
}

applyDefaultRange()

/** 首次进入自动寻找最近的匹配记录，重新进入从原历史范围开始。 */
function toggleReplay() {
  replay.value = !replay.value
  resetWindow()
  refresh()
}

/** 确认后才替换播放器范围，不改变退出回放时要恢复的历史日期。 */
function changeRange(range: ReplayRangeValue) {
  segments.clear()
  replayStart.value = range.start
  replayEnd.value = range.end
  customRange.value = true
  position.value = 0
  refresh()
}

/** 分流与当前列表使用相同的日期范围、筛选条件和翻页快照。结束日期包含当天。 */
function currentFilter(next: number) {
  const keyword = query.value.trim()
  return {
    query: keyword,
    protocol: protocol.value,
    route: route.value,
    start: replayStart.value ?? dayStart(from.value),
    end: replayEnd.value ?? nextDay(until.value),
    replay: replay.value,
    replayStart: replayStart.value,
    aliases: processAliases(keyword),
    snapshot,
    page: next,
    flow: props.flow,
  }
}

/** 点击列表时才跨页取进程和出口，切换视图、筛选条件或订阅后忽略过期响应。 */
async function routeFromList(id: string) {
  if (preparing.value || props.saving) return
  const token = version
  const profile = store.activeId
  preparing.value = true
  try {
    const filter = { ...currentFilter(1), flow: true, routing: true }
    const result = await client<Result>({ action: 'connectionHistory', filter })
    if (token !== version || profile !== store.activeId) return
    const matches = project(result.rows).filter((row) => row.app.id === id)
    if (matches.length) emit('route', id, matches)
    else error.value = t('记录已变化，请刷新后重试。', 'Records changed. Refresh and retry.')
  } catch (e) {
    if (token === version) error.value = e instanceof Error ? e.message : t('无法读取连接历史', 'Unable to read connection history.')
  } finally {
    preparing.value = false
  }
}

/** 搜索、日期变更与视图切换使旧响应失效。翻页不让新连接挤走旧记录。 */
async function load(next = 1, delayed = false) {
  const token = ++version
  window.clearTimeout(timer)
  loading.value = true
  error.value = ''
  expanded.value = ''
  const filter = currentFilter(next)
  // 同一快照翻页时保留表格和汇总，等新页返回后一起替换，避免短暂闪出空白页。
  const paging = !filter.flow && !filter.replay && filter.snapshot != null && next !== page.value
  if (!paging) data.value = undefined
  segments.clear()
  async function fetchHistory() {
    try {
      if (filter.replay) {
        const result = await client<ReplayOverview>({ action: 'connectionHistory',
          filter: { ...filter, replayOverview: true } })
        if (token !== version) return
        replayPage.value = 1
        if (result.start != null && result.end != null) {
          replayStart.value = result.start
          replayEnd.value = result.end
          position.value = filter.replayStart == null
            ? result.firstActive ?? 0
            : Math.min(position.value, Math.ceil((result.end - result.start) / 1000) - 1)
          // 分段读取沿用首次查询时的筛选和快照，不让新连接混入回放。
          segments.install(result, (start, end) => client<ReplayResult>({
            action: 'connectionHistory',
            filter: { ...filter, start, end, replayStart: start, snapshot: result.snapshot },
          }))
        }
        return
      }
      const result = await client<Result>({ action: 'connectionHistory', filter })
      if (token !== version) return
      data.value = result
      snapshot = result.snapshot
      if (!filter.flow) page.value = result.page ?? 1
      if (paging && list.value) list.value.scrollTop = 0
      if (list.value) list.value.scrollTop = 0
    } catch (e) {
      if (token === version)
        error.value =
          e instanceof Error ? e.message : t('无法读取连接历史', 'Unable to read connection history.')
    } finally {
      if (token === version) loading.value = false
    }
  }
  if (delayed) timer = window.setTimeout(fetchHistory, 220)
  else await fetchHistory()
}

/** 手动刷新取最新记录；默认窗口会推进到当前时刻。筛选条件变化从第一页开始。 */
function refresh(delayed = false, slide = false) {
  clock.value = Date.now()
  if (slide && replay.value && !customRange.value) resetWindow()
  if (slide && followDefault.value) applyDefaultRange(clock.value)
  else clampRange(clock.value)
  snapshot = undefined
  page.value = 1
  void load(1, delayed)
}
watch(
  [query, protocol, route, retention],
  (values, old) => {
    if (replay.value && values[3] !== old[3]) resetWindow()
    refresh(!!old.length && values[0] !== old[0])
  },
  { immediate: true },
)
watch(
  () => props.flow,
  () => { if (!replay.value) void load(page.value) },
)
onScopeDispose(() => {
  ++version
  window.clearTimeout(timer)
})
</script>
<template>
  <div class="connections history bee-tools" :class="{ replay }">
    <section v-if="replay" class="summary panel" :aria-label="t('回放连接汇总', 'Replay summary')">
      <article v-for="stat in replayStats" :key="stat.text">
        <div><component :is="stat.icon" :size="16" />{{ stat.text }}</div>
        <strong>{{ recording ? stat.value : '—' }}</strong>
      </article>
    </section>
    <section v-else class="summary panel" :aria-label="t('历史连接汇总', 'Connection history summary')">
      <article>
        <div><Cable :size="16" />{{ t('历史连接', 'Connections') }}</div>
        <strong>{{ data?.total ?? '—' }}</strong><span>{{ rangeLabel }}</span>
      </article>
      <article>
        <div><ArrowDown :size="16" class="down" />{{ t('累计下载', 'Received') }}</div>
        <strong>{{ data ? bytes(data.download) : '—' }}</strong><span>{{
          data?.extraDownload
            ? t('其中无明细 ', 'Unattributed ') + bytes(data.extraDownload)
            : t('目标 → 应用', 'Host → App')
        }}</span>
      </article>
      <article>
        <div><ArrowUp :size="16" class="up" />{{ t('累计上传', 'Sent') }}</div>
        <strong>{{ data ? bytes(data.upload) : '—' }}</strong><span>{{
          data?.extraUpload
            ? t('其中无明细 ', 'Unattributed ') + bytes(data.extraUpload)
            : t('应用 → 目标', 'App → Host')
        }}</span>
      </article>
      <article>
        <div><Globe2 :size="16" />{{ t('目标域名 / IP', 'Host / IP') }}</div>
        <strong>{{ data?.targets ?? '—' }}</strong><span>{{
          t('按流量发生日期统计', 'By traffic date')
        }}</span>
      </article>
    </section>
    <section class="panel records" :aria-label="t('连接历史', 'Connection history')">
      <div class="tool-row toolbar">
        <label class="tool-grow connection-search"
          ><Search :size="16" /><input
            type="search"
            v-model="query"
            autocomplete="off"
            spellcheck="false"
            :aria-label="t('搜索连接历史', 'Search history')"
            :placeholder="replay ? t('搜索域名、应用、节点…', 'Search connections…')
              : t('搜索域名、IP、应用、进程、规则或节点', 'Search hosts, IPs, apps, rules or proxies')"
        /></label>
        <ReplayRange v-if="replay" :start="replayStart" :end="replayEnd"
          :days="retention" @apply="changeRange" />
        <div v-else class="range" role="group" :aria-label="t('流量日期', 'Traffic date')">
          <input
            v-model="from"
            type="date"
            :min="rangeStart"
            :max="until || rangeEnd"
            :aria-label="t('开始日期', 'Start date')"
            @focus="clock = Date.now()"
            @change="editRange"
          />
          <span aria-hidden="true">–</span>
          <input
            v-model="until"
            type="date"
            :min="from || rangeStart"
            :max="rangeEnd"
            :aria-label="t('结束日期', 'End date')"
            @focus="clock = Date.now()"
            @change="editRange"
          />
        </div>
        <select v-model="protocol" :aria-label="t('网络协议', 'Protocol')">
          <option value="">{{ t('全部协议', 'All protocols') }}</option>
          <option>TCP</option>
          <option>UDP</option>
        </select>
        <select v-model="route" :aria-label="t('出口类型', 'Route')">
          <option value="">{{ t('全部出口', 'All routes') }}</option>
          <option value="proxy">{{ t('代理', 'Proxy') }}</option>
          <option value="direct">{{ t('直连', 'Direct') }}</option>
          <option value="other">{{ t('其他', 'Other') }}</option>
        </select>
        <div class="sampling">
          <button
            class="tool-button"
            :aria-label="t('刷新', 'Refresh')"
            :title="t('刷新', 'Refresh')"
            :disabled="loading"
            @click="refresh(false, true)"
          >
            <RefreshCw :size="15" />
          </button>
        </div>
        <button class="tool-button machine" :aria-pressed="replay" @click="toggleReplay"
          :title="replay ? t('退出时光机', 'Exit time machine') : t('网络时光机', 'Time machine')">
          <History :size="16" />{{ t('时光机', 'Time machine') }}<X v-if="replay" :size="14" />
        </button>
      </div>
      <div v-if="data?.failed || track?.failed || recording?.failed" class="tool-row feedback tool-error" role="alert">
        {{
          t(
            '最近一次写入失败，连接历史可能不完整。',
            'The last write failed. History may be incomplete.',
          )
        }}
      </div>
      <div v-if="(loading && !data) || error || !(replay ? activeRows.length : rows.length)" class="vacant" role="status">
        <LoaderCircle v-if="loading || waiting" class="spinning" :size="25" /><History v-else :size="25" />
        <h2>
          {{
            loading || waiting
              ? t('读取中', 'Loading')
              : error || segmentError ||
                (replay && track
                  ? track.firstActive != null
                    ? t('这一秒没有匹配的连接', 'No matching connections in this second')
                    : t('此时段没有匹配的连接', 'No matching connections in this interval')
                  : filtered
                  ? t('没有匹配的连接', 'No matching connections')
                  : t('暂无连接历史', 'No connection history yet'))
          }}
        </h2>
        <button v-if="error || segmentError" class="tool-button" @click="refresh()">{{ t('重试', 'Retry') }}</button>
        <button
          v-else-if="!loading && !waiting && filtered && track?.firstActive == null"
          class="tool-button"
          @click="clearFilters"
        >
          {{ t('清除筛选', 'Clear filters') }}
        </button>
        <p v-else-if="!loading && !replay">
          {{
            t(
              '代理运行时自动记录采样到的连接，并从内核日志补充短连接。历史流量总数无法还原为连接明细。',
              'Connection samples and core logs capture activity while the proxy runs. Earlier traffic totals cannot be converted into connection history.',
            )
          }}
        </p>
      </div>
      <ConnectionFlow v-else-if="flow" :rows="replay ? activeRows : rows" :replay="replay" v-model:direction="direction" history paused
        :routing="routing" :routes="routes" :saving="saving" @route="emit('route', $event, rows)" />
      <template v-else-if="replay">
        <div class="scroll" ref="list">
          <table class="replay-table">
            <colgroup><col style="width: 21%" /><col style="width: 23%" /><col /><col style="width: 9%" /><col /><col /></colgroup>
            <thead>
              <tr>
                <th>{{ t('应用', 'App') }}</th><th>{{ t('目标域名 / IP', 'Host / IP') }}</th>
                <th>{{ t('路由出口', 'Route') }}</th><th>{{ t('协议', 'Protocol') }}</th>
                <th>{{ t('开始时间', 'Started') }}</th><th>{{ observed }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="row in replayRows" :key="row.item.id">
                <td :title="[row.app.name, row.app.process].filter(Boolean).join(' · ')"><div class="replay-app">
                  <AppIcon :app-id="row.app.id" :name="row.app.name" compact /><span>{{ row.app.name }}</span>
                </div></td>
                <td :title="row.target">{{ row.target || '—' }}</td>
                <td :class="row.route" :title="row.item.chains[0]">{{ row.item.chains[0] || '—' }}</td>
                <td>{{ row.protocol || '—' }}</td>
                <td :title="eventTime(row.started)">{{ eventTime(row.started).slice(11) }}</td>
                <td :title="eventTime(row.seen)">{{ eventTime(row.seen).slice(11) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <footer class="tool-row">
          <span class="tool-note">{{ (replayPage - 1) * defaultPageSize + 1 }}–{{ (replayPage - 1) * defaultPageSize + replayRows.length }} / {{ activeRows.length }}</span>
          <span class="tool-grow" />
          <ListPager v-if="replayPages > 1" v-model:page="replayPage" :last="replayPages" />
        </footer>
      </template>
      <template v-else>
        <div class="scroll" ref="list">
          <table>
            <colgroup>
              <col />
              <col class="route-col" />
              <col class="rate-col" />
              <col class="rate-col" />
              <col class="time-col" />
              <col class="history-action" />
            </colgroup>
            <thead>
              <tr>
                <th>{{ t('目标与应用', 'Target and app') }}</th>
                <th>{{ t('出口与规则', 'Route and rule') }}</th>
                <th class="numeric">{{ t('累计下载', 'Received') }}</th>
                <th class="numeric">{{ t('累计上传', 'Sent') }}</th>
                <th>{{ observed }}</th>
                <th :aria-label="t('应用分流', 'App routing')"></th>
              </tr>
            </thead>
            <tbody v-for="row in rows" :key="row.item.id" :class="{ marked: expanded === row.item.id }">
              <tr>
                <td>
                  <button
                    class="target"
                    :aria-expanded="expanded === row.item.id"
                    @click="expanded = expanded === row.item.id ? '' : row.item.id"
                  >
                    <ChevronDown :size="15" /><span
                      ><b :title="row.target">{{ row.target }}</b
                      ><small :title="row.item.metadata.process"
                        ><em v-if="row.protocol">{{ row.protocol }}</em
                        ><AppIcon :app-id="row.app.id" :name="row.app.name" compact />{{ row.app.name }}</small
                      ></span
                    >
                  </button>
                </td>
                <td>
                  <b :title="row.item.chains?.slice().reverse().join(' → ')">{{
                    row.route === 'direct' ? t('直连', 'Direct') : row.item.chains?.[0] || '—'
                  }}</b>
                  <small :title="row.item.rulePayload">{{
                    [row.item.rule, row.item.rulePayload].filter(Boolean).join(' · ') || '—'
                  }}</small>
                </td>
                <td class="numeric">{{ row.down == null ? t('未知', 'Unknown') : bytes(row.down) }}</td>
                <td class="numeric">{{ row.up == null ? t('未知', 'Unknown') : bytes(row.up) }}</td>
                <td>
                  <b>{{ eventTime(row.seen).slice(11) }}</b><small>{{
                    eventTime(row.seen).slice(0, 10)
                  }}</small>
                </td>
                <td class="row-actions">
                  <button class="iconbtn quick-route" :disabled="saving || preparing || !row.app.id || !row.app.process"
                    :title="row.app.process ? t('应用分流', 'App routing') : row.app.name"
                    :aria-label="t('应用分流', 'App routing') + ' ' + row.app.name"
                    :aria-pressed="routing === row.app.id" @click="routeFromList(row.app.id)">
                    <Waypoints :size="15" />
                  </button>
                </td>
              </tr>
              <tr v-if="expanded === row.item.id">
                <td class="detail" colspan="6">
                  <RuleExplanation :item="row.item" history />
                  <dl>
                    <div v-for="[label, text] in details(row, row.down == null)" :key="label">
                      <dt>{{ label }}</dt>
                      <dd>{{ text }}</dd>
                    </div>
                    <div>
                      <dt>{{ observed }}</dt>
                      <dd>{{ eventTime(row.seen) }}</dd>
                    </div>
                    <div>
                      <dt>{{ t('已观测时长', 'Observed duration') }}</dt>
                      <dd>{{ row.down == null ? t('仅有日志记录，时长未知', 'Log only, duration unknown') : duration(row.started, row.seen) }}</dd>
                    </div>
                  </dl>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <footer class="tool-row">
          <span class="tool-note"
            >{{ start + 1 }}–{{ start + rows.length }} / {{ data?.total }}</span
          >
          <span class="tool-grow" />
          <ListPager v-if="pages > 1" :page="page" :last="pages" :disabled="loading" @update:page="load" />
        </footer>
      </template>
      <ReplayPlayer v-if="replay && track" v-model="position" v-model:speed="speed"
        :overview="track" :detail="detail" :waiting="waiting" :failed="!!segmentError" :flow="flow" />
    </section>
  </div>
</template>
