<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Activity, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import NetworkTools from '@/features/core/tools/NetworkTools.vue'
import '@/features/core/tools/tools.css'
import type { RuntimeTarget } from './runtimeProxy'

/** 策略组、代理和集合共用运行详情，关闭即释放临时测速参数。 */
defineProps<{ initial: RuntimeTarget }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
onMounted(() => dialog.value?.showModal())
</script>

<template>
  <Teleport to=".shell">
    <dialog ref="dialog" class="bee-tools node-runtime" aria-labelledby="node-runtime-title" @close="emit('close')">
      <header>
        <Activity :size="18" />
        <h2 id="node-runtime-title">{{ t('代理运行详情', 'Proxy runtime details') }}</h2>
        <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="dialog?.close()">
          <X :size="18" />
        </button>
      </header>
      <NetworkTools :initial />
    </dialog>
  </Teleport>
</template>

<style scoped>
.node-runtime {
  margin: auto;
  padding: 0;
  width: min(840px, 94vw);
  max-height: 92dvh;
  border: 1px solid var(--line);
  border-radius: var(--r);
  background: var(--card);
  color: var(--ink);
  box-shadow: 0 24px 80px #13235630;
  font-size: 13px;
}
.node-runtime::backdrop { background: #121a384d; backdrop-filter: blur(3px); }
header {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 13px 20px;
  border-bottom: 1px solid var(--line);
  color: var(--brand);
}
h2 { color: var(--ink); font-size: 16px; font-weight: 650; margin-right: auto; }
.network { padding: 18px 22px 22px; overflow: auto; max-height: calc(92dvh - 64px); }
</style>
