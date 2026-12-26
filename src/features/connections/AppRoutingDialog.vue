<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ArrowRight, ArrowUpRight, Check, Info, ListFilter, Network, Server, TriangleAlert, Waypoints, X } from '@lucide/vue'
import { count, t } from '@/lib/i18n'
import AppIcon from '@/components/AppIcon.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { AppRoute, AppRoutes } from '@/services/enhancements'
import type { RoutingApp } from './useAppRouting'
import type { Row } from './snapshot'

const props = defineProps<{
  app: RoutingApp
  rows: Row[]
  view?: AppRoutes
  busy: boolean
  error: string
}>()
const emit = defineEmits<{
  close: []
  retry: []
  save: [app: RoutingApp, route: AppRoute | null, revision: string]
}>()
const store = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
// 原生模态框管理键盘焦点，关闭时将焦点还给列表按钮或流向图中的应用。
onMounted(() => dialog.value?.showModal())
onBeforeUnmount(() => dialog.value?.close())
const draft = ref('')
const saved = computed(() => props.view?.routes[props.app.id])
watch(saved, (route) => { draft.value = route?.policy ?? '' }, { immediate: true })

/** 显示所有已观察的出口，策略名不能代替当前实际出口。 */
const observed = computed(() => props.app.historyRows ?? props.rows.filter((row) => row.app.id === props.app.id))
const connectionCount = computed(() => props.app.observed?.count ?? observed.value.reduce((sum, row) => sum + (row.connections ?? 1), 0))
const exits = computed(() => [...new Set(props.app.observed?.exits ?? observed.value.map((row) => row.item.chains?.[0]).filter(Boolean))]
  .map((name) => policyLabel(name!)).join('、') || '—')

/** 重新选择时保留暂时没有连接的已确认进程，跟随规则则整组清除。 */
const targets = computed(() => {
  const previous = saved.value?.targets ?? []
  if (!props.app.historyRows) return [...new Set([...previous, ...props.app.targets])]
  // 历史库仅有文件名。已有同名精确路径时，沿用路径，避免扩大到所有同名进程。
  const known = new Set(previous.map((target) => processKey(file(target))))
  return [...previous, ...props.app.targets.filter((name) => !known.has(processKey(name)))]
})

/** Windows 可执行文件名忽略大小写，其余进程名按原文匹配。 */
function processKey(name: string) {
  return /\.exe$/i.test(name) ? name.toLowerCase() : name
}
const changed = computed(() => draft.value !== (saved.value?.policy ?? '') ||
  (!!draft.value && targets.value.length !== saved.value?.targets.length))
const choices = computed(() => [...new Set(['', 'DIRECT', ...(props.view?.groups ?? []), ...(props.view?.nodes ?? [])])])
const groups = computed(() => new Set(props.view?.groups))

/** 固定选项本地化，保留用户的节点和策略组原名。 */
function policyLabel(policy: string) {
  if (!policy) return t('跟随规则', 'Follow rules')
  return policy === 'DIRECT' ? t('直连', 'Direct') : policy
}

/** 路径只用于本地精确匹配，面板默认展示进程文件名。 */
function file(target: string) {
  return target.split(/[\\/]/).pop() || target
}

/** 同名规则可覆盖任意同名路径。两端都限定路径时，只比较完整路径。 */
function overlaps(target: string, rule: AppRoutes['rules'][number]) {
  const exact = rule.path && /[\\/]/.test(target)
  const normalize = (value: string) => {
    const key = exact ? value : file(value)
    return /^(?:[a-z]:|\\\\)/i.test(value) || /\.exe$/i.test(value)
      ? key.replaceAll('\\', '/').toLowerCase()
      : key
  }
  return normalize(target) === normalize(rule.target)
}

/** 当前应用的旧规则会被整组替换；跟随规则只撤销本地选择，不新增冲突。 */
const conflicts = computed(() => {
  if (!draft.value || !changed.value) return []
  return props.view?.rules.filter((rule) =>
    rule.owner !== props.app.id && targets.value.some((target) => overlaps(target, rule)),
  ) ?? []
})

/** 保留版本号交由后端校验，不在前端拼接 Mihomo 表达式。 */
function submit() {
  if (!props.view || props.busy || !changed.value) return
  const route = draft.value ? { policy: draft.value, targets: targets.value } : null
  emit('save', props.app, route, props.view.revision)
}
</script>

<template>
  <Teleport to=".shell">
    <dialog ref="dialog" class="routing" aria-labelledby="routing-title" @cancel.prevent="!busy && emit('close')">
      <header>
        <span class="badge"><Waypoints :size="18" /></span>
        <h2 id="routing-title">{{ t('应用分流', 'App routing') }}</h2>
        <button type="button" class="dismiss" :disabled="busy" :aria-label="t('关闭', 'Close')" @click="emit('close')">
          <X :size="16" />
        </button>
      </header>
      <div class="content">
        <div class="identity">
          <span class="logo"><AppIcon :app-id="app.id" :name="app.name" /></span>
          <div>
            <b :title="app.name">{{ app.name }}</b>
            <small>{{ t(targets.length + ' 个进程', 'Processes ' + targets.length) }} · {{ count(connectionCount, '连接') }}</small>
          </div>
        </div>
        <div class="processes">
          <span v-for="target in targets" :key="target" :title="target">{{ file(target) }}</span>
        </div>
        <div class="routes">
          <div><span>{{ app.observed ? t('近 5 分钟出口', 'Last 5 min') : app.historyRows ? t('历史出口', 'Historical route') : t('当前出口', 'Current route') }}</span><b :title="exits">{{ exits }}</b></div>
          <Transition name="route-arrow"><ArrowRight :key="draft" :size="16" /></Transition>
          <div>
            <span>{{ t('新连接', 'New connections') }}</span>
            <Transition name="route-preview"><b :key="draft" :title="policyLabel(draft)">{{ policyLabel(draft) }}</b></Transition>
          </div>
        </div>
        <small v-if="app.historyRows">
          {{ t('当前订阅', 'Current profile') }} · {{ store.profile?.name }}<br />
          {{ t('新增规则按进程名匹配，影响同名进程的新连接。历史记录不变。', 'New rules apply to future connections of all processes with the same name. History stays unchanged.') }}
        </small>
        <p v-if="error" role="alert">{{ error }} <button type="button" @click="emit('retry')">{{ t('重试', 'Retry') }}</button></p>
        <p v-else-if="!view">{{ t('正在读取…', 'Loading…') }}</p>
        <template v-else>
          <h3>{{ t('分流策略', 'Routing policy') }}</h3>
          <div class="options">
            <button v-for="policy in choices" :key="policy" type="button"
              :disabled="busy" :aria-pressed="draft === policy" :title="policyLabel(policy)" @click="draft = policy">
              <ListFilter v-if="!policy" :size="15" />
              <ArrowUpRight v-else-if="policy === 'DIRECT'" :size="16" />
              <Network v-else-if="groups.has(policy)" :size="15" />
              <Server v-else :size="15" />
              <span>{{ policyLabel(policy) }}</span>
              <small v-if="policy === (saved?.policy ?? '')">{{ t('当前', 'Current') }}</small>
              <Transition name="route-check"><Check v-if="draft === policy" :size="15" /></Transition>
            </button>
          </div>
        </template>
      </div>
      <footer>
        <div v-if="conflicts.length" class="conflicts" role="alert">
          <b><TriangleAlert :size="13" />{{ t('规则重叠，新规则优先', 'Overlap · new rule first') }}</b>
          <span>{{ t('重叠部分将优先使用 ', 'Matching traffic will use ') }}{{ policyLabel(draft) }}</span>
          <span v-for="rule in conflicts" :key="rule.position" :title="rule.target">
            #{{ rule.position }} · {{ rule.owner ? t('应用分流', 'App') : rule.path ? t('路径', 'Path') : t('进程名', 'Process') }}
            · {{ file(rule.target) }} → {{ policyLabel(rule.policy) }}
          </span>
        </div>
        <small v-if="store.mode && store.mode !== '规则'">{{ t('切换到规则模式后生效。', 'Applies in Rule mode.') }}</small>
        <div class="actions">
          <small><Info :size="14" />{{ t('重载规则时连接可能短暂中断', 'Reloading rules may briefly interrupt connections.') }}</small>
          <button type="button" :disabled="busy" @click="emit('close')">{{ t('取消', 'Cancel') }}</button>
          <button type="button" :disabled="!view || busy || !changed" @click="submit">
            {{ busy ? t('应用中…', 'Applying…') : conflicts.length ? t('仍然应用', 'Apply anyway') : t('应用分流', 'Apply routing') }}
          </button>
        </div>
      </footer>
    </dialog>
  </Teleport>
</template>

<style scoped>
.routing {
  margin: auto;
  width: min(544px, 94vw);
  max-height: 92dvh;
  padding: 0;
  background: var(--card);
  color: var(--ink);
  font-size: 13px;
  border-radius: var(--r);
  border: 1px solid var(--line);
  box-shadow: 0 16px 54px #10285530;
  scrollbar-width: thin;
}
.routing[open] {
  display: flex;
  flex-direction: column;
}
.routing::backdrop {
  background: #0c193e55;
  backdrop-filter: blur(3px);
}
header, .identity, button, .actions, .routes, footer small {
  display: flex;
  align-items: center;
  gap: 10px;
}
header { flex: none; padding: 18px 22px 14px; }
h2 { font-size: 17px; font-weight: 650; }
.badge, .logo, .dismiss {
  display: grid;
  place-items: center;
  border-radius: 10px;
  width: 34px;
  height: 34px;
  color: var(--brand);
  background: var(--tint);
  flex: none;
}
.dismiss {
  margin-left: auto;
  color: var(--quiet);
  background: transparent;
}
.dismiss:hover { background: var(--back); }
.content {
  display: flex;
  flex-direction: column;
  min-height: 0;
  padding: 0 22px;
}
.content > :not(.options) { flex: none; }
.content > small { margin-bottom: 10px; overflow-wrap: anywhere; }
.identity { margin-bottom: 10px; }
.identity b { font-size: 15px; }
.identity div, .routes div, .options span, .processes span { min-width: 0; }
.identity b, .routes b, .options span, .processes span {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.logo { background: var(--back); width: 40px; height: 40px; }
small, .routes span { font-size: 12px; color: var(--quiet); }
.processes {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  max-height: 56px;
  overflow: auto;
  scrollbar-width: thin;
}
.processes span { background: var(--back); border-radius: 6px; padding: 3px 8px; font-size: 12px; }
.routes { margin: 14px 0; padding: 11px 15px; background: var(--back); border-radius: 12px; }
.routes div { flex: 1; }
.routes svg { color: var(--quiet); margin-inline: 8px; }
.routes b { margin-top: 3px; }
.routes div:last-child b, p button { color: var(--brand); }
/* 预览只跟随草稿，实时出口刷新时不重播。旧内容立即退出，避免占用两份宽度。 */
.routes .route-arrow-leave-active, .routes .route-preview-leave-active, .options .route-check-leave-active { display: none; }
@media (prefers-reduced-motion: no-preference) {
  .route-arrow-enter-active { animation: route-arrow .23s ease-out; }
  .route-preview-enter-active { animation: route-preview .23s ease-out; }
  .route-check-enter-active { animation: route-check .23s ease-out; }
}
@keyframes route-arrow { 45% { transform: translateX(4px); color: var(--brand); } }
@keyframes route-preview { from { opacity: 0; transform: translateX(8px); } }
@keyframes route-check { from { transform: scale(.5); } 65% { transform: scale(1.15); } }
h3 { margin-bottom: 9px; font-size: 13px; font-weight: 600; }
.options {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-auto-rows: 39px;
  gap: 7px;
  min-height: 85px;
  max-height: 223px;
  overflow-x: hidden;
  overflow-y: auto;
  scrollbar-width: thin;
  overscroll-behavior: contain;
}
.options button {
  border-radius: 9px;
  padding: 0 10px;
  text-align: left;
  border: 1px solid var(--line);
  gap: 7px;
}
.options span { flex: 1; }
.options svg { flex: none; color: var(--quiet); }
.options button:hover { background: var(--back); }
.options button[aria-pressed='true'] {
  background: var(--tint);
  color: var(--brand);
  border-color: var(--brand);
  font-weight: 600;
}
.options button[aria-pressed='true'] svg { color: var(--brand); }
footer { flex: none; padding: 16px 22px 20px; }
footer > small { margin-bottom: 8px; }
.actions small { gap: 6px; flex: 1; }
.actions small svg { flex: none; }
footer button { height: 35px; justify-content: center; padding-inline: 16px; border-radius: 9px; border: 1px solid var(--line); }
footer button:last-child { background: var(--brand); color: white; border: none; }
button:disabled { opacity: 0.55; cursor: default; }
.conflicts {
  display: grid;
  gap: 3px;
  max-height: 100px;
  margin-bottom: 12px;
  overflow: auto;
  scrollbar-width: thin;
  padding: 8px 12px;
  border-radius: 9px;
  color: #994300;
  background: #fff3de;
  font-size: 12px;
  overflow-wrap: anywhere;
}
.conflicts b { display: flex; align-items: center; gap: 5px; }
.dark .conflicts { color: #ffd392; background: #47321f; }
@media (max-height: 650px) {
  header { padding-block: 10px; }
  footer { padding-block: 10px; }
  .routes { margin-block: 8px; padding-block: 7px; }
  .conflicts { max-height: 68px; }
}
@media (max-height: 565px), (max-width: 480px) {
  .content { overflow-y: auto; }
  .options { flex: none; max-height: 131px; }
}
@media (max-width: 480px) {
  .options { grid-template-columns: minmax(0, 1fr); }
  .actions { flex-wrap: wrap; }
  .actions small { flex-basis: 100%; }
}
</style>
