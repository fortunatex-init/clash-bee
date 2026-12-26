import { computed, onScopeDispose, watch } from 'vue'
import type { useTraffic } from '@/features/traffic/store'
import type { useSubscriptionStore } from './store'

/** 按订阅独立计算下一次更新时间，挂起或关机期间错过的周期只补一次。 */
export function useAutoUpdate(
  store: ReturnType<typeof useSubscriptionStore>,
  traffic: ReturnType<typeof useTraffic>,
) {
  // 端口状态和连接操作都已确认后才补更新，普通订阅不受影响。
  const beeReady = computed(
    () => !traffic.pending && !traffic.failure && traffic.live?.subscriptionProxyReady === true,
  )
  const attempted = new Map<string, number>()
  let timer: number | undefined

  /** 只为最近的到期订阅设置定时器。失败后从本次尝试起算，避免短时间反复请求。 */
  function schedule() {
    window.clearTimeout(timer)
    if (!store.ready || store.busy) return
    const queue = store.profiles
      .flatMap((profile) => {
        const minutes = profile.customMinutes ?? profile.serverMinutes
        if (profile.source !== 'url' || !minutes) return []
        if (profile.route === 'bee' && !beeReady.value) return []
        const start = Math.max(profile.updatedAt * 1000, attempted.get(profile.id) ?? 0)
        return [{ id: profile.id, route: profile.route, due: start + minutes * 60_000 }]
      })
      .sort((a, b) => a.due - b.due)
    if (!queue.length) return
    const { id, route, due } = queue[0]
    const wait = Math.max(0, due - Date.now())
    timer = window.setTimeout(
      () => {
        if (Date.now() < due || store.busy || (route === 'bee' && !beeReady.value)) {
          schedule()
          return
        }
        attempted.set(id, Date.now())
        void store.refresh(id)
      },
      Math.min(wait, 2_147_483_647),
    )
  }

  watch(
    () => [
      store.ready,
      store.busy,
      beeReady.value,
      store.profiles.map((p) => [p.id, p.updatedAt, p.serverMinutes, p.customMinutes, p.route]),
    ],
    schedule,
    { immediate: true, deep: true },
  )
  window.addEventListener('focus', schedule)
  onScopeDispose(() => {
    window.clearTimeout(timer)
    window.removeEventListener('focus', schedule)
  })
}
