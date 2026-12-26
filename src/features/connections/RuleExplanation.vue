<script setup lang="ts">
import { computed } from 'vue'
import { ArrowRight, Waypoints } from '@lucide/vue'
import { t } from '@/lib/i18n'
import type { Connection } from './snapshot'

const props = defineProps<{ item: Connection; history?: boolean }>()

/** 只解释内核的实际结果。历史记录缺少路径时不从当前订阅或程序目录反查。 */
const reason = computed(() => {
  const { rule, rulePayload: value } = props.item
  const kind = rule?.replaceAll('-', '').toLowerCase()
  if (!kind) return t('内核未返回命中规则', 'No matched rule reported')
  if (kind === 'match') return t('前面的规则未命中，使用兜底策略', 'No earlier rule matched. Using the fallback policy.')
  if (!value) {
    if (props.history && kind.startsWith('processpath'))
      return t('按进程路径匹配，历史记录未保存路径', 'Matched by process path. Paths are not stored in history.')
    return rule
  }
  switch (kind) {
    case 'processname': return t('进程名为 ', 'Process name is ') + value
    case 'processpath': return t('进程路径为 ', 'Process path is ') + value
    case 'domainsuffix': return t('域名后缀匹配 ', 'Domain suffix matches ') + value
    case 'domainkeyword': return t('域名包含 ', 'Domain contains ') + value
    case 'domain': return t('域名为 ', 'Domain is ') + value
    case 'ipcidr':
    case 'ipcidr6': return t('IP 属于网段 ', 'IP is in ') + value
    case 'ruleset': return t('命中规则集 ', 'Matched rule set ') + value
    default: return value
  }
})

/** 内核以最终出口开头，按策略到出口的次序展示全部中间组。 */
const chain = computed(() => props.item.chains?.slice().reverse() ?? [])
</script>

<template>
  <section class="explanation" :aria-label="t('分流命中说明', 'Routing explanation')">
    <header>
      <Waypoints :size="15" />
      <strong>{{ t('命中规则', 'Matched rule') }}</strong>
      <template v-if="item.ruleHit">
        <span class="position">#{{ item.ruleHit.position }}</span>
        <span class="origin" :class="{ local: item.ruleHit.local }">
          {{ item.ruleHit.local ? t('本地增强', 'Local override') : t('配置文件', 'Config file') }}
        </span>
      </template>
      <span v-else-if="item.rule" class="unknown">
        {{ history ? t('未记录规则序号和来源', 'Rule number and source were not recorded')
          : t('无法唯一定位规则', 'Could not identify a unique rule') }}
      </span>
    </header>
    <div class="trace">
      <span class="condition"><span v-if="item.rule" class="kind">{{ item.rule }}</span>{{ reason }}</span>
      <template v-for="(hop, i) in chain" :key="i">
        <ArrowRight :size="14" aria-hidden="true" :style="{ animationDelay: Math.min(i * 120, 480) + 'ms' }" />
        <span class="hop" :class="{ exit: i === chain.length - 1 }"
          :style="{ animationDelay: Math.min(i * 120, 480) + 60 + 'ms' }">
          {{ hop === 'DIRECT' ? t('直连', 'Direct') : hop }}
        </span>
      </template>
      <span v-if="!chain.length" class="unknown">{{ t('未返回出口', 'No route reported') }}</span>
    </div>
  </section>
</template>

<style scoped>
.explanation {
  margin-bottom: 15px;
  padding: 12px 14px;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--card);
  text-align: left;
  white-space: normal;
  overflow-wrap: anywhere;
}
header, .trace {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 8px;
}
header { color: var(--ink); }
header svg, .position, .exit { color: var(--brand); }
.position, .exit { font-weight: 600; }
.origin, .unknown, .kind, .trace svg { color: var(--quiet); font-size: 12px; }
.origin { padding: 2px 7px; border-radius: 6px; background: var(--subtle); }
.local { color: var(--brand); background: var(--tint); }
.trace { margin-top: 8px; line-height: 1.6; color: var(--body); }
.trace > span { min-width: 0; }
.kind { margin-right: 8px; }
/* 详情首次展开时按真实路径逐跳点亮。长链限制等待时间，轮询复用原有元素。 */
@media (prefers-reduced-motion: no-preference) {
  .trace svg { animation: trace-arrow .26s ease-out backwards; }
  .hop { animation: trace-hop .25s ease-out backwards; }
  .hop.exit { animation-name: trace-exit; animation-duration: .5s; }
}
@keyframes trace-arrow {
  from { opacity: 0; transform: translateX(-5px); }
  60% { color: var(--brand); transform: translateX(3px); }
}
@keyframes trace-hop { from { opacity: 0; transform: translateX(-4px); } }
@keyframes trace-exit {
  from { opacity: 0; transform: translateX(-4px); }
  45% { opacity: 1; background: var(--tint); box-shadow: 0 0 0 4px var(--tint); border-radius: 4px; }
}
</style>
