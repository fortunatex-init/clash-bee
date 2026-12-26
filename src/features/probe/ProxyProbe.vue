<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  Activity, ArrowLeft, ArrowUpRight, CircleDot, ChevronDown, ChevronRight, Globe, ListFilter, LockKeyhole,
  LocateFixed, Maximize2, Minus, Moon, RefreshCw, Route, Sun, Unplug, X,
} from '@lucide/vue'
import AppIcon from '@/components/AppIcon.vue'
import { appInfo } from '@/lib/appLogo'
import { count, language, t, useDeviceLanguage } from '@/lib/i18n'
import { probeAction } from '@/services/probe'
import { describeNode } from '@/features/nodes/regions'
import { bytes } from '@/features/traffic/store'
import { route } from '@/features/connections/snapshot'
import type { Application, FlowTotal, Reading } from './types'
import ProbeRecorder from './ProbeRecorder.vue'
import { useProbeRecording } from './useProbeRecording'

useDeviceLanguage()
const floating = getCurrentWindow()
const reading = shallowRef<Reading>()
const windows = shallowRef<Application[]>([])
const selected = shallowRef<Application>()
const recording = useProbeRecording()
const captureTab = ref(false)
const dark = ref<boolean>()
const isDark = computed(() => dark.value ?? reading.value?.dark)
const mini = ref(false)
const details = ref(false)
const expanded = ref('')
const error = ref('')
const failed = ref(false)
const pending = ref(false)
const dragging = ref(false)
const body = ref<HTMLElement>()
let timer: number | undefined
let generation = 0
let listing = 0
let disposed = false
let suppressClick = false
/** 按下即保持准星，超过移动阈值才把点击判为拖放。 */
const pointer = shallowRef<{ id: number; x: number; y: number; target: HTMLElement }>()

/** 当前窗口优先，已关闭但最近仍有连接的应用保留在列表后面。 */
const apps = computed(() => {
  const items = new Map(windows.value.map(item => [item.id, item]))
  for (const app of reading.value?.report?.apps ?? []) {
    const item = items.get(app.id)
    items.set(app.id, item ? { ...item, count: app.count } : app)
  }
  return [...items.values()]
})
const processes = computed(() => reading.value?.report?.processes ?? [])
const flows = computed(() => (reading.value?.report?.flows ?? []).map(([path, value]) => {
  const exit = path.chains[0] ?? ''
  const via = route({ chains: path.chains })
  return {
    ...path, ...value, via, key: JSON.stringify(path),
    node: via === 'proxy' ? describeNode(exit) : undefined,
    exit: via === 'direct' ? t('直连', 'Direct') : exit || t('未知', 'Unknown'),
  }
}))
/** 仅在进入有数据的列表时展开首屏，后续流量轮询、排序和展开详情均不重播。 */
watch(() => selected.value ? (flows.value.length ? 'flows' : '') : (apps.value.length ? 'apps' : ''), view => {
  if (!view || !body.value || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const rows = body.value.querySelectorAll('.pick:nth-child(-n+7), .line:nth-child(-n+7)')
  rows.forEach((row, i) => row.animate([
    { opacity: .18, transform: 'translateY(7px)' },
    { opacity: 1, transform: 'none' },
  ], { duration: 370, delay: 105 + i * 48, easing: 'cubic-bezier(.2,.8,.25,1)', fill: 'backwards' }))
}, { flush: 'post' })

/** 占比只使用已采样字节，日志补到的连接单独计数，不分摊未归属流量。 */
const totals = computed(() => {
  const result = { direct: 0, proxy: 0, other: 0, bytes: 0, count: 0, logOnly: 0 }
  for (const flow of flows.value) {
    result[flow.via] += flow.bytes
    result.bytes += flow.bytes
    result.count += flow.count
    result.logOnly += flow.logOnly ?? 0
  }
  return result
})

/** 区分完全没有采样、部分采样和已采样但字节为零的连接。 */
function trafficLabel(flow: FlowTotal) {
  if (flow.logOnly === flow.count) return t('流量未知', 'Traffic unknown')
  return (flow.logOnly ? t('已采样 ', 'Sampled ') : '') + bytes(flow.bytes)
}

/** 按累计比例取整，避免独立四舍五入后总占比超过 100%。 */
const segments = computed(() => {
  const { proxy, direct, other, bytes } = totals.value
  let sum = 0
  let previous = 0
  return [
    { key: 'proxy', title: t('代理', 'Proxy'), n: proxy },
    { key: 'direct', title: t('直连', 'Direct'), n: direct },
    ...(other ? [{ key: 'other', title: t('其他', 'Other'), n: other }] : []),
  ].map(part => {
    sum += part.n
    const end = bytes ? Math.round(100 * sum / bytes) : 0
    const label = bytes ? (end - previous) + '%' : '—'
    previous = end
    return { ...part, label }
  })
})

/** 仅绘制有字节的去向，单一出口保持直线，未判定流量保留独立灰色分支。 */
const branches = computed(() => {
  const active = segments.value.filter(s => s.n > 0)
  return active.map((s, i) => {
    const y = active.length === 1 ? 12 : 4 + 16 * i / (active.length - 1)
    return { ...s, y, d: `M4 12 H25 C48 12 48 ${y} 72 ${y} H96` }
  })
})

/** 仅翻译本地认可的品牌名，选择和查询始终使用原始标识。 */
function name(app: Application) {
  return appInfo(app.process, app.name, app.id).name
}

/** 每次只保留一个轮询序列；切换目标后直接丢弃上一次晚到的结果。 */
async function refresh() {
  window.clearTimeout(timer)
  const seq = ++generation
  const capture = recording.request()
  try {
    const value = await probeAction<Reading>({ kind: 'read', selected: selected.value?.id, capture })
    if (disposed || seq !== generation) return
    if (capture) recording.receive(value)
    if (reading.value?.instance !== value.instance || !value.report?.flows.length) {
      expanded.value = ''
      details.value = false
    }
    language.value = value.english ? 'en' : 'zh'
    reading.value = value
    failed.value = false
  } catch {
    if (seq === generation) {
      if (capture) recording.interrupted = true
      failed.value = true
      reading.value = undefined
    }
  } finally {
    if (!disposed && seq === generation && (!mini.value || recording.locked)) {
      const delay = recording.phase === 'stopping' ? 200 : recording.locked ? 800 : 1500
      timer = window.setTimeout(refresh, capture && !recording.locked ? 0 : delay)
    }
  }
}

/** 开始与停止都立即同步一次，废弃已发出但尚未返回的上一轮读取。 */
async function toggleRecording() {
  if (recording.phase === 'stopping' || !selected.value || pending.value) return
  if (recording.locked) recording.stop()
  else {
    const id = reading.value?.instance
    if (!id || !reading.value?.report) return
    captureTab.value = true
    details.value = false
    expanded.value = ''
    pending.value = true
    error.value = ''
    try {
      await recording.start(id, selected.value.id)
    } catch {
      error.value = t('无法开始录制，请检查内核运行状态。', 'Could not start recording. Check the core status.')
    } finally {
      pending.value = false
    }
    if (disposed) return
  }
  void refresh()
}

/** 回到近五分钟时恢复普通探针读数，保留上次录制供再次查看。 */
function switchTab(capture: boolean) {
  if (recording.locked || captureTab.value === capture) return
  captureTab.value = capture
  if (!capture) void refresh()
}

/** 跨窗口枚举仅在进入列表或手动刷新时执行，避免后台频繁扫描。 */
async function list() {
  if (recording.locked) return
  recording.clear()
  captureTab.value = false
  const seq = ++listing
  selected.value = undefined
  error.value = expanded.value = ''
  details.value = false
  if (body.value) body.value.scrollTop = 0
  void refresh()
  try {
    const items = await probeAction<Application[]>({ kind: 'windows' })
    if (!disposed && seq === listing && !selected.value) windows.value = items
  } catch {
    if (!disposed && seq === listing) windows.value = []
  }
}

/** 普通探针收起时释放轮询，操作录制仍持续读取所选应用。 */
async function resize(value: boolean) {
  try {
    await probeAction({ kind: 'resize', mini: value })
    mini.value = value
    if (value && !recording.locked) {
      generation++
      window.clearTimeout(timer)
    } else void refresh()
  } catch {
    error.value = t('无法调整窗口大小', 'Could not resize the window')
  }
}

/** 清空上一目标的流向，避免在新应用名下闪现旧记录。 */
function select(app: Application) {
  if (recording.locked) return
  recording.clear()
  captureTab.value = false
  selected.value = app
  if (reading.value) reading.value = { ...reading.value, report: undefined }
  error.value = expanded.value = ''
  details.value = false
  if (body.value) body.value.scrollTop = 0
  if (mini.value) void resize(false)
  else void refresh()
}

/** 捕获指针，保证鼠标离开 WebView 后仍能收到松开事件。 */
function start(event: PointerEvent) {
  if (!event.isPrimary || event.button !== 0 || !reading.value?.picker || pending.value) return
  suppressClick = false
  const target = event.currentTarget as HTMLElement
  target.setPointerCapture(event.pointerId)
  pointer.value = { id: event.pointerId, x: event.screenX, y: event.screenY, target }
}

/** 区分点按返回列表和跨窗口拖放。 */
function move(event: PointerEvent) {
  const origin = pointer.value
  if (origin?.id === event.pointerId && Math.hypot(event.screenX - origin.x, event.screenY - origin.y) > 4)
    dragging.value = true
}

/** 失去指针或按 Esc 只取消拾取，不请求进程信息。 */
function cancel() {
  const active = pointer.value
  if (!active) return
  suppressClick = true
  pointer.value = undefined
  dragging.value = false
  // Esc 取消时鼠标可能仍按着，主动解除捕获以恢复指针所在位置的光标。
  if (active.target.hasPointerCapture(active.id)) active.target.releasePointerCapture(active.id)
}

/** 只在释放时向本机索取一次窗口归属，失败时回到可手动选择的列表。 */
async function release(event: PointerEvent) {
  if (pointer.value?.id !== event.pointerId) return
  move(event)
  const pick = dragging.value
  cancel()
  suppressClick = pick
  if (!pick) return
  pending.value = true
  try {
    const app = await probeAction<Application>({ kind: 'pick' })
    if (!disposed) select(app)
  } catch {
    if (mini.value) await resize(false)
    void list()
    error.value = t('未识别到应用，请从列表选择', 'Window not recognized. Select an app below.')
  } finally {
    pending.value = false
  }
}

/** 回到选择列表时同步展开紧凑窗口。 */
async function choose(event: MouseEvent) {
  // 指针捕获结束后浏览器可能继续派发 click，不能把刚拾取的结果切回列表。
  if (pending.value || (event.detail && suppressClick)) return
  if (mini.value) await resize(false)
  void list()
}

/** 主窗口显示当前订阅已有的分流确认框，这里不直接修改订阅。 */
async function configure() {
  const instance = reading.value?.instance
  if (!instance || !selected.value || pending.value) return
  pending.value = true
  try {
    await probeAction({ kind: 'route', instance, id: selected.value.id })
  } catch {
    error.value = t('未能确认进程或当前实例，请重新探测', 'Could not verify the process or session. Inspect again.')
  } finally {
    pending.value = false
  }
}

/** 分组与连接汇总切换时不保留上一视图的展开项。 */
function toggleDetails() {
  details.value = !details.value
  expanded.value = ''
  if (body.value) body.value.scrollTop = 0
}

onMounted(list)
onScopeDispose(() => { disposed = true; generation++; window.clearTimeout(timer) })
</script>

<template>
  <div class="shell probe" :class="{ dark: isDark, mini, aiming: pointer }" @keydown.esc="cancel">
    <header data-tauri-drag-region>
      <img src="/bee.svg" width="25" alt="" /><strong>Clash Bee</strong><span>{{ t('代理探针', 'Proxy probe') }}</span>
      <button :title="t('切换主题', 'Toggle theme')" @click="dark = !isDark"><Sun v-if="isDark" /><Moon v-else /></button>
      <button :title="mini ? t('展开', 'Expand') : t('收起', 'Collapse')" @click="resize(!mini)"><Maximize2 v-if="mini" /><Minus v-else /></button>
      <button class="probe-close" :title="t('关闭', 'Close')" @click="floating.close()"><X /></button>
    </header>
    <button v-if="mini && captureTab && selected" class="mini-record" @click="resize(false)">
      <span class="logo"><AppIcon :name="name(selected)" :app-id="selected.id" /></span>
      <span class="truncate">{{ name(selected) }}</span>
      <b :class="{ live: recording.locked }">{{ recording.locked ? t('录制中', 'Recording') : t('操作录制', 'Recording') }} {{ recording.clock }}</b>
      <Maximize2 />
    </button>
    <button v-else-if="!selected || mini" class="aim" :class="{ picker: reading?.picker }" :disabled="pending"
      @pointerdown="start" @pointermove="move" @pointerup="release"
      @pointercancel="cancel" @lostpointercapture="cancel" @click="choose">
      <span class="reticle"><LocateFixed :size="30" /></span>
      <span>
        <b>{{ dragging ? t('松开查看流量去向', 'Release to inspect') : reading?.picker ? t('拖动准星到应用窗口', 'Drag the target onto a window') : t('选择应用', 'Choose an app') }}</b>
        <small>{{ reading?.picker ? t('也可以点击这里选择应用', 'Or click here to select an app') : t('查看最近观测到的连接', 'View recently observed connections') }}</small>
      </span>
    </button>
    <template v-if="!mini">
      <p v-if="error" role="alert">{{ error }}</p>
      <div v-if="selected" :key="selected.id" class="identity">
        <span class="logo"><AppIcon :name="name(selected)" :app-id="selected.id" /><LocateFixed class="lock" aria-hidden="true" /></span>
        <div class="min-w-0">
          <h2 class="truncate" :title="name(selected)">{{ name(selected) }}</h2>
          <small class="truncate" :title="processes.join(' · ')">{{ selected.process || processes[0] }}
            <template v-if="processes.length > 1"> · {{ t(processes.length + ' 种进程', processes.length + ' executables') }}</template>
          </small>
        </div>
        <span v-if="recording.locked" class="count"><LockKeyhole />{{ t('已锁定', 'Locked') }}</span>
        <button v-else class="repick" :class="{ picker: reading?.picker }" :disabled="pending"
          :title="reading?.picker ? t('拖动准星到应用窗口', 'Drag the target onto a window') : undefined"
          @pointerdown="start" @pointermove="move" @pointerup="release"
          @pointercancel="cancel" @lostpointercapture="cancel" @click="choose">
          <LocateFixed />{{ dragging ? t('松开查看', 'Release') : t('选择应用', 'Choose app') }}
        </button>
      </div>
      <div v-if="selected" class="probe-tabs">
        <button :disabled="recording.locked" :aria-pressed="!captureTab" @click="switchTab(false)">
          <Activity />{{ t('近 5 分钟', 'Last 5 min') }}
        </button>
        <button :aria-pressed="captureTab" @click="switchTab(true)">
          <CircleDot />{{ t('操作录制', 'Record') }}
        </button>
      </div>
    </template>
    <ProbeRecorder v-if="selected && (captureTab || recording.phase !== 'ready')" v-show="!mini && captureTab" :recording="recording"
      :available="!!reading?.report && !!reading.instance && !pending"
      :offline="!!reading && !reading.instance" :failed="failed" @toggle="toggleRecording" />
    <template v-if="!mini && !captureTab">
      <p v-if="failed" role="alert">{{ t('读取失败，正在重试', 'Read failed. Retrying…') }}</p>
      <p v-else-if="reading && !reading.instance" class="probe-offline" role="status">{{ t('内核未运行，暂无可观测流量', 'Core is stopped. No traffic is available.') }}</p>
      <p v-else-if="!reading?.report" role="status">{{ t('正在等待连接采样…', 'Waiting for connection samples…') }}</p>
      <div v-if="!selected" class="section-title">
        <b>{{ t('选择应用', 'Choose an app') }}</b>
        <button :title="t('刷新', 'Refresh')" @click="list"><RefreshCw /></button>
      </div>
      <template v-else-if="flows.length">
        <section v-if="!details" class="probe-meter">
          <div>
            {{ t('已观测流量', 'Observed') }}
            <svg v-if="branches.length" class="routes" viewBox="0 0 100 24" aria-hidden="true">
              <g v-for="branch in branches" :key="branch.key" :data-via="branch.key">
                <path :d="branch.d" pathLength="1" />
                <path :d="branch.d" pathLength="1" class="packet" />
                <circle cx="96" :cy="branch.y" r="3.3" />
              </g>
              <circle cx="4" cy="12" r="3.3" fill="var(--brand)" />
            </svg>
            <b>{{ totals.logOnly === totals.count ? '—' : bytes(totals.bytes) }}</b>
            <button class="quick-record" :disabled="pending" @click="toggleRecording">
              <i />{{ t('开始录制', 'Record') }}
            </button>
          </div>
          <template v-if="totals.logOnly < totals.count">
            <div class="bar" aria-hidden="true">
              <i v-for="segment in branches" :key="segment.key" :data-via="segment.key" :style="{ flex: segment.n }"></i>
            </div>
            <div>
              <span v-for="s in segments" :key="s.key" :title="bytes(s.n)"><i :data-via="s.key"></i>{{ s.title }}
                <b>{{ s.label }}</b>
              </span>
            </div>
          </template>
          <small v-if="totals.logOnly" class="mt-2">{{ t(
            totals.logOnly + ' 条连接仅有日志记录，流量未知。',
            'Traffic unknown for ' + totals.logOnly + (totals.logOnly === 1 ? ' connection' : ' connections') + ' found only in logs.',
          ) }}</small>
        </section>
        <div class="section-title">
          <b>{{ details ? t('近 5 分钟 · 按目标与路径汇总', 'Last 5 min · By host and route') : t('流量去向', 'Traffic routes') }}</b>
          <button v-if="details" @click="toggleDetails"><ArrowLeft />{{ t('返回探针', 'Back') }}</button>
          <small v-else>{{ count(totals.count, '连接') }} · {{ t('展开查看命中规则', 'Expand to see rules') }}</small>
        </div>
      </template>
      <div ref="body" class="probe-body">
        <template v-if="!selected">
          <button v-for="app in apps" :key="app.id" class="pick" :title="app.process" :disabled="pending" @click="select(app)">
            <span class="logo"><AppIcon :app-id="app.id" :name="name(app)" /></span>
            <span class="truncate">{{ name(app) }}</span>
            <small v-if="app.count">{{ count(app.count, '连接') }}</small><ChevronRight />
          </button>
          <p v-if="!apps.length && reading?.report">{{ t('最近未识别到应用连接', 'No recent app connections identified') }}</p>
        </template>
        <template v-else-if="flows.length">
          <div v-for="item in flows" :key="item.key" class="line">
            <button :aria-expanded="expanded === item.key" @click="expanded = expanded === item.key ? '' : item.key">
              <Globe />
              <span class="domain truncate" :title="item.host">{{ item.host || '—' }}
                <small v-if="details">{{ count(item.count, '连接') }} · {{ trafficLabel(item) }}</small>
              </span>
              <span class="exit" :class="{ local: item.via === 'direct' }" :title="item.exit">
                <img v-if="item.node?.src" :src="item.node.src" alt="" /><ArrowUpRight v-else-if="item.via === 'direct'" />
                <span class="truncate">{{ item.node?.label ?? item.exit }}</span>
              </span>
              <ChevronDown />
            </button>
            <dl v-if="expanded === item.key">
              <dt>{{ t('目标', 'Target') }}</dt><dd>{{ item.host || '—' }}</dd>
              <dt>{{ t('命中规则', 'Matched rule') }}</dt><dd>{{ [item.rule, item.payload].filter(Boolean).join(', ') || '—' }}</dd>
              <dt>{{ t('分流路径', 'Route') }}</dt><dd>{{ [...item.chains].reverse().join(' → ') || '—' }}</dd>
              <dt>{{ t('连接与流量', 'Connections') }}</dt><dd>{{ count(item.count, '连接') }} · {{ trafficLabel(item) }}</dd>
            </dl>
          </div>
        </template>
        <div v-else-if="reading?.report" class="unseen">
          <Unplug :size="30" /><b>{{ t('近 5 分钟未观测到连接', 'No connections observed in the last 5 min') }}</b>
          <p>{{ t('应用可能未发起请求，或流量未经过 Clash Bee。暂时无法判断是否使用代理。', 'The app may be idle or bypassing Clash Bee. Its route cannot be determined.') }}</p>
        </div>
      </div>
      <footer v-if="selected && !details">
        <button v-if="flows.length" @click="toggleDetails"><ListFilter />{{ t('查看连接', 'Connections') }}</button>
        <button v-else @click="refresh"><RefreshCw />{{ t('重新查看', 'Refresh') }}</button>
        <button :disabled="pending || !reading?.report" @click="configure"><Route />{{ t('配置分流', 'App routing') }}</button>
      </footer>
    </template>
  </div>
</template>

<style scoped src="./probe.css"></style>
