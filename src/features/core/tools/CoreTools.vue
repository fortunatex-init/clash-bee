<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  ArrowDownToLine,
  ArrowUpRight,
  Bug,
  Cable,
  ChevronRight,
  Database,
  Globe2,
  Layers,
  ListTree,
  Power,
  Route,
  Settings2,
  Wrench,
  X,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import LiveTools from './LiveTools.vue'
import NetworkTools from './NetworkTools.vue'
import RuntimeTools from './RuntimeTools.vue'
import MaintenanceTools from './MaintenanceTools.vue'
import './tools.css'

/** 按运行信息、转发管理和内核维护分组，界面不要求用户了解控制器地址或请求格式。 */
const sections = computed(
  () =>
    [
      { id: 'status', title: t('运行状态', 'Overview'), icon: Activity },
      { id: 'proxies', title: t('策略与代理', 'Groups & proxies'), icon: Route },
      { id: 'providers', title: t('代理集合', 'Proxy providers'), icon: Layers },
      { id: 'rules', title: t('规则与集合', 'Rules & providers'), icon: ListTree },
      { id: 'dns', title: t('DNS 与缓存', 'DNS & cache'), icon: Globe2 },
      { id: 'config', title: t('运行配置', 'Configuration'), icon: Settings2 },
      { id: 'updates', title: t('数据更新', 'Updates'), icon: ArrowDownToLine },
      { id: 'storage', title: t('内核存储', 'Core storage'), icon: Database },
      { id: 'debug', title: t('调试诊断', 'Diagnostics'), icon: Bug },
    ] as const,
)
type Section = (typeof sections.value)[number]['id']
const current = ref<Section>('status')
const heading = computed(() => sections.value.find((s) => s.id === current.value)?.title)
const traffic = useTraffic()
const subscriptions = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const router = useRouter()
const visible = ref(false)

/** 先关闭当前工具和采样，再进入独立连接页。 */
function openConnections() {
  visible.value = false
  dialog.value?.close()
  void router.push({ name: 'connections' })
}

/** 弹窗关闭时卸载面板及其定时器。下次打开时只请求当前实例的数据。 */
function open() {
  current.value = 'status'
  visible.value = true
  dialog.value?.showModal()
}
</script>

<template>
  <button
    class="panel core-tools-entry"
    aria-haspopup="dialog"
    :aria-label="t('内核工具', 'Core tools')"
    @click="open"
  >
    <Wrench :size="19" aria-hidden="true" />
    <strong>{{ t('内核工具', 'Core tools') }}</strong>
    <span>{{ t('运行状态、连接与诊断', 'Status, connections and diagnostics') }}</span>
    <ChevronRight :size="17" aria-hidden="true" />
  </button>
  <dialog ref="dialog" class="bee-tools" aria-labelledby="tools-title" @close="visible = false">
    <div class="tools-brand" id="tools-title">
      <Wrench :size="18" />{{ t('内核工具', 'Core tools') }}
    </div>
    <header class="tools-head">
      <h2 id="tools-heading">{{ heading }}</h2>
      <span class="tools-profile" v-if="subscriptions.profile" :title="subscriptions.profile.name">{{
        subscriptions.profile.name
      }}</span>
      <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="dialog?.close()">
        <X :size="19" />
      </button>
    </header>
    <nav class="tools-menu" :aria-label="t('内核工具', 'Core tools')">
      <template v-for="item in sections" :key="item.id">
        <hr v-if="item.id === 'proxies' || item.id === 'config'" />
        <button :aria-current="current === item.id ? 'page' : undefined" @click="current = item.id">
          <component :is="item.icon" :size="17" aria-hidden="true" />{{ item.title }}
        </button>
        <button v-if="item.id === 'rules'" @click="openConnections">
          <Cable :size="17" aria-hidden="true" />{{ t('连接管理')
          }}<ArrowUpRight :size="15" class="ml-auto" aria-hidden="true" />
        </button>
      </template>
    </nav>
    <section
      v-if="visible"
      class="tools-body"
      aria-labelledby="tools-heading"
      :key="current + (subscriptions.activeId ?? '')"
    >
      <div v-if="!traffic.on" class="tools-offline">
        <span><Power :size="24" /></span>
        <h3>{{ t('代理尚未启动', 'Proxy is off') }}</h3>
        <p>
          {{
            t(
              '请先在概览页开启 Clash Bee 代理，再使用内核工具。',
              'Start the Clash Bee proxy on the Overview page to use core tools.',
            )
          }}
        </p>
      </div>
      <LiveTools v-else-if="current === 'status'" />
      <NetworkTools
        v-else-if="current === 'proxies' || current === 'providers' || current === 'rules'"
        :section="current"
        :key="current"
      />
      <RuntimeTools v-else-if="current === 'config'" />
      <MaintenanceTools v-else :section="current" />
    </section>
  </dialog>
</template>

<style scoped>
.core-tools-entry {
  display: flex;
  align-items: center;
  gap: 10px;
  padding-block: 16px;
  text-align: left;
  color: var(--quiet);
}
.core-tools-entry strong {
  font-size: 15px;
  color: var(--ink);
  font-weight: 620;
}
.core-tools-entry span {
  margin-left: auto;
  font-size: 13px;
}
.core-tools-entry:hover,
.core-tools-entry:hover strong {
  color: var(--brand);
}
.core-tools-entry:hover {
  border-color: color-mix(in srgb, var(--brand) 50%, var(--line));
}
.bee-tools {
  margin: auto;
  padding: 0;
  width: min(1060px, 94vw);
  height: min(750px, 92vh);
  max-width: 94vw;
  max-height: 92vh;
  border: 1px solid var(--line);
  border-radius: var(--r);
  background: var(--card);
  color: var(--ink);
  overflow: hidden;
  box-shadow: 0 24px 80px #13235630;
}
.bee-tools[open] {
  display: grid;
  grid-template-columns: 178px minmax(0, 1fr);
  grid-template-rows: 62px minmax(0, 1fr);
}
.bee-tools::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
.tools-brand,
.tools-menu {
  background: var(--back);
  border-right: 1px solid var(--line);
}
.tools-brand,
.tools-head,
.tools-menu button {
  display: flex;
  align-items: center;
  gap: 10px;
}
.tools-brand {
  padding: 0 20px;
  font-size: 15px;
  font-weight: 650;
}
.tools-brand svg {
  color: var(--brand);
}
.tools-menu {
  overflow: auto;
  padding: 6px 11px 16px;
}
.tools-menu hr {
  border: 0;
  border-top: 1px solid var(--line);
  margin: 12px 9px;
}
.tools-menu button {
  border-radius: 10px;
  min-height: 39px;
  font-size: 13px;
  letter-spacing: -0.1px;
  font-weight: 500;
  color: var(--body);
  width: 100%;
  margin-bottom: 3px;
  padding: 8px 10px;
  text-align: left;
}
.tools-menu button:hover {
  background: var(--subtle);
  color: var(--brand);
}
.tools-menu button[aria-current] {
  background: var(--tint);
  color: var(--brand);
  font-weight: 650;
}
.tools-head {
  border-bottom: 1px solid var(--line);
  padding: 0 18px 0 24px;
  min-width: 0;
}
.tools-head h2 {
  flex: none;
  font-size: 17px;
  font-weight: 650;
  margin-right: auto;
}
.tools-profile {
  font-size: 12px;
  max-width: 45%;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  color: var(--quiet);
}
.tools-head .iconbtn:hover {
  background: var(--subtle);
  color: var(--brand);
}
.tools-body {
  padding: 20px 24px;
  overflow: auto;
  overscroll-behavior: contain;
  min-width: 0;
  font-size: 13px;
}
.tools-offline {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  min-height: 100%;
  gap: 8px;
  text-align: center;
  color: var(--quiet);
}
.tools-offline span {
  display: grid;
  place-items: center;
  width: 54px;
  height: 54px;
  border-radius: 17px;
  color: var(--brand);
  background: var(--tint);
  margin-bottom: 8px;
}
.tools-offline h3 {
  font-size: 16px;
  color: var(--ink);
}
</style>
