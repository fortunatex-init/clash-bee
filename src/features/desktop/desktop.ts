import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTrayTooltip } from './tray'
import { useTraffic } from '@/features/traffic/store'
import { promptAction } from '@/services/tun'
import { systemProxyPrompt } from '@/services/systemProxy'
import { useTrayPanel, type PanelAction, type PanelSnapshot } from './useTrayPanel'
import { locale, t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import type { DesktopAction as Action } from '@/types/globalConfig'

/** 窗口显隐和快捷面板由原生端直接处理，余下动作分发到主窗口。 */
type MainAction = Exclude<Action, 'window' | 'panel'>

/** 仅桌面端可以注册系统快捷键。浏览器调试不转发任何桌面操作。 */
export const desktop = isTauri()
export const recording = ref<Action>()
export const integrationError = ref(false)

/** 托盘面板和全局快捷键共享主窗口的状态核对、授权提示和操作锁。 */
export function useDesktop() {
  if (!desktop) return
  const store = useSubscriptionStore()
  const router = useRouter()
  const traffic = useTraffic()
  const tooltip = useTrayTooltip()
  const { notify } = useNotice()
  const pending = ref(false)
  const listening = ref(false)
  const busy = computed(
    () =>
      !listening.value ||
      !store.ready ||
      !!store.failure ||
      !traffic.live ||
      !!traffic.failure ||
      !!promptAction.value ||
      systemProxyPrompt.value ||
      (store.busy && !store.updating) ||
      traffic.pending,
  )
  const status = computed(() => ({
    english: locale.value === 'en',
    dark: store.config.get('dark'),
    connected: traffic.on,
    tooltip: tooltip.value,
    recording: !!recording.value,
  }))

  const panel = useTrayPanel(computed(() => busy.value || !!recording.value), pending, () => sync(true))
  let catalog: PanelSnapshot['catalog'] | undefined
  /** 速率更新不重复发送节点列表。授权对话框和失败反馈必须可见。 */
  function sync(reveal = false) {
    const snapshot = panel.snapshot.value
    const data = snapshot && { ...snapshot, catalog: catalog === snapshot.catalog ? undefined : snapshot.catalog }
    catalog = snapshot?.catalog
    void invoke('desktop_status', { status: { ...status.value, reveal }, panel: data }).catch(() => {
      catalog = undefined
      integrationError.value = true
    })
  }
  watch([status, panel.snapshot], () => sync(), { immediate: true })
  watch([promptAction, systemProxyPrompt], ([action, proxy]) => {
    if (action || proxy) sync(true)
  })

  /** 导航不依赖内核状态，代理开关则在提交前核对订阅、运行实例和原始值。 */
  async function activate(action: MainAction) {
    if (recording.value) return
    if (action === 'nodes') {
      sync(true)
      await router.push({ name: 'nodes' })
      return
    }
    if (pending.value || busy.value || (action === 'tun' && store.busy)) return
    const connected = traffic.on
    const instance = store.runtime?.instance
    const before = action === 'tun' ? panel.tun.value : panel.system.value
    const id = store.activeId
    pending.value = true
    try {
      await traffic.poll(true)
      if (
        busy.value ||
        connected !== traffic.on ||
        id !== store.activeId ||
        instance !== store.runtime?.instance ||
        recording.value
      ) {
        sync(true)
        return
      }
      let ok = true
      if (action === 'power') {
        if (!connected && !id) {
          sync(true)
          notify(t('请先导入订阅', 'Import a profile first.'))
          return
        }
        await traffic.toggle()
        ok = traffic.on !== connected && !traffic.failure && !traffic.live?.error
      } else if (action === 'system' && before != null && panel.system.value === before) {
        ok = (await store.config.set('systemProxy', !before)) && panel.system.value === !before
      } else if (action === 'tun') {
        if (!store.profile || store.busy || before == null || panel.tun.value !== before) {
          sync(true)
          notify(!store.profile
            ? t('请先选择订阅', 'Select a profile first.')
            : t('状态已变化，请重试', 'State changed. Try again.'))
          return
        }
        // 复用订阅的 TUN 服务确认和保存流程，离线时只修改该订阅的偏好。
        ok = (await store.setLocal('tun', !before)) && panel.tun.value === !before
      }
      if (!ok || traffic.failure || traffic.live?.error || traffic.live?.syncError) sync(true)
    } catch (error) {
      notify(error instanceof Error ? error.message : t('操作失败', 'Operation failed'))
      sync(true)
    } finally {
      pending.value = false
    }
  }

  const listeners: UnlistenFn[] = []
  let disposed = false
  onMounted(async () => {
    try {
      const stop = await listen<MainAction>(
        'desktop-action',
        ({ payload }) => void activate(payload),
        { target: 'main' },
      )
      if (disposed) return stop()
      listeners.push(stop)
      listening.value = true
      const stopPanel = await listen<PanelAction>('panel-action', ({ payload }) => {
        if (payload.kind === 'ready') catalog = undefined
        void panel.handle(payload)
      }, { target: 'main' })
      if (disposed) stopPanel()
      else listeners.push(stopPanel)
    } catch {
      integrationError.value = true
    }
  })
  onScopeDispose(() => {
    disposed = true
    listeners.forEach(stop => stop())
  })
}
