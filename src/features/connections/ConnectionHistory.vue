<script setup lang="ts">
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ArrowDown,
  ArrowUp,
  Cable,
  ChevronDown,
  Globe2,
  History,
  LoaderCircle,
  RefreshCw,
  Search,
  Waypoints,
} from '@lucide/vue'
import { defaultPageSize } from '@/types/globalConfig'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { bytes } from '@/features/traffic/store'
import { eventTime, recentDays } from '@/features/logs/useLogHistory'
import { appInfo, processAliases } from '@/lib/appLogo'
import { details, duration, endpoint, route as classify, type Connection, type Row } from './snapshot'
import ListPager from '@/components/ListPager.vue'
import AppIcon from '@/components/AppIcon.vue'
import ConnectionFlow from './ConnectionFlow.vue'
import RuleExplanation from './RuleExplanation.vue'
import type { AppRoute } from '@/services/enhancements'
import type { Direction } from './flow'

/** 明细返回单条连接，图表返回同一进程、出口和目标的汇总。 */
interface RecordItem extends Connection {
  product: string
  count: number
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
const clock = ref(Date.now())
const dates = computed(() => recentDays(clock.value, retention.value))
const query = ref('')
const protocol = ref('')
const route = ref('')
const date = ref('')
const expanded = ref('')
const list = ref<HTMLElement>()
const data = shallowRef<Result>()
const error = ref('')
const loading = ref(false)
const filtered = computed(() => !!(query.value.trim() || protocol.value || route.value || date.value))
const page = ref(1)
const pageSize = computed(() => data.value?.pageSize ?? defaultPageSize)
const pages = computed(() => Math.ceil((data.value?.total ?? 0) / pageSize.value))
const start = computed(() => (page.value - 1) * pageSize.value)
let snapshot: number | undefined
let version = 0
let timer: number | undefined

/** 不计算伪实时速率。流向图复用现有布局，宽度单位改为累计字节。 */
function project(records: RecordItem[]) {
  return records.map((value, index) => {
    const { metadata: m, started, seen, product } = value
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
      down: value.download,
      up: value.upload,
    } satisfies Row & { seen: number }
  })
}
const rows = computed(() => project(data.value?.rows ?? []))
const observed = computed(() => t('最后观测', 'Last observed'))

/** 分流与当前列表使用相同的时间范围、筛选条件和翻页快照。 */
function currentFilter(next: number) {
  const period = dates.value.find((d) => d.date === date.value)
  const keyword = query.value.trim()
  return {
    query: keyword,
    protocol: protocol.value,
    route: route.value,
    // 与统计页一样，按 UTC 小时起点所属的本地日期筛选，兼容半小时和 45 分钟时区。
    start: period && Math.ceil(period.start / 3600000) * 3600000,
    end: period && Math.ceil(period.end / 3600000) * 3600000,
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
  data.value = undefined
  async function fetchHistory() {
    try {
      const result = await client<Result>({ action: 'connectionHistory', filter })
      if (token !== version) return
      data.value = result
      snapshot = result.snapshot
      if (!filter.flow) page.value = result.page ?? 1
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

/** 手动刷新取最新记录；筛选条件变化从第一页开始。 */
function refresh(delayed = false) {
  clock.value = Date.now()
  if (date.value && !dates.value.some((d) => d.date === date.value)) date.value = ''
  snapshot = undefined
  page.value = 1
  void load(1, delayed)
}
watch(
  [query, protocol, route, date, retention],
  (values, old) => refresh(!!old.length && values[0] !== old[0]),
  { immediate: true },
)
watch(
  () => props.flow,
  () => void load(page.value),
)
onScopeDispose(() => {
  ++version
  window.clearTimeout(timer)
})
</script>
<template>
  <div class="connections history bee-tools">
    <section class="summary panel" :aria-label="t('历史连接汇总', 'Connection history summary')">
      <article>
        <div><Cable :size="16" />{{ t('历史连接', 'Connections') }}</div>
        <strong>{{ data?.total ?? '—' }}</strong><span>{{
          date || t('近 ' + retention + ' 天', 'Last ' + retention + ' days')
        }}</span>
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
            :placeholder="
              t('搜索域名、IP、应用、进程、规则或节点', 'Search hosts, IPs, apps, rules or proxies')
            "
        /></label>
        <select
          v-model="date"
          :aria-label="t('流量日期', 'Traffic date')"
          @focus="clock = Date.now()"
        >
          <option value="">{{ t('全部日期', 'All dates') }}</option>
          <option v-for="d in dates" :key="d.date" :value="d.date">{{ d.date }}</option>
        </select>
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
            @click="refresh()"
          >
            <RefreshCw :size="15" />
          </button>
        </div>
      </div>
      <div v-if="data?.failed" class="tool-row feedback tool-error" role="alert">
        {{
          t(
            '最近一次写入失败，连接历史可能不完整。',
            'The last write failed. History may be incomplete.',
          )
        }}
      </div>
      <div v-if="loading || error || !rows.length" class="vacant" role="status">
        <LoaderCircle v-if="loading" class="spinning" :size="25" /><History v-else :size="25" />
        <h2>
          {{
            loading
              ? t('读取中', 'Loading')
              : error ||
                (filtered
                  ? t('没有匹配的连接', 'No matching connections')
                  : t('暂无连接历史', 'No connection history yet'))
          }}
        </h2>
        <button v-if="error" class="tool-button" @click="refresh()">{{ t('重试', 'Retry') }}</button>
        <button
          v-else-if="!loading && filtered"
          class="tool-button"
          @click="query = protocol = route = date = ''"
        >
          {{ t('清除筛选', 'Clear filters') }}
        </button>
        <p v-else-if="!loading">
          {{
            t(
              '代理运行时自动记录本机采样到的连接。升级前的统计无法还原为连接明细。',
              'Records sampled connections while the proxy runs. Earlier traffic totals cannot be converted into connection history.',
            )
          }}
        </p>
      </div>
      <ConnectionFlow v-else-if="flow" :rows="rows" v-model:direction="direction" history paused
        :routing="routing" :routes="routes" :saving="saving" @route="emit('route', $event, rows)" />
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
                        ><AppIcon :app-id="row.app.id" :name="row.app.name" compact />{{ row.app.name || '—' }}</small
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
                <td class="numeric">{{ bytes(row.item.download) }}</td>
                <td class="numeric">{{ bytes(row.item.upload) }}</td>
                <td>
                  <b>{{ eventTime(row.seen).slice(11) }}</b><small>{{
                    eventTime(row.seen).slice(0, 10)
                  }}</small>
                </td>
                <td class="row-actions">
                  <button class="iconbtn quick-route" :disabled="saving || preparing || !row.app.id || !row.app.process"
                    :title="row.app.process ? t('应用分流', 'App routing') : t('未知进程', 'Unknown process')"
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
                    <div v-for="[label, text] in details(row)" :key="label">
                      <dt>{{ label }}</dt>
                      <dd>{{ text }}</dd>
                    </div>
                    <div>
                      <dt>{{ observed }}</dt>
                      <dd>{{ eventTime(row.seen) }}</dd>
                    </div>
                    <div>
                      <dt>{{ t('已观测时长', 'Observed duration') }}</dt>
                      <dd>{{ duration(row.started, row.seen) }}</dd>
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
          <ListPager v-if="pages > 1" :page="page" :last="pages" @update:page="load" />
        </footer>
      </template>
    </section>
  </div>
</template>
<style scoped src="./connections.css"></style>
