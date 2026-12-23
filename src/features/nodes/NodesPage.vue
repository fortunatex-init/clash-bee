<script setup lang="ts">
import { count, locale, t } from '@/lib/i18n'
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import {
  Check,
  ChevronDown,
  Route,
  Globe2,
  ArrowRightLeft,
  Cloud,
  Settings2,
  Gauge,
  LocateFixed,
  Timer,
  ArrowDownAZ,
  ListOrdered,
  LoaderCircle,
  EyeOff,
  Square,
} from '@lucide/vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import SettingSegments from '@/features/overrides/SettingSegments.vue'
import SearchPanel from '@/components/SearchPanel.vue'
import CollectionEditor from '@/features/collections/CollectionEditor.vue'
import type { ProxyGroup, NodeSort } from '@/types/subscription'
import { useNotice } from '@/composables/useNotice'
import { storeToRefs } from 'pinia'
import { describeNode } from './regions'
import { describeGroup } from './groupIcon'
import GroupIcon from './GroupIcon.vue'
import { useDelay } from './useDelay'
import { builtins } from './catalog'

// 固定分段顺序，每组独立选择，切换时不影响展开或选中状态。
const sortOptions = [
  { id: 'source', label: '订阅顺序', icon: ListOrdered },
  { id: 'delay', label: '延迟从低到高', icon: Timer },
  { id: 'name', label: '名称顺序', icon: ArrowDownAZ },
] as const satisfies readonly { id: NodeSort; label: string; icon: typeof Timer }[]
const store = useSubscriptionStore()
const { notify } = useNotice()
const query = ref('')
const expanded = ref(new Set<string>())
// 各组独立决定是否隐藏测速失败的节点。默认显示，避免未操作时列表突然变少。
const hideFailed = ref(new Set<string>())
const keyword = computed(() => query.value.trim().toLowerCase())
// 同一节点可能被多个组引用，只按原始名称识别一次，选择时仍使用未修改的名称。
const identities = computed(
  () => new Map(store.nodes.map((node) => [node.name, describeNode(node.name)])),
)
// 名称作为唯一标识，组标题、被引用的组和选择摘要共用同一套展示数据。
const byName = computed(
  () =>
    new Map(
      groups.value.map((group) => {
        const display = describeGroup(group)
        // 仅翻译客户端生成的占位组，保留真实组名和配置使用的原始键。
        if (globalMode.value || !store.profile?.groups.length) display.label = t('全部节点')
        return [group.name, display]
      }),
    ),
)
const groupLabels: Record<string, string> = {
  select: '手动选择',
  'url-test': '自动测速',
  fallback: '故障转移',
  'load-balance': '负载均衡',
  relay: '链式代理',
}
// 离开节点页后停止提交新的测速批次，保留已完成的测量结果。
const controls = useDelay()
const { groups, globalMode, directMode, targets, pending, progress } = storeToRefs(controls)
const { delay, measure, stop, chosen, restricted } = controls
onScopeDispose(stop)
const partial = computed(() => store.nodes.some((n) => restricted(n.name)))
const groupOnly = computed(() =>
  t(
    '内核的 GLOBAL 未包含此节点，仍可单独测速。',
    'GLOBAL does not include this proxy. It can still be tested.',
  ),
)

/** 区分节点、嵌套组与内置策略，不尝试递归展开组引用或猜测测速结果。 */
function kind(name: string) {
  const node = store.nodeMap.get(name)
  if (node) return node.provider ? node.protocol + ' · ' + node.provider : node.protocol
  return t(byName.value.has(name) ? '代理组' : Object.hasOwn(builtins, name) ? builtins[name] : '策略')
}

const collator = computed(() => new Intl.Collator(locale.value, { numeric: true, sensitivity: 'base' }))
/** 仅对副本排序。相同延迟、失败或未测速的成员保持订阅内的相对位置。 */
function sorted(name: string, members: readonly string[]) {
  const order = store.sorts[name]
  if (order === 'delay')
    return [...members].sort((a, b) => (delay(name, a) ?? Infinity) - (delay(name, b) ?? Infinity))
  if (order === 'name') {
    const label = (n: string) => identities.value.get(n)?.label ?? byName.value.get(n)?.label ?? n
    return [...members].sort((a, b) => collator.value.compare(label(a), label(b)))
  }
  return members
}

/** 隐藏失败项时仍保留已选节点、嵌套组和未测速节点，避免当前选择从列表中消失。 */
function shown(group: string, name: string, selected: string | null) {
  if (!hideFailed.value.has(group)) return true
  if (name === selected || !store.nodeMap.has(name)) return true
  return delay(group, name) !== null
}

const filtered = computed(() =>
  groups.value.flatMap((group) => {
    const q = keyword.value
    const selected = chosen(group)
    const members = (
      !q || group.name.toLowerCase().includes(q)
        ? group.proxies
        : group.proxies.filter((name) =>
            [name, kind(name), identities.value.get(name)?.region, identities.value.get(name)?.code]
              .join(' ')
              .toLowerCase()
              .includes(q),
          )
    ).filter((name) => shown(group.name, name, selected))
    if (q && !members.length && !group.name.toLowerCase().includes(q)) return []
    return [
      {
        group,
        display: byName.value.get(group.name)!,
        members: sorted(group.name, members),
        selected,
      },
    ]
  }),
)

// 搜索期间自动展开有命中项的组，清空后恢复原来的展开状态。
const searchCollapsed = ref(new Set<string>())
watch(keyword, () => searchCollapsed.value.clear())
watch(
  () => store.profile?.id,
  () => {
    expanded.value.clear()
    hideFailed.value.clear()
    query.value = ''
  },
)

/** 各组可以单独切换是否列出测速失败的节点。 */
function toggleFailed(name: string) {
  if (hideFailed.value.has(name)) hideFailed.value.delete(name)
  else hideFailed.value.add(name)
}

/** 区分搜索时的临时展开与用户手动展开。 */
function opened(name: string) {
  return (
    globalMode.value || (keyword.value ? !searchCollapsed.value.has(name) : expanded.value.has(name))
  )
}

/** 各组可以独立展开或折叠。 */
function toggle(name: string) {
  const set = keyword.value ? searchCollapsed.value : expanded.value
  if (set.has(name)) set.delete(name)
  else set.add(name)
}

/** 展开并定位此组的已选卡片。只有搜索排除了目标时才清空搜索，不改变节点选择。 */
async function revealSelected(event: MouseEvent, group: ProxyGroup, members: readonly string[]) {
  const selected = chosen(group)
  const section = (event.currentTarget as HTMLElement).closest('.proxy-group')
  if (!section || !selected) return
  if (!members.includes(selected)) query.value = ''
  if (keyword.value) searchCollapsed.value.delete(group.name)
  else expanded.value.add(group.name)
  await nextTick()
  const card = section.querySelector<HTMLElement>('.node-card.chosen')
  if (!card) return
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  card.scrollIntoView({ block: 'center', inline: 'nearest', behavior: reduced ? 'instant' : 'smooth' })
  card.querySelector('button')?.focus({ preventScroll: true })
  if (!reduced)
    card.animate(
      [
        { boxShadow: '0 0 0 3px var(--brand)' },
        { boxShadow: '0 0 0 3px var(--brand)', offset: 0.52 },
        { boxShadow: '0 0 0 3px transparent' },
      ],
      { duration: 1250 },
    )
}

/** 记录该代理组的手动选择，不改动其他组，也不强制开启系统代理。 */
async function choose(group: ProxyGroup, member: string) {
  if (group.type !== 'select' || store.busy || restricted(member) || chosen(group) === member) return
  if (!store.profile) return
  const id = store.profile.id
  if (!(await store.chooseNode(group.name, member)) || store.profile?.id !== id) return
  if (store.runtime && store.selected(group.name) !== member) {
    notify(
      t(
        '内核尚未确认该选择，请查看当前选中项。',
        'The core has not confirmed this choice. Check the current selection.',
      ),
    )
    return
  }
  notify(globalMode.value ? t('已保存全局节点', 'Global proxy saved.') : t('已保存该组的选择'))
}
</script>

<template>
  <section class="panel mode-panel">
    <div>
      <Route :size="19" />
      <h2>{{ t('代理模式') }}</h2>
      <button class="source" @click="$router.push({ name: 'overrides', query: { field: 'mode' } })">
        <component :is="store.isLocal('mode') ? Settings2 : Cloud" :size="14" />
        {{ t(store.isLocal('mode') ? '本地设置' : '跟随订阅') }}
      </button>
    </div>
    <SettingSegments field="mode" />
  </section>
  <section v-if="directMode" class="panel direct-mode">
    <ArrowRightLeft :size="27" />
    <h2>{{ t('直连模式无需选择节点', 'Direct mode needs no proxy') }}</h2>
    <p>
      {{
        t(
          '切换为规则或全局模式后，可以继续使用之前的节点选择。',
          'Switch back to Rule or Global mode to use your saved selections.',
        )
      }}
    </p>
    <CollectionEditor />
  </section>
  <SearchPanel
    v-else-if="store.profile"
    v-model="query"
    :title="store.profile.name"
    :summary="
      globalMode
        ? t('全部节点') + ' · ' + store.nodes.length
        : count(store.profile.groups.length, '代理组') + ' · ' + count(store.nodes.length, '节点')
    "
    :label="t('搜索代理组或节点')"
    :placeholder="t('搜索分组、节点或协议')"
    :empty="filtered.length === 0"
  >
    <template #actions><CollectionEditor /></template>
    <p v-if="store.nodeError" class="node-hint" role="status">
      {{ store.nodeError }}
      <button type="button" @click="store.refreshNodes()">{{ t('重试', 'Retry') }}</button>
    </p>
    <p v-else-if="store.hasProviders && !store.runningNodes" class="node-hint" role="status">
      {{
        store.runtime
          ? t('正在加载代理集合…', 'Loading proxy providers…')
          : t(
              '开启连接后，将显示代理集合中的动态节点。',
              'Connect to load dynamic proxies from providers.',
            )
      }}
    </p>
    <p v-if="partial" class="node-hint">
      {{
        t(
          '未列入 GLOBAL 的节点可以测速。如果手动策略组包含这些节点，可在规则模式下选择。',
          'Proxies outside GLOBAL can still be tested. Select them in Rule mode if a manual group includes them.',
        )
      }}
    </p>
    <div class="groups">
      <section
        v-for="({ group, display, members, selected }, i) in filtered"
        :key="group.name"
        class="proxy-group"
      >
        <div class="group-heading" :class="{ flat: globalMode }">
          <button
            v-if="!globalMode"
            class="group-row"
            :aria-expanded="opened(group.name)"
            :aria-controls="'members-' + i"
            @click="toggle(group.name)"
          >
            <span class="group-symbol"><GroupIcon :display="display" :size="21" /></span>
            <span class="group-name"
              ><b :title="store.profile.groups.length ? group.name : display.label">{{
                display.label
              }}</b
              ><small
                >{{ groupLabels[group.type] ? t(groupLabels[group.type]) : group.type }} ·
                {{ count(members.length, '项') }}</small
              ></span
            >
            <img
              v-if="selected && identities.get(selected)?.src"
              class="selected-flag"
              :src="identities.get(selected)?.src"
              :alt="identities.get(selected)?.region"
            />
            <GroupIcon
              v-else-if="selected && byName.has(selected)"
              class="selected-symbol"
              :display="byName.get(selected)!"
              :size="18"
            />
            <span class="selection" :title="selected ?? ''">
              {{
                selected
                  ? (identities.get(selected)?.label ?? byName.get(selected)?.label ?? selected)
                  : group.type === 'select'
                    ? t('未选择')
                    : t('自动策略')
              }}
            </span>
            <ChevronDown :size="17" class="chevron" />
          </button>
          <div v-else class="all-title">
            <Globe2 :size="18" />{{ t('全部节点') }}
            <span v-if="selected" class="selection" :title="selected">{{
              selected === 'DIRECT' ? t('直连') : (identities.get(selected)?.label ?? selected)
            }}</span>
          </div>
          <div class="test-bar">
            <span v-if="progress?.group === group.name" class="progress-label"
              >{{ progress.done }} / {{ progress.total }}</span
            >
            <div
              class="sorting"
              role="group"
              :aria-label="t(display.label + '排序', 'Sort ' + display.label)"
            >
              <button
                v-for="sort in sortOptions"
                :key="sort.id"
                type="button"
                :aria-label="t(sort.label)"
                :title="t(sort.label)"
                :aria-pressed="(store.sorts[group.name] ?? 'source') === sort.id"
                @click="
                  (store.sorts[group.name] ?? 'source') !== sort.id && store.setSort(group.name, sort.id)
                "
              >
                <component :is="sort.icon" :size="15" />
              </button>
            </div>
            <!-- 排序和隐藏都改变列表展示，中间用竖线分开，避免隐藏被看成第四种排序。 -->
            <span class="bar-split" aria-hidden="true" />
            <button
              type="button"
              class="hide-failed"
              :aria-pressed="hideFailed.has(group.name)"
              :title="t(hideFailed.has(group.name) ? '显示测速失败节点' : '隐藏测速失败节点')"
              :aria-label="
                t(hideFailed.has(group.name) ? '显示测速失败节点' : '隐藏测速失败节点') +
                ' · ' +
                display.label
              "
              @click="toggleFailed(group.name)"
            >
              <EyeOff :size="17" />
            </button>
            <button
              v-if="progress?.group === group.name && progress.canStop"
              type="button"
              class="test-all"
              :disabled="progress.stopping"
              :title="t('当前批次完成后停止', 'Stop after the current batch')"
              :aria-label="t('停止后续批次', 'Stop remaining batches') + ' · ' + display.label"
              @click="stop"
            >
              <LoaderCircle v-if="progress.stopping" class="spinning" :size="17" />
              <Square v-else :size="13" fill="currentColor" />
            </button>
            <button
              v-else
              type="button"
              class="test-all"
              :disabled="pending.size > 0 || !targets.get(group.name)?.length"
              :title="t('全部测速') + ' · ' + count(targets.get(group.name)?.length ?? 0, '节点')"
              :aria-label="t(display.label + '全部测速', 'Test all in ' + display.label)"
              @click="measure(targets.get(group.name)!, group.name, true)"
            >
              <LoaderCircle v-if="progress?.group === group.name" class="spinning" :size="17" />
              <Gauge v-else :size="17" />
            </button>
            <button
              type="button"
              class="locate"
              :disabled="!selected || !group.proxies.includes(selected)"
              :title="t('滚动到已选', 'Scroll to selection')"
              :aria-label="t('滚动到已选', 'Scroll to selection') + ' · ' + display.label"
              @click="revealSelected($event, group, members)"
            >
              <LocateFixed :size="17" />
            </button>
          </div>
        </div>
        <div v-if="opened(group.name)" :id="'members-' + i">
          <div class="members">
            <div
              v-for="member in members"
              :key="member"
              class="node-card"
              :class="{ chosen: member === selected }"
            >
              <button
                class="member"
                :disabled="group.type !== 'select' || store.busy || restricted(member)"
                :title="restricted(member) ? groupOnly : undefined"
                :aria-pressed="member === selected"
                @click="choose(group, member)"
              >
                <img
                  v-if="identities.get(member)?.src"
                  class="region-flag"
                  :src="identities.get(member)?.src"
                  :alt="identities.get(member)?.region"
                  :title="identities.get(member)?.region"
                  width="25"
                  height="25"
                />
                <GroupIcon v-else-if="byName.has(member)" :display="byName.get(member)!" :size="22" />
                <component v-else :is="store.nodeMap.has(member) ? Globe2 : ArrowRightLeft" :size="17" />
                <span
                  ><b :title="member">{{
                    identities.get(member)?.label ?? byName.get(member)?.label ?? member
                  }}</b
                  ><small :title="kind(member)"
                    >{{ restricted(member) ? t('无法全局选择', 'Outside GLOBAL') + ' · ' : ''
                    }}{{ kind(member) }}</small
                  ></span
                >
                <Check v-if="member === selected" :size="16" />
              </button>
              <button
                v-if="store.nodeMap.has(member)"
                class="node-test"
                type="button"
                :title="t(pending.has(member) ? '正在测速' : '测试节点延迟')"
                :aria-label="t('测试节点延迟') + ' ' + member"
                :disabled="pending.has(member) || !!progress"
                @click="measure([member], group.name)"
              >
                <LoaderCircle v-if="pending.get(member) === group.name" :size="16" class="spinning" />
                <Gauge v-else-if="delay(group.name, member) === undefined" :size="17" />
                <span v-else-if="delay(group.name, member) === null" class="failed">{{
                  t('失败')
                }}</span>
                <span v-else class="latency">{{ delay(group.name, member) }} ms</span>
              </button>
            </div>
            <p v-if="!members.length">
              {{ t('当前组没有可用成员。', 'No members available in this group.') }}
            </p>
          </div>
        </div>
      </section>
    </div>
  </SearchPanel>
</template>

<style scoped>
.direct-mode {
  display: grid;
  place-items: center;
  text-align: center;
  gap: 10px;
  min-height: 260px;
  align-content: center;
}
.direct-mode svg {
  color: var(--brand);
  margin-bottom: 5px;
}
.direct-mode p {
  color: var(--quiet);
  font-size: 13px;
}
.mode-panel,
.mode-panel > div:first-child,
.group-row,
.member {
  display: flex;
  align-items: center;
  gap: 12px;
}
.mode-panel {
  justify-content: space-between;
  padding-block: 16px;
}
.mode-panel :deep(.segments) {
  width: 310px;
  max-width: 48%;
}
.mode-panel h2 {
  font-size: 15px;
}
.mode-panel svg,
.chevron {
  color: var(--quiet);
}
.node-hint {
  color: var(--quiet);
  font-size: 12px;
  margin-bottom: 12px;
  overflow-wrap: anywhere;
}
.node-hint button {
  color: var(--brand);
  margin-left: 6px;
}
.member small {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.groups {
  display: grid;
  gap: 9px;
}
.proxy-group {
  border: 1px solid var(--line);
  border-radius: 13px;
  overflow: hidden;
  min-width: 0;
}
.group-row {
  width: 100%;
  padding: 11px 16px;
  text-align: left;
}
.group-row:hover,
.group-row[aria-expanded='true'] {
  background: color-mix(in srgb, var(--tint) 48%, var(--card));
}
.group-symbol {
  width: 35px;
  height: 35px;
  display: grid;
  place-items: center;
  flex: none;
  color: var(--brand);
  background: var(--tint);
  border-radius: 10px;
}
.group-name,
.member span {
  min-width: 0;
}
.group-row b,
.member b {
  display: block;
  font-weight: 580;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.group-row small,
.member small {
  display: block;
  font-size: 11.5px;
  color: var(--quiet);
  margin-top: 2px;
}
.selection {
  margin-left: auto;
  font-size: 12px;
  max-width: 42%;
  color: var(--quiet);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.chevron {
  transition: transform 0.16s;
}
.group-row[aria-expanded='true'] .chevron {
  transform: rotate(180deg);
}
.group-row:focus-visible {
  outline-offset: -3px;
}
.members {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 258px), 1fr));
  gap: 10px;
  padding: 14px;
  max-height: min(480px, 54vh);
  overflow-y: auto;
  border-top: 1px solid var(--line);
}
.members p {
  grid-column: 1/-1;
  color: var(--quiet);
}
.test-bar,
.test-all,
.node-card,
.node-test {
  display: flex;
  align-items: center;
}
.group-heading {
  position: relative;
}
.group-row {
  padding-right: 286px;
}
.flat .all-title:has(+ .test-bar .progress-label),
.group-row:has(+ .test-bar .progress-label) {
  padding-right: 356px;
}
.group-row .chevron {
  position: absolute;
  right: 16px;
}
.all-title {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 16px 280px 16px 16px;
  color: var(--body);
  font-weight: 550;
}
.test-bar {
  position: absolute;
  right: 44px;
  top: 50%;
  transform: translateY(-50%);
  gap: 4px;
  color: var(--quiet);
  font-size: 12px;
}
.flat .test-bar {
  right: 14px;
}
.progress-label {
  font-variant-numeric: tabular-nums;
  padding-right: 6px;
}
.bar-split {
  width: 1px;
  height: 18px;
  margin: 0 4px;
  background: var(--line);
}
.test-bar .locate,
.test-bar .test-all,
.test-bar .hide-failed {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  padding: 0;
  border-radius: 9px;
  margin-left: 6px;
}
.sorting {
  display: inline-flex;
  align-items: center;
  background: var(--subtle);
  padding: 3px;
  gap: 2px;
  border-radius: 9px;
}
.sorting button {
  display: grid;
  place-items: center;
  width: 29px;
  height: 26px;
  border-radius: 6px;
  color: var(--quiet);
}
.sorting button:hover {
  color: var(--brand);
}
.sorting button[aria-pressed='true'] {
  background: var(--card);
  color: var(--brand);
  box-shadow:
    0 1px 3px #1625531a,
    0 0 0 1px #7785a014;
}
.locate {
  background: var(--tint);
  color: var(--brand);
}
.test-bar .hide-failed {
  margin-left: 0;
}
.test-bar .test-all {
  margin-left: 8px;
}
.locate:enabled:hover,
.hide-failed:hover {
  box-shadow: inset 0 0 0 1px var(--brand);
}
.hide-failed {
  color: var(--quiet);
}
.hide-failed[aria-pressed='true'] {
  background: var(--tint);
  color: var(--brand);
}
.test-all:disabled,
.locate:disabled {
  opacity: 0.55;
  cursor: default;
}
.test-all,
.node-test {
  justify-content: center;
  gap: 6px;
  color: var(--brand);
  font-size: 12px;
  font-weight: 550;
  padding: 6px 10px;
  border-radius: 8px;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.test-all,
.node-test:enabled:hover {
  background: var(--tint);
}
.test-all:enabled:hover {
  box-shadow: inset 0 0 0 1px var(--brand);
}
.node-test {
  margin-right: 6px;
  min-width: 32px;
  min-height: 32px;
  padding: 4px 6px;
}
.latency {
  color: var(--positive);
}
.failed {
  color: var(--quiet);
}
.node-card {
  border-radius: 10px;
  border: 1px solid var(--line);
  text-align: left;
  min-width: 0;
  content-visibility: auto;
  contain-intrinsic-size: auto 62px;
}
.member {
  min-width: 0;
  flex: 1;
  gap: 9px;
  padding: 10px 8px 10px 12px;
  text-align: left;
  border-radius: 10px;
}
.region-flag,
.selected-flag {
  flex: none;
  width: 25px;
  height: 25px;
  border-radius: 50%;
  box-shadow: 0 0 0 1px #7991af36;
}
.selected-flag {
  width: 18px;
  height: 18px;
  margin-left: auto;
}
.selected-symbol {
  margin-left: auto;
}
.selected-symbol + .selection,
.selected-flag + .selection {
  margin-left: -5px;
}
.member svg {
  color: var(--brand);
}
.member svg:last-child {
  margin-left: auto;
}
.member:disabled {
  cursor: default;
}
.node-card:has(.member:enabled:hover),
.node-card.chosen {
  border-color: var(--brand);
  background: var(--tint);
}
.member b {
  font-size: 13px;
}
</style>
