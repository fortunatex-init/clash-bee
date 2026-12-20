<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, shallowRef } from 'vue'
import {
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
  saveCollection,
  type CollectionView,
  type CollectionChange,
  type Section,
} from '@/services/enhancements'
import { policyNames, rowsFor, sourceLabel } from './model'
import CollectionList from './CollectionList.vue'
import RuleFields from './RuleFields.vue'
import ObjectFields from './ObjectFields.vue'
import ProviderFields from './ProviderFields.vue'
import SubRuleFields from './SubRuleFields.vue'

const props = defineProps<{ id: string; name: string; rules?: boolean }>()
const emit = defineEmits<{ close: [] }>()
const view = shallowRef<CollectionView>()
const section = ref<Section>(props.rules ? 'rules' : 'proxies')
/** 两个入口各自保留三类相关配置，只有主规则使用列表级拖放和插入顺序。 */
const tabs = computed(() =>
  props.rules
    ? ([
        { id: 'rules', label: t('分流规则', 'Rules') },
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
  return (view.value?.[section] ?? []).flatMap((item) =>
    item.source !== 'deleted' && typeof item.value !== 'string' && typeof item.value.name === 'string'
      ? [item.value.name]
      : [],
  )
}
const proxyProviders = computed(() => names('proxy-providers'))
const ruleProviders = computed(() => names('rule-providers'))
const subRules = computed(() => names('sub-rules'))
const rows = computed(() => rowsFor(view.value?.[section.value] ?? [], section.value))
const available = computed(() => rows.value.filter((row) => row.order))
const policies = computed(() => (view.value ? policyNames(view.value) : []))
const changed = computed(() => rows.value.some((row) => row.item.source !== 'cloud'))
const list = ref<InstanceType<typeof CollectionList>>()
const form = ref<{
  value: () => NonNullable<CollectionChange['value']>
  payloadIndices?: () => CollectionChange['payloadIndices']
}>()
const selected = ref('')
const adding = ref(false)
const dirty = ref(false)
const busy = ref(false)
const epoch = ref(0)
const position = ref(1)
const error = ref('')
const message = ref('')
const confirm = shallowRef<{ text: string; label: string; action: () => void }>()
let disposed = false
onScopeDispose(() => {
  disposed = true
  view.value = undefined
})
const row = computed(() =>
  adding.value ? undefined : rows.value.find((r) => r.item.id === selected.value),
)
const item = computed(() => row.value?.item)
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
  adding.value = create
  dirty.value = create
  selected.value = id
  error.value = message.value = ''
  epoch.value++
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
  if (busy.value) return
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
  if (confirm.value) confirm.value = undefined
  else guard(() => emit('close'))
}
defineExpose({ requestClose })

/** 执行明确确认的单项操作，确认框关闭后不保留对旧草稿的引用。 */
function accept() {
  const action = confirm.value?.action
  confirm.value = undefined
  action?.()
}

/** 首次打开及手动重读都获取一次完整快照。错误信息由原生端脱敏。 */
async function load() {
  if (busy.value) return
  error.value = message.value = ''
  busy.value = true
  try {
    const current = await loadCollections(props.id)
    if (disposed) return
    view.value = current
    select(rows.value[0]?.item.id)
    if (selected.value) void list.value?.reveal(selected.value)
  } catch (reason) {
    error.value =
      reason instanceof Error ? reason.message : t('读取失败', 'Could not load configuration.')
  } finally {
    busy.value = false
  }
}
onMounted(load)

/** 每次提交一个变更，后续操作只基于已验证的新版本。失败时保留当前输入。 */
async function commit(change: Omit<CollectionChange, 'section'>) {
  const previous = view.value
  if (busy.value || !previous) return
  error.value = message.value = ''
  busy.value = true
  try {
    const key = section.value
    const next = await saveCollection(props.id, previous.revision, { ...change, section: key })
    if (disposed) return
    let id = change.id
    if (change.kind === 'add') {
      const known = new Set(previous[key].map((item) => item.id))
      id = next[key].find((item) => !known.has(item.id))?.id
    }
    view.value = next
    select(next[key].some((item) => item.id === id) ? id : next[key][0]?.id)
    if (selected.value) void list.value?.reveal(selected.value)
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
  if (section.value === next) return
  guard(() => {
    section.value = next
    select(rows.value[0]?.item.id)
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
  <div
    class="ce-workspace"
    @keydown.alt.up="shortcut($event, -1)"
    @keydown.alt.down="shortcut($event, 1)"
  >
    <header class="ce-row" :inert="!!confirm">
      <PencilLine :size="18" />
      <h2 id="collection-title">
        {{ rules ? t('编辑分流规则', 'Edit rules') : t('编辑代理配置', 'Edit proxy configuration') }}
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
    <div v-if="view" class="ce-body" :inert="!!confirm">
      <div class="ce-rail">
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
      <div class="ce-content">
        <template v-if="item || adding">
          <div class="ce-row ce-heading">
            <strong class="ce-grow ce-cut" :title="row?.title">{{
              adding ? t('新增', 'New') + ' · ' + title : row?.title
            }}</strong>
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
          </div>
          <div :key="epoch" class="ce-scroll" :inert="busy">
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
          <div class="ce-row ce-footer">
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
              v-if="dirty"
              class="ce-btn"
              :disabled="busy"
              @click="select(selected || rows[0]?.item.id)"
            >
              {{ t('取消', 'Cancel') }}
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
    </div>
    <div v-else class="ce-center ce-muted">
      <LoaderCircle v-if="busy" :size="22" class="animate-spin" />
      <button class="ce-btn" v-else @click="load">{{ t('重试', 'Retry') }}</button>
    </div>
    <div class="ce-status ce-row" role="status">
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
    <div v-if="confirm" class="ce-confirm" @click.self="confirm = undefined">
      <div role="alertdialog" aria-modal="true" aria-labelledby="ce-confirm-text">
        <p id="ce-confirm-text">{{ confirm.text }}</p>
        <div class="ce-row">
          <button class="ce-btn" @click="confirm = undefined">{{ t('取消', 'Cancel') }}</button>
          <button class="ce-btn ce-danger" @click="accept">{{ confirm.label }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
