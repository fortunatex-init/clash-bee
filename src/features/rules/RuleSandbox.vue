<script setup lang="ts">
import { computed, nextTick, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ArrowLeft,
  ArrowLeftRight,
  ArrowRight,
  Blocks,
  ChartNoAxesCombined,
  ChevronDown,
  CircleHelp,
  FlaskConical,
  GitFork,
  Info,
  LoaderCircle,
  Play,
  ShieldCheck,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import AppIcon from '@/components/AppIcon.vue'
import ListPager from '@/components/ListPager.vue'
import { Button } from '@/components/ui/button'
import { defaultPageSize } from '@/types/globalConfig'
import type { Subscription } from '@/types/subscription'
import { parseRule } from '@/features/collections/model'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { bytes } from '@/features/traffic/store'
import { explain, summarize, type Category, type Estimate, type SandboxRow } from './sandbox'
import SandboxFlow from './SandboxFlow.vue'
import './sandbox.css'

const props = defineProps<{
  profile: Subscription
  revision: string
  policies: string[]
  initial: { raw: string; position: number }
}>()
defineEmits<{ close: [] }>()
const { config } = useSubscriptionStore()
const retention = computed(() => config.get('connectionRetentionDays'))
const ranges = computed(() => [...new Set([1, 7, 30, retention.value])].filter((n) => n <= retention.value))
const kinds = computed(
  () =>
    [
      ['DOMAIN-SUFFIX', t('域名后缀', 'Domain suffix')],
      ['DOMAIN', t('完整域名', 'Domain')],
      ['DOMAIN-KEYWORD', t('域名关键词', 'Keyword')],
      ['PROCESS-NAME', t('进程名', 'Process')],
    ] as const,
)
const draft = parseRule(props.initial.raw)
const supported = !draft.options && kinds.value.some(([k]) => k === draft.type.trim().toUpperCase())
const kind = ref(supported ? draft.type.trim().toUpperCase() : 'DOMAIN-SUFFIX')
const pattern = ref(supported ? draft.pattern.trim() : '')
const policy = ref((supported && draft.policy.trim()) || 'DIRECT')
const position = ref(props.initial.position)
const days = ref(Math.min(7, retention.value))
const result = shallowRef<Estimate>()
const report = computed(() => result.value && summarize(result.value))
const busy = ref(false)
const warning = ref(!!props.initial.raw && !supported)
const error = ref('')
const tab = ref<Category>('changed')
const page = ref(1)
const expanded = shallowRef<SandboxRow>()
const table = ref<HTMLElement>()
const tabs = computed(
  () =>
    [
      ['changed', t('将改道', 'Rerouted')],
      ['same', t('不变', 'Unchanged')],
      ['unknown', t('无法判断', 'Unknown')],
    ] as const,
)
const filtered = computed(() => report.value?.groups[tab.value] ?? [])
const pages = computed(() => Math.ceil(filtered.value.length / defaultPageSize))
const rows = computed(() =>
  filtered.value.slice((page.value - 1) * defaultPageSize, page.value * defaultPageSize),
)
const last = computed(() => props.profile.rules.length + 1)
const valid = computed(
  () =>
    pattern.value.trim() &&
    policy.value &&
    Number.isInteger(position.value) &&
    position.value > 0 &&
    position.value <= last.value &&
    props.policies.includes(policy.value),
)
const raw = computed(() => [kind.value, pattern.value.trim(), policy.value].join(','))
const delta = computed(() => {
  const change = report.value?.delta ?? 0
  return (change < 0 ? '−' : change > 0 ? '+' : '') + bytes(Math.abs(change))
})

/** 修改任何条件、历史窗口或订阅版本时作废旧结果，避免错误套用旧命中序号。 */
let version = 0
function invalidate() {
  version++
  busy.value = false
  result.value = undefined
  expanded.value = undefined
  error.value = ''
}
onScopeDispose(invalidate)
watch(
  [
    kind,
    pattern,
    policy,
    days,
    position,
    () => props.revision,
    () => props.profile.rules,
    () => props.profile.selection,
  ],
  invalidate,
)
watch(retention, () => {
  days.value = Math.min(days.value, retention.value)
  invalidate()
})

/** 明细页和图表都来自本次只读查询；选择有数据的首个分类。 */
async function run() {
  if (busy.value || !valid.value) return
  invalidate()
  const token = version
  busy.value = true
  warning.value = false
  try {
    const data = await client<Estimate>({
      action: 'ruleSandbox',
      id: props.profile.id,
      revision: props.revision,
      draft: {
        kind: kind.value,
        pattern: pattern.value.trim(),
        policy: policy.value,
        position: position.value,
        days: days.value,
      },
    })
    if (version !== token) return
    result.value = data
    show(tabs.value.find(([key]) => report.value?.counts[key])?.[0] ?? 'changed')
  } catch (reason) {
    if (version === token) {
      error.value =
        reason instanceof Error ? reason.message : t('推演失败，请重试。', 'Could not simulate. Try again.')
    }
  } finally {
    if (version === token) busy.value = false
  }
}

/** 切换分类或翻页时收起原先的依据，图表和汇总数不受分页限制。 */
function show(key: Category, n = 1) {
  tab.value = key
  page.value = n
  expanded.value = undefined
}

/** 点击应用后定位它流量最大的改道记录，可跨页展开具体依据。 */
async function locate(row: SandboxRow) {
  const index = report.value?.groups.changed.indexOf(row) ?? -1
  if (index < 0) return
  show('changed', 1 + Math.floor(index / defaultPageSize))
  expanded.value = row
  await nextTick()
  table.value?.querySelector('.sb-exp')?.scrollIntoView({ block: 'nearest' })
}
</script>

<template>
  <section class="rule-sandbox" @keydown.esc.stop="$emit('close')">
    <div class="sb-head">
      <button type="button" class="sb-back" @click="$emit('close')">
        <ArrowLeft :size="16" />{{ t('返回', 'Back') }}
      </button>
      <h2>{{ t('规则沙盘', 'Rule sandbox') }}</h2>
      <span class="sb-note">{{ profile.name }}</span>
    </div>
    <form class="panel" @submit.prevent="run">
      <div class="sb-head">
        <FlaskConical :size="17" />
        <h3>{{ t('待测规则', 'Proposed rule') }}</h3>
        <label class="sb-pos"
          >{{ t('插入第', 'Insert at') }}
          <input v-model.number="position" type="number" min="1" :max="last" required />{{ t('条', '') }}
        </label>
        <span class="sb-note"
          ><ShieldCheck :size="15" />{{ t('本地推演 · 未应用', 'Offline · Not applied') }}</span
        >
      </div>
      <div class="sb-fields">
        <div>
          <label for="sb-match">{{ t('匹配条件', 'Match condition') }}</label>
          <div class="sb-match">
            <select v-model="kind" :aria-label="t('规则类型', 'Rule type')">
              <option v-for="[value, label] in kinds" :key="value" :value>{{ label }}</option>
            </select>
            <input
              id="sb-match"
              v-model="pattern"
              required
              spellcheck="false"
              autocomplete="off"
              :placeholder="
                kind === 'PROCESS-NAME'
                  ? t('输入进程名', 'Process name')
                  : t('输入域名或关键词', 'Domain or keyword')
              "
            />
          </div>
        </div>
        <label
          >{{ t('目标出口', 'Target exit') }}
          <select v-model="policy">
            <option v-if="!policies.includes(policy)" :value="policy" disabled>{{ policy }}</option>
            <option v-for="name in policies" :key="name" :value="name">
              {{ name === 'DIRECT' ? t('直连 DIRECT', 'DIRECT') : name }}
            </option>
          </select>
        </label>
        <label
          >{{ t('历史范围', 'History') }}
          <select v-model.number="days">
            <option v-for="n in ranges" :key="n" :value="n">
              {{ n === 1 ? t('近 24 小时', 'Last 24 hours') : t('近 ' + n + ' 天', 'Last ' + n + ' days') }}
            </option>
          </select>
        </label>
        <Button type="submit" :disabled="busy || !valid">
          <LoaderCircle v-if="busy" class="animate-spin" /><Play v-else />
          {{
            busy ? t('推演中', 'Running') : result ? t('重新推演', 'Run again') : t('开始推演', 'Simulate')
          }}
        </Button>
      </div>
      <p v-if="warning" class="sb-warning">
        {{
          t(
            '该草稿含暂不支持的条件或选项，请单独填写待测条件。',
            'This draft has unsupported conditions or options. Enter a separate test condition.',
          )
        }}
      </p>
      <p v-if="error" class="sb-warning" role="alert">{{ error }}</p>
    </form>
    <template v-if="report && result && report.total">
      <section class="panel sb-stats" aria-live="polite">
        <div>
          <span><ArrowLeftRight />{{ t('将改道的连接', 'Rerouted connections') }}</span
          ><strong>{{ report.counts.changed.toLocaleString() }}</strong>
        </div>
        <div>
          <span><Blocks />{{ t('受影响应用', 'Affected apps') }}</span
          ><strong>{{ report.apps }}</strong>
        </div>
        <div :class="report.delta > 0 ? 'sb-warning' : report.delta < 0 ? 'sb-positive' : ''">
          <span><ChartNoAxesCombined />{{ t('代理流量变化', 'Proxy traffic change') }}</span
          ><strong>{{ delta }}</strong>
        </div>
        <div class="sb-warning">
          <span><CircleHelp />{{ t('无法判断', 'Unknown') }}</span
          ><strong>{{ report.counts.unknown.toLocaleString() }}</strong>
        </div>
      </section>
      <section class="panel sb-flow">
        <div class="sb-head">
          <GitFork :size="17" />
          <h3>{{ t('分流变化', 'Routing changes') }}</h3>
          <span v-if="report.counts.changed" class="sb-note">{{
            t('线宽表示历史流量', 'Width reflects historical traffic')
          }}</span>
        </div>
        <SandboxFlow
          v-if="result.destination && report.counts.changed"
          :rows="report.groups.changed"
          :destination="result.destination"
          @locate="locate"
        />
        <p v-else class="sb-empty">{{ t('没有可确认的改道记录。', 'No confirmed routing changes.') }}</p>
        <div class="sb-info">
          <Info :size="15" />
          {{
            t(
              '共评估 ' +
                report.total.toLocaleString() +
                ' 条历史连接，' +
                report.counts.changed.toLocaleString() +
                ' 条将改道。',
              'Evaluated ' +
                report.total.toLocaleString() +
                ' connections. ' +
                report.counts.changed.toLocaleString() +
                ' would be rerouted.',
            )
          }}
          {{ t('无法判断的记录不计入流量变化。', 'Unknowns are excluded from the traffic estimate.') }}
        </div>
      </section>
      <section ref="table" class="panel sb-detail">
        <div class="rule-tabs">
          <button v-for="[key, name] in tabs" :key :aria-pressed="tab === key" @click="show(key)">
            {{ name }} <small>{{ report.counts[key].toLocaleString() }}</small>
          </button>
          <span class="sb-note">{{ t('按应用与目标汇总', 'By app and destination') }}</span>
        </div>
        <div class="sb-line sb-labels">
          <span>{{ t('应用', 'App') }}</span><span>{{ t('目标域名 / IP', 'Host / IP') }}</span>
          <span>{{ t('原出口 → 模拟出口', 'Original → Simulated') }}</span><span>{{
            t('连接数', 'Count')
          }}</span
          ><span>{{ t('历史流量', 'Traffic') }}</span>
        </div>
        <template v-for="(row, i) in rows" :key="i">
          <button
            class="sb-line"
            :aria-expanded="row === expanded"
            @click="expanded = expanded === row ? undefined : row"
          >
            <span :title="row.sample.process"
              ><AppIcon :app-id="row.app.id" :name="row.app.name" compact />{{ row.app.name }}</span
            >
            <span :title="row.sample.host">{{ row.sample.host || '—' }}</span>
            <span class="sb-route"
              ><span :title="row.sample.node">{{ row.sample.node || '—' }}</span
              ><ArrowRight :size="13" />
              <span :title="row.to" :class="{ 'sb-positive': row.to === 'DIRECT', 'sb-warning': !row.to }">{{
                row.to ?? t('未确定', 'Unknown')
              }}</span></span
            >
            <span>{{ row.sample.count.toLocaleString() }}</span><span>{{ bytes(row.sample.bytes) }}</span
            ><ChevronDown :size="14" />
          </button>
          <dl v-if="row === expanded" class="sb-exp">
            <dt>{{ t('进程', 'Process') }}</dt>
            <dd>{{ row.sample.process || '—' }}</dd>
            <dt>{{ t('原命中', 'Original hit') }}</dt>
            <dd>
              #{{ row.sample.position }} ·
              {{ [row.sample.rule, row.sample.payload].filter(Boolean).join(',') }} →
              {{ row.sample.node || '—' }}
            </dd>
            <dt>{{ t('待测规则', 'Proposed rule') }}</dt>
            <dd>#{{ position }} · {{ raw }}</dd>
            <dt>{{ t('判断依据', 'Reason') }}</dt>
            <dd>{{ explain(row) }}</dd>
          </dl>
        </template>
        <div v-if="!rows.length" class="sb-empty">
          {{ t('没有这类连接', 'No connections in this category') }}
        </div>
        <ListPager v-if="pages > 1" :page :last="pages" @update:page="show(tab, $event)" />
      </section>
    </template>
    <section v-else-if="!error" class="panel sb-empty" role="status">
      <LoaderCircle v-if="busy" class="animate-spin" />
      <template v-else-if="result">{{
        result.hasHistory
          ? t('没有符合条件的历史连接。', 'No matching connections.')
          : t(
              '该时段没有可归属到当前订阅的历史连接。',
              'No attributable history for this subscription in the selected period.',
            )
      }}</template>
      <template v-else>{{
        t('填写待测条件，查看哪些历史连接会改变出口。', 'Enter a condition to preview routing changes.')
      }}</template>
    </section>
    <div class="sb-foot">
      {{
        t(
          '仅使用能归属到当前订阅的连接，按小时汇总上下行流量。',
          'Only connections attributed to this subscription are included. Traffic uses hourly totals for both directions.',
        )
      }}
    </div>
  </section>
</template>
