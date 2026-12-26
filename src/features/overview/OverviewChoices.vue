<script setup lang="ts">
import { computed, ref } from 'vue'
import { useResizeObserver } from '@vueuse/core'
import { Check, LoaderCircle, Zap } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useDelay } from '@/features/nodes/useDelay'
import { useTraffic } from '@/features/traffic/store'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { ProxyGroup } from '@/types/subscription'
import OverviewMember from './OverviewMember.vue'
import OverviewLatency from './OverviewLatency.vue'

const props = defineProps<{
  group: ProxyGroup
  /** 由固定栏统一协调保存、关闭菜单和确认后的翻牌。 */
  select: (group: ProxyGroup, member: string) => Promise<void>
}>()
const store = useSubscriptionStore()
const traffic = useTraffic()
const controls = useDelay()
const saving = ref(false)
const list = ref<HTMLElement>()
const selected = computed(() => controls.chosen(props.group))
const manual = computed(() => props.group.type === 'select')
const groupTypes: Record<string, string> = {
  'url-test': '自动测速', fallback: '故障转移', 'load-balance': '负载均衡', relay: '链式代理',
}

/** 复用节点页的全局限制、离线保存及内核确认流程，始终传入原始组名和成员名。 */
async function choose(member: string) {
  if (saving.value || traffic.pending) return
  saving.value = true
  try {
    await props.select(props.group, member)
  } finally {
    saving.value = false
  }
}

// 浮层完成定位后才有可用高度。只初始化一次，后续尺寸变化不打断用户滚动。
const { stop } = useResizeObserver(list, () => {
  if (!list.value?.clientHeight) return
  stop()
  const active = list.value?.querySelector<HTMLElement>('[aria-pressed="true"]')
  if (active) list.value.scrollTop = active.offsetTop - list.value.clientHeight / 2
})
</script>

<template>
  <div ref="list" class="overview-choices">
    <p v-if="!manual">{{ t(groupTypes[group.type] ?? group.type) }} · {{ t('只读', 'Read only') }}</p>
    <p v-if="!group.proxies.length">{{ t('当前组没有可用成员。', 'No members available in this group.') }}</p>
    <div v-for="name in group.proxies" :key="name" class="member-row" :class="{ selected: name === selected }">
      <button
        type="button"
        class="choose"
        :aria-pressed="name === selected"
        :disabled="!manual || controls.restricted(name) || saving || store.busy || traffic.pending"
        :title="controls.restricted(name) ? t('无法全局选择', 'Outside GLOBAL') : name"
        @click="choose(name)"
      >
        <OverviewMember :group="group" :member="name" />
        <Check v-if="name === selected" :size="16" />
      </button>
      <button
        v-if="store.nodeMap.has(name)"
        type="button"
        class="member-test"
        :disabled="controls.pending.has(name) || !!controls.progress"
        :aria-label="t('测试节点延迟') + ' ' + name"
        :title="controls.pending.has(name) ? t('正在测速') : t('测试节点延迟')"
        @click="controls.measure([name], group.name)"
      >
        <LoaderCircle v-if="controls.pending.get(name) === group.name" class="spinning" :size="16" />
        <Zap v-else-if="controls.delay(group.name, name) === undefined" :size="16" fill="currentColor" fill-opacity="0.23" />
        <OverviewLatency v-else :group="group.name" :name="name" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.overview-choices { position: relative; overflow: auto; overscroll-behavior: contain; min-height: 0; }
.overview-choices p { padding: 8px; color: var(--quiet); font-size: 13px; }
.member-row { display: flex; align-items: center; border-radius: 9px; }
.member-row:not(.selected):has(.choose:enabled:hover) { background: var(--subtle); }
.member-row.selected { color: var(--brand); background: var(--tint); }
.member-row button {
  display: flex;
  align-items: center;
  border-radius: 9px;
  outline-offset: -2px;
}
.choose { flex: 1; min-width: 0; gap: 6px; padding: 11px 5px 11px 10px; }
.member-row button:disabled { cursor: default; }
.choose:disabled:not([aria-pressed=true]) { color: var(--quiet); }
.member-test { flex: none; padding: 0 8px; height: 32px; color: var(--brand); white-space: nowrap; }
.member-test:enabled:hover { background: var(--tint); box-shadow: inset 0 0 0 1px var(--brand); }
.member-test:disabled .lucide-zap { opacity: .45; }
.overview-choices :deep(.flag) { width: 20px; height: 20px; }
</style>
