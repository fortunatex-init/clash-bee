<script setup lang="ts">
import { computed, onMounted, onScopeDispose, reactive, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  ArrowUpRight, Cable, ChevronDown, CircleAlert, CircleCheck, CircleDashed, CircleHelp,
  CircleMinus, Globe2, Info, LoaderCircle, Monitor, Network, RefreshCw, ShieldCheck,
} from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { checks, describe, type Check, type Report, type Tone } from './diagnosis'

const props = defineProps<{ immediate: boolean }>()
const emit = defineEmits<{ close: [] }>()
const store = useSubscriptionStore()
const router = useRouter()
const reports = reactive(new Map<Check, Report>())
const pending = reactive(new Set<Check>())
const expanded = reactive(new Set<Check>())
const icons = { dns: Globe2, ports: Cable, system: Monitor, tun: Network, service: ShieldCheck }
const symbols = {
  ok: CircleCheck, issue: CircleAlert, skipped: CircleMinus, unknown: CircleHelp,
  idle: CircleDashed, pending: LoaderCircle,
}
const labels = computed(() => ({
  dns: t('DNS 解析', 'DNS lookup'), ports: t('端口检测', 'Ports'),
  system: t('系统代理', 'System proxy'), tun: t('TUN 模式', 'TUN mode'),
  service: t('服务状态', 'Service status'),
}))
const hints = computed(() => ({
  dns: t('通过当前内核查询 example.com', 'Resolve example.com through the core'),
  ports: t('检查配置端口与实际监听状态', 'Check configured ports and listener ownership'),
  system: t('核对 HTTP 和 HTTPS 代理指向', 'Check HTTP and HTTPS proxy settings'),
  tun: t('核对内核开关与虚拟网卡状态', 'Check TUN settings and interface status'),
  service: t('检查 Windows TUN 服务或当前内核', 'Check the Windows TUN service or active core'),
}))
const rows = computed(() => checks.map(item => {
  const report = reports.get(item)
  const waiting = pending.has(item)
  const tone: Tone = waiting ? 'pending' : 'idle'
  const data = report ? describe(item, report, store.config.get('systemProxy'), store.read('tun') === true)
    : { tone, message: waiting ? t('诊断中…', 'Checking…') : hints.value[item], field: '', detail: '' }
  return { ...data, item, name: labels.value[item] }
}))
const summary = computed(() => {
  if (pending.size) return t('诊断中', 'Checking') + ' · ' + reports.size + ' / ' + checks.length
  if (!reports.size) return t('检查本机网络和内核状态', 'Check local network and core status')
  const names = { issue: t('异常', 'issues'), ok: t('正常', 'passed'), unknown: t('无法确认', 'unverified'), skipped: t('跳过', 'skipped') }
  return (Object.keys(names) as (keyof typeof names)[]).flatMap(tone => {
    const count = rows.value.filter(r => r.tone === tone).length
    return count ? [count + ' ' + names[tone]] : []
  }).join(' · ')
})
let generation = 0

/** 状态变更后不混用不同订阅或不同实例的检查结果。 */
function reset() {
  generation++
  reports.clear()
  pending.clear()
  expanded.clear()
}
watch([() => store.profile, () => store.runtime?.instance, () => store.runtime?.tun,
  () => store.config.get('systemProxy')], reset)
onScopeDispose(reset)

/** 每项独立完成。即使 DNS 超时，其他项目仍能展示和重测。 */
async function check(item: Check) {
  if (pending.has(item)) return
  const token = generation
  pending.add(item)
  reports.delete(item)
  try {
    const data = await client<Report>({
      action: 'networkDiagnosis', item, profile: store.activeId, instance: store.runtime?.instance,
    })
    if (token === generation) reports.set(item, data)
  } catch (e) {
    if (token === generation)
      reports.set(item, { state: 'unknown', error: e instanceof Error ? e.message : t('检测失败', 'Check failed') })
  } finally {
    if (token === generation) {
      pending.delete(item)
      // 复测时用检查提示替代旧详情，等结果返回再决定是否收起，避免连续异常时先合后开。
      if (rows.value.some(row => row.item === item && row.tone === 'issue')) expanded.add(item)
      else expanded.delete(item)
    }
  }
}

/** 仅由用户点击触发并发检查，不占用服务检测的外站请求队列。 */
function runAll() {
  if (pending.size) return
  // 各项在 check 中同步清除旧报告，展开状态保留到各自的新结果返回。
  for (const item of checks) void check(item)
}
onMounted(() => { if (props.immediate) runAll() })

/** 只定位配置项，不代替用户改端口、安装服务或切换开关。 */
function locate(item: Check, field: string) {
  emit('close')
  if (!store.profile || field === 'listeners' || field === 'tunnels') {
    void router.push({ name: 'subscriptions' })
    return
  }
  const group = item === 'dns' || field === 'dns.listen' ? 'dns'
    : item === 'service' || field === 'port' || field === 'socks-port' ? 'network' : undefined
  const focus = field || ({ dns: 'dns.enable', ports: 'mixed-port', system: 'system', tun: 'tun.enable', service: 'service' })[item]
  void router.push({ name: 'overrides', query: { group, focus } })
}
</script>

<template>
  <section class="diagnostics">
    <div class="summary">
      <span role="status">{{ summary }}</span>
      <Button :disabled="!!pending.size" @click="runAll">
        <RefreshCw :size="15" :class="{ spin: pending.size }" />
        {{ pending.size ? t('诊断中', 'Checking') : reports.size ? t('重新诊断', 'Retest all') : t('开始诊断', 'Run diagnostics') }}
      </Button>
    </div>
    <div class="checks">
      <div v-for="row in rows" :key="row.item" class="check" :class="row.tone">
        <div class="line">
          <button
            class="result" :disabled="!reports.has(row.item)"
            :aria-expanded="expanded.has(row.item)"
            @click="expanded.has(row.item) ? expanded.delete(row.item) : expanded.add(row.item)"
          >
            <span class="icon"><component :is="icons[row.item]" :size="18" /></span>
            <strong>{{ row.name }}</strong>
            <span class="check-message">
              <component :is="symbols[row.tone]" :size="15" :class="{ spin: row.tone === 'pending' }" />
              {{ row.message }}
            </span>
            <ChevronDown v-if="reports.has(row.item)" class="chevron" :size="16" />
          </button>
          <button
            class="retry" :disabled="pending.has(row.item)"
            :title="t('单项检测', 'Check this item')"
            :aria-label="t('检测 ', 'Check ') + row.name" @click="check(row.item)"
          ><RefreshCw :size="15" /></button>
        </div>
        <Transition name="fold" @before-leave="el => el.setAttribute('inert', '')">
          <div v-if="expanded.has(row.item)" class="disclosure" :inert="pending.has(row.item)">
            <div class="clip">
              <div class="detail">
                <p>{{ row.detail || hints[row.item] }}</p>
                <button @click="locate(row.item, row.field)">
                  {{ !store.profile || ['listeners', 'tunnels'].includes(row.field) ? t('订阅管理', 'Profiles') : t('前往设置', 'Settings') }}
                  <ArrowUpRight :size="14" />
                </button>
              </div>
            </div>
          </div>
        </Transition>
      </div>
    </div>
    <p class="note"><Info :size="15" />{{ t('诊断不会修改设置。内核停止时仍可检查端口、系统代理和服务状态。',
      'Checks do not change settings. Ports, system proxy and service status can be checked while the core is stopped.') }}</p>
  </section>
</template>

<style scoped>
.summary, .line, .result, .check-message, .note, .detail, .detail button {
  display: flex;
  align-items: center;
  gap: 8px;
}
.summary { margin: 16px 0; justify-content: space-between; color: var(--body); }
.summary button { background: var(--ocean-blue); color: white; border-radius: 9px; }
.checks { display: grid; gap: 9px; }
.check {
  --tone: var(--quiet);
  border: 1px solid var(--line);
  border-radius: 12px;
  background: linear-gradient(110deg, var(--card), color-mix(in srgb, var(--subtle) 40%, var(--card)));
}
.ok { --tone: var(--positive); }
.issue { --tone: #db485b; border-color: color-mix(in srgb, var(--tone) 40%, var(--line)); }
.unknown { --tone: var(--warning); }
.pending { --tone: var(--brand); }
.line { padding: 9px 13px; }
.result { min-height: 36px; gap: 12px; text-align: left; flex: 1; min-width: 0; }
.result:disabled { cursor: default; opacity: 1; }
.result strong { flex: 0 0 112px; font-size: 14px; font-weight: 600; }
.check-message { font-size: 13px; color: var(--tone); overflow-wrap: anywhere; }
.check-message svg, .note svg { flex: none; }
.chevron { margin-left: auto; color: var(--quiet); }
[aria-expanded=true] .chevron { transform: rotate(180deg); }
.icon, .retry { flex: none; width: 32px; height: 32px; border-radius: 9px; display: grid; place-items: center; color: var(--brand); }
.icon, .retry:enabled:hover { background: var(--tint); }
.retry:disabled { opacity: .4; }
.result:enabled:hover strong, .detail button { color: var(--brand); }
.detail { margin: 0 14px 0 57px; padding: 10px 0 12px; border-top: 1px solid var(--line); }
.detail p { flex: 1; overflow-wrap: anywhere; max-height: 104px; overflow-y: auto; }
.detail button { gap: 3px; white-space: nowrap; }
.detail, .note { line-height: 1.65; color: var(--quiet); font-size: 12px; }
.note { margin-top: 15px; }
.spin { animation: turn 1s linear infinite; }
/* 按详情实际高度展开，长错误信息仍在原有文本区域内滚动。 */
@media (prefers-reduced-motion: no-preference) {
  .chevron { transition: transform .2s ease; }
  .issue { animation: issue-light .52s ease-out; }
  .disclosure { display: grid; grid-template-rows: 1fr; }
  .clip { min-height: 0; overflow: hidden; }
  .fold-enter-active, .fold-leave-active {
    transition: grid-template-rows .21s ease, opacity .18s ease;
  }
  .fold-enter-from, .fold-leave-to { grid-template-rows: 0fr; opacity: 0; }
}
@keyframes issue-light {
  from { box-shadow: inset 0 0 24px color-mix(in srgb, var(--tone) 18%, transparent); }
}
@keyframes turn { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
@media (max-width: 700px) {
  .result { display: grid; grid-template-columns: auto 1fr auto; gap: 4px 10px; }
  .icon { grid-row: span 2; }
  .check-message { grid-column: 2; }
  .chevron { grid-column: 3; grid-row: 1 / 3; }
}
</style>
