<script setup lang="ts">
import { computed } from 'vue'
import { ArrowRightLeft, Globe2 } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useDelay } from '@/features/nodes/useDelay'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { builtins } from '@/features/nodes/catalog'
import { describeGroup } from '@/features/nodes/groupIcon'
import { describeNode } from '@/features/nodes/regions'
import { nodeTitle } from '@/features/nodes/useNodeSearch'
import GroupIcon from '@/features/nodes/GroupIcon.vue'
import OverviewLatency from './OverviewLatency.vue'
import type { ProxyGroup } from '@/types/subscription'

/** 固定栏与抽屉共用组摘要。传入 member 时只展示候选成员。 */
const props = defineProps<{
  group: ProxyGroup
  member?: string
  /** 保存期间固定栏保留原牌面，null 表示此前没有选点。 */
  held?: string | null
}>()
const store = useSubscriptionStore()
const controls = useDelay()
const display = computed(() => {
  const result = describeGroup(props.group)
  if (controls.globalMode) result.label = t('全局节点', 'Global proxy')
  else if (!store.groups.length) result.label = t('全部节点')
  return result
})
const name = computed(() => props.held !== undefined ? props.held : props.member ?? controls.chosen(props.group))
const node = computed(() => name.value && store.nodeMap.has(name.value) ? describeNode(name.value) : null)
/** 嵌套组不冒充实际出口，只有叶子节点使用地区图标及手测结果。 */
const nested = computed(() => {
  if (!name.value || node.value) return
  const group = store.groups.find(g => g.name === name.value)
  return group && describeGroup(group)
})
const label = computed(() => {
  const key = name.value
  if (!key) {
    if (props.group.type === 'load-balance') return t('负载均衡')
    if (props.group.type === 'relay') return t('链式代理')
    return props.group.type === 'select' ? t('未选择') : t('自动', 'Automatic')
  }
  if (node.value) return store.nodeNote(key)?.alias || node.value.label
  return nested.value?.label ?? (Object.hasOwn(builtins, key) ? t(builtins[key]!) : key)
})
</script>

<template>
  <span v-if="member == null" class="group-mark">
    <GroupIcon :display="display" :size="18" />
  </span>
  <span class="identity">
    <small v-if="member == null" :title="display.label">{{ display.label }}</small>
    <span class="choice" :title="node && name ? nodeTitle(name, store.nodeNote(name)) : label">
      <img v-if="node?.src" class="flag" :src="node.src" :alt="node.region" />
      <GroupIcon v-else-if="nested" :display="nested" :size="16" />
      <component v-else-if="name" :is="node ? Globe2 : ArrowRightLeft" :size="16" />
      <span>{{ label }}</span>
    </span>
  </span>
  <!-- 候选行的延迟属于独立测速按钮，点击数值重测时不会选中节点。 -->
  <OverviewLatency v-if="member == null && node && name" :group="group.name" :name="name" />
</template>

<style scoped>
.group-mark {
  flex: none;
  display: grid;
  place-items: center;
  width: 35px;
  height: 35px;
  border-radius: 10px;
  background: var(--tint);
  color: var(--brand);
}
.group-mark :deep(.group-icon) { color: inherit; }
.identity { min-width: 0; flex: 1; text-align: left; }
.identity small, .choice > span:last-child {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.identity small { font-size: 12px; color: var(--quiet); margin-bottom: 3px; }
.choice { display: flex; align-items: center; gap: 6px; font-size: 13px; font-weight: 580; }
.choice .flag { width: 16px; height: 16px; flex: none; }
</style>
