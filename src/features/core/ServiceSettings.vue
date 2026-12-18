<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { ShieldCheck, RotateCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { Button } from '@/components/ui/button'
import { readService } from '@/services/client'
import { serviceInfo as info, askForService, serviceLabel, serviceBusy } from '@/services/tun'

const error = ref('')
/** 进入设置时只查询，不启动服务。 */
async function refresh() {
  error.value = ''
  try {
    await readService()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('无法访问 Clash Bee 系统服务')
  }
}
onMounted(refresh)
</script>
<template>
  <section v-if="info?.supported || error" class="panel service-row">
    <h2><ShieldCheck :size="19" />{{ t('TUN 系统服务') }}</h2>
    <template v-if="error">
      <small role="alert">{{ error }}</small>
      <Button variant="outline" @click="refresh"><RotateCw />{{ t('重新加载') }}</Button>
    </template>
    <template v-else-if="info">
      <span class="svc-state" :class="{ ok: info.running && !info.update }"
        ><i />{{
          !info.installed
            ? t('未安装')
            : info.update
              ? t('待更新')
              : info.running
                ? t('运行中', 'Running')
                : t('已停止', 'Stopped')
        }}</span
      >
      <div>
        <Button
          v-if="info.installed"
          variant="ghost"
          :disabled="serviceBusy"
          @click="askForService('serviceUninstall')"
          >{{ t('卸载服务') }}</Button
        >
        <Button
          variant="outline"
          :disabled="serviceBusy"
          @click="askForService(!info.installed || info.update ? 'serviceInstall' : 'serviceRestart')"
          >{{ serviceLabel }}</Button
        >
      </div>
    </template>
  </section>
</template>
<style scoped>
.service-row,
h2,
.svc-state,
.service-row div {
  display: flex;
  align-items: center;
  gap: 10px;
}
.service-row {
  padding-block: 16px;
  flex-wrap: wrap;
}
.service-row div {
  margin-left: auto;
}
h2 {
  font-size: 15px;
}
h2 svg,
.svc-state,
small {
  color: var(--quiet);
}
.svc-state {
  font-size: 12px;
  gap: 6px;
  margin-left: 4px;
}
.svc-state i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
}
.svc-state.ok {
  color: var(--positive);
}
</style>
