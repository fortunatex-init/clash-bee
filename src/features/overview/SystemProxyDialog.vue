<script setup lang="ts">
import { ref, watch } from 'vue'
import { ShieldAlert } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { Button } from '@/components/ui/button'
import { settleSystemProxy, systemProxyPrompt } from '@/services/systemProxy'

const dialog = ref<HTMLDialogElement>()
const autoButton = ref<{ $el?: HTMLButtonElement }>()
watch(
  systemProxyPrompt,
  (open) => {
    if (open) {
      dialog.value?.showModal()
      // showModal 会先落到第一个按钮，打开后再把默认选择放到自动处理。
      autoButton.value?.$el?.focus()
    } else dialog.value?.close()
  },
  { flush: 'post' },
)
</script>
<template>
  <dialog
    ref="dialog"
    class="network-prompt proxy-dialog"
    aria-labelledby="system-proxy-title"
    aria-describedby="system-proxy-explain"
    @cancel.prevent="settleSystemProxy('manual')"
  >
    <header>
      <span><ShieldAlert :size="23" /></span>
      <div>
        <h2 id="system-proxy-title">{{ t('系统代理需要处理', 'System proxy needs attention') }}</h2>
        <small>{{ t('接管系统代理前确认') }}</small>
      </div>
    </header>
    <p id="system-proxy-explain">
      {{
        t(
          '检测到系统代理已经指向本次要使用的端口。可能是上次没有正常退出，或其他代理程序留下的设置。',
        )
      }}
    </p>
    <p class="hint">
      {{
        t(
          '自动处理会让 Clash Bee 接管系统代理，并在停止内核时关闭系统代理。手动处理会保留当前设置，请先关闭其他代理程序或系统代理，然后重试。',
        )
      }}
    </p>
    <footer>
      <Button variant="outline" @click="settleSystemProxy('manual')">{{
        t('手动处理', 'Handle manually')
      }}</Button>
      <Button ref="autoButton" autofocus @click="settleSystemProxy('auto')">{{
        t('自动处理', 'Handle automatically')
      }}</Button>
    </footer>
  </dialog>
</template>
