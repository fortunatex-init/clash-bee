<script setup lang="ts">
import { count, locale, t } from '@/lib/i18n'
import { computed, defineAsyncComponent, nextTick, onScopeDispose, ref, watch } from 'vue'
import {
  Activity,
  Check,
  ChartNoAxesCombined,
  Trophy,
  ChevronDown,
  Route,
  Globe2,
  ArrowRightLeft,
  Cloud,
  Settings2,
  Zap,
  LocateFixed,
  Timer,
  ArrowDownAZ,
  ListOrdered,
  LoaderCircle,
  EyeOff,
  Star,
  Pin,
  SquarePen,
} from '@lucide/vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useNotice } from '@/composables/useNotice'
import SettingSegments from '@/features/overrides/SettingSegments.vue'
import SearchPanel from '@/components/SearchPanel.vue'
import CollectionEditor from '@/features/collections/CollectionEditor.vue'
import type { ProxyGroup, NodeSort } from '@/types/subscription'
import { storeToRefs } from 'pinia'
import { nodeTitle, useNodeSearch } from './useNodeSearch'
import { describeGroup } from './groupIcon'
import GroupIcon from './GroupIcon.vue'
import GroupMember from './GroupMember.vue'
import GroupDelayButton from './GroupDelayButton.vue'
import { useDelay } from './useDelay'
import { splitFavorites } from './catalog'
import { animateFilter } from './nodeMotion'
import NodeFavorite from './NodeFavorite.vue'
import NodeNoteDialog from './NodeNoteDialog.vue'
import { changeRuntimeProxy, type RuntimeTarget } from './runtimeProxy'

// 用户打开时才加载曲线和统计逻辑，保持节点列表首屏轻量。
const NodeQualityDialog = defineAsyncComponent(() => import('./NodeQualityDialog.vue'))
// 内核详情按需加载，不增加普通选点和离线测速的请求。
const NodeRuntimeDialog = defineAsyncComponent(() => import('./NodeRuntimeDialog.vue'))
// 竞技场是节点页内的临时视图，返回时保留搜索、排序和展开状态。
const NodeArena = defineAsyncComponent(() => import('./NodeArena.vue'))
const arena = ref(false)

// 固定分段顺序，每组独立选择，切换时不影响展开或选中状态。
const sortOptions = [
  { id: 'source', label: '订阅顺序', icon: ListOrdered },
  { id: 'delay', label: '延迟从低到高', icon: Timer },
  { id: 'name', label: '名称顺序', icon: ArrowDownAZ },
] as const satisfies readonly { id: NodeSort; label: string; icon: typeof Timer }[]
const store = useSubscriptionStore()
const expanded = ref(new Set<string>())
// 各组独立决定是否隐藏测速失败的节点。默认显示，避免未操作时列表突然变少。
const hideFailed = ref(new Set<string>())
// 过滤条件只在本页生效，收藏本身则在同一订阅的所有组共享。
const onlyFavorites = ref(new Set<string>())
const favorites = computed(() => new Set([...store.favorites].filter(name => store.nodeMap.has(name))))
// 名称作为唯一标识，组标题、被引用的组和选择摘要共用同一套展示数据。
const groupIndex = computed(() => new Map(groups.value.map(group => [group.name, group])))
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
const { groups, globalMode, directMode, targets, pending, progress, switching } = storeToRefs(controls)
const { delay, measure, stop, chosen, choose, restricted } = controls
const { query, keyword, identities, kind, matchesGroup, matchesMember } = useNodeSearch(
  () => store.nodes, () => groups.value, store.nodeNote,
)
const quality = ref<{ group: string; name: string }>()
const qualityGroup = computed(() => groups.value.find((g) => g.name === quality.value?.group))
const menu = ref<HTMLElement>()
const groupList = ref<HTMLElement>()
const context = ref<{ group: string; name: string }>()
const editing = ref<string>()
const { notify } = useNotice()
const runtimeTarget = ref<RuntimeTarget>()
const instance = computed(() => store.runtime?.instance)
const changing = ref<string>()

/** 全局视图和无组订阅使用内核的 GLOBAL，其余策略组保留原名。 */
function runtimeGroup(name: string) {
  return globalMode.value || !store.groups.length ? 'GLOBAL' : name
}

/** 仅手动组提供临时切换，自动组固定操作留在运行详情中。 */
const temporary = computed(() => {
  const item = context.value
  if (!item || !instance.value || groupIndex.value.get(item.group)?.type !== 'select') return
  const name = runtimeGroup(item.group)
  const group = store.runtime?.groups[name]
  if (group?.all.includes(item.name) && group.now !== item.name) return { ...item, target: name }
})

/** 右键临时切换只修改当前内核，保留普通点击保存选择的行为。 */
async function switchTemporarily() {
  const item = temporary.value
  const id = instance.value
  if (!id || !item || changing.value || store.busy || switching.value.has(item.group)) return
  menu.value?.hidePopover()
  changing.value = item.group
  try {
    const message = await changeRuntimeProxy(id, item.target, false, item.name)
    if (instance.value === id) notify(message)
  } catch (error) {
    if (instance.value === id && error instanceof Error) notify(error.message)
  } finally {
    if (instance.value === id) changing.value = undefined
  }
}

/** 顶栏可查看当前模式未展示的内置代理，组标题和成员菜单直接打开对应详情。 */
function inspectRuntime(mode: RuntimeTarget['mode'], name?: string) {
  menu.value?.hidePopover()
  if (instance.value) runtimeTarget.value = { mode, name }
}

// 断开、切换订阅或更换内核时，不保留旧实例的详情和操作目标。
watch(instance, () => {
  runtimeTarget.value = undefined
  changing.value = undefined
  menu.value?.hidePopover()
  context.value = undefined
})

/** 在线时嵌套组和内置出口也有运行详情，收藏、备注及质量分析仍只属于实际节点。 */
async function openMenu(event: MouseEvent | KeyboardEvent, group: string, name: string) {
  if ((!store.nodeMap.has(name) && !instance.value) || !menu.value) return
  event.preventDefault()
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  const mouse = event instanceof MouseEvent && event.clientX > 0
  const x = mouse ? event.clientX : rect.left
  const y = mouse ? event.clientY : rect.bottom
  context.value = { group, name }
  const panel = menu.value
  await nextTick()
  if (!panel.isConnected) return
  panel.showPopover()
  panel.style.left = Math.max(8, Math.min(x, window.innerWidth - panel.offsetWidth - 8)) + 'px'
  panel.style.top = Math.max(8, Math.min(y, window.innerHeight - panel.offsetHeight - 8)) + 'px'
  panel.querySelector('button')?.focus()
}

/** 菜单关闭后再弹出编辑器，动态目录变化时不编辑已消失的节点。 */
function editNote(name: string) {
  menu.value?.hidePopover()
  if (store.nodeMap.has(name)) editing.value = name
}

/** 保存成功后仅让同名卡片的两行文字淡入，保留星标、选中态与测速结果。 */
async function showSavedNote(name: string) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
  await nextTick()
  const cards = groupList.value?.querySelectorAll('.node-card:not([inert])[data-node="' + CSS.escape(name) + '"]')
  cards?.forEach(card => {
    card.querySelectorAll('.member > span > :is(b, small)').forEach((line, i) => {
      line.animate([{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1, transform: 'none' }],
        { duration: 260, delay: i * 60, fill: 'backwards', easing: 'ease-out' })
    })
  })
}

/** 卡片和组标题均通过完整原名查看备注，未设置时保留原提示。 */
function titleFor(name: string) {
  return nodeTitle(name, identities.value.get(name)?.annotation)
}

/** 工具栏优先分析已选的叶子，嵌套组和内置策略不冒充测速节点。 */
function analyze(group: string, preferred?: string | null) {
  menu.value?.hidePopover()
  const nodes = targets.value.get(group)
  if (!nodes?.length) return
  quality.value = { group, name: preferred && nodes.includes(preferred) ? preferred : nodes[0] }
}
watch([() => store.profile?.id, () => store.mode], () => {
  arena.value = false
  runtimeTarget.value = undefined
  menu.value?.hidePopover()
  quality.value = undefined
  context.value = undefined
  editing.value = undefined
})
onScopeDispose(stop)
const partial = computed(() => store.nodes.some((n) => restricted(n.name)))
const groupOnly = computed(() =>
  t(
    '内核的 GLOBAL 未包含此节点，仍可单独测速。',
    'GLOBAL does not include this proxy. It can still be tested.',
  ),
)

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
    const wholeGroup = matchesGroup(group.name)
    const selected = chosen(group)
    const matches = group.proxies.filter(name =>
      (wholeGroup || matchesMember(name)) && shown(group.name, name, selected),
    )
    if (!wholeGroup && !matches.length) return []
    const starred = onlyFavorites.value.has(group.name)
    const { pinned, rest } = splitFavorites(sorted(group.name, matches), favorites.value)
    const members = starred ? pinned : pinned.length ? pinned.concat(rest) : rest
    // 筛选时只测本组直接列出的收藏节点，不递归测试被隐藏的子组。
    const batch = starred
      ? [...new Set(group.proxies.filter(name => favorites.value.has(name)))]
      : targets.value.get(group.name) ?? []
    return [
      {
        group,
        // 固定项不替代 selected。固定成员失效时，实际出口仍可能切换。
        fixed: store.runtime?.groups[runtimeGroup(group.name)]?.fixed,
        display: byName.value.get(group.name)!,
        members,
        analysisNode: starred && !members.includes(selected ?? '') ? members[0] : selected,
        batch,
        starred,
        testLabel: starred ? t('收藏测速', 'Test favorites') : t('全部测速'),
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
    onlyFavorites.value.clear()
    query.value = ''
  },
)

/** 手动切换时只对本组补位，自动测速和搜索仍直接刷新。 */
function toggleFailed(name: string, event: MouseEvent) {
  const grid = (event.currentTarget as HTMLElement).closest('.proxy-group')?.querySelector<HTMLElement>('.members')
  void animateFilter(grid, () => {
    if (!hideFailed.value.delete(name)) hideFailed.value.add(name)
  })
}

/** 展开刚启用筛选的组，便于直接看到结果或取消空筛选。 */
function toggleFavorites(name: string) {
  if (onlyFavorites.value.delete(name)) return
  onlyFavorites.value.add(name)
  if (!opened(name)) toggle(name)
}

/** 区分搜索时的临时展开与用户手动展开。 */
function opened(name: string) {
  return (
    globalMode.value || (keyword.value ? !searchCollapsed.value.has(name) : expanded.value.has(name))
  )
}

// 仅可见的嵌套组需要读取出口探测记录，搜索展开和收藏过滤也遵循同一规则。
watch(
  () => filtered.value.some(({ group, members }) =>
    opened(group.name) && members.some(name => groupIndex.value.has(name)),
  ),
  visible => { store.groupCardsVisible = visible },
  { immediate: true },
)
onScopeDispose(() => { store.groupCardsVisible = false })

/** 各组可以独立展开或折叠。 */
function toggle(name: string) {
  const set = keyword.value ? searchCollapsed.value : expanded.value
  if (set.has(name)) set.delete(name)
  else set.add(name)
}

/** 仅对展开后首屏的卡片错峰淡入。滚动、测速或筛选补位不重复播放。 */
function revealMembers(panel: Element) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const grid = panel.querySelector<HTMLElement>('.members')
  if (!grid) return
  const bottom = grid.clientHeight
  let index = 0
  for (const card of grid.children) {
    if (!(card instanceof HTMLElement) || card.offsetTop >= bottom) break
    if (!card.classList.contains('node-card')) continue
    card.animate([{ opacity: 0, transform: 'translateY(-5px)' }, { opacity: 1, transform: 'none' }],
      { duration: 210, delay: Math.min(index++ * 35, 175), easing: 'ease-out', fill: 'backwards' })
  }
}

/** 展开并定位此组的已选卡片。只有搜索排除了目标时才清空搜索，不改变节点选择。 */
async function revealSelected(event: MouseEvent, group: ProxyGroup) {
  const selected = chosen(group)
  const section = (event.currentTarget as HTMLElement).closest('.proxy-group')
  if (!section || !selected) return
  if (!favorites.value.has(selected)) onlyFavorites.value.delete(group.name)
  if (!filtered.value.find(item => item.group.name === group.name)?.members.includes(selected))
    query.value = ''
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

/** 只有现有选点流程成功后才退出质量窗口。 */
async function applyNode(member: string) {
  const group = qualityGroup.value
  if (group?.proxies.includes(member) && await choose(group, member)) quality.value = undefined
}
</script>

<template>
  <NodeArena v-if="arena && store.profile" @close="arena = false" />
  <template v-else>
  <Teleport to="#page-actions">
    <button v-if="instance" class="arena-entry" aria-haspopup="dialog" @click="inspectRuntime('groups')">
      <Activity :size="16" />{{ t('运行详情', 'Runtime details') }}
    </button>
    <button v-if="store.profile" class="arena-entry" @click="arena = true">
      <Trophy :size="16" />{{ t('节点竞技场', 'Proxy arena') }}
    </button>
  </Teleport>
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
    :label="t('搜索分组、节点、别名、备注或协议')"
    :placeholder="t('搜索节点、别名或备注')"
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
              '启动内核后，将加载代理集合中的动态节点。',
              'Start the core to load dynamic proxies from providers.',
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
    <div ref="groupList" class="groups">
      <section
        v-for="({ group, display, members, selected, fixed, analysisNode, batch, starred, testLabel }, i) in filtered"
        :key="group.name"
        class="proxy-group"
      >
        <div class="group-heading" :class="{ flat: globalMode, online: !!instance }">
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
              ><small :title="fixed ? t('已固定', 'Pinned') + ' · ' + fixed : undefined"
                >{{ groupLabels[group.type] ? t(groupLabels[group.type]) : group.type }} ·
                {{ count(members.length, '项') }}<template v-if="fixed"> · {{ t('已固定', 'Pinned') }} {{ fixed }}</template></small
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
            <span class="selection" :title="selected ? titleFor(selected) : undefined">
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
            <span v-if="selected" class="selection" :title="titleFor(selected)">{{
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
              class="favorite-filter"
              :aria-pressed="starred"
              :aria-label="t('仅显示收藏', 'Favorites only') + ' · ' + display.label"
              :title="starred ? t('显示全部节点', 'Show all proxies') : t('仅显示收藏', 'Favorites only')"
              @click="toggleFavorites(group.name)"
            >
              <Star :size="17" :fill="starred ? 'currentColor' : 'none'" />
            </button>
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
              @click="toggleFailed(group.name, $event)"
            >
              <EyeOff :size="17" />
            </button>
            <GroupDelayButton
              class="test-all"
              :group="group.name"
              :label="display.label"
              :batch="batch"
              :test-label="testLabel"
            />
            <button
              type="button"
              class="quality-trigger"
              :disabled="!targets.get(group.name)?.length"
              :aria-label="t('质量分析', 'Quality') + ' · ' + display.label"
              :title="t('节点质量分析', 'Node quality')"
              @click="analyze(group.name, analysisNode)"
            >
              <ChartNoAxesCombined :size="16" /><span>{{ t('质量分析', 'Quality') }}</span>
            </button>
            <button
              v-if="instance"
              type="button"
              class="runtime-trigger"
              aria-haspopup="dialog"
              :aria-label="t('运行详情', 'Runtime details') + ' · ' + display.label"
              :title="t('查看策略组运行详情', 'View group runtime details')"
              @click="inspectRuntime('groups', runtimeGroup(group.name))"
            >
              <Activity :size="17" />
            </button>
            <button
              type="button"
              class="locate"
              :disabled="!selected || !group.proxies.includes(selected)"
              :title="t('滚动到已选', 'Scroll to selection')"
              :aria-label="t('滚动到已选', 'Scroll to selection') + ' · ' + display.label"
              @click="revealSelected($event, group)"
            >
              <LocateFixed :size="17" />
            </button>
          </div>
        </div>
        <Transition name="bee-fold" @enter="revealMembers" @before-leave="el => el.setAttribute('inert', '')">
          <div v-if="opened(group.name)" :id="'members-' + i">
            <div>
              <div class="members">
                <div
                  v-for="member in members"
                  :key="member"
                  class="node-card"
                  :data-node="member"
                  :class="{ chosen: member === selected, measuring: pending.get(member) === group.name }"
                  @contextmenu="openMenu($event, group.name, member)"
                  @keydown.shift.f10="openMenu($event, group.name, member)"
                >
                  <button
                    class="member"
                    :disabled="group.type !== 'select' || store.busy || changing === group.name || restricted(member)"
                    :aria-busy="switching.get(group.name)?.member === member"
                    :title="restricted(member) ? groupOnly : identities.has(member) ? titleFor(member) : undefined"
                    :aria-pressed="member === selected"
                    @click="choose(group, member)"
                  >
                    <GroupMember
                      v-if="byName.has(member)"
                      :name="member"
                      :display="byName.get(member)!"
                      :groups="groupIndex"
                      :selected="member === selected"
                    />
                    <template v-else>
                      <img
                        v-if="identities.get(member)?.src"
                        class="region-flag"
                        :src="identities.get(member)?.src"
                        :alt="identities.get(member)?.region"
                        :title="identities.get(member)?.region"
                        width="25"
                        height="25"
                      />
                      <component v-else :is="store.nodeMap.has(member) ? Globe2 : ArrowRightLeft" :size="17" />
                      <span>
                        <b :title="titleFor(member)">{{ identities.get(member)?.label ?? member }}</b>
                        <small :title="identities.get(member)?.annotation ? kind(member) + '\n' + titleFor(member) : kind(member)">
                          {{ restricted(member) ? t('无法全局选择', 'Outside GLOBAL') + ' · ' : '' }}{{ kind(member, identities.get(member)?.annotation?.note) }}
                        </small>
                      </span>
                    </template>
                    <LoaderCircle
                      v-if="switching.get(group.name)?.member === member"
                      class="spinning"
                      :size="16"
                      :aria-label="t('正在切换节点', 'Switching proxy')"
                    />
                    <Check v-else-if="!byName.has(member) && member === selected" :size="16" />
                  </button>
                  <Pin v-if="member === fixed" class="fixed-member" :size="15" role="img" :aria-label="t('已固定', 'Pinned')" />
                  <NodeFavorite v-if="store.nodeMap.has(member)" :name="member" />
                  <button
                    v-if="store.nodeMap.has(member)"
                    class="node-test"
                    type="button"
                    :class="{ stale: !pending.has(member) && controls.details(group.name, member)?.stale }"
                    :title="pending.has(member) ? t('正在测速') : controls.details(group.name, member)?.title ?? t('测试节点延迟')"
                    :aria-label="t('测试节点延迟') + ' ' + member"
                    :disabled="pending.has(member) || !!progress"
                    @click="measure([member], group.name)"
                  >
                    <Transition name="measured">
                      <LoaderCircle v-if="pending.get(member) === group.name" :size="16" class="spinning" />
                      <Zap
                        v-else-if="delay(group.name, member) === undefined"
                        :size="17"
                        fill="currentColor"
                        fill-opacity="0.23"
                      />
                      <span v-else-if="delay(group.name, member) === null" class="failed">{{ t('失败') }}</span>
                      <span v-else class="latency">{{ delay(group.name, member) }} ms</span>
                    </Transition>
                  </button>
                </div>
                <p v-if="!members.length">
                  {{ starred ? t('没有匹配的收藏节点，点击星标取消筛选。', 'No matching favorites. Click the star to clear the filter.')
                    : t('当前组没有可用成员。', 'No members available in this group.') }}
                </p>
              </div>
            </div>
          </div>
        </Transition>
      </section>
    </div>
  </SearchPanel>
  <div ref="menu" popover="auto" class="quality-menu" role="menu">
    <template v-if="context && store.nodeMap.has(context.name)">
      <NodeFavorite :name="context.name" menu @click="menu?.hidePopover()" />
      <button role="menuitem" aria-haspopup="dialog" @click="editNote(context.name)">
        <SquarePen :size="16" />{{ t('编辑别名与备注') }}
      </button>
      <button role="menuitem" @click="analyze(context.group, context.name)">
        <ChartNoAxesCombined :size="16" />{{ t('查看质量分析', 'View node quality') }}
      </button>
    </template>
    <button v-if="temporary" role="menuitem" :disabled="!!changing || store.busy || switching.has(temporary.group)"
      @click="switchTemporarily">
      <ArrowRightLeft :size="16" />{{ t('临时切换（不保存）', 'Switch without saving') }}
    </button>
    <button v-if="context && instance" role="menuitem" aria-haspopup="dialog" @click="inspectRuntime('proxies', context.name)">
      <Activity :size="16" />{{ t('运行详情与测速', 'Runtime details and test') }}
    </button>
  </div>
  <NodeRuntimeDialog v-if="runtimeTarget && instance" :key="instance" :initial="runtimeTarget" @close="runtimeTarget = undefined" />
  <NodeNoteDialog
    v-if="editing && store.profile"
    :id="store.profile.id"
    :name="editing"
    @saved="showSavedNote"
    @close="editing = undefined"
  />
  <NodeQualityDialog
    v-if="quality && qualityGroup && store.profile && targets.get(quality.group)?.length"
    :id="store.profile.id"
    :group="qualityGroup"
    :initial="quality.name"
    :names="targets.get(quality.group) ?? []"
    :identities="identities"
    @choose="applyNode"
    @close="quality = undefined"
  />
  </template>
</template>

<style scoped>
.arena-entry {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 7px 12px;
  border: 1px solid var(--line);
  border-radius: 9px;
  color: var(--brand);
  background: var(--card);
  font-size: 13px;
  font-weight: 550;
}
.arena-entry:hover { background: var(--tint); }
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
.member small,
.group-name small {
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
  position: relative;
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
  --runtime-space: 0px;
}
.group-heading.online { --runtime-space: 36px; }
.fixed-member { flex: none; color: var(--brand); margin-right: 5px; }
.group-row {
  padding-right: calc(422px + var(--runtime-space));
}
.flat .all-title:has(+ .test-bar .progress-label),
.group-row:has(+ .test-bar .progress-label) {
  padding-right: calc(492px + var(--runtime-space));
}
.group-row .chevron {
  position: absolute;
  right: 16px;
}
.all-title {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 16px calc(416px + var(--runtime-space)) 16px 16px;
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
.test-bar .runtime-trigger,
.test-bar .test-all,
.test-bar .favorite-filter,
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
.test-bar .favorite-filter,
.test-bar .runtime-trigger,
.test-bar .hide-failed {
  margin-left: 0;
}
.runtime-trigger:hover { color: var(--brand); background: var(--tint); }
.favorite-filter:is([aria-pressed=true], :hover) {
  color: #e6a013;
  background: color-mix(in srgb, currentColor 12%, var(--card));
}
@media (hover: hover) {
  .node-card:not(:hover, :focus-within) .node-favorite[aria-pressed=false] { opacity: 0; }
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
.node-test.stale:not(:hover) {
  opacity: 0.62;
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
/* 只在本组实际请求中的卡片扫光。批次结束立即显示结果，不为动效延长测速。 */
@media (prefers-reduced-motion: no-preference) {
  .node-card.measuring {
    position: relative;
    isolation: isolate;
    overflow: clip;
  }
  .measuring::before {
    content: '';
    pointer-events: none;
    position: absolute;
    inset: 0;
    z-index: -1;
    background: linear-gradient(104deg, transparent 10%, color-mix(in srgb, var(--brand) 13%, transparent) 53%,
      #52cfff61 54%, transparent 55%);
    animation: node-scan 1.12s ease-in-out infinite backwards;
  }
  .measuring:nth-child(3n+2)::before { animation-delay: .08s; }
  .measuring:nth-child(3n)::before { animation-delay: .16s; }
  .node-test span.measured-enter-active { animation: node-result .38s cubic-bezier(.2,.8,.25,1); }
}
@keyframes node-scan {
  from { transform: translateX(-61%); }
  to { transform: translateX(90%); }
}
@keyframes node-result {
  from { opacity: .3; transform: translateY(4px) scale(.86); }
  60% { transform: translateY(-1px) scale(1.09); }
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
  flex: none;
}
.member:disabled {
  cursor: default;
}
.node-card:has(.member:enabled:hover),
.node-card:has(.member[aria-busy='true']),
.node-card.chosen {
  border-color: var(--brand);
  background: var(--tint);
}
.member b {
  font-size: 13px;
}
.quality-trigger, .quality-menu button {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 0 9px;
  min-height: 32px;
  border-radius: 8px;
  white-space: nowrap;
}
.quality-trigger {
  margin-left: 6px;
  color: var(--brand);
  background: var(--tint);
  font-weight: 550;
}
.quality-trigger:enabled:hover { box-shadow: inset 0 0 0 1px var(--brand); }
.quality-trigger:disabled { opacity: .55; }
.quality-menu {
  position: fixed;
  inset: auto;
  margin: 0;
  padding: 5px;
  background: var(--card);
  border: 1px solid var(--line);
  color: var(--ink);
  border-radius: 11px;
  box-shadow: 0 8px 24px #12224525;
  font-size: 13px;
}
.quality-menu button { display: flex; justify-content: flex-start; width: 100%; }
.quality-menu button:is(:hover,:focus-visible) { color: var(--brand); background: var(--tint); }
@media (max-width: 980px) {
  .quality-trigger span { display: none; }
  .group-row, .all-title { padding-right: calc(366px + var(--runtime-space)); }
  .flat .all-title:has(+ .test-bar .progress-label),
  .group-row:has(+ .test-bar .progress-label) { padding-right: calc(436px + var(--runtime-space)); }
}
</style>
