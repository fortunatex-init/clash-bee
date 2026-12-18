import { computed, onScopeDispose, ref, shallowRef, watch, type ComputedRef } from 'vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTraffic } from '@/features/traffic/store'
import { loadSettings, restoreSetting, saveSetting, type SettingsView } from '@/services/enhancements'
import { t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import type { SettingValue } from '@/types/subscription'
import type { Setting } from './settingsSchema'

/** 仅高级页读取可编辑的列表和映射，切换订阅、退出高级页或关闭页面时使旧响应失效。 */
export function useSettingForm(advanced: ComputedRef<boolean>) {
  const store = useSubscriptionStore()
  const traffic = useTraffic()
  const { notify } = useNotice()
  const view = shallowRef<SettingsView>()
  const pending = ref('')
  const error = ref('')
  const blocked = computed(() => !!pending.value || store.busy || traffic.pending)
  let generation = 0
  let disposed = false
  onScopeDispose(() => {
    disposed = true
    generation++
    view.value = undefined
  })

  /** 即便服务端在同一秒内连续更新，订阅对象替换也会触发重新读取。 */
  async function reload() {
    const token = ++generation
    view.value = undefined
    error.value = ''
    const id = store.activeId
    if (!advanced.value || !id || disposed) return
    try {
      const data = await loadSettings(id)
      if (token === generation) view.value = data
    } catch (e) {
      if (token === generation)
        error.value = e instanceof Error ? e.message : t('无法读取设置', 'Could not read settings.')
    }
  }
  watch([advanced, () => store.activeId, () => store.profile?.updatedAt], reload, { immediate: true })
  watch(
    () => store.profile,
    (next, old) => {
      if (next?.id === old?.id && next?.updatedAt === old?.updatedAt && !pending.value && advanced.value)
        void reload()
    },
  )

  /** 基础项继续由现有仓库负责，传递实际路径的高级项由修订版本保护。 */
  function source(field: Setting) {
    const legacy = field.legacy
    return {
      value: legacy ? store.read(legacy) : view.value?.effective[field.path],
      cloud: legacy ? store.profile?.settings[legacy] : view.value?.cloud[field.path],
      local: legacy ? store.isLocal(legacy) : !!view.value?.overridden.includes(field.path),
    }
  }

  /** 普通设置仅在用户选择全部恢复时按需取得版本，不把高级凭据添加到全局状态中。 */
  async function commit(field?: Setting, value?: unknown): Promise<boolean> {
    const id = store.activeId
    if (!id || blocked.value) return false
    pending.value = field?.path ?? '*'
    error.value = ''
    const token = generation
    try {
      if (field?.legacy) {
        if (value === undefined) {
          await store.follow(field.legacy)
          return !store.isLocal(field.legacy)
        }
        return await store.setLocal(field.legacy, value as SettingValue)
      }
      if (!field && !(await store.canFollow())) return false
      const current = view.value ?? (await loadSettings(id))
      if (token !== generation || id !== store.activeId) return false
      const next =
        field && value !== undefined
          ? await saveSetting(id, current.revision, field.path, value)
          : await restoreSetting(id, current.revision, field?.path)
      if (token === generation && advanced.value) view.value = next
      if (!field) notify(t('已恢复跟随订阅'))
      return true
    } catch (e) {
      if (token === generation) error.value = e instanceof Error ? e.message : t('无法保存本地选择')
      return false
    } finally {
      pending.value = ''
    }
  }

  /** 系统代理始终是全局偏好，与本订阅内可恢复的字段分开。 */
  async function setSystem(value: boolean) {
    if (blocked.value) return
    pending.value = 'systemProxy'
    try {
      await store.config.set('systemProxy', value)
    } finally {
      pending.value = ''
    }
  }
  return { view, blocked, pending, error, source, commit, reload, setSystem }
}
