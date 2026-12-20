<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { Clock3, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'
import { retentionRange, validDays, type RetentionKey } from '@/types/globalConfig'

defineOptions({ inheritAttrs: false })
const props = defineProps<{ scope: RetentionKey; compact?: boolean }>()
const { config } = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const busy = ref(false)
const error = ref('')
const draft = ref<number | ''>('')
const days = computed(() => config.get(props.scope))
const title = computed(() => {
  switch (props.scope) {
    case 'connectionRetentionDays':
      return t('连接历史保留时间', 'Connection history retention')
    case 'trafficRetentionDays':
      return t('流量统计保留时间', 'Traffic history retention')
    case 'logRetentionDays':
      return t('日志保留时间', 'Log retention')
  }
})
const shorter = computed(() => validDays(draft.value) && draft.value < days.value)

/** 每次打开只读取当前页面的保留时间，取消不修改配置。 */
async function open() {
  draft.value = days.value
  error.value = ''
  await nextTick()
  dialog.value?.showModal()
}
/** 单次原子保存，失败时保留输入并在弹窗中提示。 */
async function save() {
  if (!validDays(draft.value) || busy.value) return
  busy.value = true
  error.value = ''
  try {
    if (await config.set(props.scope, draft.value)) dialog.value?.close()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('无法保存全局设置')
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <button
    v-bind="$attrs"
    class="retention-trigger"
    type="button"
    :class="{ compact }"
    aria-haspopup="dialog"
    :aria-label="title"
    :title="title"
    @click="open"
  >
    <Clock3 :size="15" /><span v-if="!compact">{{
      t('保留 ' + days + ' 天', 'Keep ' + days + ' days')
    }}</span>
  </button>
  <Teleport to=".shell">
    <dialog
      ref="dialog"
      :aria-label="title"
      class="retention-modal"
      @cancel="busy && $event.preventDefault()"
    >
      <form @submit.prevent="save">
        <header>
          <Clock3 :size="19" />
          <h2>{{ title }}</h2>
          <button
            class="iconbtn"
            type="button"
            :aria-label="t('关闭', 'Close')"
            :disabled="busy"
            @click="dialog?.close()"
          >
            <X :size="17" />
          </button>
        </header>
        <p>
          {{
            t(
              '可设置 1 至 365 天，过期记录会自动清理。',
              'Choose 1–365 days. Older records are automatically removed.',
            )
          }}
        </p>
        <label>
          <span>{{ t('保留时间', 'Keep for') }}</span>
          <input
            v-model.number="draft"
            autofocus
            type="number"
            step="1"
            :min="retentionRange.min"
            :max="retentionRange.max"
            required
            :disabled="busy"
          />
          {{ t('天', 'days') }}
        </label>
        <p class="warning" v-if="shorter">
          {{
            t(
              '缩短保留时间会清除超出期限的记录，无法恢复。',
              'Shortening retention permanently removes older records.',
            )
          }}
        </p>
        <p v-if="error" role="alert">{{ error }}</p>
        <footer>
          <Button type="button" variant="outline" :disabled="busy" @click="dialog?.close()">{{
            t('取消', 'Cancel')
          }}</Button><Button type="submit" :disabled="busy">{{ t('保存', 'Save') }}</Button>
        </footer>
      </form>
    </dialog>
  </Teleport>
</template>
<style scoped>
.retention-trigger,
header,
label,
footer {
  display: flex;
  align-items: center;
  gap: 9px;
}
.retention-trigger {
  color: var(--quiet);
  font-size: 12px;
  white-space: nowrap;
  justify-content: center;
  gap: 6px;
  border-radius: 8px;
  padding: 5px;
}
.retention-trigger.compact {
  width: 32px;
  height: 32px;
  border: 1px solid var(--line);
  background: var(--card);
}
.retention-trigger:hover {
  color: var(--brand);
  background: var(--tint);
}
.retention-modal {
  margin: auto;
  padding: 20px 24px 23px;
  width: min(410px, 92vw);
  background: var(--card);
  border: 1px solid var(--line);
  color: var(--ink);
  border-radius: var(--r);
  box-shadow: 0 12px 48px #13235625;
}
.retention-modal::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
header {
  color: var(--brand);
}
h2,
label span {
  flex: 1;
  color: var(--ink);
  font-weight: 550;
}
h2 {
  font-size: 17px;
  font-weight: 650;
}
p {
  font-size: 13px;
  color: var(--quiet);
  margin: 8px 0 12px;
  line-height: 1.55;
}
label {
  font-size: 13px;
  padding: 13px 0;
  border-block: 1px solid var(--line);
  color: var(--quiet);
}
label span {
  font-size: 14px;
}
input {
  width: 85px;
  height: 33px;
  padding-left: 9px;
  border-radius: 8px;
  border: 1px solid var(--line);
  background: var(--back);
  color: var(--ink);
  font-variant-numeric: tabular-nums;
}
input:focus {
  outline: 2px solid var(--brand);
  outline-offset: 1px;
}
footer {
  justify-content: flex-end;
  margin-top: 20px;
}
footer button[type='submit'] {
  color: #fff;
  background: var(--ocean-blue);
}
footer button[type='submit']:hover {
  background: #184dd3;
}
.warning {
  color: var(--warning);
}
[role='alert'] {
  color: #db6541;
}
</style>
