<script setup lang="ts">
import { computed, nextTick, ref, watchPostEffect } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { CloudCheck, LoaderCircle, Network, RotateCcw } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import { t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import CoreTools from '@/features/core/tools/CoreTools.vue'
import ServiceSettings from '@/features/core/ServiceSettings.vue'
import LanguageSettings from './LanguageSettings.vue'
import DesktopSettings from '@/features/desktop/DesktopSettings.vue'
import ConfigPreview from '@/features/preview/ConfigPreview.vue'
import DelaySettings from './DelaySettings.vue'
import SettingRow from './SettingRow.vue'
import { advancedSettings, ordinarySettings, type Setting, type SettingModes } from './settingsSchema'
import { useSettingForm } from './useSettingForm'

const route = useRoute()
const router = useRouter()
const fieldList = ref<HTMLElement>()
const page = ref<HTMLElement>()
const store = useSubscriptionStore()
const traffic = useTraffic()
const basic = computed(ordinarySettings)
const groups = computed(advancedSettings)
/** 保留从概览、节点页或既有设置链接按字段定位的方式。 */
const group = computed(() => {
  const { group, field } = route.query
  return (
    groups.value.find((item) => item.key === group) ??
    groups.value.find((item) =>
      item.sections.some((section) => section.fields.some((f) => f.legacy && f.legacy === field)),
    )
  )
})
const advanced = computed(() => !!group.value)
const { view, error, pending, blocked, source, commit, reload, setSystem } = useSettingForm(advanced)
/** 从网络诊断进入时定位现有行，等待异步加载的高级设置就绪，不触发开关。 */
watchPostEffect(() => {
  const focus = route.query.focus
  if (!page.value || typeof focus !== 'string') return
  if (advanced.value && focus !== 'service' && !fieldList.value) return
  const row = focus === 'system' ? page.value.querySelector('#settings-system-proxy')?.closest('.pref-row')
    : focus === 'service' ? page.value.querySelector('.admin-tools')
    : [...page.value.querySelectorAll<HTMLElement>('[data-setting]')].find(el => el.dataset.setting === focus)
  if (!row) return
  row.scrollIntoView({ block: 'center', inline: 'nearest' })
  if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches)
    row.animate([{ background: 'var(--tint)' }, { background: 'transparent' }], 1800)
})
/** TUN 协议栈由基础设置仓库管理，DNS 模式来自高级设置合并后的有效值。 */
const modes = computed<SettingModes>(() => ({
  fakeIp: String(view.value?.effective['dns.enhanced-mode']).toLowerCase() === 'fake-ip',
  mips: String(store.read('stack')).toLowerCase() === 'mips',
}))

/** Mihomo 从 DNS 的 IPv4 前缀取出主机地址，网卡前缀固定为 /30。只供预览，不写入增强。 */
const tunIpv4 = computed(() => {
  const pool = view.value?.effective['dns.fake-ip-range']
  if (pool == null || pool === '') return '198.18.0.1/30'
  if (typeof pool !== 'string' || !/^\d{1,3}(?:\.\d{1,3}){3}\/\d+$/.test(pool)) return t('未指定')
  return pool.split('/')[0] + '/30'
})

/** DNS 隐藏地址池时，网卡页直接编辑同一配置键，保留派生地址预览。 */
const tunRange = computed<Setting>(() => ({
  path: 'dns.fake-ip-range',
  label: t('IPv4 网卡地址来源', 'Interface IPv4 range'),
  kind: 'text',
  example: '198.18.0.1/16',
  hint:
    t('沿用 DNS 的 IPv4 地址池，网卡地址为 ', 'Derived from the DNS IPv4 range. Interface address ') +
    tunIpv4.value,
}))

/** 定位到唯一可编辑的来源，避免 DNS 和 TUN 各自保留一份地址。 */
async function editIpv4() {
  await router.replace({ name: 'overrides', query: { group: 'dns' } })
  await nextTick()
  const input = fieldList.value?.querySelector<HTMLInputElement>(
    '[data-setting="dns.fake-ip-range"] input',
  )
  input?.scrollIntoView({ block: 'center' })
  input?.focus({ preventScroll: true })
}

/** 全局系统代理与当前订阅无关。连接时只展示本应用实际接管的状态。 */
const system = computed(() => (traffic.on ? traffic.live?.systemProxy : store.config.get('systemProxy')))
const systemHint = computed(() => {
  if (pending.value === 'systemProxy') return t('正在切换…', 'Switching…')
  if (!traffic.on) return t('内核启动后生效', 'On core start')
  if (system.value == null) return t('状态未知', 'Unknown')
  if (!system.value && store.config.get('systemProxy')) return t('未接管', 'Not in use')
  return system.value ? t('已接管', 'Active') : t('已关闭', 'Off')
})

/** 每一行只接收自己的值和单项保存操作，不向编辑器传递整份配置。 */
function bind(field: Setting) {
  return {
    field: field.path === 'tun.enable' && traffic.tunWarning
      ? { ...field, warning: traffic.tunWarning }
      : field,
    ...source(field),
    routeProviders: ['tun.route-address-set', 'tun.route-exclude-address-set'].includes(field.path)
      ? view.value?.routeProviders
      : undefined,
    blocked: blocked.value,
    busy: pending.value === field.path,
    error: error.value,
    save: (value?: unknown) => commit(field, value),
  }
}
</script>

<template>
  <div ref="page" class="settings-page">
    <div class="settings-switch" role="group" :aria-label="t('应用设置')">
      <button
        :disabled="!!pending"
        :aria-pressed="!advanced"
        @click="advanced && $router.replace({ name: 'overrides' })"
      >
        {{ t('普通设置') }}
      </button>
      <button
        :disabled="!!pending"
        :aria-pressed="advanced"
        @click="!advanced && $router.replace({ name: 'overrides', query: { group: 'network' } })"
      >
        {{ t('高级设置') }}
      </button>
    </div>
    <div v-if="!advanced" class="settings-grid app-preferences">
      <DesktopSettings>
        <LanguageSettings />
        <div class="pref-row">
          <div>
            <label for="settings-system-proxy">{{ t('系统代理') }}</label>
            <small>{{ t('全局设置', 'Global') }} · {{ systemHint }}</small>
          </div>
          <Switch
            id="settings-system-proxy"
            :aria-label="t('系统代理')"
            :model-value="system === true"
            :disabled="blocked || system == null"
            @update:model-value="setSystem($event)"
          />
        </div>
        <div class="pref-row">
          <div>
            <label for="disconnect-on-switch">{{ t('切换节点时断开旧连接', 'Disconnect on proxy switch') }}</label>
            <small>{{ t('手动切换成功后断开全部旧连接，下载和通话可能中断。', 'After a manual switch, close all previous connections. Downloads and calls may stop.') }}</small>
          </div>
          <Switch
            id="disconnect-on-switch"
            :model-value="store.config.get('disconnectOnSwitch')"
            @update:model-value="store.config.set('disconnectOnSwitch', $event)"
          />
        </div>
      </DesktopSettings>
    </div>
    <div v-else class="admin-tools">
      <ServiceSettings />
      <CoreTools />
    </div>
    <template v-if="store.profile">
      <div class="enhance-status">
        <div class="profile-scope">
          <CloudCheck :size="19" aria-hidden="true" />
          <span>{{ t('当前订阅') }}</span>
          <h2 :title="store.profile.name">{{ store.profile.name }}</h2>
          <small>{{ t(store.hasOverrides ? '已使用本地设置' : '全部跟随订阅') }}</small>
        </div>
        <div class="summary-actions">
          <ConfigPreview v-if="advanced" :key="store.profile.id" :id="store.profile.id" />
          <Button
            v-if="store.hasOverrides"
            variant="outline"
            class="restore"
            :disabled="blocked"
            :title="
              t(
                '恢复所有普通与高级设置，保留节点和规则修改',
                'Restore general and advanced settings while keeping proxy and rule edits',
              )
            "
            @click="commit()"
          >
            <RotateCcw />{{ t('全部恢复') }}
          </Button>
        </div>
      </div>
      <p v-if="error" class="form-error" role="alert">
        {{ error }}<button v-if="advanced" :disabled="blocked" @click="reload">{{ t('重新加载') }}</button>
      </p>
      <div v-if="!group" class="settings-grid">
        <section class="panel settings-group ordinary" :key="store.activeId ?? ''">
          <h2 class="settings-heading"><Network aria-hidden="true" />{{ t('代理设置', 'Proxy settings') }}</h2>
          <SettingRow v-for="field in basic" :key="field.path" v-bind="bind(field)" />
          <p class="settings-note">
            {{
              t(
                '本地设置仅对当前订阅生效，恢复后重新跟随订阅。',
                'Changes apply to this subscription only. Reset to use its original values.',
              )
            }}
          </p>
        </section>
        <DelaySettings :key="'delay:' + store.profile.id" />
      </div>
      <section v-else class="panel advanced">
        <nav :aria-label="t('高级设置')">
          <button
            v-for="item in groups"
            :key="item.key"
            :disabled="!!pending"
            :aria-current="group.key === item.key ? 'page' : undefined"
            @click="$router.replace({ name: 'overrides', query: { group: item.key } })"
          >
            <component :is="item.icon" :size="17" />{{ item.label }}
          </button>
        </nav>
        <div v-if="view" ref="fieldList" :key="group.key + (store.activeId ?? '')" class="fields">
          <div v-for="section in group.sections" :key="section.title" class="field-set">
            <h3>{{ section.title }}</h3>
            <template v-for="field in section.fields" :key="field.path">
              <SettingRow
                v-if="field.path === 'tun.inet6-address' && !modes.fakeIp"
                v-bind="bind(tunRange)"
              />
              <div v-else-if="field.path === 'tun.inet6-address'" class="derived-ip">
                <div>
                  <b>{{ t('IPv4 网卡地址', 'Interface IPv4 address') }}</b>
                  <p>
                    {{ t('由 DNS 的 Fake-IP IPv4 地址池推导', 'Derived from the DNS Fake-IP IPv4 range') }}
                  </p>
                </div>
                <button type="button" :disabled="blocked" @click="editIpv4">
                  <code>{{ tunIpv4 }}</code>
                  <span>{{ t('在 DNS 中修改', 'Edit in DNS') }}</span>
                </button>
              </div>
              <!-- 保留原来的显隐条件和行内草稿，仅为 DNS 条件项提供可折叠的容器。 -->
              <Transition v-if="group.key === 'dns' && field.visible" name="bee-fold">
                <div v-show="field.visible(modes)" class="dns-option" :inert="!field.visible(modes)">
                  <div><SettingRow v-bind="bind(field)" /></div>
                </div>
              </Transition>
              <SettingRow v-else v-show="!field.visible || field.visible(modes)" v-bind="bind(field)" />
            </template>
          </div>
        </div>
        <div v-else-if="!error" class="loading" role="status">
          <LoaderCircle class="spinning" :size="17" />{{ t('正在读取本机配置') }}
        </div>
      </section>
    </template>
  </div>
</template>
<style src="./settings.css"></style>
<style scoped>
.summary-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.settings-switch {
  align-self: flex-start;
  display: flex;
  gap: 4px;
  padding: 4px;
  border-radius: 12px;
  background: color-mix(in srgb, var(--line) 75%, var(--back));
}
.settings-switch button {
  min-width: 108px;
  padding: 7px 18px;
  font-size: 14px;
  font-weight: 550;
  color: var(--quiet);
  border-radius: 9px;
}
.settings-switch button:hover {
  color: var(--brand);
}
.settings-switch button[aria-pressed='true'] {
  color: var(--brand);
  background: var(--card);
  box-shadow: 0 1px 5px #1b2b5114;
}
.form-error,
.loading,
.advanced nav button {
  display: flex;
  align-items: center;
  gap: 10px;
}
.loading {
  color: var(--quiet);
}
.admin-tools {
  display: flex;
  gap: var(--settings-gap);
  flex-wrap: wrap;
}
.admin-tools :deep(.service-row) {
  flex: 1.35 1 415px;
}
.admin-tools :deep(.core-tools-entry) {
  flex: 1 1 320px;
}
.enhance-status {
  min-height: 36px;
  padding: 0 2px;
  border: 0;
  background: none;
  border-radius: 0;
  flex-wrap: wrap;
}
.profile-scope {
  display: flex;
  align-items: center;
  min-width: 0;
  gap: 9px;
  flex: 1 1 290px;
}
.profile-scope svg {
  color: var(--brand);
}
.profile-scope span,
.profile-scope small {
  flex: none;
  color: var(--quiet);
  font-size: 13px;
}
.profile-scope h2 {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 15px;
}
.profile-scope small {
  padding: 2px 8px;
  border-radius: 6px;
  font-size: 12px;
  color: var(--brand);
  background: var(--tint);
}
.form-error {
  color: #df4a5d;
  font-size: 13px;
  overflow-wrap: anywhere;
}
.form-error button {
  margin-left: auto;
  color: var(--brand);
  white-space: nowrap;
}
.advanced {
  display: grid;
  grid-template-columns: clamp(162px, 15vw, 197px) minmax(0, 1fr);
  padding: 0;
  overflow: hidden;
}
.advanced nav {
  min-width: 0;
  padding: 13px 10px;
  background: color-mix(in srgb, var(--back) 45%, var(--card));
  border-right: 1px solid var(--divider);
}
.advanced nav button {
  width: 100%;
  min-height: 41px;
  padding: 9px 12px;
  color: var(--body);
  font-size: 13px;
  font-weight: 520;
  border-radius: 10px;
  text-align: left;
}
.advanced nav button + button {
  margin-top: 4px;
}
.advanced nav button:hover,
.advanced nav button[aria-current] {
  background: var(--tint);
  color: var(--brand);
}
.advanced nav button[aria-current] {
  font-weight: 640;
}
/* 窄窗口用横向分组导航，给配置项保留完整的编辑宽度。 */
@container settings (max-width: 520px) {
  .advanced {
    grid-template-columns: minmax(0, 1fr);
  }
  .advanced nav {
    display: flex;
    overflow-x: auto;
    padding: 8px;
    border: 0;
    border-bottom: 1px solid var(--divider);
  }
  .advanced nav button,
  .advanced nav button + button {
    flex: none;
    width: auto;
    margin: 0;
  }
}
.fields {
  min-width: 0;
  padding: 20px var(--pad) 8px;
  max-height: max(
    398px,
    calc(100dvh - var(--topbar-height) - 4 * var(--settings-gap) - 154px - var(--page-bottom))
  );
  overflow: auto;
  scrollbar-width: thin;
  overscroll-behavior: contain;
}
.derived-ip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 10px;
  padding: 15px 0;
  border-block: 1px solid var(--divider);
  font-size: 14px;
}
.derived-ip b {
  font-weight: 560;
}
.derived-ip p {
  margin-top: 3px;
  font-size: 12px;
  color: var(--quiet);
}
.derived-ip button {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 13px;
  color: var(--brand);
  padding: 7px 10px;
  margin-right: 42px;
  border-radius: 9px;
}
.derived-ip button:hover {
  background: var(--tint);
}
.derived-ip code {
  color: var(--body);
  font-size: 12px;
}
.field-set + .field-set {
  margin-top: 14px;
}
.dns-option { --fold-time: .24s; }
.dns-option .setting-row { border-top: 1px solid var(--divider); }
.field-set h3 {
  font-size: 14px;
  font-weight: 630;
  line-height: 1.6;
  color: var(--brand);
  margin-bottom: 3px;
}
.loading {
  justify-content: center;
}
</style>
