<script setup lang="ts">
import { ref } from 'vue'
import { LocateFixed } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { openProbe } from '@/services/probe'

defineProps<{ compact?: boolean }>()
const emit = defineEmits<{ error: [message: string] }>()
const pending = ref(false)

/** 窗口创建失败时保留当前界面，交给入口所在窗口显示错误。 */
async function open() {
  if (pending.value) return
  pending.value = true
  try {
    await openProbe()
  } catch (error) {
    emit('error', error instanceof Error ? error.message : t('无法打开代理探针', 'Could not open proxy probe'))
  } finally {
    pending.value = false
  }
}
</script>

<template>
  <button type="button" class="probe-entry" :class="{ compact }" :disabled="pending"
    :title="t('选择应用，查看流量去向', 'Select an app to inspect its routes')" @click="open">
    <LocateFixed :size="16" />{{ t('代理探针', 'Proxy probe') }}
  </button>
</template>

<style scoped>
.probe-entry {
  display: inline-flex; align-items: center; justify-content: center; gap: 7px; padding: 0 12px;
  white-space: nowrap; border-radius: 10px; height: 36px; font-size: 13px; font-weight: 500;
  background: var(--tint); color: var(--brand); border: 1px solid color-mix(in srgb, var(--brand) 18%, var(--tint));
}
.probe-entry.compact { flex: 1; border-radius: 8px; height: 30px; padding: 0 5px; }
.probe-entry:hover { background: var(--ocean-blue); color: white; }
</style>
