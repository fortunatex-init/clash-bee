<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'

/** 打开时复制本地偏好，取消编辑不修改任何卡片或订阅。 */
const props = defineProps<{ id: string; name: string }>()
const emit = defineEmits<{ close: []; saved: [name: string] }>()
const store = useSubscriptionStore()
const initial = store.nodeNote(props.name)
const alias = ref(initial?.alias ?? '')
const note = ref(initial?.note ?? '')
const dialog = ref<HTMLDialogElement>()
const saving = ref(false)
const failed = ref(false)
const limit = 20
const length = computed(() => Array.from(note.value).length)
const missing = computed(() => props.id !== store.profile?.id || !store.nodeMap.has(props.name))
onMounted(() => dialog.value?.showModal())

/** 按码点而非 UTF-16 长度计数。等输入法完成组词，粘贴时只截断插入部分，保留光标后的文字。 */
function updateNote(event: Event) {
  if (event instanceof InputEvent && event.isComposing) return
  const field = event.target as HTMLTextAreaElement
  const text = Array.from(field.value)
  if (text.length > limit) {
    const tail = field.value.slice(field.selectionEnd)
    const room = Math.max(0, limit - Array.from(tail).length)
    const head = text.slice(0, room).join('')
    field.value = head + Array.from(tail).slice(0, limit).join('')
    field.setSelectionRange(head.length, head.length)
  }
  note.value = field.value
}

/** 两项均清空时删除偏好。失败保留草稿，防止模态框遮住全局错误提示。 */
async function save() {
  if (saving.value || missing.value) return
  const value = { alias: alias.value.trim(), note: note.value.trim() }
  if (value.alias === (initial?.alias ?? '') && value.note === (initial?.note ?? '')) {
    dialog.value?.close()
    return
  }
  saving.value = true
  failed.value = false
  try {
    if (await store.setNodeNote(props.id, props.name, value)) {
      dialog.value?.close()
      emit('saved', props.name)
    } else failed.value = true
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Teleport to=".shell">
    <dialog ref="dialog" class="node-note" aria-labelledby="node-note-heading"
      @cancel="saving && $event.preventDefault()" @close="emit('close')">
      <form @submit.prevent="save">
        <h2 id="node-note-heading">{{ t('编辑别名与备注') }}</h2>
        <div class="original"><span>{{ t('节点原名') }}</span>{{ name }}</div>
        <label>
          {{ t('别名') }}
          <input v-model="alias" autofocus :disabled="saving" :placeholder="t('留空使用节点原名')" />
        </label>
        <label>
          <span class="caption">{{ t('备注') }}<small aria-hidden="true">{{ length }} / {{ limit }}</small></span>
          <textarea :value="note" :disabled="saving" rows="2" :placeholder="t('填写用途或使用体验')"
            aria-describedby="node-note-limit" @input="updateNote" @compositionend="updateNote" />
          <span id="node-note-limit" class="sr-only">{{ t('节点备注最多 20 个字') }}</span>
        </label>
        <p v-if="missing" role="alert">{{ t('当前节点已不可用', 'This node is no longer available.') }}</p>
        <p v-else-if="failed" role="alert">{{ t('无法保存本地选择') }}</p>
        <footer>
          <Button type="button" variant="outline" :disabled="saving" @click="dialog?.close()">{{ t('取消') }}</Button>
          <Button type="submit" :disabled="saving || missing">{{ t('保存') }}</Button>
        </footer>
      </form>
    </dialog>
  </Teleport>
</template>

<style scoped>
.node-note {
  margin: auto;
  width: min(410px, 92vw);
  padding: 21px 24px;
  background: var(--card);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: var(--r);
  box-shadow: 0 12px 48px #13235625;
  font-size: 13px;
}
.node-note::backdrop { background: #121a384d; backdrop-filter: blur(3px); }
form, label { display: grid; gap: 15px; grid-template-columns: minmax(0, 1fr); }
h2 { font-size: 17px; font-weight: 650; }
.original {
  display: grid;
  gap: 4px;
  background: var(--subtle);
  padding: 10px 12px;
  border-radius: 9px;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}
.original span, small { font-size: 12px; color: var(--quiet); font-weight: 400; }
label { gap: 6px; font-weight: 550; }
.caption, footer { display: flex; align-items: center; justify-content: space-between; }
small { font-variant-numeric: tabular-nums; }
input, textarea {
  min-width: 0;
  font: inherit;
  font-weight: 400;
  padding: 8px 10px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: var(--card);
  resize: vertical;
}
input:focus, textarea:focus { outline: 2px solid var(--brand); outline-offset: 1px; }
footer { justify-content: flex-end; gap: 9px; margin-top: 3px; }
footer button[type='submit'] { background: var(--ocean-blue); color: #fff; }
footer button[type='submit']:enabled:hover { background: #184dd3; }
[role='alert'] { color: var(--warning); }
</style>
