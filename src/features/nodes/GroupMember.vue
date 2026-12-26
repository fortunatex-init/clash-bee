<script setup lang="ts">
import { computed } from 'vue'
import { Check } from '@lucide/vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'
import type { ProxyGroup } from '@/types/subscription'
import { builtins, exitLatency, resolveGroupExit } from './catalog'
import GroupIcon from './GroupIcon.vue'
import type { GroupDisplay } from './groupIcon'
import { describeNode } from './regions'
import { nodeTitle } from './useNodeSearch'
import { useDelay } from './useDelay'

/** 外层按钮始终选择策略组，第二行只读展示当前实例实际选中的出口。 */
const props = defineProps<{
  name: string
  display: GroupDisplay
  groups: ReadonlyMap<string, ProxyGroup>
  selected: boolean
}>()
const store = useSubscriptionStore()
const controls = useDelay()
const exit = computed(() => store.runtime
  ? resolveGroupExit(props.name, props.groups, controls.chosen)
  : undefined)
const identity = computed(() => {
  const name = exit.value?.name
  if (!name) return
  return Object.hasOwn(builtins, name) ? { label: t(builtins[name]), src: undefined } : describeNode(name)
})

/** 同名节点只采用能确认来源的探测，手测沿用原有按组、来源和目标隔离的缓存。 */
const latency = computed(() => {
  if (!exit.value || Object.hasOwn(builtins, exit.value.name)) return
  const { owner, name } = exit.value
  const details = controls.details(owner.name, name)
  const probe = store.groupProbe(owner.name, name)
  const result = exitLatency(probe, controls.delay(owner.name, name), details?.tested)
  const ms = result.value
  // 与概览中策略组的延迟分级保持一致。未测和失败分开显示。
  const tier = ms === undefined ? undefined : ms === null || ms >= 250 ? 'high' : ms < 100 ? 'good' : 'mid'
  return {
    tier,
    text: ms === undefined ? '—' : ms === null ? t('失败') : ms + ' ms',
    title: result.manual ? details?.title : undefined,
    stale: result.manual && details?.stale,
  }
})
</script>

<template>
  <GroupIcon :display="display" :size="22" />
  <span class="group-info">
    <span class="heading">
      <b :title="name">{{ display.label }}</b>
      <Check v-if="selected" :size="16" />
    </span>
    <small class="exit">
      <img v-if="identity?.src" :src="identity.src" alt="" width="15" height="15" />
      <span class="label" :title="exit && nodeTitle(exit.name, store.nodeNote(exit.name))">{{
        (exit && store.nodeNote(exit.name)?.alias) || identity?.label || t('代理组')
      }}</span>
      <span v-if="latency" class="delay" :class="{ stale: latency.stale }" :data-tier="latency.tier"
        :title="latency.title">{{ latency.text }}</span>
    </small>
  </span>
</template>

<style scoped>
.group-info { min-width: 0; flex: 1; padding-right: 4px; }
.heading, .exit { display: flex; align-items: center; gap: 6px; }
.heading b, .label { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.heading b { font-size: 13px; font-weight: 580; }
.heading svg { margin-left: auto; color: var(--brand); }
.exit { font-size: 11.5px; color: var(--quiet); margin-top: 2px; }
.exit img { flex: none; border-radius: 50%; box-shadow: 0 0 0 1px #7991af36; }
.delay { margin-left: auto; flex: none; font-size: 12px; line-height: 1.45; font-weight: 550; font-variant-numeric: tabular-nums; }
.delay[data-tier=good] { color: var(--positive); }
.delay[data-tier=mid] { color: var(--warning); }
.delay[data-tier=high] { color: light-dark(#c43f46, #ff898e); }
.stale { opacity: .65; }
</style>
