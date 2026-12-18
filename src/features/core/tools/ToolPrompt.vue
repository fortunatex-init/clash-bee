<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'
import { t } from '@/lib/i18n'

const modal = ref<HTMLDialogElement>()
const title = ref('')
const description = ref('')
let resolve: ((answer: boolean) => void) | undefined

/** 由当前面板发起确认。关闭父弹窗或按下 Esc 均不执行该操作。 */
function ask(action: string, detail: string) {
  title.value = action
  description.value = detail
  return new Promise<boolean>((done) => {
    resolve = done
    modal.value?.showModal()
  })
}
/** 先清除待处理回调，重复关闭不会重复提交。 */
function answer(confirmed: boolean) {
  resolve?.(confirmed)
  resolve = undefined
  modal.value?.close()
}
onBeforeUnmount(() => answer(false))
defineExpose({ ask })
</script>
<template>
  <dialog
    ref="modal"
    aria-labelledby="tool-ask-title"
    aria-describedby="tool-ask-detail"
    @cancel.prevent="answer(false)"
  >
    <div class="tool-stack">
      <h3 id="tool-ask-title">{{ title }}</h3>
      <p id="tool-ask-detail">{{ description }}</p>
      <div class="tool-row">
        <button class="tool-button" autofocus @click="answer(false)">{{ t('取消', 'Cancel') }}</button>
        <button class="tool-primary" @click="answer(true)">{{ title }}</button>
      </div>
    </div>
  </dialog>
</template>
<style scoped>
dialog {
  width: min(420px, 80vw);
  border: 1px solid var(--line);
  border-radius: var(--r);
  box-shadow: 0 12px 54px #10182b30;
  background: var(--card);
  color: var(--ink);
  padding: 22px;
  margin: auto;
}
dialog::backdrop {
  background: #121a384d;
  backdrop-filter: blur(2px);
}
h3 {
  font-size: 16px;
  font-weight: 650;
}
p {
  color: var(--body);
  font-size: 14px;
  line-height: 1.75;
  overflow-wrap: anywhere;
}
.tool-row {
  justify-content: flex-end;
  margin-top: 6px;
}
</style>
