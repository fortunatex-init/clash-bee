<script setup lang="ts">
import { Archive, Download, RefreshCw, RotateCcw } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { version } from '../../../package.json'
import { openMaintenance } from './updates'
</script>
<template>
  <section class="panel maintenance-settings" :aria-label="t('更新与备份', 'Updates and backups')">
    <div class="manage-row">
      <h2 class="settings-heading">
        <RefreshCw aria-hidden="true" />
        <span>{{ t('客户端更新', 'Client updates') }}
          <small>{{ t('当前版本', 'Installed') }} v{{ version }}</small>
        </span>
      </h2>
      <Button variant="outline" @click="openMaintenance('update')">
        {{ t('检查更新', 'Check for updates') }}
      </Button>
    </div>
    <div class="manage-row">
      <h2 class="settings-heading"><Archive aria-hidden="true" />{{ t('备份与恢复', 'Backups') }}</h2>
      <div class="backup-actions">
        <Button variant="outline" @click="openMaintenance('backup')"><Download />{{ t('备份', 'Back up') }}</Button>
        <Button variant="outline" @click="openMaintenance('restore')"><RotateCcw />{{ t('恢复', 'Restore') }}</Button>
      </div>
    </div>
  </section>
</template>
<style scoped>
.manage-row,
.backup-actions,
h2 {
  display: flex;
  align-items: center;
  gap: 10px;
}
.maintenance-settings {
  grid-column: 1 / -1;
  display: grid;
  grid-template-columns: subgrid;
  padding: 11px 0;
}
.manage-row {
  padding-inline: var(--settings-pad);
  position: relative;
  justify-content: space-between;
  flex-wrap: wrap;
}
.manage-row + .manage-row::before {
  content: '';
  position: absolute;
  left: calc(var(--settings-gap) / -2);
  width: 1px;
  height: 100%;
  background: var(--divider);
}
.manage-row small {
  display: block;
  font-weight: 450;
}
@container settings (max-width: 760px) {
  .maintenance-settings {
    row-gap: 12px;
  }
  .manage-row + .manage-row {
    border-top: 1px solid var(--divider);
    padding-top: 12px;
  }
  .manage-row + .manage-row::before {
    display: none;
  }
}
small {
  color: var(--quiet);
  font-size: 12px;
}
</style>
