import { computed, onScopeDispose, ref, watch, type Ref } from 'vue'
import { useRouter } from 'vue-router'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { bytes, useTraffic } from '@/features/traffic/store'
import { useDelay } from '@/features/nodes/useDelay'
import { splitFavorites } from '@/features/nodes/catalog'
import { fields } from '@/features/overrides/fields'
import { locale, t } from '@/lib/i18n'

/** 仅传显示和操作需要的字段，绝不发送订阅链接、原文或完整运行配置。 */
export type PanelAction =
  | { kind: 'ready' | 'hidden' | 'settings' }
  | { kind: 'power' | 'system' | 'tun' | 'test' | 'update'; token: number }
  | { kind: 'group' | 'choose' | 'mode'; token: number; value: string }

/** 主窗口共享现有的状态、操作和授权流程，面板只在显示期间订阅。 */
export function useTrayPanel(blocked: Ref<boolean>, pending: Ref<boolean>, reveal: () => void) {
  const store = useSubscriptionStore()
  const traffic = useTraffic()
  const controls = useDelay()
  const router = useRouter()
  const { notice, notify } = useNotice()
  const focused = ref<string>()
  const token = ref(0)
  const group = computed(() => controls.groups.find(g => g.name === focused.value)
    ?? controls.groups.find(g => g.type === 'select') ?? controls.groups[0])
  const selected = computed(() => group.value ? controls.chosen(group.value) : null)
  const system = computed(() => traffic.on ? traffic.live?.systemProxy : store.config.get('systemProxy'))
  const tun = computed(() => traffic.on ? store.runtime?.tun : store.read('tun') === true)
  const busy = computed(() => blocked.value || store.busy)
  watch([() => store.profile?.id, () => store.mode], () => { focused.value = undefined })
  // 速率与延迟更新不会作废用户点击，订阅、运行实例、组或开关变化则必须重新确认。
  watch(() => store.panelVisible ? [
    store.profile, store.runtime?.instance, traffic.on, store.mode, group.value?.name,
    selected.value, system.value, tun.value,
  ] : [], (next, before) => {
    if (next.length !== before.length || next.some((value, i) => value !== before[i])) token.value++
  }, { flush: 'sync' })
  onScopeDispose(() => { store.panelVisible = false })

  /** 仅传当前组，收藏置顶。嵌套组和内置策略没有独立延迟。 */
  const catalog = computed(() => {
    const current = group.value
    if (!current) return { groups: [], members: [] }
    const { pinned, rest } = splitFavorites(current.proxies, store.favorites)
    return {
      groups: controls.groups.map(g => ({
        name: g.name,
        label: controls.globalMode || !store.groups.length ? t('全部节点') : g.name,
      })),
      members: [...pinned, ...rest].map(name => {
        const node = store.nodeMap.get(name)
        // 仅发送本组实际节点的展示偏好，筛选在面板内完成，选择仍回传原名。
        return {
          name, protocol: node?.protocol, provider: node?.provider, favorite: store.favorites.has(name),
          annotation: store.nodeNote(name),
          disabled: current.type !== 'select' || controls.restricted(name),
          delay: node ? controls.delay(current.name, name) : undefined,
          timing: node ? controls.details(current.name, name) : undefined,
        }
      }),
    }
  })

  /** 仅公开已启用的本机代理入口。仅使用 TUN 时没有可复制地址。 */
  const addresses = computed(() => {
    const ports = traffic.live?.ports
    if (!ports || traffic.failure) return []
    return ['mixed-port', 'port', 'socks-port'].flatMap(key => {
      const port = ports[key]
      if (!Number.isInteger(port) || port <= 0 || port > 65535) return []
      const protocol = key === 'socks-port' ? 'socks5' : 'http'
      return [{ label: key === 'mixed-port' ? t('混合', 'Mixed') : protocol.toUpperCase(),
        address: protocol + '://127.0.0.1:' + port }]
    })
  })

  const snapshot = computed(() => {
    if (!store.panelVisible) return
    const stats = traffic.live?.stats
    const live = traffic.on && stats && !stats.failed && !traffic.failure ? stats : undefined
    const current = group.value
    const progress = controls.progress
    return {
      token: token.value, dark: store.config.get('dark'), language: locale.value,
      profile: store.profile?.name, connected: traffic.on, state: traffic.failure ? 'idle' : traffic.coreState,
      status: traffic.failure ? t('状态未知', 'Unknown') : traffic.coreLabel,
      up: live ? bytes(live.up) + '/s' : '—', down: live ? bytes(live.down) + '/s' : '—',
      system: system.value, tun: tun.value, warning: traffic.tunWarning, mode: store.mode,
      busy: busy.value || pending.value, notice: notice.value,
      remote: store.profile?.source === 'url', updating: !!store.updating,
      addresses: addresses.value, catalog: catalog.value, group: current?.name, selected: selected.value,
      testable: !!current && !!controls.targets.get(current.name)?.length && !controls.pending.size && !progress,
      progress: progress ? progress.done + ' / ' + progress.total : '',
    }
  })

  /** 命令只引用当前展示组，执行前重新读取实际状态并校验操作版本。 */
  async function handle(action: PanelAction) {
    if (action.kind === 'hidden') {
      store.panelVisible = false
      return
    }
    if (action.kind === 'ready') {
      store.panelVisible = true
      token.value++
      return
    }
    if (action.kind === 'settings') {
      reveal()
      await router.push('/overrides')
      return
    }
    if (!('token' in action) || !store.panelVisible || pending.value || busy.value) return
    if (action.token !== token.value) return notify(t('状态已变化，请重试', 'State changed. Try again.'))
    if (action.kind === 'group') {
      if (controls.groups.some(g => g.name === action.value)) focused.value = action.value
      return
    }
    pending.value = true
    try {
      await traffic.poll(true)
      if (busy.value || action.token !== token.value) {
        notify(t('状态已变化，请重试', 'State changed. Try again.'))
        return
      }
      const current = group.value
      if (action.kind === 'power') {
        if (traffic.on || store.profile) await traffic.toggle()
        else {
          reveal()
          await router.push('/subscriptions')
        }
      } else if (store.profile) {
        switch (action.kind) {
          case 'system':
            if (system.value != null) await store.config.set('systemProxy', !system.value)
            break
          case 'tun':
            if (tun.value != null) await store.setLocal('tun', !tun.value)
            break
          case 'mode':
            if (fields.mode.options.includes(action.value) && action.value !== store.mode)
              await store.setLocal('mode', action.value)
            break
          case 'choose':
            if (current) await controls.choose(current, action.value)
            break
          case 'update':
            if (store.profile.source === 'url') await store.refresh()
            break
          case 'test':
            if (current) void controls.measure(controls.targets.get(current.name) ?? [], current.name, true)
            break
        }
      }
      if (traffic.failure || traffic.live?.error || traffic.live?.syncError) reveal()
    } catch (error) {
      notify(error instanceof Error ? error.message : t('操作失败', 'Operation failed'))
    } finally {
      pending.value = false
    }
  }
  // 全局快捷键也按面板显示的实际开关状态判断切换方向。
  return { snapshot, handle, system, tun }
}

/** 由快照推导视图契约，速率变化时省略未改变的节点目录。 */
export type PanelSnapshot = NonNullable<ReturnType<typeof useTrayPanel>['snapshot']['value']>
