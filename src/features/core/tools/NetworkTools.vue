<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { LoaderCircle, RefreshCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import NetworkProxies from './NetworkProxies.vue'
import type { RuntimeTarget } from '@/features/nodes/runtimeProxy'

const props = defineProps<{ initial: RuntimeTarget }>()
// 代理集合和策略组共用运行详情，只读取当前选中的分类。
const modes = computed(() => [
  { id: 'groups', label: t('策略组', 'Groups') },
  { id: 'proxies', label: t('全部代理', 'All proxies') },
  { id: 'proxyProviders', label: t('代理集合', 'Proxy providers') },
] as const)
const mode = ref<(typeof modes.value)[number]['id']>(props.initial.mode)
// 从详情切换到其他标签后，返回时正常展示列表。
const initialName = ref(props.initial.name)
const hint = computed(() => {
  if (mode.value === 'proxyProviders')
    return t('健康检查使用集合自身的测速配置。', 'Health checks use the provider’s test settings.')
  return t('选点与测速参数仅本次生效，不覆盖已保存的设置。', 'Selections and test settings here do not overwrite saved preferences.')
})
const panel = ref<InstanceType<typeof NetworkProxies>>()
const busy = ref(false)
const error = ref('')
const notice = ref('')
let disposed = false
onScopeDispose(() => {
  disposed = true
})

/** 同一面板一次执行一个操作。卸载后不再展示旧结果或请求新的运行快照。 */
async function execute(task: () => Promise<string | void>) {
  if (busy.value || disposed) return
  busy.value = true
  notice.value = error.value = ''
  try {
    const message = await task()
    if (!disposed && message) notice.value = message
  } catch (reason) {
    if (!disposed)
      error.value = reason instanceof Error ? reason.message : t('内核请求失败', 'Core request failed.')
  } finally {
    busy.value = false
  }
}

/** 子视图按类型重建。手动刷新当前层级时保留搜索条件。 */
function refresh() {
  void execute(async () => panel.value?.refresh())
}
onMounted(refresh)
watch(mode, () => { initialName.value = undefined })
watch(mode, refresh, { flush: 'post' })
</script>

<template>
  <div class="network tool-stack">
    <div class="tool-row">
      <div class="net-tabs">
        <button
          v-for="tab in modes"
          :key="tab.id"
          :aria-pressed="mode === tab.id"
          :disabled="busy"
          @click="mode = tab.id"
        >
          {{ tab.label }}
        </button>
      </div>
      <span class="tool-note tool-grow">{{ hint }}</span>
      <button class="tool-button" :disabled="busy" @click="refresh">
        <LoaderCircle v-if="busy" class="animate-spin" :size="15" />
        <RefreshCw v-else :size="15" />{{ t('刷新', 'Refresh') }}
      </button>
    </div>
    <p v-if="error" class="tool-error" role="alert">{{ error }}</p>
    <p v-else-if="notice" class="tool-ok" role="status">{{ notice }}</p>
    <NetworkProxies ref="panel" :key="mode" :mode :initial-name :busy :execute />
  </div>
</template>

<style scoped>
.network {
  min-width: 0;
  grid-template-columns: minmax(0, 1fr);
}
.net-tabs {
  display: inline-flex;
  gap: 3px;
  padding: 3px;
  background: var(--subtle);
  border-radius: 10px;
}
.net-tabs button {
  padding: 6px 13px;
  color: var(--quiet);
  font-weight: 550;
  font-size: 13px;
  border-radius: 8px;
}
.net-tabs button[aria-pressed='true'] {
  color: var(--brand);
  background: var(--card);
  box-shadow: var(--shadow);
}
.network :deep(.net-line) {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 56px;
  padding: 10px 14px;
  color: var(--body);
  font-size: 13px;
}
.network :deep(.net-line:hover) {
  background: var(--back);
}
.network :deep(.net-name) {
  display: block;
  font-size: 13px;
  font-weight: 600;
  color: var(--ink);
  text-align: left;
}
.network :deep(.net-name),
.network :deep(.net-clip) {
  text-overflow: ellipsis;
  overflow: hidden;
  white-space: nowrap;
}
.network :deep(.net-icon) {
  display: grid;
  place-items: center;
  flex: none;
  width: 32px;
  height: 32px;
  border-radius: 10px;
  color: var(--brand);
  background: var(--tint);
}
.network :deep(.net-link) {
  color: var(--brand);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  min-height: 30px;
  padding-inline: 8px;
  border-radius: 7px;
  white-space: nowrap;
}
.network :deep(.net-link:enabled:hover) {
  background: var(--tint);
}
.network :deep(.net-link:disabled) {
  opacity: 0.6;
}
.network :deep(.net-meta) {
  font-variant-numeric: tabular-nums;
  color: var(--quiet);
  font-size: 12px;
  white-space: nowrap;
}
.network :deep(.net-expand) {
  padding: 10px 14px;
  background: var(--back);
  font-size: 12px;
  color: var(--body);
  overflow-wrap: anywhere;
}
.network :deep(summary) {
  cursor: pointer;
  font-size: 12px;
  color: var(--quiet);
}
.network :deep(pre) {
  color: var(--body);
  background: var(--subtle);
  font-size: 12px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  max-height: 210px;
  overflow-y: auto;
  border-radius: 8px;
  padding: 10px;
  margin-top: 8px;
}
</style>
