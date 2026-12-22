<script setup lang="ts">
import { useTraffic } from '@/features/traffic/store'
import { count, t, clientError } from '@/lib/i18n'
import { computed } from 'vue'
import { describeNode, globalSelectionKey } from '@/features/nodes/regions'
import { ChevronRight, Power, Globe2, Cloud } from '@lucide/vue'
import SubscriptionCard from '@/features/subscriptions/SubscriptionCard.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import FlowArt from './FlowArt.vue'
import TrafficChart from './TrafficChart.vue'
import QuickSettings from './QuickSettings.vue'
import ServiceChecks from './ServiceChecks.vue'

const store = useSubscriptionStore()
const traffic = useTraffic()

/** 单个手选组可直接显示其选择，多组有各自的选择时仅做汇总，避免误报当前出口。 */
const summary = computed(() => {
  const groups = store.groups
  if (store.mode === '直连') return { label: t('直连模式', 'Direct mode') }
  if (store.mode === '全局') {
    const selected = store.selected(globalSelectionKey)
    if (selected === 'DIRECT') return { label: t('直连') }
    return selected && (store.runtime || store.nodeMap.has(selected))
      ? describeNode(selected)
      : { label: t('选择全局节点', 'Choose a global proxy') }
  }
  const selections = groups.flatMap((group) => {
    const choice = store.selected(group.name)
    return choice && group.proxies.includes(choice) ? [{ group: group.name, choice }] : []
  })
  if (!groups.length) {
    const selected = store.selected('全部节点')
    return selected && store.nodeMap.has(selected)
      ? describeNode(selected)
      : { label: t('选择代理节点') }
  }
  if (selections.length === 1) {
    const { group, choice } = selections[0]
    const node = describeNode(choice)
    return { ...node, label: group + ' · ' + node.label }
  }
  const selected = selections.length
    ? ' · ' +
      (store.runtime
        ? t(count(selections.length, '组') + '运行中', selections.length + ' active')
        : t('已选择 ' + count(selections.length, '组'), selections.length + ' selected'))
    : ''
  return { label: count(groups.length, '代理组') + selected }
})
</script>
<template>
  <ServiceChecks />
  <section class="hero" :class="{ offline: traffic.coreState !== 'running' }">
    <FlowArt />
    <div class="hero-copy">
      <div class="connection">
        <i />{{
          traffic.coreState === 'failed'
            ? t('内核异常', 'Core error')
            : t(traffic.coreState === 'running' ? '已开启' : '已关闭')
        }}
        <span class="config-only">{{
          traffic.pending ? t('正在切换…', 'Switching…') : t('本机代理', 'Local proxy')
        }}</span>
      </div>
      <p v-if="traffic.ports" class="addresses">{{ traffic.ports }}</p>
      <span class="uptime"
        ><Cloud :size="16" />{{ store.profile?.name }} · {{ count(store.nodes.length, '节点') }}</span
      >
      <button class="node-pick" @click="$router.push('/nodes')" :aria-label="t('选择代理节点')">
        <img
          v-if="'src' in summary && summary.src"
          class="flag"
          :src="summary.src"
          :alt="summary.region"
        />
        <Globe2 v-else :size="18" />
        <strong :title="summary.label">{{ summary.label }}</strong>
        <ChevronRight :size="17" />
      </button>
    </div>
    <button
      class="power"
      :disabled="traffic.pending"
      :title="
        traffic.on ? t('停止本机代理', 'Stop local proxy') : t('启动本机代理', 'Start local proxy')
      "
      :aria-label="t('连接开关')"
      :aria-pressed="traffic.on"
      @click="traffic.toggle()"
    >
      <Power :stroke-width="2.3" />
    </button>
  </section>
  <p v-if="traffic.live?.error || traffic.failure" role="alert" class="network-error">
    {{ traffic.failure || clientError(traffic.live?.error ?? '') }}
    <span v-if="traffic.on">{{
      t('仍使用上次生效的配置', 'The previous profile is still active.')
    }}</span>
  </p>
  <p v-else-if="traffic.live?.syncError" class="network-error" role="alert">
    {{ clientError(traffic.live.syncError) }}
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
.addresses {
  font-size: 13px;
  color: #e1edff;
  margin-top: 7px;
  letter-spacing: 0;
  font-variant-numeric: tabular-nums;
}
.hero-copy {
  position: relative;
  min-width: 0;
  max-width: 65%;
}
/* 长订阅名或多端口可能延伸到地球高光处，遮罩只跟随文案宽度，不影响按钮。 */
.hero-copy::before {
  content: '';
  position: absolute;
  inset: -100% -72px -100% 0;
  background: linear-gradient(90deg, transparent 270px, #082973d9 410px);
  mask-image: linear-gradient(270deg, transparent, #000 72px);
  z-index: -1;
  pointer-events: none;
}
.node-pick {
  max-width: 100%;
}
.node-pick strong,
.uptime {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.uptime {
  display: block;
}
.uptime svg {
  display: inline;
  margin-right: 6px;
  vertical-align: -3px;
}
.config-only {
  font-size: 12px;
  font-weight: 500;
  border-radius: 20px;
  padding: 5px 10px;
  background: #318fff55;
  color: #e1f3ff;
}
.node-pick img,
.node-pick svg {
  flex: none;
}
.node-pick img {
  border-radius: 50%;
}
</style>
