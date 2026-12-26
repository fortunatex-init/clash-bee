<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Check, ChevronDown, ChevronRight, Keyboard, LoaderCircle, Power, SlidersHorizontal, X } from '@lucide/vue'
import { pages, type PageName } from '@/app/router'
import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import { t } from '@/lib/i18n'
import MaintenanceSettings from '@/features/maintenance/MaintenanceSettings.vue'
import { desktop, integrationError, recording } from './desktop'
import TrayIconSettings from './TrayIconSettings.vue'
import { desktopActions as actions, type DesktopAction as Action, type DesktopChange, type DesktopView } from '@/types/globalConfig'
import { useSubscriptionStore } from '@/features/subscriptions/store'

const { config } = useSubscriptionStore()

/** 选择记忆模式时当前页就是应用设置，后续由主窗口跟随导航更新。 */
const startupPage = computed<PageName | 'last'>({
  get() {
    const startup = config.get('startupPage')
    return startup.remember ? 'last' : startup.page
  },
  set(value) {
    void config.set('startupPage', {
      page: value === 'last' ? 'overrides' : value,
      remember: value === 'last',
    })
  },
})

const view = ref<DesktopView>()
const pending = ref(false)
const error = ref('')
const shortcutDialog = ref<HTMLDialogElement>()
const dialogOpen = ref(false)
const draft = ref('')
/** 静默启动依赖登录项与托盘，显示不可用原因时保留用户保存的偏好。 */
const silentAvailable = computed(() => !!view.value?.autostart && view.value.tray)
/** 按当前环境说明静默启动的前置条件。 */
const silentHint = computed(() => {
  if (!desktop) return t('仅桌面端可用', 'Desktop only')
  if (!view.value) {
    return pending.value
      ? t('正在读取设置…', 'Loading settings…')
      : t('无法读取桌面设置', 'Could not load desktop settings.')
  }
  if (!view.value.tray) return t('系统托盘不可用', 'Tray unavailable')
  if (view.value.autostart == null) return t('系统自启动不可用', 'Startup setting unavailable')
  if (!view.value.autostart) return t('开启自启动后可用', 'Enable launch at login first')
  return t('自启动时仅显示托盘图标', 'Show only the tray icon at login')
})
const labels = computed(() => ({
  window: t('显示或隐藏主窗口', 'Show or hide main window'),
  panel: t('打开托盘快捷面板', 'Open the tray quick panel'),
  power: t('启动或停止内核', 'Start or stop the core'),
  system: t('切换系统代理', 'Toggle system proxy'),
  tun: t('切换 TUN 模式', 'Toggle TUN mode'),
  nodes: t('打开代理节点页', 'Open the Proxies page'),
}))

/** 对齐旧配置中的常见修饰键别名和顺序，主键仍区分数字区与主键盘。 */
function shortcutKey(value: string) {
  const parts = value.toLowerCase().split('+').map(part => part.trim())
  const key = parts.pop()?.replace(/^(?:key|digit)(?=[a-z0-9]$)/, '')
  const modifiers = parts.map(part => {
    if (part === 'control') return 'ctrl'
    if (part === 'command' || part === 'cmd') return 'super'
    if (/^cmdorctrl$|^commandorcontrol$/.test(part))
      return /Mac/i.test(navigator.platform) ? 'super' : 'ctrl'
    return part
  })
  return [...modifiers.sort(), key].join('+')
}

/** 冲突名称复用录制行标题，切换语言后同步更新。 */
function conflictText(owner: Action) {
  const label = labels.value[owner]
  return t(`该快捷键已被「${label}」占用。`, `Already assigned to “${label}”.`)
}

/** 页内快捷键只在特定界面生效，提示可能受影响的功能，不改变全局快捷键的保存规则。 */
function localShortcut(key: string) {
  switch (key) {
    case 'ctrl+f':
    case 'super+f':
      return t('配置预览搜索', 'Find in configuration preview')
    case 'alt+arrowup':
      return t('上移规则', 'Move rule up')
    case 'alt+arrowdown':
      return t('下移规则', 'Move rule down')
    case 'shift+f10':
      return t('节点和订阅的右键菜单', 'Node and profile context menus')
  }
}

/** 优先提示已保存的全局绑定，重复录入自己的快捷键可正常确认。 */
const conflict = computed(() => {
  if (!recording.value || !draft.value) return
  const candidate = shortcutKey(draft.value)
  const owner = actions.find(action => action !== recording.value &&
    shortcutKey(view.value?.shortcuts[action] ?? '') === candidate)
  if (owner) return { blocking: true, text: conflictText(owner) }
  const local = localShortcut(candidate)
  if (local) return {
    blocking: false,
    text: t(`「${local}」也使用此快捷键。`, `Also used by “${local}”.`),
  }
})

const message = computed(() => {
  const owner = actions.find(action => error.value === 'duplicate:' + action)
  if (owner) return conflictText(owner)
  switch (error.value) {
    case 'read':
      return t('无法读取桌面设置', 'Could not load desktop settings.')
    case 'save':
      return t('无法保存桌面设置', 'Could not save desktop settings.')
    case 'invalidShortcut':
      return t('无法识别这个按键组合，请重新录入。', 'Unsupported shortcut. Try another combination.')
    case 'duplicate':
      return t('这个快捷键已用于其他操作。', 'This shortcut is already assigned to another action.')
    case 'shortcutUnavailable':
      return t(
        '快捷键已被占用或系统不支持，请换一个组合。',
        'Shortcut unavailable or already in use. Try another combination.',
      )
    case 'autostart':
      return t(
        '无法修改开机自启动，请检查系统权限。',
        'Could not change startup settings. Check system permissions.',
      )
    case 'rollback':
      return t(
        '未能完整恢复旧设置，请检查系统自启动和快捷键状态。',
        'Could not fully restore settings. Check startup and shortcuts.',
      )
    case '':
      return ''
    default:
      return t('当前系统无法使用此功能。', 'This feature is unavailable on this system.')
  }
})

/** 只在用户确认后提交快捷键，切换页面或失去焦点会退出录制。 */
function cancel() {
  recording.value = undefined
  draft.value = ''
}

/** 使用物理键名避免 Shift、输入法和键盘布局改变保存的组合。 */
function capture(event: KeyboardEvent, action: Action) {
  if (recording.value !== action || event.key === 'Tab') return
  event.preventDefault()
  event.stopPropagation()
  if (event.key === 'Escape') {
    cancel()
    return
  }
  if (event.repeat || ['Control', 'Alt', 'Meta', 'Shift'].includes(event.key)) return
  if (!event.code || event.code === 'Unidentified') {
    draft.value = ''
    error.value = 'invalidShortcut'
    return
  }
  draft.value = [
    event.ctrlKey && 'Ctrl',
    event.altKey && 'Alt',
    event.shiftKey && 'Shift',
    event.metaKey && 'Super',
    event.code,
  ]
    .filter(Boolean)
    .join('+')
  error.value = ''
}

/** 只更新界面显示，插件保存的物理键和修饰符保持跨平台兼容。 */
function display(value?: string) {
  if (!value) return t('未设置', 'Not set')
  return value
    .split('+')
    .map((part) => {
      if (part === 'Super') {
        if (/Mac/i.test(navigator.platform)) return '⌘'
        if (/Win/i.test(navigator.platform)) return 'Win'
      }
      return part.replace(/^(?:Key|Digit)(?=[A-Z0-9]$)/, '')
    })
    .join(' + ')
}

// 键盘输入和系统快捷键回调都写入草稿。只对当前录入行反馈，保存和取消不重播。
watch(draft, value => {
  if (!value || !recording.value || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const active = shortcutDialog.value?.querySelector('.capture.active')
  if (conflict.value) {
    active?.closest('.key-row')?.animate([0, -4, 4, -2, 2, 0].map(x => ({ translate: x + 'px' })), 260)
  } else {
    active?.querySelectorAll('.key-part').forEach((part, i) => {
      part.animate([{ translate: '0 -2px' }, { translate: '0 3px' }, { translate: '0 0' }],
        { duration: 180, delay: i * 45, easing: 'ease-out' })
    })
  }
}, { flush: 'post' })

/** 读取失败可重试。操作失败后回读系统状态，避免把未注册的组合显示为已生效。 */
async function update(change?: DesktopChange) {
  if (!desktop || pending.value) return
  pending.value = true
  error.value = ''
  try {
    view.value = change ? await config.set('desktop', change) : await config.get('desktop')
    if (change) cancel()
  } catch (reason) {
    error.value = typeof reason === 'string' ? reason : 'read'
    if (change) {
      cancel()
      view.value = await config.get('desktop').catch(() => undefined)
    }
  } finally {
    pending.value = false
  }
}

/** 暂停触发已有动作，等待用户确认新的按键组合。 */
function begin(action: Action, event: MouseEvent) {
  // macOS 的 WebKit 不会自动聚焦鼠标点选的按钮。
  const button = event.currentTarget as HTMLButtonElement
  button.focus()
  error.value = ''
  draft.value = ''
  recording.value = action
}

/** 只在用户点击设置时打开，初始化发现快捷键冲突时在入口处提示。 */
function openShortcuts() {
  if (!shortcutDialog.value || pending.value) return
  if (view.value) error.value = ''
  shortcutDialog.value.showModal()
  dialogOpen.value = true
}

/** 录制时按 Esc 只放弃本次输入，保存期间等待原生端确认。 */
function handleEscape(event: Event) {
  if (pending.value || recording.value) event.preventDefault()
  if (!pending.value) cancel()
}

/** 关闭弹窗后清理未确认的组合并恢复全局快捷键。 */
function closeShortcuts() {
  cancel()
  dialogOpen.value = false
  if (view.value) error.value = ''
}

/** 在同一行的录制、保存与取消按钮间切换允许保留草稿。 */
function leaveRow(event: FocusEvent, action: Action) {
  if (recording.value !== action || pending.value) return
  if (!(event.currentTarget as HTMLElement).contains(event.relatedTarget as Node | null)) cancel()
}

let stopRecording: UnlistenFn | undefined
let disposed = false
onMounted(async () => {
  void update()
  window.addEventListener('blur', cancel)
  if (!desktop) return
  try {
    // 全局组合可能只有系统回调而没有 DOM 按键事件，使用原绑定还原此次输入。
    const stop = await listen<Action>('desktop-recorded', ({ payload }) => {
      const accelerator = view.value?.shortcuts[payload]
      if (!accelerator || !recording.value || pending.value || !dialogOpen.value) return
      draft.value = accelerator
      error.value = ''
    }, { target: 'main' })
    if (disposed) stop()
    else stopRecording = stop
  } catch {
    integrationError.value = true
  }
})
onScopeDispose(() => {
  disposed = true
  stopRecording?.()
  cancel()
  window.removeEventListener('blur', cancel)
})
</script>

<template>
  <section class="panel settings-group" aria-labelledby="preferences-title">
    <h2 id="preferences-title" class="settings-heading">
      <SlidersHorizontal aria-hidden="true" />{{ t('应用偏好', 'Preferences') }}
    </h2>
    <slot />
    <div class="pref-row">
      <div>
        <h3>{{ t('全局快捷键', 'Global shortcuts') }}</h3>
        <small v-if="!desktop">{{ t('仅桌面端可用', 'Desktop only') }}</small>
        <small v-else-if="view && !view.shortcutsAvailable">{{
          t('当前桌面环境不支持快捷键', 'Shortcuts unavailable on this desktop')
        }}</small>
        <small v-else-if="view?.conflicts.length" class="warning">{{
          t('注册失败，请重新设置', 'Registration failed. Reassign this shortcut.')
        }}</small>
        <small v-else-if="view?.x11Only">{{ t('Linux 仅支持 X11 应用', 'X11 apps only on Linux') }}</small>
        <small v-else>{{ t('在其他应用中也可使用', 'Also works outside the app') }}</small>
      </div>
      <Button
        variant="outline"
        :disabled="pending"
        aria-haspopup="dialog"
        aria-controls="desktop-keys"
        :aria-label="t('设置全局快捷键', 'Configure global shortcuts')"
        @click="openShortcuts"
      >
        <LoaderCircle v-if="pending" class="spinning" :size="15" />
        {{ t('设置', 'Configure') }}<ChevronRight :size="15" />
      </Button>
    </div>
    <MaintenanceSettings />
  </section>
  <section class="panel settings-group" aria-labelledby="startup-title">
    <h2 id="startup-title" class="settings-heading">
      <Power aria-hidden="true" />{{ t('启动与托盘', 'Startup and tray') }}
    </h2>
    <div class="pref-row">
      <div>
        <label for="desktop-start">{{ t('开机自启动', 'Launch at login') }}</label>
        <small v-if="!desktop">{{ t('仅桌面端可用', 'Desktop only') }}</small>
        <small v-else-if="view && view.autostart == null">{{
          t('系统自启动不可用', 'Startup setting unavailable')
        }}</small>
        <small v-else>{{ t('登录系统后自动打开 Clash Bee', 'Open Clash Bee when you sign in') }}</small>
      </div>
      <Switch
        id="desktop-start"
        :model-value="view?.autostart ?? false"
        :disabled="pending || view?.autostart == null"
        @update:model-value="update({ kind: 'autostart', enabled: $event })"
      />
    </div>
    <div class="pref-row" :class="{ unavailable: !silentAvailable }">
      <div>
        <label for="desktop-silent">{{ t('静默启动', 'Start silently') }}</label>
        <small id="silent-hint">{{ silentHint }}</small>
      </div>
      <Switch
        id="desktop-silent"
        aria-describedby="silent-hint"
        :model-value="silentAvailable && !!view?.silentAutostart"
        :disabled="pending || !silentAvailable"
        @update:model-value="update({ kind: 'silentAutostart', enabled: $event })"
      />
    </div>
    <div class="pref-row">
      <div>
        <label for="restore-connection">{{ t('启动时恢复上次连接', 'Restore connection on startup') }}</label>
        <small>{{ t('上次退出时已连接才会自动重连', 'Reconnect only if connected on exit') }}</small>
      </div>
      <Switch
        id="restore-connection"
        :model-value="config.get('restoreConnectionOnStartup')"
        @update:model-value="config.set('restoreConnectionOnStartup', $event)"
      />
    </div>
    <div class="pref-row">
      <label for="startup-page">{{ t('启动后打开的页面', 'Page on startup') }}</label>
      <div class="pref-picker">
        <select id="startup-page" v-model="startupPage">
          <option v-for="page in pages" :key="page.name" :value="page.name">{{ t(page.meta.title) }}</option>
          <option value="last">{{ t('上次浏览的页面', 'Last visited page') }}</option>
        </select>
        <ChevronDown :size="16" aria-hidden="true" />
      </div>
    </div>
    <div class="pref-row">
      <div>
        <label for="desktop-tray">{{ t('关闭时最小化到托盘', 'Minimize to tray on close') }}</label>
        <small v-if="!desktop">{{ t('仅桌面端可用', 'Desktop only') }}</small>
        <small v-else-if="view && !view.tray">{{ t('系统托盘不可用', 'Tray unavailable') }}</small>
        <small v-else>{{ t('右键点击托盘图标，从快捷面板退出', 'Right-click the tray icon to quit from the quick panel') }}</small>
      </div>
      <Switch
        id="desktop-tray"
        :model-value="view?.closeToTray ?? false"
        :disabled="pending || !view?.tray"
        @update:model-value="update({ kind: 'closeToTray', enabled: $event })"
      />
    </div>
    <TrayIconSettings :view="view" :pending="pending" @saved="view = $event" />
  </section>
  <dialog
    ref="shortcutDialog"
    id="desktop-keys"
    aria-labelledby="desktop-keys-title"
    @cancel="handleEscape"
    @close="closeShortcuts"
  >
    <header>
      <h2 id="desktop-keys-title"><Keyboard :size="19" />{{ t('全局快捷键', 'Global shortcuts') }}</h2>
      <button
        type="button"
        class="icon"
        :disabled="pending"
        :aria-label="t('关闭', 'Close')"
        @click="shortcutDialog?.close()"
      >
        <X :size="18" />
      </button>
    </header>
    <div class="keys">
      <div
        v-for="action in actions"
        :key="action"
        class="key-row"
        @focusout="leaveRow($event, action)"
      >
        <div>
          <span>{{ labels[action] }}</span>
          <small v-if="recording === action && conflict" class="warning" role="alert">{{ conflict.text }}</small>
          <small v-else-if="recording === action">{{
            t('按下组合键，Esc 取消', 'Press a shortcut, Esc to cancel')
          }}</small>
          <small v-else-if="view?.conflicts.includes(action)" class="warning">{{
            t('注册失败，请重新设置', 'Registration failed. Reassign this shortcut.')
          }}</small>
        </div>
        <button
          type="button"
          class="capture"
          :class="{ active: recording === action }"
          :disabled="pending || !view?.shortcutsAvailable"
          :aria-label="labels[action] + ' · ' + display(recording === action ? draft : view?.shortcuts[action])"
          @click="begin(action, $event)"
          @keydown="capture($event, action)"
        >
          <span v-if="recording === action && draft">
            <template v-for="(key, i) in display(draft).split(' + ')" :key="i">
              <template v-if="i">{{ ' + ' }}</template><span class="key-part">{{ key }}</span>
            </template>
          </span>
          <template v-else-if="recording === action">{{ t('等待按键…', 'Press keys…') }}</template>
          <template v-else>{{ display(view?.shortcuts[action]) }}</template>
        </button>
        <template v-if="recording === action">
          <button
            type="button"
            class="icon accept"
            :aria-label="t('保存', 'Save')"
            :title="t('保存', 'Save')"
            :disabled="pending || !draft || conflict?.blocking"
            @mousedown.prevent
            @click="update({ kind: 'shortcut', action, accelerator: draft })"
          >
            <Check :size="16" />
          </button>
          <button
            type="button"
            class="icon"
            :aria-label="t('取消', 'Cancel')"
            :title="t('取消', 'Cancel')"
            :disabled="pending"
            @click="cancel"
          >
            <X :size="16" />
          </button>
        </template>
        <button
          v-else
          type="button"
          class="icon"
          :title="t('清除快捷键', 'Remove shortcut')"
          :aria-label="t('清除快捷键', 'Remove shortcut') + ' · ' + labels[action]"
          :disabled="pending || !view?.shortcutsAvailable || !view?.shortcuts[action]"
          @click="update({ kind: 'shortcut', action, accelerator: '' })"
        >
          <X :size="16" />
        </button>
      </div>
    </div>
    <p v-if="message" role="alert" class="warning">{{ message }}</p>
    <small v-else-if="!desktop">{{ t('仅桌面端可用', 'Desktop only') }}</small>
    <small v-else-if="view && !view.shortcutsAvailable">{{
      t('当前桌面环境不支持快捷键', 'Shortcuts unavailable on this desktop')
    }}</small>
  </dialog>
  <p v-if="(!dialogOpen && message) || integrationError" role="alert" class="warning">
    {{ message || t('桌面事件连接失败，请重启应用。', 'Desktop events unavailable. Restart the app.') }}
    <button
      v-if="!view && desktop"
      type="button"
      class="configure"
      :disabled="pending"
      @click="update()"
    >
      {{ t('重新加载', 'Retry') }}
    </button>
  </p>
</template>

<style scoped>
dialog h2,
.key-row,
dialog button,
.configure {
  display: flex;
  align-items: center;
  gap: 10px;
}
dialog h2 {
  margin-right: auto;
  font-size: 15px;
}
dialog h2 svg,
small,
.icon {
  color: var(--quiet);
}
small {
  display: block;
  font-size: 12px;
}
.configure,
.capture,
.icon {
  font-size: 13px;
  min-height: 32px;
  border-radius: 9px;
  justify-content: center;
}
.configure {
  padding: 0 9px;
  background: var(--tint);
  color: var(--brand);
  gap: 5px;
}
dialog {
  margin: auto;
  padding: 20px 22px 22px;
  width: min(580px, 92vw);
  max-height: 86vh;
  background: var(--card);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: var(--r);
  box-shadow: 0 16px 70px #11204b32;
}
dialog::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
header {
  display: flex;
  align-items: center;
  margin-bottom: 14px;
}
header h2 {
  font-size: 16px;
}
header h2 svg {
  color: var(--brand);
}
dialog > small,
dialog > p.warning {
  margin: 12px 0 0;
}
.keys {
  padding: 2px 13px;
  background: var(--subtle);
  border-radius: 12px;
}
.key-row {
  min-height: 62px;
  font-size: 13px;
  gap: 6px;
}
.key-row + .key-row {
  border-top: 1px solid var(--divider);
}
.key-row > div {
  margin-right: auto;
}
.capture {
  background: var(--card);
  border: 1px solid var(--line);
  padding: 5px 12px;
  min-width: 128px;
  overflow-wrap: anywhere;
  color: var(--body);
}
.key-part { display: inline-block; }
.capture.active,
.capture:hover:not(:disabled) {
  border-color: var(--brand);
  color: var(--brand);
}
.icon {
  width: 31px;
  flex-shrink: 0;
}
.accept,
.icon:hover:not(:disabled) {
  background: var(--tint);
  color: var(--brand);
}
button:disabled {
  opacity: 0.48;
  cursor: default;
}
.warning {
  color: #d34b60;
  font-size: 12px;
}
p.warning {
  grid-column: 1 / -1;
  margin-bottom: 12px;
}
</style>
