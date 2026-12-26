<script setup lang="ts">
import { t } from '@/lib/i18n'
import { computed, ref } from 'vue'
import { useTraffic } from '@/features/traffic/store'
import { Cloud, Monitor, Network, Route, Settings2 } from '@lucide/vue'
import { Switch } from '@/components/ui/switch'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import SettingSegments from '@/features/overrides/SettingSegments.vue'

const store = useSubscriptionStore()
const traffic = useTraffic()
const changing = ref<'systemProxy' | 'tun'>()
// 刷新订阅时仍能关闭系统代理，TUN 变更继续与订阅配置串行。
const blocked = computed(() => !!changing.value || (store.busy && !store.updating) || traffic.pending)
// 连接中只展示本实例的实际接管结果，不把其他代理程序的开启状态当作 Clash Bee 的状态。
const system = computed(() => (traffic.on ? traffic.live?.systemProxy : store.config.get('systemProxy')))
const tun = computed(() => (traffic.on ? store.runtime?.tun : store.read('tun') === true))

/** 用户明确开启电源后才接管网络。切换期间等待原生层确认，失败由设置仓库回退。 */
async function change(key: 'systemProxy' | 'tun', enabled: boolean) {
  if (blocked.value || (key === 'tun' && store.busy)) return
  changing.value = key
  try {
    if (key === 'systemProxy') await store.config.set(key, enabled)
    else await store.setLocal('tun', enabled)
  } finally {
    changing.value = undefined
  }
}

/** 断开时显示下一次启动配置，读取运行状态失败时避免显示虚假的开启状态。 */
function hint(key: 'systemProxy' | 'tun', value: boolean | null | undefined) {
  if (changing.value === key) return t('正在切换…', 'Switching…')
  if (!traffic.on) return t('内核启动后生效', 'On core start')
  if (value == null) return t('状态未知', 'Unknown')
  if (key === 'systemProxy' && !value && store.config.get('systemProxy')) return t('未接管', 'Not in use')
  return ''
}
</script>

<template>
  <section class="panel quick">
    <div class="section-title">
      <h2>{{ t('快捷设置') }}</h2>
      <button
        class="iconbtn"
        :aria-label="t('打开设置')"
        :title="t('设置')"
        @click="$router.push('/overrides')"
      >
        <Settings2 :size="19" />
      </button>
    </div>
    <div class="fast">
      <label for="system-proxy">
        <span><Monitor />{{ t('系统代理') }}</span>
        <small>{{ hint('systemProxy', system) }}</small>
        <Switch
          id="system-proxy"
          :aria-label="t('系统代理')"
          :model-value="system === true"
          :disabled="blocked || system == null"
          :title="
            t(
              '让支持系统代理的应用使用 Clash Bee，关闭时恢复原设置',
              'Route supported apps through Clash Bee and restore the previous proxy when disabled.',
            )
          "
          @update:model-value="change('systemProxy', $event)"
        />
      </label>
      <label for="tun">
        <span><Network />{{ t('TUN 模式') }}</span>
        <small>{{ hint('tun', tun) }}</small>
        <Switch
          id="tun"
          :aria-label="t('TUN 模式')"
          :aria-describedby="traffic.tunWarning ? 'tun-stop-hint' : undefined"
          :title="
            traffic.tunWarning || t(
              '通过虚拟网卡转发流量，可能与其他 VPN 冲突',
              'Route traffic through a virtual adapter. Other VPNs may conflict.',
            )
          "
          :model-value="tun === true"
          :disabled="blocked || store.busy || tun == null"
          @update:model-value="change('tun', $event)"
        />
      </label>
      <small v-if="traffic.tunWarning" id="tun-stop-hint">{{ traffic.tunWarning }}</small>
    </div>
    <div class="mode-box">
      <div class="modelabel">
        <span><Route />{{ t('代理模式') }}</span>
        <button
          class="source"
          :aria-label="t('查看代理模式的设置来源')"
          :class="{ over: store.isLocal('mode') }"
          @click="$router.push({ name: 'overrides', query: { field: 'mode' } })"
        >
          <Settings2 v-if="store.isLocal('mode')" :size="14" /><Cloud v-else :size="14" />
          {{ store.isLocal('mode') ? t('本地设置') : t('跟随订阅') }}
        </button>
      </div>
      <SettingSegments field="mode" />
    </div>
  </section>
</template>
<style scoped>
#tun-stop-hint {
  color: var(--body);
  font-size: 12px;
}
/* 仅首页的三段模式开关滑动，设置页仍使用原来的通用选项。 */
@media (prefers-reduced-motion: no-preference) {
  .fast :deep([data-slot=switch]), .fast :deep([data-slot=switch-thumb]) {
    transition-duration: .33s;
  }
  .mode-box :deep(.segments) {
    position: relative;
    isolation: isolate;
  }
  .mode-box :deep(.segments:has([aria-pressed=true])::before) {
    content: '';
    position: absolute;
    z-index: -1;
    inset: 4px auto 4px 4px;
    /* 减去两侧各 4px 内边距和两处 2px 间隙。 */
    width: calc((100% - 12px) / 3);
    border-radius: 8px;
    background: var(--ocean-blue);
    box-shadow: 0 2px 6px #164fc22b;
    transition: translate .39s cubic-bezier(.2,.8,.25,1);
  }
  .mode-box :deep(.segments:has(button:nth-child(2)[aria-pressed=true])::before) {
    translate: calc(100% + 2px);
  }
  .mode-box :deep(.segments:has(button:nth-child(3)[aria-pressed=true])::before) {
    translate: calc(200% + 4px);
  }
  .mode-box :deep(.segments button[aria-pressed=true]) {
    background: transparent;
    box-shadow: none;
    transition: color .28s;
  }
}
.fast label small {
  margin-left: auto;
  margin-right: 10px;
  color: var(--quiet);
  font-size: 11.5px;
}
</style>
