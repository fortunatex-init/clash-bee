<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ArrowLeft,
  FlaskConical,
  Split,
  ScanLine,
  ListOrdered,
  Layers,
  GitBranch,
  ArrowDown,
  ArrowUp,
  Check,
  Cloud,
  LoaderCircle,
  PencilLine,
  Plus,
  RefreshCw,
  RotateCcw,
  Trash2,
  X,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import {
  loadCollections,
  ruleIndex,
  ruleDetail,
  type RuleIndex,
  type CollectionItem,
  saveCollection,
  type CollectionView,
  type CollectionChange,
  type Section,
} from '@/services/enhancements'
import { onBeforeRouteLeave } from 'vue-router'
import type { Subscription } from '@/types/subscription'
import RuleTable from '@/features/rules/RuleTable.vue'
import RuleRuntimePanel from '@/features/rules/RuleRuntimePanel.vue'
import { useRuleRuntime } from '@/features/rules/useRuleRuntime'
import RuleSimulation from '@/features/rules/RuleSimulation.vue'
import RuleSandbox from '@/features/rules/RuleSandbox.vue'
import RuleConflicts from '@/features/rules/RuleConflicts.vue'
import { Button } from '@/components/ui/button'
import { withBuiltinPolicies, policyNames, rowsFor, sourceLabel } from './model'
import CollectionList from './CollectionList.vue'
import RuleFields from './RuleFields.vue'
import ObjectFields from './ObjectFields.vue'
import ProviderFields from './ProviderFields.vue'
import SubRuleFields from './SubRuleFields.vue'

const props = defineProps<{ id: string; name: string; profile?: Subscription }>()
const emit = defineEmits<{ close: [] }>()
const view = shallowRef<CollectionView | RuleIndex>()
/** 敏感明细仅属于当前编辑器，不合入列表和全局订阅。 */
const detail = shallowRef<CollectionItem>()
const table = ref<InstanceType<typeof RuleTable>>()
/** 从模拟或检查结果进入规则编辑时保留原工具，返回时无需重新输入。 */
const tool = ref<'test' | 'check'>()
const ruleDialog = ref<HTMLDialogElement>()
/** 弹窗关闭后按稳定标识保留高亮，不让选中状态阻止再次编辑。 */
const lastRule = ref('')
/** 从结果定位规则后，返回时把焦点交还给原定位按钮。 */
let returnTo: HTMLElement | undefined
/** 沙盘只复制新增草稿，返回时保留原编辑器、筛选和翻页状态。 */
const sandbox = shallowRef<{ raw: string; position: number }>()

/** 独立推演默认从首位观察完整影响，新增草稿沿用编辑器指定的顺序。 */
function openSandbox() {
  const creating = mainRules.value && adding.value
  try {
    const raw = creating ? form.value?.value() : ''
    sandbox.value = { raw: typeof raw === 'string' ? raw : '', position: creating ? position.value : 1 }
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : t('请输入规则', 'Enter a rule.')
  }
}
const editing = computed(() => !!selected.value || adding.value)
const icons = [ListOrdered, Layers, GitBranch]

/** 分流摘要只包含三类规则，节点工作区仍然使用完整配置。 */
function records(snapshot: CollectionView | RuleIndex | undefined, key: Section) {
  const sections: Partial<CollectionView> | undefined = snapshot
  return sections?.[key] ?? []
}
const counts = computed(() => tabs.value.map(tab =>
  records(view.value, tab.id).reduce((n, item) => n + Number(item.source !== 'deleted'), 0),
))
const section = ref<Section>(props.profile ? 'rules' : 'proxies')
/** 两个入口各自保留三类相关配置，只有主规则使用列表级拖放和插入顺序。 */
const tabs = computed(() =>
  props.profile
    ? ([
        { id: 'rules', label: t('主规则', 'Rules') },
        { id: 'rule-providers', label: t('规则集合', 'Providers') },
        { id: 'sub-rules', label: t('子规则', 'Sub-rules') },
      ] as const)
    : ([
        { id: 'proxies', label: t('节点', 'Proxies') },
        { id: 'proxy-groups', label: t('策略组', 'Groups') },
        { id: 'proxy-providers', label: t('代理集合', 'Providers') },
      ] as const),
)
const title = computed(() => tabs.value.find((tab) => tab.id === section.value)!.label)
const mainRules = computed(() => section.value === 'rules')

/** 只从未删除项读取名称，提供者地址和密钥不进入候选列表。 */
function names(section: Section) {
  return records(view.value, section).flatMap((item) =>
    item.source !== 'deleted' && typeof item.value !== 'string' && typeof item.value.name === 'string'
      ? [item.value.name]
      : [],
  )
}
const proxyProviders = computed(() => names('proxy-providers'))
const ruleProviders = computed(() => names('rule-providers'))
const subRules = computed(() => names('sub-rules'))
const rows = computed(() => rowsFor(records(view.value, section.value), section.value))
const available = computed(() => rows.value.filter((row) => row.order))
const policies = computed(() => {
  if (props.profile) return withBuiltinPolicies([...props.profile.groups, ...props.profile.nodes].map(x => x.name))
  return view.value && 'proxies' in view.value ? policyNames(view.value) : []
})
const changed = computed(() => rows.value.some((row) => row.item.source !== 'cloud'))
const list = ref<InstanceType<typeof CollectionList>>()
const form = ref<{
  value: () => NonNullable<CollectionChange['value']>
  payloadIndices?: () => CollectionChange['payloadIndices']
}>()
const selected = ref('')
const adding = ref(false)
const modalEditor = computed(() => !!props.profile && mainRules.value && editing.value)
// 确认框和保存反馈也必须位于原生弹窗内，避免被浏览器的模态焦点限制挡住。
const inDialog = computed(() => modalEditor.value || !!tool.value)
watch([modalEditor, tool, sandbox], ([editor, activeTool, draft]) => {
  const dialog = ruleDialog.value
  if (!dialog) return
  if (draft || (!editor && !activeTool)) {
    dialog.close()
    returnTo = undefined
    return
  }
  if (!dialog.open) dialog.showModal()
  if (editor) dialog.querySelector<HTMLElement>('.ce-heading')?.focus()
  else {
    if (returnTo?.isConnected) returnTo.focus()
    returnTo = undefined
  }
}, { flush: 'post' })
const dirty = ref(false)
const busy = ref(false)
const epoch = ref(0)
const position = ref(1)
const error = ref('')
const message = ref('')
const confirm = shallowRef<{ text: string; label: string; action: () => void; cancel?: () => void }>()
const cancelButton = ref<HTMLButtonElement>()
// 背景区域进入 inert 时焦点会丢失；聚焦取消按钮以保留键盘退出路径。
watch(confirm, value => { if (value) cancelButton.value?.focus() }, { flush: 'post' })
let disposed = false
onScopeDispose(() => {
  disposed = true
  detail.value = undefined
  confirm.value?.cancel?.()
  view.value = undefined
})
const row = computed(() =>
  adding.value ? undefined : rows.value.find((r) => r.item.id === selected.value),
)
const item = computed(() => detail.value ?? row.value?.item)
/** 弹窗强调编辑对象，集合和子规则侧栏沿用当前条目的名称。 */
const editorTitle = computed(() => {
  if (!modalEditor.value) return adding.value ? t('新增', 'New') + ' · ' + title.value : row.value?.title
  if (adding.value) return t('新增规则', 'Add rule')
  const number = row.value?.order ? ' #' + String(row.value.order).padStart(2, '0') : ''
  return t('编辑规则', 'Edit rule') + number + ' · ' + row.value?.title
})
const needsDetail = computed(() => props.profile && !mainRules.value && item.value && item.value.source !== 'deleted' && !detail.value)
const data = computed(() => {
  if (item.value && typeof item.value.value !== 'string') return item.value.value
  if (section.value === 'sub-rules') return { name: '', rules: [] }
  if (section.value === 'proxy-providers' || section.value === 'rule-providers') return { name: '' }
  return section.value === 'proxies' ? { name: '', type: 'ss' } : { name: '', type: 'select' }
})
const origin = computed(() => {
  const value = item.value?.original ?? (item.value?.source === 'cloud' ? item.value.value : undefined)
  return typeof value === 'object' ? value : undefined
})

/** 切换条目时重建表单，保证明文可见状态、字段草稿和高级参数不会跨项复用。 */
function select(id = '', create = false) {
  detail.value = undefined
  adding.value = create
  dirty.value = create
  selected.value = id
  if (mainRules.value && id) lastRule.value = id
  error.value = message.value = ''
  epoch.value++
  if (needsDetail.value) void loadDetail()
}

/** 按选择读取一条完整明细；切换、关闭或重新加载后丢弃迟到的结果。 */
async function loadDetail() {
  const snapshot = view.value
  const key = section.value
  const token = epoch.value
  if (!snapshot || (key !== 'rule-providers' && key !== 'sub-rules')) return
  error.value = ''
  try {
    const value = await ruleDetail(props.id, key, selected.value, snapshot.revision)
    if (!disposed && token === epoch.value && snapshot === view.value) detail.value = value
  } catch (reason) {
    if (!disposed && token === epoch.value)
      error.value = reason instanceof Error ? reason.message : t('读取失败', 'Could not load configuration.')
  }
}

/** 工具与编辑器在同一弹窗内切换。定位后保留原工具的输入和结果。 */
function showTool(next: 'test' | 'check') {
  guard(() => {
    section.value = 'rules'
    select()
    tool.value = next
  })
}

/** 问题序号只对应未删除的主规则，不使用过滤后的行号。 */
async function locate(position: number) {
  if (busy.value || !mainRules.value) return
  const target = available.value[position - 1]
  if (!target) return
  returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : undefined
  select(target.item.id)
  await table.value?.reveal(target.item.id, true)
}

/** 分流页离开时同样保留原弹窗的放弃确认，取消后继续编辑当前草稿。 */
onBeforeRouteLeave(() => {
  if (!props.profile) return
  if (busy.value || confirm.value) return false
  if (!dirty.value) return
  // 确认框属于原编辑器。离开沙盘前先恢复编辑器，防止确认框随工作区一起隐藏。
  sandbox.value = undefined
  return new Promise<boolean>((resolve) => {
    guard(() => resolve(true))
    if (confirm.value) confirm.value.cancel = () => resolve(false)
  })
})

/** 取消确认也要结束等待中的路由跳转。 */
function dismiss() {
  confirm.value?.cancel?.()
  confirm.value = undefined
}

/** 默认把新规则放在第一条兜底规则之前，用户可以直接调整位置。 */
function add() {
  const fallback = available.value.find(
    (row) => typeof row.item.value === 'string' && /^MATCH\s*,/i.test(row.item.value.trim()),
  )
  position.value = fallback?.order ?? available.value.length + 1
  select('', true)
}

/** 离开有改动的草稿前保留取消路径。 */
function guard(action: () => void) {
  if (busy.value || confirm.value) return
  if (dirty.value)
    confirm.value = {
      text: t('放弃尚未保存的更改？', 'Discard unsaved changes?'),
      label: t('放弃更改', 'Discard'),
      action,
    }
  else action()
}
/** 按 Esc 优先收起当前确认框，然后再处理未保存内容。 */
function requestClose() {
  if (sandbox.value) {
    sandbox.value = undefined
    return
  }
  if (confirm.value) dismiss()
  else if (props.profile) guard(() => {
    // 从工具定位后，关闭编辑只退回上一步。
    if (!modalEditor.value) tool.value = undefined
    select()
  })
  else guard(() => emit('close'))
}
defineExpose({ requestClose })

/** 主规则关闭弹窗，其他编辑器保持原来取消当前草稿的行为。 */
function cancelEdit() {
  if (modalEditor.value) requestClose()
  else select(selected.value || (props.profile ? undefined : rows.value[0]?.item.id))
}

/** 执行明确确认的单项操作，确认框关闭后不保留对旧草稿的引用。 */
function accept() {
  const action = confirm.value?.action
  confirm.value = undefined
  action?.()
}

/** 分流页只读摘要；仅节点编辑弹窗加载完整快照。 */
async function load() {
  if (busy.value) return
  error.value = message.value = ''
  busy.value = true
  try {
    const current = await (props.profile ? ruleIndex(props.id) : loadCollections(props.id))
    if (disposed) return
    outdated.value = false
    view.value = current
    tool.value = undefined
    select(props.profile ? undefined : rows.value[0]?.item.id)
    if (selected.value) void list.value?.reveal(selected.value)
  } catch (reason) {
    error.value =
      reason instanceof Error ? reason.message : t('读取失败', 'Could not load configuration.')
  } finally {
    busy.value = false
  }
}
onMounted(load)
// 同一订阅自动更新时重读列表；有未保存草稿时保留旧版本，提交仍由原生端检查冲突。
const outdated = ref(false)
// 只给已加载的规则工作区绑定运行实例。旧草稿仍可编辑，不再向新实例提交临时操作。
const ruleOrder = computed(() => {
  const snapshot = view.value
  return !outdated.value && snapshot && 'ruleOrder' in snapshot ? snapshot.ruleOrder : undefined
})
const { rules: runningRules, panel, run: runRuntime } = useRuleRuntime(section, rows, row, ruleOrder)
watch(() => props.profile?.rules, () => {
  if (!props.profile || busy.value) return
  if (dirty.value || confirm.value) outdated.value = true
  else void load()
})
watch([dirty, confirm], () => {
  if (!dirty.value && !confirm.value && outdated.value && !busy.value) void load()
})

/** 每次提交一个变更，后续操作只基于已验证的新版本。失败时保留当前输入。 */
async function commit(change: Omit<CollectionChange, 'section'>) {
  const previous = view.value
  if (busy.value || !previous) return
  error.value = message.value = ''
  busy.value = true
  try {
    const key = section.value
    const submit = props.profile ? ruleIndex : saveCollection
    const next = await submit(props.id, previous.revision, { ...change, section: key })
    if (disposed) return
    let id = change.id
    if (change.kind === 'add') {
      const known = new Set(records(previous, key).map((item) => item.id))
      id = records(next, key).find((item) => !known.has(item.id))?.id
    }
    view.value = next
    outdated.value = false
    const entries = records(next, key)
    const exists = entries.some((item) => item.id === id)
    if (props.profile) {
      const wasOpen = editing.value
      // 保存成功后回到列表或原工具。上移、下移时保留弹窗，方便连续调整。
      const saved = mainRules.value && (change.kind === 'edit' || change.kind === 'add')
      if (saved && id) lastRule.value = id
      const keep = !saved && exists && change.kind !== 'delete' && (wasOpen || change.kind !== 'move')
      select(keep ? id : undefined)
      if (exists && id && change.kind !== 'delete') await table.value?.reveal(id, false, saved)
    } else {
      select(exists ? id : entries[0]?.id)
      if (selected.value) void list.value?.reveal(selected.value)
    }
    message.value = t('已保存', 'Saved')
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : t('保存失败', 'Could not save changes.')
  } finally {
    busy.value = false
  }
}

/** 保存时才读取表单，避免凭据和高级配置进入列表投影或自动同步任务。 */
function save() {
  if (!form.value || !dirty.value || busy.value) return
  try {
    const value = form.value.value()
    if (adding.value) {
      if (
        mainRules.value &&
        (!Number.isInteger(position.value) ||
          position.value < 1 ||
          position.value > available.value.length + 1)
      )
        throw new Error(t('插入位置超出范围', 'Position is out of range.'))
      void commit({
        kind: 'add',
        value,
        before: mainRules.value ? (available.value[position.value - 1]?.item.id ?? null) : null,
      })
    } else if (item.value)
      void commit({
        kind: 'edit',
        id: item.value.id,
        value,
        payloadIndices: form.value.payloadIndices?.(),
      })
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : t('请检查输入', 'Check your input.')
  }
}

/** 切换集合前先处理未保存的稿件。 */
function switchSection(next: Section) {
  if (section.value === next && !tool.value) return
  guard(() => {
    section.value = next
    tool.value = undefined
    select(props.profile ? undefined : rows.value[0]?.item.id)
  })
}

/** 下拉框与输入框保留原生快捷键，避免展开选项时误改规则顺序。 */
function shortcut(event: KeyboardEvent, direction: -1 | 1) {
  if (
    !mainRules.value ||
    (event.target instanceof Element && event.target.closest('input,textarea,select'))
  )
    return
  event.preventDefault()
  step(direction)
}

/** 拖动、快捷键与按钮都用目标条目 ID 排序，不把筛选后的行号写入配置。 */
function move(id: string, before: string | null) {
  if (!dirty.value && !confirm.value && !busy.value) void commit({ kind: 'move', id, before })
}
/** 上下移动时跳过已删除的条目。 */
function step(direction: -1 | 1) {
  const current = row.value
  if (!mainRules.value || !current?.order) return
  const destination = current.order + direction
  if (destination < 1 || destination > available.value.length) return
  move(current.item.id, available.value[direction < 0 ? destination - 1 : destination]?.item.id ?? null)
}

/** 所有恢复和删除操作均标出作用范围，重置仅影响当前集合。 */
function ask(kind: 'reset' | 'delete' | 'restore') {
  const id = kind === 'reset' ? undefined : item.value?.id
  const text =
    kind === 'reset'
      ? t(
          '恢复「' + title.value + '」的全部订阅内容？本地新增和更改将移除。',
          'Restore ' +
            title.value +
            ' from the subscription? Local additions and edits will be removed.',
        )
      : kind === 'restore'
        ? t('将此项恢复为订阅值？', 'Restore this item from the subscription?')
        : item.value?.source === 'local'
          ? t('永久删除此本地新增项？', 'Delete this local item permanently?')
          : t(
              '从本地配置删除此项？可以随时恢复。',
              'Remove this item locally? You can restore it later.',
            )
  confirm.value = {
    text,
    label: kind === 'delete' ? t('删除', 'Delete') : t('恢复', 'Restore'),
    action: () => void commit({ kind, id }),
  }
}
</script>

<template>
  <RuleSandbox v-if="sandbox && profile && view" :profile :revision="view.revision" :initial="sandbox"
    :policies @close="sandbox = undefined" />
  <div
    v-show="!sandbox"
    class="ce-workspace"
    :class="{ 'rules-workspace panel ce-host': profile }"
    @keydown.esc="profile && !inDialog && !$event.defaultPrevented && requestClose()"
    @keydown.alt.up="shortcut($event, -1)"
    @keydown.alt.down="shortcut($event, 1)"
  >
    <header v-if="profile" class="rule-header" :inert="!!confirm">
      <div class="section-title">
        <h2 :title="name"><Cloud :size="18" />{{ name }}</h2>
        <div class="list-tools">
          <Button variant="outline" :disabled="busy || !view || outdated" @click="openSandbox">
            <Split />{{ t('规则沙盘', 'Rule sandbox') }}
          </Button>
          <Button variant="outline" :disabled="busy || !view" aria-haspopup="dialog" @click="showTool('test')">
            <FlaskConical />{{ t('模拟测试', 'Simulate') }}
          </Button>
          <Button variant="outline" :disabled="busy || !view" aria-haspopup="dialog" @click="showTool('check')">
            <ScanLine />{{ t('冲突检查', 'Check conflicts') }}
          </Button>
          <button class="reload" :disabled="busy" :title="t('重新读取', 'Reload')" :aria-label="t('重新读取', 'Reload')" @click="guard(load)">
            <RefreshCw :size="16" :class="{ 'animate-spin': busy }" />
          </button>
        </div>
      </div>
      <div class="rule-tabs" role="group" :aria-label="t('配置类别', 'Configuration sections')">
        <button v-for="(tab, i) in tabs" :key="tab.id" :aria-pressed="section === tab.id" :disabled="busy" @click="switchSection(tab.id)">
          <component :is="icons[i]" :size="16" />{{ tab.label }}<small>{{ counts[i] }}</small>
        </button>
        <button class="reset" :disabled="!changed || dirty || busy" @click="ask('reset')">
          <RotateCcw :size="14" />{{ t('恢复本分类', 'Restore section') }}
        </button>
      </div>
    </header>
    <header v-else class="ce-row" :inert="!!confirm">
      <PencilLine :size="18" />
      <h2 id="collection-title">
        {{ t('编辑代理配置', 'Edit proxy configuration') }}
      </h2>
      <span class="ce-muted ce-grow ce-cut">{{ name }}</span>
      <button
        class="ce-icon"
        :disabled="busy"
        :title="t('重新读取', 'Reload')"
        :aria-label="t('重新读取', 'Reload')"
        @click="guard(load)"
      >
        <RefreshCw :size="16" />
      </button>
      <button class="ce-icon" :disabled="busy" :aria-label="t('关闭', 'Close')" @click="requestClose">
        <X :size="18" />
      </button>
    </header>
    <dialog
      v-if="profile" ref="ruleDialog" class="rule-dialog"
      :class="{ 'editing-rule': modalEditor, 'checking-rules': !modalEditor && tool === 'check' }"
      :aria-labelledby="modalEditor ? 'rule-edit-title' : tool === 'test' ? 'sim-title' : 'check-title'"
      @cancel.prevent="requestClose"
    >
      <div v-if="tool" v-show="!modalEditor" class="rule-tool" :inert="!!confirm">
        <RuleSimulation v-if="tool === 'test'" :profile @close="requestClose" @locate="locate" />
        <RuleConflicts v-else :profile @close="requestClose" @locate="locate" />
      </div>
    </dialog>
    <div v-if="view" class="ce-body" :inert="!!confirm">
      <RuleTable
        v-if="profile"
        ref="table"
        :rows
        :section
        :current="selected || (mainRules ? lastRule : '')"
        :running-rules="runningRules"
        :busy
        :dirty
        :compact="editing && !modalEditor"
        @add="guard(add)"
        @choose="(r) => selected !== r.item.id && guard(() => select(r.item.id))"
        @move="move"
      />
      <div v-else class="ce-rail">
        <div class="ce-tabs" role="group" :aria-label="t('配置类别', 'Configuration sections')">
          <button
            v-for="tab in tabs"
            :key="tab.id"
            :aria-pressed="section === tab.id"
            :disabled="busy"
            @click="switchSection(tab.id)"
          >
            {{ tab.label }}
          </button>
        </div>

        <CollectionList
          :key="section"
          ref="list"
          :rows
          :current="selected"
          :rules="mainRules"
          :busy
          :dirty
          @choose="(r) => selected !== r.item.id && guard(() => select(r.item.id))"
          @move="move"
        />
        <div class="ce-row">
          <button class="ce-btn ce-accent ce-grow" :disabled="busy" @click="guard(add)">
            <Plus :size="15" />{{ t('新增', 'Add') }}
          </button>
          <button class="ce-btn" :disabled="!changed || dirty || busy" @click="ask('reset')">
            {{ t('全部恢复', 'Restore all') }}
          </button>
        </div>
      </div>
      <Teleport :to="ruleDialog ?? 'body'" :disabled="!modalEditor">
        <div v-if="!profile || editing" class="ce-content" :class="{ 'rule-editor': profile }" :inert="!!confirm">
          <template v-if="item || adding">
            <div class="ce-row ce-heading" :tabindex="modalEditor ? -1 : undefined">
              <ListOrdered v-if="modalEditor" class="rule-symbol" :size="18" />
              <strong class="ce-grow ce-cut" :id="modalEditor ? 'rule-edit-title' : undefined" :title="row?.title">
                {{ editorTitle }}
              </strong>
              <span v-if="item" class="ce-badge"
                ><Cloud v-if="item.source === 'cloud'" :size="14" />{{ sourceLabel(item.source) }}</span
              >
              <template v-if="mainRules && row?.order">
                <button
                  class="ce-icon"
                  :aria-label="t('上移规则', 'Move rule up')"
                  :disabled="busy || dirty || row.order === 1"
                  @click="step(-1)"
                >
                  <ArrowUp :size="15" />
                </button>
                <button
                  class="ce-icon"
                  :aria-label="t('下移规则', 'Move rule down')"
                  :disabled="busy || dirty || row.order === available.length"
                  @click="step(1)"
                >
                  <ArrowDown :size="15" />
                </button>
              </template>
              <button v-if="profile" class="ce-icon" :disabled="busy" :aria-label="t('关闭', 'Close')" @click="requestClose"><X :size="16" /></button>
            </div>
            <div v-if="needsDetail" class="ce-center">
              <button v-if="error" class="ce-btn" @click="loadDetail">{{ t('重试', 'Retry') }}</button>
              <LoaderCircle v-else class="animate-spin" :size="18" />
            </div>
            <div v-else :key="epoch" class="ce-scroll" :inert="busy">
              <RuleRuntimePanel
                v-if="profile && row?.order && (mainRules || section === 'rule-providers')"
                :panel :main="mainRules" :outdated
                :source="typeof data.type === 'string' ? data.type : ''"
                :usage="mainRules ? table?.usage(row.order) : undefined"
                @run="runRuntime"
              />
              <p v-if="item?.source === 'deleted'" class="ce-muted">
                {{
                  t(
                    '此项已从本地配置删除，订阅原文仍保留。',
                    'Removed locally. The original subscription is unchanged.',
                  )
                }}
              </p>
              <template v-else-if="mainRules">
                <label v-if="adding" class="ce-position"
                  >{{ t('插入位置', 'Position') }}
                  <input type="number" min="1" :max="available.length + 1" v-model.number="position" /> /
                  {{ available.length + 1 }}
                </label>
                <RuleFields
                  ref="form"
                  :value="typeof item?.value === 'string' ? item.value : 'DOMAIN-SUFFIX,,DIRECT'"
                  :policies
                  :sub-rules="subRules"
                  :rule-providers="ruleProviders"
                  @change="dirty = true"
                />
                <p v-if="typeof item?.original === 'string' && item.original !== item.value" class="ce-muted original-rule">
                  {{ t('订阅原值', 'Subscription value') }}　{{ item.original }}
                </p>
              </template>
              <ProviderFields
                v-else-if="section === 'proxy-providers' || section === 'rule-providers'"
                ref="form"
                :section
                :payload-origins="item?.payloadOrigins"
                :value="data"
                :original="origin"
                :adding
                :policies
                @change="dirty = true"
              />
              <SubRuleFields
                v-else-if="section === 'sub-rules'"
                ref="form"
                :value="data"
                :original="origin"
                :rule-ids="item?.ruleIds"
                :original-rule-ids="item?.originalRuleIds"
                :adding
                :policies
                :rule-providers="ruleProviders"
                :sub-rules="subRules"
                @change="dirty = true"
              />
              <ObjectFields
                v-else
                ref="form"
                :data
                :original="origin"
                :providers="proxyProviders"
                :group="section === 'proxy-groups'"
                :policies
                @change="dirty = true"
              />
            </div>
            <div v-if="!needsDetail" class="ce-row ce-footer">
              <button v-if="modalEditor && adding" class="ce-btn" :disabled="busy || outdated" @click="openSandbox">
                <Split :size="14" />{{ t('规则沙盘', 'Rule sandbox') }}
              </button>
              <button
                v-if="item && item.source !== 'deleted'"
                class="ce-btn ce-danger"
                :disabled="busy || dirty"
                @click="ask('delete')"
              >
                <Trash2 :size="14" />{{ t('删除', 'Delete') }}
              </button>
              <button
                v-if="item && ['edited', 'deleted'].includes(item.source)"
                class="ce-btn"
                :disabled="busy || dirty"
                @click="ask('restore')"
              >
                <RotateCcw :size="14" />{{ t('恢复订阅值', 'Restore') }}
              </button>
              <span class="ce-grow" />
              <button
                v-if="modalEditor || dirty"
                class="ce-btn"
                :disabled="busy"
                @click="cancelEdit"
              >
                <ArrowLeft v-if="tool" :size="14" />
                <template v-if="tool">{{ tool === 'test' ? t('返回模拟测试', 'Back to simulation') : t('返回冲突检查', 'Back to conflicts') }}</template>
                <template v-else>{{ t('取消', 'Cancel') }}</template>
              </button>
              <button
                v-if="item?.source !== 'deleted'"
                class="ce-btn ce-accent"
                :disabled="!dirty || busy"
                @click="save"
              >
                <Check :size="15" />{{ t('保存', 'Save') }}
              </button>
            </div>
          </template>
          <p v-else class="ce-center ce-muted">
            {{ t('暂无条目，点击新增开始编辑。', 'No items yet. Choose Add to get started.') }}
          </p>
        </div>
      </Teleport>
    </div>
    <div v-else class="ce-center ce-muted">
      <LoaderCircle v-if="busy" :size="22" class="animate-spin" />
      <button class="ce-btn" v-else @click="load">{{ t('重试', 'Retry') }}</button>
    </div>
    <Teleport :to="ruleDialog ?? 'body'" :disabled="!inDialog">
      <div v-if="!profile || error || message || (editing && !modalEditor)" class="ce-status ce-row" role="status">
        <LoaderCircle v-if="busy" class="animate-spin" :size="14" />
        <span v-if="error" class="ce-danger">{{ error }}</span>
        <span v-else-if="message && !dirty">{{ message }}</span>
        <span v-else-if="mainRules && !dirty">{{
          t('拖动左侧手柄排序，或使用 Alt + ↑ / ↓', 'Drag to reorder or press Alt + ↑ / ↓')
        }}</span>
        <span v-else>{{
          t(
            '仅保存本地更改，未修改的内容继续跟随订阅。',
            'Only your edits are saved locally. Other values follow the subscription.',
          )
        }}</span>
      </div>
      <div v-if="confirm" class="ce-confirm" @click.self="dismiss">
        <div role="alertdialog" aria-modal="true" aria-labelledby="ce-confirm-text">
          <p id="ce-confirm-text">{{ confirm.text }}</p>
          <div class="ce-row">
            <button ref="cancelButton" class="ce-btn" @click="dismiss">{{ t('取消', 'Cancel') }}</button>
            <button class="ce-btn ce-danger" @click="accept">{{ confirm.label }}</button>
          </div>
        </div>
      </div>
    </Teleport>
  </div>
</template>
