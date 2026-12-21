import { t } from '@/lib/i18n'
import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import { createGlobalConfig } from '@/services/globalConfig'
import { useTraffic } from '@/features/traffic/store'
import { globalSelectionKey } from '@/features/nodes/regions'
import { useRuntimeNodes } from '@/features/nodes/useRuntimeNodes'
import { useNotice } from '@/composables/useNotice'
import {
  client,
  ensureTunService,
  type Snapshot,
  type ImportRequest,
  type SelectionChange,
} from '@/services/client'
import type { FieldId, SettingValue, Subscription, NodeSort, DelaySettings } from '@/types/subscription'

/** 订阅来自本机文件。转发开启时由 Rust 联动应用变更，测速过程与转发隔离。 */
export const useSubscriptionStore = defineStore('subscription', () => {
  const { notify } = useNotice()
  const traffic = useTraffic()
  const profiles = ref<Subscription[]>([])
  const activeId = ref<string | null>(null)
  const ready = ref(false)
  const failure = ref('')
  const busy = ref(false)
  const updating = ref<string>()
  const { config, loadSettings } = createGlobalConfig(activeId, activate)
  // 订阅更新返回的磁盘快照可能早于用户刚提交的本地修改。
  const pendingSelections = new Map<
    string,
    {
      saved: Subscription['selection']
      latest: NonNullable<Subscription['selection']>
    }
  >()
  // 列表仍有本地订阅时，备份也可以明确指定当前没有选中的订阅。
  const profile = computed(() => profiles.value.find((item) => item.id === activeId.value))
  const choices = computed<Record<string, string>>(() => profile.value?.selection?.choices ?? {})
  const sorts = computed<Record<string, NodeSort>>(() => profile.value?.selection?.sorts ?? {})
  // 仅本订阅显式覆盖的测速配置。策略组的 url 与用户设置分开处理。
  const delaySettings = computed<Partial<DelaySettings>>(() => profile.value?.selection?.delay ?? {})
  const local = computed(() => profile.value?.selection?.local ?? {})
  const hasOverrides = computed(
    () =>
      !!profile.value?.hasAdvanced ||
      Object.keys(local.value).length > 0 ||
      Object.keys(delaySettings.value).length > 0,
  )

  /** 手选、自动测速和故障转移组均以内核返回的 now 为准，不写回订阅或选择文件。 */
  const runtime = computed(() =>
    traffic.runtime?.id === profile.value?.id ? traffic.runtime : undefined,
  )
  const mode = computed(() => runtime.value?.mode ?? (profile.value ? read('mode') : null))
  const catalog = useRuntimeNodes(profile, runtime)

  /** 无组订阅的“全部节点”和全局模式指向同一 GLOBAL，真实同名策略组保持独立。 */
  function choiceKey(name: string) {
    return name === '全部节点' && !catalog.groups.value.length ? globalSelectionKey : name
  }

  /** 优先展示内核实际选择。离线时只读取当前策略组对应的选择键。 */
  function selected(name: string) {
    const savedKey = choiceKey(name)
    if (!runtime.value) return choices.value[savedKey] ?? null
    const key = savedKey === globalSelectionKey ? 'GLOBAL' : savedKey
    const real = runtime.value.groups[key] ?? catalog.runningNodes.value?.groups?.[key]
    return real?.now ?? null
  }

  /** 提交成功后立即读取运行配置，避免沿用上一个订阅或上一次手选的结果。 */
  async function sync() {
    if (traffic.on) await traffic.poll(true)
  }

  /** 从磁盘加载，先拿到快照再切换，失败时保留原本可用的页面。 */
  function apply(snapshot: Snapshot) {
    for (const item of snapshot.profiles) {
      const pending = pendingSelections.get(item.id)
      if (pending) item.selection = pending.latest
    }
    profiles.value = snapshot.profiles
    activeId.value = snapshot.settings.activeProfile
  }

  /** 变更后只更新目标订阅，避免旧的编辑窗口覆盖刚切换的当前订阅。 */
  async function acceptEnhancement(item: Subscription) {
    const index = profiles.value.findIndex((profile) => profile.id === item.id)
    if (index < 0) return
    const pending = pendingSelections.get(item.id)
    if (pending) item.selection = pending.latest
    profiles.value[index] = item
    if (activeId.value === item.id) await sync()
  }

  /** 首次启动按上次退出状态恢复当前订阅，等待授权和连接完成再放行自动更新。 */
  async function load() {
    failure.value = ''
    ready.value = false
    try {
      const snapshot = await client<Snapshot>({ action: 'load' })
      loadSettings(snapshot.settings)
      apply(snapshot)
      if (snapshot.restoreConnection && profile.value) await traffic.setConnection(true)
      return snapshot.checkUpdates === true
    } catch (e) {
      failure.value = e instanceof Error ? e.message : t('读取应用数据失败')
    } finally {
      ready.value = true
    }
  }

  /** 链接只用于此次提交，不进入 Pinia 持久状态。失败时由表单显示错误。 */
  async function importSubscription(request: ImportRequest) {
    busy.value = true
    try {
      apply(await client<Snapshot>(request))
      await sync()
      notify(t('订阅已导入并启用'))
    } finally {
      busy.value = false
    }
  }

  /** 只更新索引中的地址，不将链接放入快照，也不切换订阅或重载内核。 */
  async function updateAddress(id: string, original: string, address: string) {
    if (busy.value) throw new Error(t('正在处理订阅，请稍后再试'))
    busy.value = true
    try {
      await client({ action: 'updateAddress', id, original, address })
      notify(t('订阅地址已保存'))
    } finally {
      busy.value = false
    }
  }

  /** 保留用户的显式选择，后续下载只更新服务端的推荐值。 */
  async function setSchedule(id: string, minutes: number | null) {
    await client({ action: 'schedule', id, minutes })
    const target = profiles.value.find((item) => item.id === id)
    if (target) target.customMinutes = minutes
    notify(t('自动更新设置已保存'))
  }

  /** 切换时不复制其他订阅的增强项。 */
  async function activate(id: string) {
    if (busy.value) return false
    busy.value = true
    try {
      await client({ action: 'activate', id })
      activeId.value = id
      await sync()
      notify(t('已切换订阅'))
      return true
    } catch (e) {
      notify(e instanceof Error ? e.message : t('切换订阅失败'))
      return false
    } finally {
      busy.value = false
    }
  }

  /** 获取并校验新快照，下载失败时保留原内容并显示失败提示。 */
  async function refresh(id = profile.value?.id) {
    if (!id || busy.value) return
    updating.value = id
    busy.value = true
    try {
      apply(await client<Snapshot>({ action: 'refresh', id }))
      await sync()
      notify(t('订阅已更新'))
      return true
    } catch (e) {
      notify(e instanceof Error ? e.message : t('订阅更新失败'))
      return false
    } finally {
      updating.value = undefined
      busy.value = false
    }
  }

  /** 编辑器按需读取原文，不把节点密钥放进 Pinia 的常驻状态。 */
  function readYaml(id: string) {
    return client<string>({ action: 'readYaml', id })
  }

  /** 删除和编辑都使用原生层确认后的最新快照，失败时保留当前界面和编辑内容。 */
  async function changeProfile(
    action:
      | { action: 'delete'; id: string }
      | { action: 'saveYaml'; id: string; original: string; content: string },
  ) {
    if (busy.value) throw new Error(t('正在处理订阅，请稍后再试'))
    busy.value = true
    try {
      apply(await client<Snapshot>(action))
      await sync()
      notify(action.action === 'delete' ? t('订阅已删除') : t('本地 YAML 已保存'))
    } finally {
      busy.value = false
    }
  }

  /** 读取界面值，未提供的字段明确为 null，不猜测内核默认值。 */
  function read(id: FieldId) {
    return isLocal(id) ? (local.value[id] ?? null) : (profile.value?.settings[id] ?? null)
  }

  /** 判断字段存在性，保留用户显式选择的 false 和 0。 */
  function isLocal(id: FieldId) {
    return id in local.value
  }

  /** 局部预览立即反馈。只传单次变动，提交完成后使用磁盘确认的完整结果。 */
  async function saveSelection(change: SelectionChange) {
    const target = profile.value
    if (!target) return false
    const selection = {
      choices: { ...choices.value },
      local: { ...local.value },
      sorts: { ...sorts.value },
      delay: { ...delaySettings.value },
    }
    switch (change.kind) {
      case 'field':
        selection.local[change.key] = change.value
        break
      case 'follow':
        if (change.key) delete selection.local[change.key]
        else selection.local = {}
        break
      case 'node':
        selection.choices[change.group] = change.name
        break
      case 'delay':
        if (change.value === undefined) delete selection.delay[change.key]
        else Object.assign(selection.delay, { [change.key]: change.value })
        break
      case 'sort':
        if (change.order === 'source') delete selection.sorts[change.group]
        else selection.sorts[change.group] = change.order
        break
    }
    const pending = pendingSelections.get(target.id) ?? { saved: target.selection, latest: selection }
    pending.latest = selection
    pendingSelections.set(target.id, pending)
    target.selection = selection
    try {
      pending.saved = await client<NonNullable<Subscription['selection']>>({
        action: 'selection',
        id: target.id,
        change,
      })
      if (pending.latest === selection) {
        const current = profiles.value.find((item) => item.id === target.id)
        if (current) current.selection = pending.saved
        pendingSelections.delete(target.id)
        if (change.kind !== 'sort' && change.kind !== 'delay') await sync()
      }
      return true
    } catch (e) {
      const current = profiles.value.find((item) => item.id === target.id)
      if (current && pending.latest === selection) current.selection = pending.saved
      if (pending.latest === selection) await sync()
      notify(e instanceof Error ? e.message : t('无法保存本地选择'))
      return false
    } finally {
      if (pendingSelections.get(target.id) === pending && pending.latest === selection)
        pendingSelections.delete(target.id)
    }
  }

  /** 排序只影响本组的展示。切回订阅顺序时删除对应偏好。 */
  function setSort(group: string, order: NodeSort) {
    return saveSelection({ kind: 'sort', group, order })
  }

  /** 未传值时仅删除该项偏好，保留其余测速参数和已有选择。 */
  function setDelay(key: keyof DelaySettings, value?: string | number): Promise<boolean> {
    return saveSelection({ kind: 'delay', key, value })
  }

  /** 记录用户主动选中的节点，不保存其他组的自动决策。 */
  function chooseNode(group: string, name: string) {
    return saveSelection({ kind: 'node', group: choiceKey(group), name })
  }

  /** 确认完成后仍要核对订阅，防止一次等待把设置写到另一个订阅。 */
  async function checkService() {
    const id = profile.value?.id
    try {
      return (await ensureTunService()) && id === profile.value?.id
    } catch (e) {
      notify(e instanceof Error ? e.message : t('无法访问 Clash Bee 系统服务'))
      return false
    }
  }

  /** 未连接时也要在首次主动开启前确认。取消操作不会写入本地覆盖。 */
  async function setLocal(key: FieldId, value: SettingValue) {
    if (key === 'tun' && value === true && !(await checkService())) return false
    return saveSelection({ kind: 'field', key, value })
  }

  /** 单项恢复与全部恢复都可能重新启用订阅中的 TUN。取消安装时保留全部原设置。 */
  async function canFollow(key?: FieldId) {
    if ((!key || key === 'tun') && local.value.tun === false && profile.value?.settings.tun === true)
      return checkService()
    return true
  }

  /** 恢复跟随订阅时删除本地项，不把云端的值复制到本地。 */
  async function follow(key?: FieldId) {
    if (!(await canFollow(key))) return
    if ((await saveSelection({ kind: 'follow', key })) && !key) notify(t('已恢复跟随订阅'))
  }

  return {
    profiles,
    // 保留订阅相关页面的只读标识，用户主动切换统一走 config.set。
    activeId: computed(() => config.get('activeProfile')),
    profile,
    choices,
    runtime,
    ...catalog,
    delaySettings,
    setDelay,
    mode,
    selected,
    sorts,
    setSort,
    hasOverrides,
    ready,
    failure,
    busy,
    updating,
    config,
    acceptEnhancement,
    load,
    setSchedule,
    read,
    isLocal,
    setLocal,
    canFollow,
    follow,
    importSubscription,
    updateAddress,
    readYaml,
    changeProfile,
    chooseNode,
    refresh,
  }
})
