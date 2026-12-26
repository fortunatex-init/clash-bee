<script setup lang="ts">
import { onMounted, onScopeDispose, shallowRef } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'
import type { RoutingRequest } from './types'
import ProbeRuleEditor from './ProbeRuleEditor.vue'

const request = shallowRef<RoutingRequest>()
const store = useSubscriptionStore()
const { notify } = useNotice()
let stop: UnlistenFn | undefined
let disposed = false

// 仅在明确请求分流时挂载编辑器，不在应用启动时额外读取任何规则。
onMounted(async () => {
  stop = await listen<RoutingRequest>('probe-route', ({ payload }) => {
    if (disposed) return
    if (request.value || document.querySelector('dialog[open]')) {
      notify(t('请先关闭当前对话框', 'Close the current dialog first'))
    } else if (payload.profile !== store.activeId || payload.instance !== store.runtime?.instance) {
      notify(t('运行实例已变化，请重新探测', 'The session changed. Inspect the app again.'))
    } else request.value = payload
  }, { target: 'main' })
  if (disposed) stop()
})
onScopeDispose(() => { disposed = true; stop?.() })
</script>

<template>
  <ProbeRuleEditor v-if="request" :request="request" @close="request = undefined" />
</template>
