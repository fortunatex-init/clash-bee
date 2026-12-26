<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import ProbeEntry from '@/features/probe/ProbeEntry.vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
  ArrowDown, ArrowLeft, ArrowUp, ArrowUpRight, Check, ChevronRight, Copy, Globe2,
  LoaderCircle, LogOut, Monitor, Network, Power, RefreshCw, Search, Settings2, Star, X, Zap,
} from '@lucide/vue'
import { Switch } from '@/components/ui/switch'
import { language, t, useDeviceLanguage } from '@/lib/i18n'
import { describeNode } from '@/features/nodes/regions'
import { nodeTitle, useNodeSearch } from '@/features/nodes/useNodeSearch'
import { fields, displayValue } from '@/features/overrides/fields'
import type { PanelAction, PanelSnapshot } from './useTrayPanel'

useDeviceLanguage()
const data = shallowRef<PanelSnapshot>()
const panel = ref<HTMLElement>()
const view = ref<'home' | 'nodes' | 'copy'>('home')
const feedback = ref('')
const search = ref<HTMLInputElement>()
const entries = ref<HTMLElement>()
// 速率快照复用同一目录，不因速率变化重新识别地区或重置输入。
const catalog = computed(() => data.value?.catalog)
const { query, keyword, matchesGroup, matchesMember } = useNodeSearch(
  () => catalog.value?.members ?? [], () => catalog.value?.groups ?? [],
)
const results = computed(() => {
  const members = catalog.value?.members ?? []
  if (!keyword.value || matchesGroup(group.value?.label ?? '')) return members
  return members.filter(node => matchesMember(node.name))
})
const selected = computed(() => data.value?.selected ? describeNode(data.value.selected) : undefined)
const current = computed(() => data.value?.catalog.members.find(m => m.name === data.value?.selected))
const group = computed(() => data.value?.catalog.groups.find(g => g.name === data.value?.group))
const disabled = computed(() => data.value?.busy || !data.value?.profile)
let timer: number | undefined
let stop: UnlistenFn | undefined
let disposed = false

// 换组时沿用关键词，退出节点列表后清空。翻页动效不延迟搜索框获得焦点。
watch(view, page => {
  if (page === 'nodes') search.value?.focus()
  else query.value = ''
  // 只移动新页内容，保留顶栏和搜索焦点。收起面板时不播放返回动画。
  if (!data.value || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const start = page === 'home' ? '-10px' : '10px'
  panel.value?.querySelectorAll(':scope > :not(header, .toast)').forEach(el => {
    el.animate([{ translate: start, opacity: .25 }, { translate: '0px', opacity: 1 }],
      { duration: 160, easing: 'ease-out' })
  })
}, { flush: 'post' })
watch(keyword, () => {
  if (entries.value) entries.value.scrollTop = 0
})

/** 清空时保留搜索框焦点，不改变分组和选点。 */
function clearSearch() {
  query.value = ''
  search.value?.focus()
}

/** 剪贴板操作在当前有焦点的面板完成，无需授予原生剪贴板权限。 */
async function copy(address: string) {
  try {
    await navigator.clipboard.writeText(address)
    view.value = 'home'
    flash(t('已复制代理地址', 'Proxy address copied'))
  } catch {
    flash(t('无法写入剪贴板', 'Clipboard unavailable'))
  }
}

/** 短暂显示面板本地操作反馈，其他操作沿用主窗口的通知。 */
function flash(message: string) {
  window.clearTimeout(timer)
  feedback.value = message
  timer = window.setTimeout(() => { feedback.value = '' }, 2000)
}

/** 面板只发送用户意图，所有开关等待主窗口回读后再展示。 */
async function send(kind: PanelAction['kind'] | 'hide' | 'main' | 'quit', value?: string) {
  try {
    await invoke('panel_action', { action: { kind, value, token: data.value?.token } })
  } catch {
    flash(t('操作失败，请打开主窗口', 'Open the main window to retry'))
  }
}

/** 收起时丢弃上次选择和缓存。速率增量只复用同一次打开期间的节点目录。 */
function receive(next: PanelSnapshot | null) {
  if (!next) {
    data.value = undefined
    feedback.value = ''
    view.value = 'home'
    return
  }
  language.value = next.language === 'zh' ? 'zh' : 'en'
  const catalog = next.catalog ?? data.value?.catalog
  if (!catalog) return
  if ((view.value === 'nodes' && !next.group) || (view.value === 'copy' && !next.addresses.length))
    view.value = 'home'
  data.value = { ...next, catalog }
}

/** Esc 依次清空关键词、返回概览、隐藏面板，输入法选字期间交给输入法处理。 */
function escape(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.isComposing) return
  if (view.value === 'nodes' && query.value) clearSearch()
  else if (view.value === 'home') void send('hide')
  else view.value = 'home'
}

/** 使用真实延迟，超时与尚未测速分开展示。 */
function latency(delay?: number | null) {
  return delay === null ? t('超时', 'Timeout') : delay === undefined ? '' : delay + ' ms'
}

onMounted(async () => {
  window.addEventListener('keydown', escape)
  stop = await listen<PanelSnapshot | null>('panel-snapshot', e => receive(e.payload), { target: 'panel' })
  if (disposed) stop()
  else await send('ready')
})
onScopeDispose(() => {
  disposed = true
  stop?.()
  window.removeEventListener('keydown', escape)
  window.clearTimeout(timer)
})
</script>

<template>
  <div ref="panel" class="shell tray-panel" :class="{ dark: data?.dark }">
    <header>
      <template v-if="view === 'home'">
        <img src="/bee.svg" width="25" alt="" /><strong>Clash Bee</strong>
      </template>
      <template v-else>
        <button :title="t('返回', 'Back')" @click="view = 'home'"><ArrowLeft /></button>
        <strong>{{ view === 'nodes' ? t('代理节点') : t('复制代理地址', 'Copy proxy address') }}</strong>
      </template>
      <button class="settings" :title="t('应用设置')" @click="send('settings')"><Settings2 /></button>
      <button :title="t('显示主窗口', 'Show main window')" @click="send('main')"><ArrowUpRight /></button>
    </header>
    <div v-if="!data" class="waiting"><LoaderCircle class="spinning" /></div>
    <template v-else-if="view === 'home'">
      <section class="summary">
        <div class="state">
          <i :class="data.state"></i><b>{{ data.status }}</b>
          <span class="truncate" :title="data.profile">{{ data.profile || t('未选择订阅', 'No profile') }}</span>
        </div>
        <div class="speeds">
          <span><ArrowDown />{{ data.down }}</span><span><ArrowUp />{{ data.up }}</span>
        </div>
      </section>
      <button class="node" :disabled="!group" @click="view = 'nodes'">
        <img v-if="selected?.src" :src="selected.src" alt="" /><Globe2 v-else />
        <span class="truncate">
          <small v-if="group" class="truncate">{{ group.label }}</small>
          <b :title="current && nodeTitle(current.name, current.annotation)">{{
            current?.annotation?.alias || selected?.label ||
              (data.mode === '直连' ? t('直连模式', 'Direct mode') : t('选择代理节点'))
          }}</b>
        </span>
        <em :class="{ warning: current?.delay === null, stale: current?.timing?.stale }"
          :title="current?.timing?.title">{{ latency(current?.delay) }}</em><ChevronRight v-if="group" />
      </button>
      <div class="toggles">
        <label><Monitor />{{ t('系统代理') }}
          <small v-if="!data.connected">{{ t('内核启动后生效', 'On core start') }}</small>
          <small v-else-if="data.system == null">{{ t('状态未知', 'Unknown') }}</small>
          <Switch :aria-label="t('系统代理')" :disabled="disabled || data.system == null"
            :model-value="data.system === true" @update:model-value="send('system')" />
        </label>
        <label><Network />{{ t('TUN 模式') }}
          <small v-if="!data.connected">{{ t('内核启动后生效', 'On core start') }}</small>
          <small v-else-if="data.tun == null">{{ t('状态未知', 'Unknown') }}</small>
          <small v-else-if="data.warning" class="warning" :title="data.warning">{{ t('关闭将停止内核', 'Off stops core') }}</small>
          <Switch :aria-label="t('TUN 模式')" :disabled="disabled || data.tun == null"
            :model-value="data.tun === true" @update:model-value="send('tun')" />
        </label>
      </div>
      <div class="segments" role="group" :aria-label="t('代理模式')">
        <button v-for="mode in fields.mode.options" :key="mode" :disabled="disabled"
          :aria-pressed="data.mode === mode" @click="data.mode !== mode && send('mode', mode)">
          {{ displayValue(mode) }}
        </button>
      </div>
      <div class="tools">
        <button :disabled="disabled || !data.testable" :title="group?.label" @click="send('test')">
          <Zap fill="currentColor" fill-opacity="0.23" />{{ data.progress || t('本组测速', 'Test group') }}
        </button>
        <button :disabled="disabled || !data.remote" @click="send('update')">
          <RefreshCw :class="{ spinning: data.updating }" />{{ t('更新订阅', 'Update profile') }}
        </button>
        <button :disabled="!data.addresses.length" @click="data.addresses.length === 1 ? copy(data.addresses[0].address) : view = 'copy'">
          <Copy />{{ t('复制代理', 'Copy proxy') }}
        </button>
        <button class="power-button" :class="{ start: !data.connected }" :disabled="data.busy" @click="send('power')">
          <Power />{{ data.connected ? t('停止内核', 'Stop core') : data.profile ? t('启动内核', 'Start core') : t('导入订阅') }}
        </button>
      </div>
    </template>
    <template v-else-if="view === 'nodes'">
      <select :aria-label="t('代理组')" :value="data.group" :disabled="disabled"
        @change="send('group', ($event.target as HTMLSelectElement).value)">
        <option v-for="item in data.catalog.groups" :key="item.name" :value="item.name">{{ item.label }}</option>
      </select>
      <div class="search" role="search" :aria-label="t('搜索代理组或节点')">
        <Search />
        <input ref="search" v-model="query" type="text" :aria-label="t('搜索代理组或节点')"
          :placeholder="t('搜索节点、协议或地区', 'Search nodes, protocols or regions')" />
        <button v-if="query" :aria-label="t('清空搜索')" @click="clearSearch"><X /></button>
      </div>
      <div ref="entries" :key="data.group" class="entries">
        <button v-for="node in results" :key="node.name" :title="nodeTitle(node.name, node.annotation)"
          :aria-pressed="node.name === data.selected" :disabled="disabled || node.disabled"
          @click="node.name !== data.selected && send('choose', node.name); view = 'home'">
          <Star v-if="node.favorite" class="star" />
          <span class="truncate">{{ node.annotation?.alias || node.name }}</span>
          <em :class="{ warning: node.delay === null, stale: node.timing?.stale }"
            :title="node.timing?.title">{{ latency(node.delay) }}</em>
          <Check v-if="node.name === data.selected" />
        </button>
        <p v-if="!results.length" role="status">{{ keyword ? t('没有匹配项') : t('暂无可用节点', 'No proxies available') }}</p>
      </div>
    </template>
    <div v-else class="entries">
      <button v-for="item in data.addresses" :key="item.label" @click="copy(item.address)">
        <b>{{ item.label }}</b><span>{{ item.address }}</span><Copy />
      </button>
    </div>
    <footer v-if="view === 'home'">
      <ProbeEntry compact @error="flash" />
      <button class="quit" @click="send('quit')"><LogOut />{{ t('退出 Clash Bee', 'Quit Clash Bee') }}</button>
    </footer>
    <div v-if="feedback || data?.notice" class="toast" role="status">{{ feedback || data?.notice }}</div>
  </div>
</template>

<style scoped>
em.stale:not(:hover) { opacity: 0.62; }
.tray-panel {
  background: var(--card);
  border: 1px solid var(--line);
  padding: 10px 15px 7px;
  height: 100vh;
  display: flex;
  flex-direction: column;
  gap: 9px;
  overflow: auto;
  user-select: none;
  font-size: 13px;
}
header, header button, .state, .speeds, .speeds span, .node, label, .tools button, .entries button {
  display: flex; align-items: center; gap: 8px;
}
header { height: 32px; flex: none; gap: 5px; }
header strong { margin-left: 3px; font-size: 15px; letter-spacing: -.3px; }
header button { width: 30px; height: 30px; justify-content: center; border-radius: 8px; }
.settings, label :deep([data-slot='switch']), em { margin-left: auto; }
svg { width: 17px; height: 17px; color: var(--body); }
button:disabled { cursor: default; opacity: .58; }
button:enabled:hover { background: var(--subtle); }
.waiting { margin: auto; }
.summary {
  background: linear-gradient(115deg,#1543bc,#2466f6 76%,#3384ff);
  padding: 13px 15px;
  border-radius: 14px;
  color: white;
}
.dark .summary { background: linear-gradient(115deg,#152f74,#1e51bc); }
.state i { width: 8px; height: 8px; flex: none; border-radius: 50%; background: #d7ddf0; }
.state i.running { background: #54f3b4; box-shadow: 0 0 0 4px #54f3b420; }
.state i.failed { background: #ffaf76; }
.state b { white-space: nowrap; }
.state span { margin-left: auto; font-size: 12px; opacity: .88; }
.speeds { margin-top: 9px; gap: 0; }
.speeds span { flex: 1; font-size: 15px; font-weight: 600; font-variant-numeric: tabular-nums; gap: 5px; }
.speeds span + span { padding-left: 12px; border-left: 1px solid #ffffff44; }
.speeds svg { color: #b1ffed; }
.speeds span + span svg { color: #dbecff; }
.node { text-align: left; min-height: 52px; border: 1px solid var(--line); padding: 6px 10px; border-radius: 11px; }
.node img { width: 21px; border-radius: 50%; }
small { display: block; color: var(--quiet); font-size: 11px; }
em { color: var(--positive); white-space: nowrap; font-size: 12px; font-style: normal; }
.toggles { padding: 0 5px; }
label { min-height: 38px; font-weight: 500; }
.warning { color: var(--warning); }
.segments button { height: 30px; }
.tools { margin-top: auto; display: grid; grid-template-columns: repeat(2, 1fr); gap: 8px; }
.tools button, select { border: 1px solid var(--line); border-radius: 10px; justify-content: center; height: 39px; }
.tools svg, .entries svg { color: var(--brand); width: 16px; height: 16px; }
.tools .power-button, .power-button svg { color: #d54050; }
.dark .power-button, .dark .power-button svg { color: #ff919f; }
.tools .start { color: white; background: var(--ocean-blue); }
.tools .start svg { color: white; }
.tools .start:enabled:hover { background: #144ccc; }
select { padding: 0 10px; background: var(--subtle); flex: none; }
.search { flex: none; width: 100%; }
.search button { padding: 4px; margin-right: -6px; border-radius: 6px; }
.search button:hover { background: var(--line); }
.entries { overflow: auto; }
.entries button { width: 100%; padding: 12px 9px; border-bottom: 1px solid var(--divider); text-align: left; }
.entries button[aria-pressed='true'] { background: var(--tint); color: var(--brand); }
.entries .star { color: #e8ab32; fill: currentColor; }
.entries p { color: var(--quiet); padding: 15px; text-align: center; }
footer { display: flex; align-items: center; gap: 6px; border-top: 1px solid var(--divider); padding-top: 5px; flex: none; }
.quit {
  display: flex; align-items: center; justify-content: center; gap: 7px;
  flex: 1; height: 30px; border-radius: 8px; color: var(--body);
}
.quit svg { color: currentColor; width: 15px; height: 15px; }
.quit:enabled:hover { color: #c43140; }
.dark .quit:enabled:hover { color: #ff919f; }
.toast {
  position: fixed; bottom: 54px; left: 50%; transform: translateX(-50%);
  background: var(--ink); color: var(--card); padding: 8px 13px; border-radius: 10px;
  width: max-content; max-width: 90%; overflow-wrap: anywhere; pointer-events: none;
}
</style>
