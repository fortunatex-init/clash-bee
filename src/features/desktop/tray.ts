import { computed } from 'vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { bytes, useTraffic } from '@/features/traffic/store'

/** 限制悬浮提示中订阅名称的长度，保留原始名称的首尾。 */
function label(value: string) {
  const clean = Array.from(value.replace(/[\x00-\x1f\x7f]/g, ' ').trim())
  return clean.length <= 42 ? clean.join('') : clean.slice(0, 29).join('') + '…' + clean.slice(-10).join('')
}

/** 仅订阅名称、连接状态和实时速率用于悬浮提示，右键菜单与这些数据无关。 */
export function useTrayTooltip() {
  const store = useSubscriptionStore()
  const traffic = useTraffic()
  return computed(() => {
    const profile = store.profile ? label(store.profile.name) : t('未选择订阅', 'No profile selected')
    const state = traffic.on ? t('已连接', 'Connected') : t('未连接', 'Disconnected')
    const stats = traffic.live?.stats
    const speed = traffic.on && stats && !stats.failed && !traffic.failure
      ? '\n↓ ' + bytes(stats.down) + '/s   ↑ ' + bytes(stats.up) + '/s'
      : ''
    return 'Clash Bee · ' + state + '\n' + profile + speed
  })
}
