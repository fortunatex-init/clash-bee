<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/lib/i18n'
import { useDelay } from '@/features/nodes/useDelay'

/** 固定栏与候选列表按原组名和节点名读取同一份手测结果。 */
const props = defineProps<{ group: string; name: string }>()
const controls = useDelay()
const delay = computed(() => controls.delay(props.group, props.name))
const timing = computed(() => controls.details(props.group, props.name))
/** 仅首页胶囊使用三色分级；未测速不渲染标签，超时与高延迟都使用红色。 */
const tier = computed(() => {
  const ms = delay.value
  if (ms === undefined) return
  if (ms === null || ms >= 250) return 'high'
  return ms < 100 ? 'good' : 'mid'
})
</script>

<template>
  <span
    v-if="delay !== undefined"
    class="latency"
    :data-tier="tier"
    :class="{ stale: timing?.stale, failed: delay === null }"
    :title="timing?.title"
  >{{ delay === null ? t('超时', 'Timeout') : delay + ' ms' }}</span>
</template>

<style scoped>
.latency { flex: none; color: var(--positive); font-size: 12px; font-variant-numeric: tabular-nums; }
.failed { color: var(--warning); }
.stale { opacity: .65; }
</style>
