<script setup lang="ts">
import { onScopeDispose, ref, shallowRef } from 'vue'
import { ArrowRight, Database, Download, Pause, Play } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { coreApi } from './api'
import NetworkList from './NetworkList.vue'

/** 索引由内核下发。筛选、翻页及展示编号都不能改变禁用目标。 */
interface Rule {
  index: number
  type: string
  payload: string
  proxy: string
  size: number
  extra?: { disabled?: boolean; hitCount?: number; missCount?: number }
}
/** 集合名称取自内核字典的键，详情字段以当前版本实际返回值为准。 */
interface Provider {
  name: string
  behavior?: string
  vehicleType?: string
  ruleCount?: number
}

const props = defineProps<{
  mode: string
  busy: boolean
  execute: (task: () => Promise<string | void>) => Promise<void>
}>()
const rules = shallowRef<Rule[]>([])
const providers = shallowRef<Provider[]>([])
const expanded = ref<string | number>()
let disposed = false
onScopeDispose(() => {
  disposed = true
})

/** 不从本地 YAML 重建规则，确保统计与禁用标记均来自当前运行实例。 */
async function refresh() {
  if (disposed) return
  if (props.mode === 'rules') {
    const data = await coreApi<{ rules: Rule[] }>('rules')
    rules.value = (data.rules ?? []).map((rule, index) =>
      rule.index == null ? { ...rule, index } : rule,
    )
  } else {
    const data = await coreApi<{ providers: Record<string, Provider> }>('ruleProviders')
    providers.value = Object.entries(data.providers ?? {}).map(([name, info]) => ({ ...info, name }))
  }
}
defineExpose({ refresh })

/** 仅提交单个索引，不影响其他临时开关。操作后回读内核状态。 */
function toggle(rule: Rule) {
  void props.execute(async () => {
    await coreApi('disableRules', { disabled: { [rule.index]: !rule.extra?.disabled } })
    await refresh()
    return rule.extra?.disabled
      ? t('规则已启用', 'Rule enabled.')
      : t('规则已临时禁用', 'Rule temporarily disabled.')
  })
}

/** 更新指定集合并重新获取条目数。 */
function update(provider: string) {
  void props.execute(async () => {
    await coreApi('updateRuleProvider', { provider })
    await refresh()
    return t('规则集合已更新', 'Rule provider updated.')
  })
}

/** 搜索仅匹配页面展示内容，不触发额外请求。 */
function ruleText(item: Rule) {
  return [item.index, item.type, item.payload, item.proxy].join(' ')
}
/** 集合检索包括来源类型与匹配行为。 */
function providerText(item: Provider) {
  return [item.name, item.behavior, item.vehicleType].join(' ')
}
</script>

<template>
  <template v-if="mode === 'rules'">
    <p class="tool-note">
      {{
        t(
          '临时禁用仅在本次运行中有效，重启内核后恢复。',
          'Disabled rules are restored when the core restarts.',
        )
      }}
    </p>
    <NetworkList
      v-if="rules.length || !busy"
      :items="rules"
      :search="ruleText"
      :placeholder="t('搜索索引、类型、匹配内容或策略', 'Search by index, type, match or policy')"
      :empty="t('内核中暂无分流规则', 'No active rules.')"
      v-slot="{ rows }"
    >
      <div v-for="rule in rows" :key="rule.index">
        <div class="net-line">
          <span class="net-meta">#{{ rule.index }}</span>
          <button
            class="tool-grow text-left"
            :aria-expanded="expanded === rule.index"
            @click="expanded = expanded === rule.index ? undefined : rule.index"
          >
            <span class="net-name" :title="rule.payload">{{ rule.payload || rule.type }}</span>
            <span class="net-meta"
              >{{ rule.type
              }}<template v-if="rule.extra?.hitCount != null">
                · {{ t('命中', 'Hits') }} {{ rule.extra.hitCount }}</template
              ></span
            >
          </button>
          <ArrowRight :size="14" />
          <span class="net-clip policy" :title="rule.proxy">{{ rule.proxy }}</span>
          <button class="net-link" :disabled="busy" @click="toggle(rule)">
            <Play v-if="rule.extra?.disabled" :size="14" /><Pause v-else :size="14" />
            {{ rule.extra?.disabled ? t('重新启用', 'Enable') : t('临时禁用', 'Disable') }}
          </button>
        </div>
        <div v-if="expanded === rule.index" class="net-expand">
          <pre>{{ JSON.stringify(rule, null, 2) }}</pre>
        </div>
      </div>
    </NetworkList>
  </template>
  <NetworkList
    v-else-if="providers.length || !busy"
    :items="providers"
    :search="providerText"
    :placeholder="t('搜索规则集合', 'Search rule providers')"
    :empty="t('暂无规则集合', 'No rule providers.')"
    v-slot="{ rows }"
  >
    <div v-for="item in rows" :key="item.name">
      <div class="net-line">
        <span class="net-icon"><Database :size="16" /></span>
        <button
          class="tool-grow text-left"
          :aria-expanded="expanded === item.name"
          @click="expanded = expanded === item.name ? undefined : item.name"
        >
          <span class="net-name">{{ item.name }}</span>
          <span class="net-meta">{{
            [item.vehicleType, item.behavior].filter(Boolean).join(' · ')
          }}</span>
        </button>
        <span v-if="item.ruleCount != null" class="net-meta"
          >{{ t('规则', 'Rules') }} {{ item.ruleCount }}</span
        >
        <button class="net-link" :disabled="busy" @click="update(item.name)">
          <Download :size="14" />{{ t('更新', 'Update') }}
        </button>
      </div>
      <div v-if="expanded === item.name" class="net-expand">
        <pre>{{ JSON.stringify(item, null, 2) }}</pre>
      </div>
    </div>
  </NetworkList>
</template>

<style scoped>
.policy {
  width: 23%;
  color: var(--brand);
  font-weight: 500;
}
button[aria-expanded='true'] .net-name {
  color: var(--brand);
}
</style>
