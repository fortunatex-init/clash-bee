<script setup lang="ts">
import { ref } from 'vue'
import { Plus, RotateCcw, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import ProviderSecret from './ProviderSecret.vue'

type Fields = Record<string, unknown>
const props = defineProps<{ data: Fields; original?: Fields; headers?: boolean; reserved?: string[] }>()
const emit = defineEmits<{ change: [] }>()
const baseline = props.original ?? props.data
let sequence = 0

/** HTTP 请求头支持多个独立值。高级参数保留类型，未动过的字段直接沿用原值。 */
function makeRow(key: string, source: Fields, exists = true) {
  const present = exists && Object.hasOwn(source, key)
  const value = present ? source[key] : undefined
  const json = present && !props.headers && typeof value !== 'string'
  const list =
    props.headers && Array.isArray(value)
      ? value.map(String)
      : [json ? JSON.stringify(value, null, 2) : String(value ?? '')]
  return {
    id: sequence++,
    key,
    sourceKey: key,
    json,
    raw: value,
    removed: exists && !present,
    edited: !exists,
    values: (list.length ? list : ['']).map((text) => ({ id: sequence++, text })),
  }
}
type Row = ReturnType<typeof makeRow>
const rows = ref(
  [...new Set([...Object.keys(props.data), ...Object.keys(baseline)])].map((key) =>
    makeRow(key, props.data),
  ),
)

/** 键名、值或类型有变动时才提交重建的内容。 */
function mark(row: Row) {
  row.edited = true
  emit('change')
}

/** 单个请求头可以对应多个值，按原始次序增删。 */
function editValue(row: Row, index?: number, text?: string) {
  if (index === undefined) row.values.push({ id: sequence++, text: '' })
  else if (text === undefined) row.values.splice(index, 1)
  else row.values[index].text = text
  mark(row)
}
/** 空行不写回配置，直到用户填入内容。 */
function add() {
  rows.value.push(makeRow('', {}, false))
  emit('change')
}
/** 仅恢复本行的订阅值或已保存值，不影响同表中其他请求头和扩展。 */
function restore(index: number) {
  rows.value[index] = makeRow(rows.value[index].sourceKey, baseline)
  emit('change')
}

/** 原始键即使被本地清除也保留恢复入口，新增行则直接移除。 */
function remove(index: number) {
  const row = rows.value[index]
  if (Object.hasOwn(baseline, row.sourceKey)) row.removed = true
  else rows.value.splice(index, 1)
  emit('change')
}

/** 导出时忽略全空白的新行。只要填了内容就校验键名，避免重名静默覆盖。 */
function read() {
  const output = new Map<string, unknown>()
  const used = new Set(props.reserved)
  for (const row of rows.value) {
    if (row.removed) continue
    const key = row.key.trim()
    const active = row.values.filter((v) => v.text.trim()).map((v) => v.text)
    if (row.edited && !active.length) continue
    const id = props.headers ? key.toLowerCase() : key
    if (!key || used.has(id))
      throw new Error(
        props.headers
          ? t('请求头名称不能为空或重复', 'Header names must be unique and non-empty.')
          : t('高级参数不能与已有字段重名或留空', 'Advanced keys must be unique and non-empty.'),
      )
    used.add(id)
    if (!row.edited) output.set(row.sourceKey, row.raw)
    else if (props.headers) output.set(key, active)
    else if (!row.json) output.set(key, active[0])
    else {
      try {
        output.set(key, JSON.parse(active[0]))
      } catch {
        throw new Error(t('高级参数的 JSON 格式无效', 'Invalid JSON in advanced parameters.'))
      }
    }
  }
  return Object.fromEntries(output)
}
defineExpose({ value: read })
</script>
<template>
  <div class="map">
    <div v-for="(row, i) in rows" :key="row.id" class="entry">
      <template v-if="row.removed">
        <span class="ce-muted ce-grow ce-cut">{{ row.sourceKey }} · {{ t('已清除', 'Cleared') }}</span>
      </template>
      <template v-else>
        <div class="keys">
          <input
            v-model="row.key"
            autocomplete="off"
            :aria-label="headers ? t('请求头名称', 'Header name') : t('参数名', 'Key')"
            :placeholder="headers ? 'User-Agent' : t('参数名', 'Key')"
            spellcheck="false"
            @input="mark(row)"
          />
          <select
            v-if="!headers"
            v-model="row.json"
            :aria-label="t('值类型', 'Value type')"
            @change="mark(row)"
          >
            <option :value="false">{{ t('文本', 'Text') }}</option>
            <option :value="true">JSON</option>
          </select>
        </div>
        <div class="values ce-grow">
          <div class="ce-row" v-for="(v, j) in row.values" :key="v.id">
            <ProviderSecret
              :label="
                (headers ? t('请求头值', 'Header value') : t('参数值', 'Value')) +
                ' ' +
                (row.key || i + 1) +
                ' · ' +
                (j + 1)
              "
              :text="v.text"
              :multiline="row.json"
              @edit="editValue(row, j, $event)"
            />
            <button
              type="button"
              v-if="headers && row.values.length > 1"
              class="ce-icon"
              :aria-label="t('移除此值', 'Remove this value')"
              @click="editValue(row, j)"
            >
              <X :size="14" />
            </button>
          </div>
          <button type="button" v-if="headers" class="add-value ce-row" @click="editValue(row)">
            <Plus :size="13" />{{ t('添加值', 'Add value') }}
          </button>
        </div>
      </template>
      <button
        type="button"
        class="ce-icon"
        v-if="
          Object.hasOwn(baseline, row.sourceKey) &&
          (row.edited ||
            row.removed ||
            JSON.stringify(row.raw) !== JSON.stringify(baseline[row.sourceKey]))
        "
        :title="t('恢复原值', 'Restore value')"
        :aria-label="t('恢复原值', 'Restore value') + ' ' + row.sourceKey"
        @click="restore(i)"
      >
        <RotateCcw :size="14" />
      </button>
      <button
        v-if="!row.removed"
        type="button"
        class="ce-icon"
        :aria-label="headers ? t('删除请求头', 'Delete header') : t('删除参数', 'Delete parameter')"
        @click="remove(i)"
      >
        <X :size="15" />
      </button>
    </div>
    <button type="button" class="ce-btn" @click="add">
      <Plus :size="14" />{{ headers ? t('添加请求头', 'Add header') : t('添加参数', 'Add parameter') }}
    </button>
  </div>
</template>
<style scoped>
.entry {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin-bottom: 12px;
}
.entry > button {
  margin-top: 3px;
}
.keys {
  width: 32%;
  min-width: 0;
}
.keys,
.values {
  display: grid;
  gap: 5px;
}
.add-value {
  font-size: 12px;
  color: var(--brand);
  gap: 3px;
  width: fit-content;
}
</style>
