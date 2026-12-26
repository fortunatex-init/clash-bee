<script setup lang="ts">
import { shallowRef, watch } from 'vue'
import { useAppRouting } from '@/features/connections/useAppRouting'
import AppRoutingDialog from '@/features/connections/AppRoutingDialog.vue'
import { useNotice } from '@/composables/useNotice'
import { t } from '@/lib/i18n'
import type { RoutingRequest } from './types'

const { request } = defineProps<{ request: RoutingRequest }>()
const emit = defineEmits<{ close: [] }>()
const { notify } = useNotice()
// 沿用连接管理的版本校验、规则冲突提示和手动确认，不在探针里自行生成配置。
const { app, view, busy, error, load, apply, undo } = useAppRouting(shallowRef())
app.value = {
  id: request.id, name: request.name, targets: request.targets,
  observed: request.observed,
}
watch(app, current => {
  if (current) return
  if (undo.value) notify(t('已更新应用分流', 'App routing updated'))
  emit('close')
})
</script>

<template>
  <AppRoutingDialog v-if="app" :app="app" :rows="[]" :view="view" :busy="busy" :error="error"
    @close="emit('close')" @retry="load" @save="apply" />
</template>
