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
    class="proxy-dialog"
    aria-labelledby="system-proxy-title"
    aria-describedby="system-proxy-explain"
    @cancel.prevent="settleSystemProxy('manual')"
  >
    <header>
      <span><ShieldAlert :size="23" /></span>
      <div>
        <h2 id="system-proxy-title">{{ t('系统代理需要处理', 'System proxy needs attention') }}</h2>
        <small>{{ t('连接前确认', 'Confirm before connecting') }}</small>
      </div>
    </header>
    <p id="system-proxy-explain">
      {{
        t(
          '检测到系统代理已经指向本次要使用的端口。可能是上次没有正常退出，或其他代理程序留下的设置。',
          'The system proxy already points to the port this connection will use. It may be left over from an earlier session or another proxy app.',
        )
      }}
    </p>
    <p class="hint">
      {{
        t(
          '自动处理会由 Clash Bee 接管当前系统代理，断开后再关闭。手动处理不会改动系统设置，需要你先关闭其他代理程序后再连接。',
          'Automatic handling lets Clash Bee take over the current system proxy and turn it off after disconnecting. Manual handling leaves system settings unchanged, so close the other proxy app before connecting again.',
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
<style scoped>
.proxy-dialog {
  margin: auto;
  padding: 24px;
  width: 440px;
  max-width: 92vw;
  color: var(--ink);
  background: var(--card);
  border-radius: var(--r);
  border: 1px solid var(--line);
  box-shadow: 0 12px 48px #13235625;
}
.proxy-dialog::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
header,
footer {
  display: flex;
  align-items: center;
  gap: 12px;
}
header span {
  width: 42px;
  height: 42px;
  display: grid;
  place-items: center;
  border-radius: 12px;
  color: var(--brand);
  background: var(--tint);
}
h2 {
  font-size: 17px;
}
small,
.hint {
  color: var(--quiet);
  font-size: 12px;
}
p {
  margin-top: 18px;
  color: var(--body);
  font-size: 14px;
  line-height: 1.75;
}
.hint {
  background: var(--subtle);
  padding: 10px 12px;
  border-radius: 10px;
  margin-top: 12px;
}
footer {
  justify-content: flex-end;
  margin-top: 22px;
}
</style>
