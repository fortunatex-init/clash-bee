<script setup lang="ts">
import { computed, ref, shallowReactive, shallowRef } from 'vue'
import { ArrowDown, ArrowUp, Plus, RotateCcw, Trash2 } from '@lucide/vue'
import { t } from '@/lib/i18n'
import CollectionList from './CollectionList.vue'
import RuleFields from './RuleFields.vue'
import { rowsFor, type CollectionRow } from './model'
import { serializeSubRules, subRuleRows, writeExpression } from './subRuleDraft'

const props = defineProps<{
  value: Record<string, unknown>
  original?: Record<string, unknown>
  policies: string[]
  subRules: string[]
  ruleProviders: string[]
  ruleIds?: string[]
  originalRuleIds?: string[]
  adding: boolean
}>()
const emit = defineEmits<{ change: [] }>()
const list = ref<InstanceType<typeof CollectionList>>()
const name = ref(String(props.value.name ?? ''))
const originalName = computed(() =>
  typeof props.original?.name === 'string' ? props.original.name : '',
)
const targets = computed(() =>
  props.subRules.filter((target) => target !== name.value && target !== props.value.name),
)

// 仅挂载一个 RuleFields；其他草稿和它们的稳定 ID 保存在弹窗内，切换行时不会丢失。
const rows = shallowRef<CollectionRow[]>(
  subRuleRows(props.value, props.original, props.ruleIds, props.originalRuleIds).map((row) =>
    shallowReactive(row),
  ),
)
const current = shallowRef<CollectionRow | undefined>(rows.value[0])
const live = computed(() => rows.value.filter((row) => row.order > 0))
const text = computed(() => String(current.value?.item.value ?? ''))
const changed = computed(
  () => current.value?.item.original !== undefined && current.value.item.original !== text.value,
)
const revision = ref(0)
let sequence = 0

/** 改名只更新当前草稿，引用由原生端在同一笔保存中同步。 */
function rename(next: string) {
  name.value = next
  emit('change')
}

/** 立即接收尚未完成的表达式，不能等子表单卸载时再回读。 */
function edit(expression: string) {
  if (!current.value) return
  writeExpression(current.value, expression)
  emit('change')
}

/** 仅结构改变时重编号，删除行在编辑器中留有恢复入口。 */
function applyOrder(next: CollectionRow[], selected: CollectionRow) {
  let index = 0
  for (const row of next) row.order = row.item.source === 'deleted' ? 0 : ++index
  rows.value = next
  current.value = selected
  void list.value?.reveal(selected.item.id)
  emit('change')
}

/** 新规则插入第一条 MATCH 之前。没有兜底规则时追加到末尾。 */
function add() {
  const [draft] = rowsFor(
    [{ id: 'draft:' + ++sequence, source: 'local', value: 'DOMAIN-SUFFIX,,DIRECT' }],
    'rules',
  )
  const insert = shallowReactive(draft)
  const next = rows.value.slice()
  const at = next.findIndex((row) => row.order && /^MATCH\s*,/i.test(String(row.item.value).trim()))
  next.splice(at < 0 ? next.length : at, 0, insert)
  applyOrder(next, insert)
}

/** 拖动和按钮复用同一定位逻辑，规则原文即使相同也不会交换身份。 */
function move(id: string, before: string | null) {
  if (before === id) return
  const next = rows.value.slice()
  const from = next.findIndex((row) => row.item.id === id && row.order)
  if (from < 0) return
  const [row] = next.splice(from, 1)
  const to = before === null ? next.length : next.findIndex((entry) => entry.item.id === before)
  if (to < 0) return
  next.splice(to, 0, row)
  applyOrder(next, row)
}

/** 移动时以有效规则为准，不计算已删除的占位行。 */
function step(direction: -1 | 1) {
  const row = current.value
  if (!row?.order) return
  const target = row.order + direction
  if (target < 1 || target > live.value.length) return
  move(row.item.id, live.value[direction < 0 ? target - 1 : target]?.item.id ?? null)
}

/** 输入框和下拉框保留原生快捷键，其余位置只移动本组内的规则。 */
function shortcut(event: KeyboardEvent, direction: -1 | 1) {
  if (event.target instanceof Element && event.target.closest('input,textarea,select')) return
  event.preventDefault()
  step(direction)
}

/** 删除仅改变当前弹窗的草稿，保存前可撤销本地行的移除。 */
function remove() {
  const row = current.value
  if (!row?.order) return
  writeExpression(row, text.value, true)
  applyOrder(rows.value.slice(), row)
}

/** 恢复原文与位置调整互相独立。单条恢复不丢失同组的其他草稿。 */
function restore() {
  const row = current.value
  if (!row) return
  writeExpression(row, String(row.item.original ?? row.item.value))
  revision.value++
  applyOrder(rows.value.slice(), row)
}

/** 由外层统一校验并保存。未填完的条目会被定位，绝不因暂时留空而被删除。 */
function value() {
  if (!name.value.trim()) throw new Error(t('请输入子规则名称', 'Enter a sub-rule name.'))
  const blank = live.value.find((row) => !String(row.item.value).trim())
  if (blank) {
    current.value = blank
    void list.value?.reveal(blank.item.id)
    throw new Error(t('请填写空白规则或将其删除', 'Complete or remove the empty rule.'))
  }
  return serializeSubRules(name.value, rows.value)
}
defineExpose({ value })
</script>

<template>
  <div
    class="sub-rules"
    @keydown.alt.up.stop="shortcut($event, -1)"
    @keydown.alt.down.stop="shortcut($event, 1)"
  >
    <div class="ce-grid sub-overview">
      <div class="ce-row ce-wide">
        <label class="ce-grow">
          {{ t('子规则名称', 'Sub-rule name') }}
          <input
            :value="name"
            autocomplete="off"
            spellcheck="false"
            :placeholder="adding ? t('供 SUB-RULE 引用', 'Referenced by SUB-RULE') : undefined"
            @input="rename(($event.target as HTMLInputElement).value)"
          />
        </label>
        <button
          v-if="originalName && originalName !== name"
          type="button"
          class="ce-icon"
          :aria-label="t('恢复订阅名称', 'Restore original name')"
          :title="t('恢复订阅名称', 'Restore original name')"
          @click="rename(originalName)"
        >
          <RotateCcw :size="15" />
        </button>
        <button type="button" class="ce-btn" @click="add">
          <Plus :size="15" />{{ t('新增规则', 'Add rule') }}
        </button>
      </div>
      <CollectionList
        v-if="rows.length"
        class="sub-list ce-wide"
        :style="{ height: Math.min(3, rows.length) * 58 + 45 + 'px' }"
        ref="list"
        :rows
        :current="current?.item.id"
        rules
        :busy="false"
        :dirty="false"
        @choose="current = $event"
        @move="move"
      />
      <p v-else class="ce-muted ce-wide">
        {{ t('点击新增规则，按匹配优先级排列。', 'Add rules in the order they should match.') }}
      </p>
    </div>

    <div v-if="current" class="ce-row actions">
      <strong class="ce-grow ce-cut">
        {{
          current.order
            ? t('规则', 'Rule') + ' ' + current.order + ' / ' + live.length
            : t('已删除', 'Deleted')
        }}
      </strong>
      <template v-if="current.order">
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('上移规则', 'Move rule up')"
          :disabled="current.order === 1"
          @click="step(-1)"
        >
          <ArrowUp :size="15" />
        </button>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('下移规则', 'Move rule down')"
          :disabled="current.order === live.length"
          @click="step(1)"
        >
          <ArrowDown :size="15" />
        </button>
        <button
          type="button"
          class="ce-icon ce-danger"
          :aria-label="t('删除规则', 'Remove rule')"
          :title="t('删除规则', 'Remove rule')"
          @click="remove"
        >
          <Trash2 :size="15" />
        </button>
      </template>
      <button v-if="!current.order || changed" type="button" class="ce-btn" @click="restore">
        <RotateCcw :size="14" />{{ t('恢复此条', 'Restore rule') }}
      </button>
    </div>
    <RuleFields
      v-if="current?.order"
      :key="revision + ':' + current.item.id"
      :value="text"
      :policies
      :sub-rules="targets"
      :rule-providers
      @update:value="edit"
    />
  </div>
</template>

<style scoped>
.sub-overview {
  gap: 12px;
  padding: 14px;
}
.sub-overview > .ce-row {
  align-items: flex-end;
}
.sub-overview label {
  display: grid;
  gap: 5px;
}
.sub-list {
  /* 700px 高的桌面仍可看到当前规则的类型和策略，其他字段使用外层滚动。 */
  max-height: clamp(161px, 91dvh - 475px, 219px);
}
.sub-list :deep(.filter) {
  padding-inline: 0;
}
.sub-list :deep(.filter select) {
  width: min(41%, 160px);
}
.actions {
  margin: 11px 1px;
  gap: 6px;
}
.actions strong {
  color: var(--body);
  font-weight: 580;
}
.sub-rules > :deep(.ce-grid:not(.sub-overview)) {
  padding: 14px;
  gap: 10px 14px;
}
</style>
