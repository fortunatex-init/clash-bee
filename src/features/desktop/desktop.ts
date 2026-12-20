import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTrayTooltip } from './tray'
import { useTraffic } from '@/features/traffic/store'
import { promptAction } from '@/services/tun'
import { locale, t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import type { DesktopAction as Action } from '@/types/globalConfig'

/** 仅桌面端可以注册系统快捷键。浏览器调试不转发任何桌面操作。 */
export const desktop = isTauri()
export const recording = ref<Action>()
export const integrationError = ref(false)

/** 托盘仅同步展示信息，全局快捷键沿用已有的状态核对、授权和回滚流程。 */
export function useDesktop() {
  if (!desktop) return
  const store = useSubscriptionStore()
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
      store.busy ||
      traffic.pending,
  )
  const system = computed(() => (traffic.on ? traffic.live?.systemProxy : store.config.get('systemProxy')))
  const status = computed(() => ({
    english: locale.value === 'en',
    connected: traffic.on,
    tooltip: tooltip.value,
    recording: !!recording.value,
  }))

  /** 授权对话框和失败反馈必须可见，普通成功操作保持窗口原有状态。 */
  function sync(reveal = false) {
    void invoke('desktop_status', { status: { ...status.value, reveal } }).catch(() => {
      integrationError.value = true
    })
  }
  watch(status, () => sync(), { immediate: true })
  watch(promptAction, (action) => {
    if (action) sync(true)
  })

  /** 全局快捷键只处理代理开关，提交前核对订阅与内核实例。 */
  async function activate(action: Exclude<Action, 'window'>) {
    if (pending.value || recording.value || busy.value) return
    if (action !== 'power' && action !== 'system') return
    const connected = traffic.on
    const instance = store.runtime?.instance
    const before = system.value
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
      } else if (action === 'system' && before != null && system.value === before) {
        ok = (await store.config.set('systemProxy', !before)) && system.value === !before
      }
      if (!ok || traffic.failure || traffic.live?.error) sync(true)
    } catch (error) {
      notify(error instanceof Error ? error.message : t('操作失败', 'Operation failed'))
      sync(true)
    } finally {
      pending.value = false
    }
  }

  let unlisten: UnlistenFn | undefined
  let disposed = false
  onMounted(async () => {
    try {
      const stop = await listen<Exclude<Action, 'window'>>(
        'desktop-action',
        ({ payload }) => void activate(payload),
        { target: 'main' },
      )
      if (disposed) stop()
      else {
        unlisten = stop
        listening.value = true
      }
    } catch {
      integrationError.value = true
    }
  })
  onScopeDispose(() => {
    disposed = true
    unlisten?.()
  })
}
