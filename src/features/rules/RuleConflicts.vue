<script setup lang="ts">
import { computed, ref, shallowRef, watch } from 'vue'
import { ArrowRight, ChevronDown, CircleCheck, Cloud, Copy, Info, Layers, Lightbulb, LocateFixed, ScanLine, TriangleAlert, X } from '@lucide/vue'
import ListPager from '@/components/ListPager.vue'
import { client } from '@/services/client'
import { t } from '@/lib/i18n'
import { defaultPageSize } from '@/types/globalConfig'
import type { Rule, Subscription } from '@/types/subscription'

/** 编号对应未筛选的主规则，从 1 开始。每个问题只对比两条规则。 */
interface Issue {
  first: number
  last: number
  kind: 'conflict' | 'shadow' | 'duplicate'
}
interface Report {
  total: number
  issues: Issue[]
  /** 仅用来确认结果与页面上仍然是同一份规则。 */
  rules: Record<number, Rule>
}

const props = defineProps<{ profile: Subscription }>()
const emit = defineEmits<{ close: []; locate: [position: number] }>()
const list = ref<HTMLElement>()
const issues = shallowRef<Issue[]>()
const error = ref('')
const expanded = ref<number>()
const page = ref(1)
const revision = ref(0)
const pages = computed(() => Math.ceil((issues.value?.length ?? 0) / defaultPageSize))
const rows = computed(() => issues.value?.slice((page.value - 1) * defaultPageSize, page.value * defaultPageSize))
const labels = computed(() => ({
  conflict: t('策略冲突', 'Policy conflict'),
  shadow: t('规则遮挡', 'Shadowed'),
  duplicate: t('重复规则', 'Duplicate'),
}))
const icons = { conflict: TriangleAlert, shadow: Layers, duplicate: Copy }

/** 订阅更新后废弃旧查询。即使在外部编辑了文件，也不带着旧行号定位。 */
watch([() => props.profile.rules, revision], async ([rules], _, cleanup) => {
  let stale = false
  cleanup(() => { stale = true })
  issues.value = undefined
  error.value = ''
  page.value = 1
  try {
    const report = await client<Report>({ action: 'ruleConflicts', id: props.profile.id })
    if (stale) return
    const changed = Object.entries(report.rules).some(([n, entry]) => {
      const row = rules[Number(n) - 1]
      return !row || row.type !== entry.type || row.pattern !== entry.pattern ||
        row.policy !== entry.policy || !!row.local !== !!entry.local
    })
    if (changed || report.total !== rules.length) {
      error.value = t('规则已变化，请刷新后重新检查。', 'Rules changed. Refresh and check again.')
      return
    }
    issues.value = report.issues
    expanded.value = rows.value?.[0]?.last
  } catch {
    if (!stale) error.value = t('读取订阅规则失败，请重试。', 'Could not read rules. Please try again.')
  }
}, { immediate: true })

watch(page, () => {
  expanded.value = rows.value?.[0]?.last
  if (list.value) list.value.scrollTop = 0
})

/** 保留订阅里的原始名称，只翻译 MATCH 的展示占位。 */
function pattern(row: Rule) {
  return row.type === 'MATCH' ? t('其余流量') : row.pattern
}

/** 提示调整意图及顺序，检查器本身没有任何写入操作。 */
function advice(issue: Issue) {
  const first = '#' + order(issue.first)
  const last = '#' + order(issue.last)
  if (issue.kind === 'duplicate') return t(
    '条件和策略相同。保留 ' + first + ' 即可，可在编辑时移除 ' + last + '。',
    'Both conditions and policies match. Keep ' + first + ' and consider removing ' + last + '.')
  if (issue.kind === 'conflict') return t(
    '条件相同，' + first + ' 优先。如需使用 ' + last + ' 的策略，请调整 ' + first + '。',
    'The same condition has two policies. ' + first + ' takes priority. Edit the earlier rule to use the policy from ' + last + '.')
  return t(first + ' 已覆盖 ' + last + ' 的匹配范围。若要让 ' + last + ' 优先生效，可将它移到 ' + first + ' 之前。',
    first + ' covers all matches of ' + last + '. Move ' + last + ' above ' + first + ' to give it priority.')
}

/** 序号格式与规则表一致。 */
function order(n: number) {
  return String(n).padStart(2, '0')
}
</script>

<template>
  <section class="rule-check" aria-labelledby="check-title">
    <header>
      <span class="symbol"><ScanLine :size="19" /></span>
      <h2 id="check-title">{{ t('规则冲突检查', 'Rule conflict check') }}</h2>
      <button :aria-label="t('关闭', 'Close')" @click="emit('close')"><X :size="18" /></button>
    </header>
    <div class="summary" aria-live="polite">
      <Cloud :size="16" /><b :title="profile.name">{{ profile.name }}</b>
      <template v-if="issues">
        <span>{{ t('已检查 ' + profile.rules.length + ' 条规则', profile.rules.length + ' rules checked') }}</span>
        <strong v-if="issues.length">{{ t('发现 ' + issues.length + ' 处问题', issues.length + (issues.length === 1 ? ' issue' : ' issues')) }}</strong>
      </template>
    </div>
    <div ref="list" class="findings">
      <div v-if="error" role="alert" class="state">{{ error }}</div>
      <div v-else-if="!issues" role="status" class="state">{{ t('正在检查规则…', 'Checking rules…') }}</div>
      <div v-else-if="!issues.length" role="status" class="state">
        <CircleCheck :size="22" />{{ t('未发现可确认的规则冲突、遮挡或重复', 'No definite conflicts, shadowed rules or duplicates found') }}
      </div>
      <article v-for="issue in rows" :key="issue.last">
        <button class="toggle" :aria-expanded="expanded === issue.last"
          @click="expanded = expanded === issue.last ? undefined : issue.last">
          <span class="severity" :class="issue.kind"><component :is="icons[issue.kind]" :size="14" />{{ labels[issue.kind] }}</span>
          <strong>{{ pattern(profile.rules[issue.last - 1]) }}</strong>
          <span class="order">#{{ order(issue.first) }}<ArrowRight :size="13" />#{{ order(issue.last) }}</span>
          <ChevronDown :size="16" />
        </button>
        <Transition name="bee-fold" @before-leave="el => el.setAttribute('inert', '')">
          <div v-if="expanded === issue.last">
            <div>
              <div class="detail">
                <div v-for="n in [issue.first, issue.last]" :key="n" class="pair">
                  <span class="priority">{{ n === issue.first ? t('优先匹配', 'Earlier') : t('被遮挡', 'Shadowed') }}</span>
                  <strong>#{{ order(n) }}</strong>
                  <div class="text">
                    <b>{{ pattern(profile.rules[n - 1]) }}</b>
                    <small>{{ profile.rules[n - 1].type }} · {{ profile.rules[n - 1].local ? t('本地增强', 'Local override') : t('配置文件', 'Config file') }}</small>
                  </div>
                  <span class="policy" :class="{ directPolicy: profile.rules[n - 1].policy === 'DIRECT' }">{{ profile.rules[n - 1].policy }}</span>
                  <button class="go" :aria-label="t('定位第 ' + n + ' 条规则', 'Locate rule ' + n)" @click="emit('locate', n)">
                    <LocateFixed :size="14" />{{ t('定位', 'Locate') }}
                  </button>
                </div>
                <div class="advice"><Lightbulb :size="15" /><span>{{ advice(issue) }}</span></div>
              </div>
            </div>
          </div>
        </Transition>
      </article>
    </div>
    <footer>
      <span><Info :size="15" />{{ t('仅检查，未修改任何规则', 'Read-only check') }}</span>
      <ListPager v-if="pages > 1" v-model:page="page" :last="pages" />
      <button class="done" :disabled="!issues && !error" @click="revision++">{{ t('重新检查', 'Check again') }}</button>
    </footer>
  </section>
</template>

<style scoped>
.rule-check {
  display: flex;
  flex-direction: column;
  min-height: 0;
  width: 100%;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
header, footer, footer span, button, .summary, .advice, .order, .severity, .priority, .state {
  display: flex;
  align-items: center;
  gap: 7px;
}
header, footer, .summary { flex: none; }
header { padding: 14px 16px 0; gap: 10px; }
header button { margin-left: auto; color: var(--quiet); padding: 6px; }
.symbol { display: grid; place-items: center; padding: 8px; border-radius: 10px; color: var(--brand); background: var(--tint); }
h2 { font-size: 16px; font-weight: 650; }
.summary { margin: 12px 16px; flex-wrap: wrap; color: var(--quiet); font-size: 12px; }
.summary b { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.summary b, .summary strong { font-weight: 550; color: var(--body); }
.summary span { border-left: 1px solid var(--line); padding-left: 12px; margin-left: 5px; }
.summary span, .summary strong { flex: none; }
.summary strong, .order { margin-left: auto; }
.findings { padding: 0 14px 14px; flex: 1; overflow-y: auto; scrollbar-width: thin; }
.state { justify-content: center; min-height: 100px; color: var(--quiet); }
.state svg { color: var(--positive); }
article { border: 1px solid var(--line); border-radius: 13px; overflow-wrap: anywhere; }
article + article { margin-top: 10px; }
article:has([aria-expanded=true]) { border-color: color-mix(in srgb, var(--brand) 25%, var(--line)); }
.toggle { width: 100%; padding: 11px; gap: 7px; flex-wrap: wrap; color: var(--quiet); text-align: left; border-radius: 12px; }
.toggle strong { color: var(--ink); font-size: 14px; font-weight: 600; min-width: 0; }
.toggle[aria-expanded=true] { border-radius: 12px 12px 0 0; background: color-mix(in srgb, var(--tint) 48%, var(--card)); }
.toggle[aria-expanded=true] > svg { transform: rotate(180deg); }
/* 只在切换展开项时突出优先级，默认展开的首项不重播。 */
@media (prefers-reduced-motion: no-preference) {
  .toggle > svg { transition: transform .2s ease; }
  .bee-fold-enter-active .priority { animation: rule-priority .15s ease-out backwards; }
  .bee-fold-enter-active .pair + .pair .priority { animation-delay: .07s; }
}
@keyframes rule-priority { from { opacity: 0; transform: translateY(4px); } }
.toggle:hover, .go:hover, header button:hover { color: var(--brand); background: var(--tint); }
.order, .severity, .priority, .policy, .go { font-size: 12px; }
.severity, .policy { border-radius: 6px; padding: 4px 8px; background: var(--subtle); }
.severity, .order { flex: none; gap: 5px; }
.severity.conflict { color: #c83143; background: #fff0f2; }
.dark .severity.conflict { color: #ff929b; background: #472534; }
.shadow { color: var(--warning); background: color-mix(in srgb, var(--warning) 10%, var(--card)); box-shadow: none; }
.detail { padding: 0 15px 14px; }
.pair { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; gap: 9px; align-items: center; padding: 13px 0; }
.pair + .pair { border-top: 1px solid var(--line); }
.pair .priority { grid-column: 1 / 3; }
.pair .go { grid-column: 3; grid-row: 1; justify-self: end; }
.priority { color: var(--quiet); }
.priority::before { content: ''; flex: none; width: 9px; height: 9px; border-radius: 50%; border: 2px solid currentColor; }
.pair:first-child .priority { color: var(--brand); }
.pair:first-child .priority::before { background: currentColor; box-shadow: 0 0 0 3px var(--tint); }
.text b { font-weight: 550; }
.text small { display: block; color: var(--quiet); margin-top: 3px; font-size: 11px; }
.policy { justify-self: center; color: var(--brand); background: var(--tint); }
.directPolicy { color: var(--positive); background: color-mix(in srgb, var(--green) 12%, var(--card)); }
.go { padding: 6px 3px; color: var(--brand); gap: 4px; border-radius: 6px; }
.advice { padding: 10px 11px; align-items: flex-start; background: var(--subtle); color: var(--body); border-radius: 8px; font-size: 12px; line-height: 1.65; }
.advice svg { color: var(--brand); margin-top: 2px; }
footer { justify-content: space-between; padding: 12px 16px; flex-wrap: wrap; border-top: 1px solid var(--line); }
footer span { color: var(--quiet); font-size: 12px; }
.done { padding: 0 21px; height: 35px; border-radius: 9px; font-weight: 550; color: white; background: var(--ocean-blue); box-shadow: 0 3px 8px #215ef627; }
.done:hover { filter: brightness(1.08); }
</style>
