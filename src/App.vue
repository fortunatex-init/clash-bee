<script setup lang="ts">
import { t, useDeviceLanguage } from '@/lib/i18n'
import { onMounted, onUnmounted } from 'vue'
import { desktop, useDesktop } from '@/features/desktop/desktop'
import { useTraffic } from '@/features/traffic/store'
import { checkOnStartup } from '@/features/maintenance/updates'
import { useAutoUpdate } from '@/features/subscriptions/useAutoUpdate'
import TunServiceDialog from '@/features/core/TunServiceDialog.vue'
import SystemProxyDialog from '@/features/overview/SystemProxyDialog.vue'
import AppLayout from '@/app/layouts/AppLayout.vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import ImportSubscription from '@/features/subscriptions/ImportSubscription.vue'
import { Button } from '@/components/ui/button'
import { CloudDownload, LoaderCircle } from '@lucide/vue'

const store = useSubscriptionStore()
useDeviceLanguage()
useDesktop()
useAutoUpdate()
onMounted(async () => {
  if ((await store.load()) && desktop) void checkOnStartup()
})
// 后台采样由 Rust 负责，界面只轮询已汇总的快照。
const traffic = useTraffic()
onMounted(() => traffic.poll())
const timer = window.setInterval(() => {
  // 窗口隐藏时仍需更新托盘图标、速率提示和快捷键依赖的实际状态。
  if (desktop || !document.hidden) void traffic.poll()
}, 1500)
onUnmounted(() => window.clearInterval(timer))
</script>

<template>
  <AppLayout>
    <div v-if="!store.ready" class="panel empty" role="status">
      <LoaderCircle class="spinning" />{{ t('正在读取本机配置') }}
    </div>
    <div v-else-if="store.failure" class="panel empty" role="alert">
      {{ store.failure }}<Button variant="outline" @click="store.load">{{ t('重新加载') }}</Button>
    </div>
    <div
      v-else-if="
        !store.profiles.length &&
        $route.name !== 'overrides' &&
        $route.name !== 'traffic' &&
        $route.name !== 'connections' &&
        $route.name !== 'logs'
      "
      class="panel empty"
    >
      <CloudDownload :size="32" />
      <h2>{{ t('还没有订阅') }}</h2>
      <ImportSubscription />
    </div>
    <div
      v-else-if="!store.profile && ['overview', 'nodes', 'rules'].includes(String($route.name))"
      class="panel empty"
    >
      <CloudDownload :size="32" />
      <h2>{{ t('未选择订阅', 'No profile selected') }}</h2>
      <Button @click="$router.push('/subscriptions')">{{ t('订阅管理') }}</Button>
    </div>
    <RouterView v-else />
    <TunServiceDialog />
    <SystemProxyDialog />
  </AppLayout>
</template>
