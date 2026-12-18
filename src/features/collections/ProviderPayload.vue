<script setup lang="ts">
import { computed, ref, shallowRef } from 'vue'
import { Check, Pencil, Plus, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import ObjectFields from './ObjectFields.vue'

type Fields = Record<string, unknown>
const props = defineProps<{
  data: Fields[]
  original?: Fields[]
  origins?: (string | null)[]
  policies: string[]
}>()
const emit = defineEmits<{ change: [] }>()
// 同时只挂载一份节点草稿，避免展开时为大集合中每个节点都渲染凭据。
const items = shallowRef(props.data)
// 记录打开时的行号，删除前面的节点或更名时也能找回同一来源。
const originalIndices = shallowRef<(number | null)[]>(props.data.map((_, i) => i))
const edit = ref<number>()
const touched = ref(false)
const fields = ref<{ value: () => Fields }>()
const error = ref('')
// 按节点原名定位订阅值，删除其他节点后也不能按旧下标恢复。
const activeOriginal = computed(() => {
  const index = edit.value
  if (index === undefined || !items.value[index]) return
  const origin = originalIndices.value[index]
  if (origin == null) return
  const name = props.origins ? props.origins[origin] : props.data[origin]?.name
  if (name == null) return
  return props.original?.find((node) => node.name === name)
})

/** 打开或取消一项不会改变数据。点击工作区保存时也纳入尚未收起的草稿。 */
function select(index?: number) {
  edit.value = index
  touched.value = false
  error.value = ''
}

/** 让外层保存和离开确认同步感知正在编辑的节点。 */
function mark() {
  touched.value = true
  error.value = ''
  emit('change')
}
/** 只更新本次编辑的节点，其余协议特有字段和节点顺序保持不变。 */
function read() {
  const index = edit.value
  if (index === undefined || !fields.value || !touched.value) return items.value
  const next = items.value.slice()
  next[index] = fields.value.value()
  return next
}

/** 应用到本地草稿，提交仍由外层提供者表单负责。 */
function apply() {
  try {
    if (!touched.value && edit.value === items.value.length)
      throw new Error(t('请填写节点信息', 'Enter a proxy first.'))
    items.value = read()
    if (items.value.length > originalIndices.value.length)
      originalIndices.value = [...originalIndices.value, null]
    select()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('请检查节点信息', 'Check the proxy settings.')
  }
}

/** 只移除目标节点，不把被删除的凭据留在待提交列表中。 */
function remove(index: number) {
  items.value = items.value.filter((_, i) => i !== index)
  originalIndices.value = originalIndices.value.filter((_, i) => i !== index)
  emit('change')
}
/** 外层直接保存时也纳入尚未收起的新增节点。 */
function indices() {
  return edit.value === items.value.length && touched.value
    ? [...originalIndices.value, null]
    : originalIndices.value
}
defineExpose({ value: read, indices })
</script>
<template>
  <div v-if="edit !== undefined">
    <ObjectFields
      ref="fields"
      :data="items[edit] ?? {}"
      :original="activeOriginal"
      :group="false"
      :policies
      @change="mark"
    />
    <p v-if="error" class="ce-danger" role="alert">{{ error }}</p>
    <div class="ce-row controls">
      <button type="button" class="ce-btn" @click="select()">{{ t('取消', 'Cancel') }}</button>
      <button type="button" class="ce-btn" @click="apply()">
        <Check :size="14" />{{ t('应用节点', 'Apply proxy') }}
      </button>
    </div>
  </div>
  <div v-else>
    <div v-if="items.length" class="payload">
      <div v-for="(node, i) in items" :key="i" class="ce-row">
        <span class="ce-grow ce-cut">{{ node.name }}</span>
        <span class="ce-muted">{{ node.type }}</span>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('编辑节点', 'Edit proxy') + ' ' + (i + 1)"
          @click="select(i)"
        >
          <Pencil :size="14" />
        </button>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('移除节点', 'Remove proxy') + ' ' + (i + 1)"
          @click="remove(i)"
        >
          <X :size="15" />
        </button>
      </div>
    </div>
    <button type="button" class="ce-btn" @click="select(items.length)">
      <Plus :size="14" />{{ t('添加节点', 'Add proxy') }}
    </button>
  </div>
</template>
<style scoped>
.payload {
  max-height: 200px;
  overflow: auto;
  margin: 0 0 10px;
}
.payload .ce-row {
  padding: 3px 4px 3px 10px;
  border-bottom: 1px solid var(--line);
}
.controls {
  justify-content: flex-end;
  margin-top: 8px;
}
</style>
