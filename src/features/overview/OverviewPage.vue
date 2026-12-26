<script setup lang="ts">
import { useTraffic } from '@/features/traffic/store'
import { t, clientError } from '@/lib/i18n'
import { computed, ref, watch } from 'vue'
import { useTimeoutFn } from '@vueuse/core'
import { Check, ChevronRight, Copy, EthernetPort, Layers, Power, X } from '@lucide/vue'
import OverviewGroups from './OverviewGroups.vue'
import SubscriptionCard from '@/features/subscriptions/SubscriptionCard.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import FlowArt from './FlowArt.vue'
import TrafficChart from './TrafficChart.vue'
import QuickSettings from './QuickSettings.vue'
import ServiceChecks from './ServiceChecks.vue'
import ProbeEntry from '@/features/probe/ProbeEntry.vue'
import { useNotice } from '@/composables/useNotice'

const { notify } = useNotice()
const store = useSubscriptionStore()
const traffic = useTraffic()
const checks = ref<InstanceType<typeof ServiceChecks>>()

/** 切换时显示请求方向，完成后以实际内核状态为准。 */
const coreStatus = computed(() => {
  if (traffic.pending) {
    return traffic.connectionTarget
      ? t('正在启动内核…', 'Starting core…')
      : t('正在停止内核…', 'Stopping core…')
  }
  return traffic.coreLabel
})

const groups = ref<InstanceType<typeof OverviewGroups>>()
const ports = ref<HTMLDialogElement>()
const feedback = ref<{ address: string; ok: boolean }>()
const { start: clearFeedback } = useTimeoutFn(() => { feedback.value = undefined }, 1800, { immediate: false })

/** 复制与行内显示完全一致的地址；反馈只跟随刚刚操作的入口。 */
async function copyPort(address: string) {
  try {
    await navigator.clipboard.writeText(address)
    feedback.value = { address, ok: true }
  } catch {
    feedback.value = { address, ok: false }
  }
  clearFeedback()
}

const art = ref<InstanceType<typeof FlowArt>>()
const started = ref(0)
// 只在内核从停止变为运行时播放成功反馈，刷新快照和重新进入首页不重播。
watch(() => traffic.coreState, (state, previous) => {
  if (state === 'running' && previous !== 'running' && !traffic.failure) {
    started.value++
    art.value?.trace()
  }
})

const hasGroups = computed(() => store.mode !== '全局' && store.mode !== '直连' && store.groups.length > 0)

/** 连接后按真实路由模式说明流量去向，不将启用系统代理描述成所有流量均经代理。 */
const mode = computed(() => {
  const value = traffic.on ? traffic.live?.runtime?.mode : store.mode
  if (value === '全局') return t('全局模式', 'Global mode')
  if (value === '直连') return t('直连模式', 'Direct mode')
  return value === '规则' ? t('规则模式', 'Rule mode') : ''
})

/** 等待、失败和未知状态优先，只有内核停止时才描述下次启动的偏好。 */
const status = computed(() => {
  const live = traffic.live
  if (traffic.pending) return { title: coreStatus.value }
  if (!live || traffic.failure) return { title: t('接管状态未知', 'Proxy status unknown') }
  if (traffic.coreState === 'failed') return { title: t('代理运行异常', 'Proxy error') }
  if (!traffic.on && traffic.coreState === 'idle') {
    const system = store.config.get('systemProxy')
    const tun = store.read('tun') === true
    const hint = system && tun ? t('下次启动将启用系统代理与 TUN。', 'System proxy and TUN will start with the core.')
      : system ? t('下次启动将启用系统代理。', 'The system proxy will start with the core.')
      : tun ? t('下次启动将启用 TUN。', 'TUN will start with the core.')
      : t('下次启动不启用系统代理或 TUN。', 'System proxy and TUN will stay off on startup.')
    return { title: t('代理已停止', 'Proxy stopped'), hint }
  }
  if (live.systemProxyChanged) {
    return {
      title: t('系统代理已发生变化', 'System proxy changed'),
      hint: t('请检查当前系统代理设置。', 'Check the current system proxy settings.'),
    }
  }
  const system = live.systemProxy
  const tun = live.runtime?.tun
  if (system == null || tun == null || traffic.coreState !== 'running') {
    return { title: t('接管状态未知', 'Proxy status unknown') }
  }
  if (!system && !tun) {
    return traffic.ports.length
      ? { title: t('仅开放本机端口', 'Local ports only'), hint: t('应用需手动填写本机代理地址。', 'Configure the local proxy address in each app.') }
      : { title: t('未启用系统代理或 TUN', 'System proxy and TUN are off') }
  }
  const title = system && tun ? t('系统代理与 TUN 已启用', 'System proxy and TUN enabled')
    : tun ? t('TUN 已启用', 'TUN enabled') : t('系统代理已启用', 'System proxy enabled')
  const hint = live.runtime?.mode === '直连' ? t('流量直接连接，不经过代理节点。', 'Traffic goes directly to its destination.')
    : live.runtime?.mode === '全局' ? t('流量按全局选择转发。', 'Traffic follows the global selection.')
    : tun ? t('已开启虚拟网卡转发，流量按规则分流。', 'TUN traffic follows routing rules.')
    : t('使用系统代理的应用将按规则分流。', 'Apps using the system proxy follow routing rules.')
  return { title, hint }
})

/** 按钮操作与 toggle 使用相同的判断，异常时仍可停止现有实例。 */
const powerHint = computed(() => {
  if (traffic.pending) return coreStatus.value
  return traffic.on ? t('停止内核', 'Stop core') : t('启动内核', 'Start core')
})
</script>
<template>
  <ServiceChecks ref="checks" />
  <Teleport to="#page-actions"><ProbeEntry @error="notify" /></Teleport>
  <section class="overview-card">
    <div class="hero" :class="{ offline: traffic.coreState !== 'running' || traffic.failure }">
      <FlowArt ref="art" :running="traffic.coreState === 'running' && !traffic.failure" />
      <div class="hero-copy">
        <div role="status">
          <div class="connection">
            <i />{{ traffic.failure || !traffic.live ? t('状态未知', 'Unknown') : coreStatus }}
            <Transition name="rise"><span v-if="mode" :key="mode">· {{ mode }}</span></Transition>
          </div>
          <Transition name="rise"><h2 :key="status.title">{{ status.title }}</h2></Transition>
          <div class="status-hint">
            <Transition name="rise"><p v-if="status.hint" :key="status.hint">{{ status.hint }}</p></Transition>
          </div>
        </div>
        <div class="shortcuts">
          <button v-if="hasGroups" aria-haspopup="dialog" @click="groups?.show()">
            <Layers :size="15" />
            {{ t(store.groups.length + ' 个策略组', store.groups.length === 1 ? '1 group' : store.groups.length + ' groups') }}
            <ChevronRight :size="14" />
          </button>
          <button aria-haspopup="dialog" @click="ports?.showModal()">
            <EthernetPort :size="15" />{{ t('本机端口', 'Local ports') }}<ChevronRight :size="14" />
          </button>
        </div>
      </div>
      <button
        class="power"
        :disabled="traffic.pending"
        :title="powerHint"
        :aria-label="t('内核开关')"
        :aria-pressed="traffic.on"
        @click="traffic.toggle()"
      >
        <Power :stroke-width="2.3" />
        <span v-if="started && traffic.coreState === 'running' && !traffic.failure" :key="started" class="pulse" aria-hidden="true">
          <i v-for="i in 3" :key="i" :style="{ animationDelay: (i - 1) * 180 + 'ms' }" />
        </span>
      </button>
    </div>
    <OverviewGroups ref="groups" :key="store.profile?.id" @switched="index => art?.trace(index)" />
    <dialog ref="ports" aria-labelledby="ports-heading" @click.self="ports?.close()" @close="feedback = undefined">
      <div class="section-title">
        <h2 id="ports-heading">{{ t('本机端口', 'Local ports') }}</h2>
        <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="ports?.close()"><X :size="18" /></button>
      </div>
      <p v-if="traffic.failure || !traffic.live">{{ t('状态未知', 'Unknown') }}</p>
      <p v-else-if="!traffic.ports.length">{{ t('暂无监听端口', 'No listening ports') }}</p>
      <div v-for="port in traffic.ports" :key="port.key" class="port-row">
        <span>{{ port.label }}</span>
        <code>{{ port.address }}</code>
        <button :aria-label="t('复制', 'Copy') + ' ' + port.label + ' ' + port.address"
          @click="copyPort(port.address)">
          <template v-if="feedback?.address === port.address && feedback.ok">
            <Check :size="15" />{{ t('已复制', 'Copied') }}
          </template>
          <template v-else><Copy :size="15" />{{ t('复制', 'Copy') }}</template>
        </button>
      </div>
      <div role="status" :class="{ 'sr-only': !feedback || feedback.ok }">
        <template v-if="feedback">
          {{ feedback.ok ? t('已复制', 'Copied') + ' ' + feedback.address : t('无法写入剪贴板，请手动复制地址', 'Clipboard unavailable. Select and copy the address manually.') }}
        </template>
      </div>
    </dialog>
  </section>
  <p v-if="traffic.live?.error || traffic.failure" role="alert" class="network-error">
    {{ traffic.failure || clientError(traffic.live?.error ?? '') }}
    <span v-if="traffic.on">{{
      t('仍使用上次生效的配置', 'The previous profile is still active.')
    }}</span>
    <button @click="checks?.diagnose()">{{ t('立即诊断', 'Diagnose now') }}</button>
  </p>
  <p v-else-if="traffic.live?.syncError" class="network-error" role="alert">
    {{ clientError(traffic.live.syncError) }}
    <button @click="checks?.diagnose()">{{ t('立即诊断', 'Diagnose now') }}</button>
  </p>
  <div class="split">
    <TrafficChart />
    <QuickSettings />
  </div>
  <SubscriptionCard summary />
</template>
<style scoped>
.network-error {
  color: #dc5364;
  font-size: 13px;
}
.network-error button {
  margin-left: 10px;
  color: var(--brand);
  font-weight: 550;
}
.network-error button:hover { text-decoration: underline; }
.overview-card:has(.quick-group[data-state=open]) {
  /* 保证下拉菜单覆盖相邻卡片内定位的数字和曲线端点。 */
  z-index: 1;
}
/* 让扩散光波延伸到下方固定栏的背景，不裁掉策略组的下拉浮层。 */
.hero {
  overflow: visible;
  clip-path: inset(0 0 -60px round var(--r));
}
.hero-copy {
  max-width: 62%;
  text-shadow: 0 1px 5px #00245c66;
}
.hero h2 {
  margin: 5px 0 3px;
  font-size: clamp(23px, 2.3vw, 30px);
  line-height: 1.3;
}
.status-hint {
  /* 启停期间保留一行说明的高度，避免居中的状态和快捷按钮上下跳动。 */
  min-height: 1lh;
  color: #e4efff;
  font-size: 13px;
}
.shortcuts, .shortcuts button {
  display: flex;
  align-items: center;
  gap: 9px;
  flex-wrap: wrap;
}
.shortcuts { margin-top: 12px; }
.shortcuts button {
  padding: 6px 10px;
  font-size: 12px;
  border-radius: 8px;
  border: 1px solid #d5e6ff55;
  background: #90bcff1c;
  gap: 6px;
}
.shortcuts button:hover { background: #ffffff33; }
dialog {
  margin: auto;
  background: var(--card);
  color: var(--ink);
  padding: 18px 22px 24px;
  border-radius: var(--r);
  width: min(420px, 92vw);
}
dialog::backdrop { background: #05193746; }
dialog p { color: var(--body); margin-top: 12px; font-variant-numeric: tabular-nums; }
.port-row {
  display: grid;
  grid-template-columns: 58px 1fr auto;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  padding-block: 9px;
}
.port-row + .port-row { border-top: 1px solid var(--divider); }
.port-row code { user-select: all; color: var(--body); }
.port-row button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-width: 76px;
  height: 32px;
  border-radius: 8px;
  color: var(--brand);
}
.port-row button:hover { background: var(--tint); }
dialog [role=status] { color: var(--warning); font-size: 12px; }
/* 只播放新文案的入场动画，避免 Vue 移除旧文案前两份内容同时占位。 */
.rise-leave-active { display: none; }
@media (prefers-reduced-motion: no-preference) {
  .rise-enter-active { animation: rise .37s cubic-bezier(.2,.8,.25,1); }
  .hero-copy p.rise-enter-active { animation-delay: 65ms; animation-fill-mode: backwards; }
  .power { transition-duration: .3s; }
  .power:has(.pulse) svg { animation: settle .5s ease-out; }
  .pulse i {
    position: absolute;
    inset: 0;
    border-radius: 50%;
    pointer-events: none;
    border: 1.5px solid #bdffff;
    box-shadow: 0 0 8px #64f6ff99, inset 0 0 5px #9aeaff77;
    animation: ripple 1.3s ease-out both;
  }
}
.pulse { position: absolute; inset: 0; pointer-events: none; }
@keyframes rise { from { opacity: .25; transform: translateY(5px); } }
@keyframes settle { 0% { scale: .86; } 60% { scale: 1.08; } }
@keyframes ripple {
  from { opacity: 0; transform: scale(1); }
  32% { opacity: .72; }
  to { opacity: 0; transform: scale(3.35); }
}
@media (max-height: 775px) {
  .hero { min-height: 130px; padding-block: 8px; }
  .hero h2 { font-size: 23px; margin-block: 3px 2px; }
  .shortcuts { margin-top: 7px; }
}
</style>
