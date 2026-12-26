<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { LoaderCircle, ShieldCheck } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { Button } from '@/components/ui/button'
import { useTraffic } from '@/features/traffic/store'
import { client, readService } from '@/services/client'
import {
  serviceInfo as info,
  serviceLabel,
  promptAction,
  serviceBusy as busy,
  serviceFailure as failure,
  settleService,
  type ServiceInfo,
} from '@/services/tun'

const dialog = ref<HTMLDialogElement>()
const traffic = useTraffic()
const remove = computed(() => promptAction.value === 'serviceUninstall')
const title = computed(() => (remove.value ? t('卸载服务') : serviceLabel.value))
const description = computed(() => {
  if (remove.value) return t('如果正在使用 TUN，卸载服务会停止内核，中断所有经 Bee 转发的连接。下次开启 TUN 需重新安装服务。')
  if (!info.value?.installed)
    return t(
      '首次使用 TUN 需要安装 Windows 系统服务。请在系统弹窗中确认，之后可用普通权限启动 Clash Bee。',
    )
  if (info.value.update) return t('当前 TUN 服务需要更新或修复，期间会短暂断开 TUN 连接。')
  if (!info.value.running) return t('系统服务已停止，启动后才能使用 TUN。')
  return t('重启服务会短暂断开 TUN 连接，随后自动恢复。')
})
watch(
  promptAction,
  (action) => {
    if (action) dialog.value?.showModal()
    else dialog.value?.close()
  },
  { flush: 'post' },
)

/** 只有确认按钮允许调用提权命令。失败时保留具体原因，便于重试或取消。 */
async function confirm() {
  const action = promptAction.value
  if (!action || busy.value) return
  busy.value = true
  failure.value = ''
  try {
    info.value = await client<ServiceInfo>({ action })
    if (action === 'serviceUninstall' ? info.value.installed : !info.value.running || info.value.update)
      throw new Error(t('系统服务操作失败，请检查权限或安全软件'))
    await traffic.poll(true)
  } catch (e) {
    failure.value = e instanceof Error ? e.message : t('系统服务操作失败，请检查权限或安全软件')
    await readService().catch(() => undefined)
    return
  } finally {
    busy.value = false
  }
  settleService(true)
}
</script>
<template>
  <dialog
    ref="dialog"
    class="tun-dialog"
    aria-labelledby="tun-service-title"
    aria-describedby="tun-explain"
    @cancel.prevent="settleService(false)"
  >
    <header>
      <span><ShieldCheck :size="23" /></span>
      <div>
        <h2 id="tun-service-title">{{ title }}</h2>
        <small>Clash Bee TUN Service</small>
      </div>
    </header>
    <p id="tun-explain">{{ description }}</p>
    <p v-if="!info?.installed && !remove" class="hint">
      {{ t('服务随 Windows 启动。只有内核运行且启用 TUN 时，虚拟网卡才会转发流量。') }}
    </p>
    <p v-if="failure" role="alert">{{ failure }}</p>
    <footer>
      <Button variant="outline" :disabled="busy" autofocus @click="settleService(false)">{{
        t('取消')
      }}</Button>
      <Button :disabled="busy" :class="{ remove }" @click="confirm"
        ><LoaderCircle v-if="busy" class="spinning" />{{ title }}</Button
      >
    </footer>
  </dialog>
</template>
<style scoped>
.tun-dialog {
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
.tun-dialog::backdrop {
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
[role='alert'] {
  color: #e15161;
}
.remove {
  background: #ca3647;
  color: white;
}
footer {
  justify-content: flex-end;
  margin-top: 22px;
}
</style>
