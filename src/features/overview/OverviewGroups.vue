<script setup lang="ts">
import { computed, nextTick, onScopeDispose, ref, shallowReactive, watch } from 'vue'
import { ArrowLeft, ChevronDown, ChevronRight, Pin, Route, Search, X } from '@lucide/vue'
import { PopoverRoot, PopoverTrigger, PopoverContent } from 'reka-ui'
import { count, t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import { useDelay } from '@/features/nodes/useDelay'
import GroupDelayButton from '@/features/nodes/GroupDelayButton.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { describeGroup } from '@/features/nodes/groupIcon'
import { matchesNodeText } from '@/features/nodes/useNodeSearch'
import type { ProxyGroup } from '@/types/subscription'
import ListPager from '@/components/ListPager.vue'
import OverviewMember from './OverviewMember.vue'
import OverviewChoices from './OverviewChoices.vue'

const store = useSubscriptionStore()
const emit = defineEmits<{ switched: [index: number] }>()
const strip = ref<HTMLElement>()
const controls = useDelay()
// 收起菜单后仍可继续测速，离开首页时与节点页一样停止后续批次。
onScopeDispose(controls.stop)
const { notice, notify } = useNotice()
/** 固定栏仅占一行；抽屉按预览中的七行分页，短窗口可在列表内部滚动。 */
const limit = 3
const pageSize = 7
const drawer = ref<HTMLDialogElement>()
const visible = ref(false)
const search = ref<HTMLInputElement>()
const query = ref('')
const page = ref(1)
const popup = ref<string>()
const detail = ref<{ name: string; replace: boolean }>()
const saving = ref(false)
const byName = computed(() => new Map(controls.groups.map(group => [group.name, group])))
const current = computed(() => detail.value && byName.value.get(detail.value.name))

/** 初始展示订阅前三组。保留用户主动清空的结果，忽略已消失的组，不向订阅写入默认值。 */
const pinned = computed(() => {
  const saved = store.profile?.selection?.homeGroups
  if (controls.globalMode || !store.groups.length || !saved) return controls.groups.slice(0, limit)
  return [...new Set(saved)].flatMap(name => byName.value.get(name) ?? []).slice(0, limit)
})
const names = computed(() => pinned.value.map(g => g.name))
/** 菜单标题和测速提示使用相同的组名，避免显示全局模式的内部标识。 */
function menuLabel(group: ProxyGroup) {
  return controls.globalMode || !store.groups.length ? t('全部节点') : describeGroup(group).label
}

/** 同一节点可以在多个组中选中，命中时仍逐组展示。 */
const matches = computed(() => {
  const text = query.value.trim().toLowerCase()
  if (!text) return controls.groups
  return controls.groups.filter(g => {
    const name = controls.chosen(g)
    return g.name.toLowerCase().includes(text) || (name && matchesNodeText(name, store.nodeNote(name), text))
  })
})
const last = computed(() => Math.max(1, Math.ceil(matches.value.length / pageSize)))
const rows = computed(() => matches.value.slice((page.value - 1) * pageSize, page.value * pageSize))
watch(query, () => { page.value = 1 })
watch(last, n => { page.value = Math.min(page.value, n) })
// 订阅刷新或模式改变时丢弃旧菜单，防止按上一份目录提交选择。
watch([() => store.profile, () => store.mode], () => {
  drawer.value?.close()
  popup.value = undefined
  held.clear()
})

/** 仅真实策略组使用抽屉，全局与无组订阅直接展开节点。 */
async function show() {
  popup.value = undefined
  detail.value = undefined
  query.value = ''
  page.value = 1
  visible.value = true
  await nextTick()
  drawer.value?.showModal()
  search.value?.focus()
}
defineExpose({ show })

// 只暂存触发按钮的牌面，候选列表始终读取真实选中项。
const held = shallowReactive(new Map<string, { previous: string | null }>())

/** 下拉菜单和抽屉共用确认流程。失败时保留菜单，重复选择只关闭菜单。 */
async function select(group: ProxyGroup, member: string) {
  const name = group.name
  const face = { previous: controls.chosen(group) ?? null }
  const changed = member !== face.previous
  if (held.has(name)) return
  if (changed) held.set(name, face)
  try {
    if (changed && (!(await controls.choose(group, member)) || held.get(name) !== face)) return
    if (detail.value?.name === name) void back()
    if (popup.value === name) popup.value = undefined
    const index = names.value.indexOf(name)
    if (!changed || index < 0 || matchMedia('(prefers-reduced-motion: reduce)').matches) return
    await nextTick()
    const button = strip.value?.querySelectorAll('.quick-group')[index]
    if (!button || held.get(name) !== face) return
    emit('switched', index)
    button.animate([{
      boxShadow: 'inset 0 0 0 1.5px #83f8ff, 0 0 18px #29deff88', offset: .32,
    }], 930)
    // 仅翻转节点及延迟，组名、箭头、焦点和弹层定位始终留在原位。
    const outgoing = Array.from(button.querySelectorAll('.choice, .latency'), el =>
      el.animate([{ transform: 'perspective(220px) rotateX(-90deg)', opacity: 0 }], {
        duration: 180, easing: 'ease-in', fill: 'forwards',
      }))
    await Promise.allSettled(outgoing.map(a => a.finished))
    outgoing.forEach(a => a.cancel())
    if (held.get(name) !== face || !button.isConnected) return
    held.delete(name)
    await nextTick()
    for (const el of button.querySelectorAll('.choice, .latency')) {
      el.animate([{ transform: 'perspective(220px) rotateX(90deg)', opacity: 0 }, { transform: 'none', opacity: 1 }],
        { duration: 290, easing: 'cubic-bezier(.16,.76,.32,1)' })
    }
  } finally {
    if (held.get(name) === face) held.delete(name)
  }
}

/** 菜单默认聚焦列表首项会把长列表卷回顶部，优先保留已选节点的位置。 */
function focusChoice(event: Event) {
  if (!(event.target instanceof HTMLElement)) return
  const active = event.target.querySelector<HTMLButtonElement>('[aria-pressed="true"]')
  if (!active) return
  event.preventDefault()
  active.focus({ preventScroll: true })
}

/** 返回时保留搜索词和页码，键盘焦点回到原来的组。 */
async function back() {
  const name = detail.value?.name
  detail.value = undefined
  await nextTick()
  const index = rows.value.findIndex(g => g.name === name)
  const target = drawer.value?.querySelectorAll<HTMLButtonElement>('.browse')[index]
  const focus = target ?? search.value
  focus?.focus()
}

/** 按 Esc 依次返回组列表、清空搜索、关闭抽屉。 */
function cancel(event: Event) {
  if (detail.value) {
    event.preventDefault()
    void back()
  } else if (query.value) {
    event.preventDefault()
    query.value = ''
    search.value?.focus()
  }
}

/** 替换操作只修改指定位置；存储失败由订阅仓库回退并提示。 */
async function pin(group: ProxyGroup, slot?: number) {
  if (saving.value || store.busy || !byName.value.has(group.name)) return
  const next = [...names.value]
  const index = next.indexOf(group.name)
  if (index >= 0) next.splice(index, 1)
  else if (slot != null) next[slot] = group.name
  else if (next.length < limit) next.push(group.name)
  else {
    detail.value = { name: group.name, replace: true }
    return
  }
  saving.value = true
  const profile = store.profile
  try {
    if (await store.setHomeGroups(next) && store.profile === profile) {
      if (slot != null) drawer.value?.close()
      notify(index >= 0 ? t('已取消首页固定', 'Removed from overview') : t('已固定到首页', 'Pinned to overview'))
    }
  } finally {
    saving.value = false
  }
}

/** 固定状态和按钮名称一致，图标之外也提供明确的操作说明。 */
function pinLabel(name: string) {
  return names.value.includes(name) ? t('取消首页固定', 'Unpin from overview') : t('固定到首页', 'Pin to overview')
}
</script>

<template>
  <div ref="strip" class="pinned" :class="{ dense: pinned.length === limit }">
    <div v-if="controls.directMode" class="placeholder">
      <Route :size="18" />{{ t('直连模式 · 保留原有节点选择', 'Direct mode · Previous selections are saved') }}
    </div>
    <button v-else-if="!pinned.length" class="placeholder" @click="show">
      <Pin :size="16" />{{ t('选择首页固定组', 'Pin groups to overview') }}
    </button>
    <PopoverRoot
      v-for="group in pinned"
      :key="group.name"
      :open="popup === group.name"
      @update:open="value => popup = value ? group.name : undefined"
    >
      <PopoverTrigger class="quick-group">
        <OverviewMember :group="group" :held="held.get(group.name)?.previous" />
        <ChevronDown :size="16" />
      </PopoverTrigger>
      <PopoverContent :side-offset="6" :collision-padding="12" @open-auto-focus="focusChoice">
        <div class="node-menu">
          <div class="menu-heading">
            <p>{{ menuLabel(group) }}</p>
            <GroupDelayButton class="group-test" :group="group.name" :label="menuLabel(group)" with-label />
          </div>
          <OverviewChoices :group="group" :select="select" />
        </div>
      </PopoverContent>
    </PopoverRoot>
  </div>
  <dialog ref="drawer" aria-labelledby="groups-heading" @click.self="drawer?.close()" @cancel="cancel" @close="visible = false">
    <div v-if="visible" class="drawer-body">
      <div class="drawer-header">
        <button v-if="current" class="iconbtn" :aria-label="t('返回', 'Back')" @click="back"><ArrowLeft :size="18" /></button>
        <h2 id="groups-heading">
          {{ !current ? t('全部策略组', 'All groups') : detail?.replace ? t('更换首页固定组', 'Replace pinned group') : current.name }}
        </h2>
        <GroupDelayButton v-if="current && !detail?.replace" class="group-test"
          :group="current.name" :label="current.name" with-label />
        <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="drawer?.close()"><X :size="18" /></button>
      </div>
      <template v-if="current && detail?.replace">
        <p class="hint">{{ t('选择要用「' + current.name + '」替换的组。原组的节点选择会保留。',
          'Choose a group to replace with “' + current.name + '”. Its proxy selection will be kept.') }}</p>
        <button v-for="(group, i) in pinned" :key="group.name" class="slot" :disabled="saving" @click="pin(current, i)">
          <OverviewMember :group="group" />
        </button>
      </template>
      <OverviewChoices v-else-if="current" :group="current" :select="select" />
      <template v-else>
        <div class="search-box">
          <Search :size="16" />
          <input ref="search" v-model="query" autofocus :aria-label="t('搜索代理组或节点')"
            :placeholder="t('搜索策略组或当前节点', 'Search groups or current proxies')" />
          <button v-if="query" :aria-label="t('清空搜索', 'Clear search')" @click="query = ''; search?.focus()">
            <X :size="16" />
          </button>
        </div>
        <div class="summary">
          <span :title="store.profile?.name">{{ store.profile?.name }}</span>
          · {{ count(matches.length, '组') }}
          <span><Pin :size="13" />{{ t('首页固定', 'Pinned') }} {{ pinned.length }} / {{ limit }}</span>
        </div>
        <div :key="page" class="group-list">
          <p v-if="!rows.length" class="hint">{{ t('没有匹配的策略组或当前节点。', 'No matching groups or current proxies.') }}</p>
          <div v-for="group in rows" :key="group.name" class="group-row">
            <button class="browse" @click="detail = { name: group.name, replace: false }">
              <OverviewMember :group="group" /><ChevronRight :size="15" />
            </button>
            <button class="iconbtn pin" :disabled="saving || store.busy" :aria-pressed="names.includes(group.name)"
              :title="pinLabel(group.name)" :aria-label="pinLabel(group.name) + ' · ' + group.name" @click="pin(group)">
              <Pin :size="16" />
            </button>
          </div>
        </div>
        <ListPager v-if="last > 1" v-model:page="page" :last="last" />
      </template>
      <p v-if="notice" role="status" class="drawer-notice">{{ notice }}</p>
    </div>
  </dialog>
</template>

<style scoped>
.quick-group, .placeholder, .group-row, .browse, .slot, .drawer-header, .summary, .search-box {
  display: flex;
  align-items: center;
  gap: 10px;
}
.pinned {
  /* 短组按内容收拢，剩余宽度由较长的组均分，避免一条长名称挤掉其他节点。 */
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: minmax(0, max-content);
  justify-content: start;
  gap: 10px;
  padding: 4px clamp(26px, 3vw, 49px) 19px;
  position: relative;
  z-index: 2;
  container-type: inline-size;
}
.pinned.dense { gap: 8px; }
.quick-group, .placeholder {
  height: 41px;
  border-radius: 24px;
  background: linear-gradient(110deg, #ffffff0b, #00266610), #061e5c85;
  box-shadow: inset 0 0 0 1px #e0f6ff42, 0 3px 6px #0020640a;
  backdrop-filter: blur(16px);
  color: white;
  outline-offset: -2px;
}
.quick-group {
  min-width: 0;
  padding: 0 12px 0 13px;
  gap: 7px;
}
.quick-group:hover, .quick-group[data-state=open], button.placeholder:hover { background-color: #12407bb8; }
.quick-group:focus-visible, .placeholder:focus-visible { outline-color: #b6e4ff; }
.quick-group > svg { flex: none; width: 14px; margin-left: 1px; color: #e1eeff; }
.quick-group[data-state=open] > svg { transform: rotate(180deg); }
.quick-group :deep(.group-mark) {
  width: 17px;
  height: 18px;
  background: none;
  color: inherit;
}
.quick-group :deep(.emoji) { font-size: 15px; }
.quick-group :deep(.identity) {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, max-content));
  align-items: center;
  gap: 11px;
  flex: 0 1 auto;
}
.quick-group :deep(.identity small) {
  color: #e1eeff;
  font-size: 13px;
  margin: 0;
  min-width: 0;
}
.quick-group :deep(.choice) {
  min-width: 0;
  padding-left: 12px;
  border-left: 1px solid #ffffff47;
  gap: 7px;
  font-weight: 550;
}
.quick-group :deep(.choice .flag) { width: 17px; height: 17px; }
.quick-group :deep(.choice .group-icon) { color: inherit; }
.quick-group :deep(.latency) {
  margin-left: 2px;
  font-size: 12.5px;
  font-weight: 625;
  white-space: nowrap;
}
.quick-group :deep([data-tier=good]) { color: #60ffc0; }
.quick-group :deep([data-tier=mid]) { color: #ffdc57; }
.quick-group :deep([data-tier=high]) { color: #ff8789; }
/* 三组时先压缩间距。保留延迟和箭头，长名称沿用省略号和悬停全名。 */
.dense .quick-group { padding-inline: 10px; gap: 5px; }
.dense .quick-group :deep(.identity) { gap: 7px; }
.dense .quick-group :deep(.choice) { padding-left: 7px; gap: 5px; }
.dense .quick-group :deep(.latency) { font-size: 12px; }
.dense .quick-group :deep(.group-mark) { width: 16px; }
.placeholder { padding-inline: 16px; color: #e1eeff; font-size: 13px; min-width: 0; }
.browse {
  flex: 1;
  min-width: 0;
  padding-inline: clamp(10px, 2cqi, 23px);
  outline-offset: -2px;
}
.group-row:nth-child(3n+2) :deep(.group-mark) {
  color: light-dark(#8051d1, #c49bff);
  background: color-mix(in srgb, currentColor 11%, var(--card));
}
.group-row:nth-child(3n) :deep(.group-mark) {
  color: var(--positive);
  background: color-mix(in srgb, currentColor 11%, var(--card));
}
.browse > svg { color: var(--quiet); }
.node-menu {
  width: min(310px, 90vw);
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 14px;
  box-shadow: 0 8px 26px #00205027;
  padding: 7px;
  color: var(--ink);
  display: flex;
  flex-direction: column;
  max-height: min(400px, var(--reka-popover-content-available-height));
}
.node-menu p, .summary, .hint {
  color: var(--quiet);
  font-size: 12px;
}
.menu-heading {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 1px 3px 6px 10px;
}
.menu-heading p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.group-test {
  flex: none;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  margin-left: auto;
  padding: 0 9px;
  height: 29px;
  border-radius: 8px;
  font-size: 12px;
  font-weight: 550;
  font-variant-numeric: tabular-nums;
  background: var(--tint);
  color: var(--brand);
}
.group-test:enabled:hover { box-shadow: inset 0 0 0 1px var(--brand); }
.group-test:disabled { opacity: .6; cursor: default; }
.drawer-header .group-test + .iconbtn:last-child { margin-left: 0; }
dialog {
  position: fixed;
  inset: 0 0 0 auto;
  margin: 0;
  width: min(410px, 100vw);
  max-width: 100vw;
  height: 100dvh;
  max-height: 100dvh;
  background: var(--card);
  color: var(--ink);
  box-shadow: -7px 0 30px #04163321;
}
dialog::backdrop { background: #05193746; }
@media (prefers-reduced-motion: no-preference) {
  dialog[open] { animation: slide-in .16s ease-out; }
  .quick-group > svg { transition: transform .36s ease; }
  .node-menu {
    transform-origin: var(--reka-popover-content-transform-origin, top center);
    animation: open-menu .27s cubic-bezier(.2,.8,.25,1);
  }
}
@keyframes open-menu { from { opacity: .2; transform: scale(.97) translateY(-5px); } }
@keyframes slide-in { from { transform: translateX(24px); opacity: .8; } }
.drawer-body {
  display: flex;
  flex-direction: column;
  height: 100%;
  gap: 12px;
  padding: 22px;
}
.drawer-header h2, .summary span:first-child {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.drawer-header .iconbtn:last-child { margin-left: auto; background: var(--subtle); }
.drawer-header .iconbtn, .pin { flex: none; }
.search-box {
  border-radius: 11px;
  border: 1px solid var(--line);
  background: var(--subtle);
  color: var(--quiet);
  padding: 0 12px;
  min-height: 42px;
}
.search-box:focus-within { border-color: var(--brand); box-shadow: 0 0 0 3px var(--tint); }
.search-box input { flex: 1; min-width: 0; color: var(--ink); outline: none; font-size: 13px; }
.summary { gap: 5px; white-space: nowrap; }
.summary span:last-child { display: flex; align-items: center; gap: 4px; color: var(--brand); margin-left: auto; }
.group-list { overflow: auto; min-height: 0; overscroll-behavior: contain; }
.group-row { border-bottom: 1px solid var(--line); gap: 3px; }
.browse, .slot { padding: 11px 5px; border-radius: 10px; }
.browse:hover, .slot:hover { background: var(--subtle); }
.pin[aria-pressed=true] { color: var(--brand); }
.pin[aria-pressed=true] svg { fill: currentColor; }
.slot { border: 1px solid var(--line); padding-inline: 12px; }
.hint { overflow-wrap: anywhere; }
.drawer-notice { color: var(--body); background: var(--subtle); padding: 9px; border-radius: 9px; font-size: 13px; }
.drawer-body :deep(.pager) { justify-content: flex-end; }
@container (max-width: 720px) {
  .dense .quick-group :deep(.group-mark) { display: none; }
}
@container (max-width: 625px) {
  .dense .quick-group :deep(.identity) { display: block; }
  .dense .quick-group :deep(.identity small) { font-size: 11px; }
  .dense .quick-group :deep(.choice) { padding: 0; border: 0; font-size: 12px; }
}
</style>
