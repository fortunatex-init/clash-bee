<script setup lang="ts">
import { computed, ref } from 'vue'
import { Download, LoaderCircle, Pause, Play, RefreshCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { canUpdateProvider } from '@/features/core/tools/providers'
import type { RuntimePanel } from './useRuleRuntime'

/** 当前内核的状态与操作独立于下方配置表单，历史用量仍由规则表统一读取。 */
const props = defineProps<{
  panel: RuntimePanel
  main: boolean
  outdated: boolean
  source: string
  usage?: string
}>()
const emit = defineEmits<{ run: [apply: boolean] }>()
const paused = computed(() => props.panel.rule?.extra?.disabled)
const providerType = computed(() => props.panel.provider?.vehicleType ?? props.source)
const details = computed(() => props.main ? props.panel.rule : props.panel.provider)
// 内联集合可能包含大量匹配项，仅展开时序列化当前条目的详情。
const expanded = ref(false)
const json = computed(() => expanded.value ? JSON.stringify(details.value, null, 2) : '')
const status = computed(() => {
  if (!props.panel.online) return t('内核未启动', 'Core not running')
  if (props.outdated) return t('配置已更改', 'Configuration changed')
  if (!details.value) return props.panel.pending ? t('正在读取…', 'Loading…') : t('状态未知', 'Unknown')
  if (!props.main) return providerType.value.toUpperCase()
  return paused.value ? t('已临时禁用', 'Temporarily disabled') : t('已启用', 'Enabled')
})
</script>

<template>
  <section class="rule-runtime" :aria-label="t('运行状态', 'Runtime status')">
    <div class="runtime-head">
      <strong :class="{ active: details && !paused }" role="status">{{ status }}</strong>
      <button v-if="panel.online && !outdated" type="button" class="ce-icon"
        :aria-label="t('刷新运行状态', 'Refresh runtime status')" :title="t('刷新运行状态', 'Refresh runtime status')"
        :disabled="panel.pending" @click="emit('run', false)">
        <LoaderCircle v-if="panel.pending" class="animate-spin" :size="14" />
        <RefreshCw v-else :size="14" />
      </button>
      <button v-if="main || canUpdateProvider(providerType)" type="button" class="ce-btn"
        :disabled="!details || panel.pending || outdated || !panel.online" @click="emit('run', true)">
        <template v-if="main">
          <Play v-if="paused" :size="14" /><Pause v-else :size="14" />
          {{ paused ? t('重新启用', 'Enable') : t('临时禁用', 'Disable temporarily') }}
        </template>
        <template v-else><Download :size="14" />{{ t('立即更新', 'Update now') }}</template>
      </button>
    </div>
    <template v-if="main">
      <p v-if="panel.rule">{{ t('本次命中', 'Session hits') }}　<b>{{
        panel.rule.extra?.hitCount == null ? '—' : panel.rule.extra.hitCount.toLocaleString() + t(' 次', '')
      }}</b></p>
      <p>{{ usage }}</p>
      <p v-if="panel.rule">{{ t('临时禁用仅在本次运行中有效，重启内核后恢复。', 'Disabled rules are restored when the core restarts.') }}</p>
    </template>
    <p v-else-if="panel.provider">{{ t('规则数量', 'Rules') }}　<b>{{ panel.provider.ruleCount?.toLocaleString() ?? '—' }}</b></p>
    <p v-if="panel.error" class="failure" role="alert">{{ panel.error }}</p>
    <p v-else-if="panel.notice" class="success" role="status">{{ panel.notice }}</p>
    <details v-if="details" @toggle="expanded = ($event.currentTarget as HTMLDetailsElement).open">
      <summary>{{ t('运行详情', 'Runtime details') }}</summary>
      <pre v-if="expanded">{{ json }}</pre>
    </details>
  </section>
</template>

<style scoped>
.rule-runtime {
  border: 1px solid var(--line);
  border-radius: 12px;
  margin-bottom: 12px;
  padding: 10px 13px;
  font-size: 12px;
  color: var(--quiet);
  background: var(--card);
  font-variant-numeric: tabular-nums;
}
.runtime-head, .runtime-head strong {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.runtime-head strong { font-size: 13px; font-weight: 600; }
.runtime-head strong::before {
  content: '';
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--weak);
}
.runtime-head strong.active::before { background: var(--positive); }
.runtime-head .ce-btn { margin-left: auto; min-height: 29px; font-size: 12px; padding: 4px 9px; color: var(--brand); }
.rule-runtime p { margin-top: 5px; overflow-wrap: anywhere; }
.rule-runtime b { color: var(--ink); font-weight: 600; }
.rule-runtime .failure { color: var(--ce-danger); }
.rule-runtime .success { color: var(--positive); }
.rule-runtime details { margin-top: 9px; padding-top: 8px; }
.rule-runtime pre {
  max-height: 185px;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  background: var(--subtle);
  color: var(--body);
  border-radius: 8px;
  padding: 9px;
}
</style>
