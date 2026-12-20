<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { LoaderCircle, RefreshCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import NetworkProxies from './NetworkProxies.vue'
import NetworkRules from './NetworkRules.vue'

const props = defineProps<{ section: 'proxies' | 'providers' | 'rules' }>()
const modes = computed(() => {
  // 外层决定可用资源，内层操作名直接对应原生接口。
  const tabs: Record<typeof props.section, Record<string, string>> = {
    proxies: { groups: t('策略组', 'Groups'), proxies: t('全部代理', 'All proxies') },
    providers: { proxyProviders: t('代理集合', 'Proxy providers') },
    rules: { rules: t('分流规则', 'Rules'), ruleProviders: t('规则集合', 'Rule providers') },
  }
  return tabs[props.section]
})
const mode = ref(Object.keys(modes.value)[0])
const panel = ref<{ refresh: () => Promise<void> }>()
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
watch(mode, refresh, { flush: 'post' })
</script>

<template>
  <div class="network tool-stack">
    <div class="tool-row">
      <div v-if="Object.keys(modes).length > 1" class="net-tabs">
        <button
          v-for="(label, key) in modes"
          :key="key"
          :aria-pressed="mode === key"
          :disabled="busy"
          @click="mode = key"
        >
          {{ label }}
        </button>
      </div>
      <span class="tool-note tool-grow">{{ t('仅作用于当前运行的内核', 'Runtime changes only') }}</span>
      <button class="tool-button" :disabled="busy" @click="refresh">
        <LoaderCircle v-if="busy" class="animate-spin" :size="15" />
        <RefreshCw v-else :size="15" />{{ t('刷新', 'Refresh') }}
      </button>
    </div>
    <p v-if="error" class="tool-error" role="alert">{{ error }}</p>
    <p v-else-if="notice" class="tool-ok" role="status">{{ notice }}</p>
    <NetworkRules v-if="section === 'rules'" ref="panel" :key="'rule:' + mode" :mode :busy :execute />
    <NetworkProxies v-else ref="panel" :key="mode" :mode :busy :execute />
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
