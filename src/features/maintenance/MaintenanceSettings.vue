<script setup lang="ts">
import { Download, RotateCcw } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { version } from '../../../package.json'
import { openMaintenance } from './updates'
</script>
<template>
  <div class="pref-row">
    <h3>{{ t('备份与恢复', 'Backups') }}</h3>
    <div class="backup-actions">
      <Button variant="outline" @click="openMaintenance('backup')"><Download />{{ t('备份', 'Back up') }}</Button>
      <Button variant="outline" @click="openMaintenance('restore')"><RotateCcw />{{ t('恢复', 'Restore') }}</Button>
    </div>
  </div>
  <div class="pref-row">
    <div>
      <h3>{{ t('客户端更新', 'Client updates') }}</h3>
      <small>{{ t('当前版本', 'Installed') }} v{{ version }}</small>
    </div>
    <Button variant="outline" @click="openMaintenance('update')">
      {{ t('检查更新', 'Check for updates') }}
    </Button>
  </div>
</template>
<style scoped>
.backup-actions {
  display: flex;
  gap: 10px;
}
</style>
