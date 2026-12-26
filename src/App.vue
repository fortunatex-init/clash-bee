<script setup lang="ts">
import { t, useDeviceLanguage } from '@/lib/i18n'
import { onMounted, onUnmounted, watch } from 'vue'
import { pages, router, type PageName } from '@/app/router'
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
import ProbeRouting from '@/features/probe/ProbeRouting.vue'

const store = useSubscriptionStore()
const traffic = useTraffic()
useDeviceLanguage()
useDesktop()
useAutoUpdate(store, traffic)

/** 仅替换默认入口，加载期间用户已切换页面时保留其选择。 */
async function openStartupPage(page: PageName) {
  await router.isReady()
  if (router.currentRoute.value.fullPath !== '/' || page === 'overview') return
  await router.replace({ name: page })
}

/** 首次加载失败后手动重试也能收到原生端的启动指令。 */
async function load() {
  if ((await store.load(openStartupPage)) && desktop) void checkOnStartup()
}
onMounted(load)

/** 仅记录成功进入的主页面，不保存筛选参数、订阅标识或搜索词。 */
watch(() => router.currentRoute.value.name, name => {
  if (!store.ready || store.failure) return
  const startup = store.config.get('startupPage')
  if (!startup.remember || startup.page === name) return
  const page = pages.find(item => item.name === name)
  if (page) void store.config.set('startupPage', { page: page.name, remember: true })
})
// 后台采样由 Rust 负责，界面只轮询已汇总的快照。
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
      {{ store.failure }}<Button variant="outline" @click="load">{{ t('重新加载') }}</Button>
    </div>
    <div
      v-else-if="
        !store.profiles.length &&
        !store.unavailableProfiles.length &&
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
      <h2>
        {{
          store.unavailableProfiles.length
            ? t('请检查或选择可用订阅', 'Check or select an available profile')
            : t('未选择订阅', 'No profile selected')
        }}
      </h2>
      <Button @click="$router.push('/subscriptions')">{{ t('订阅管理') }}</Button>
    </div>
    <RouterView v-else />
    <TunServiceDialog />
    <SystemProxyDialog />
    <ProbeRouting v-if="desktop" />
  </AppLayout>
</template>
