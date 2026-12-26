import { coreApi } from '@/features/core/tools/api'
import { useTraffic } from '@/features/traffic/store'
import { t } from '@/lib/i18n'

/** 节点页可直接打开组或代理详情。未指定名称时显示本次运行的完整列表。 */
export interface RuntimeTarget {
  mode: 'groups' | 'proxies'
  name?: string
}

/** 订阅与控制器分别使用 url-test 和 URLTest 表示自动测速组。 */
export function canPin(type?: string) {
  return ['url-test', 'urltest', 'fallback'].includes(type?.toLowerCase() ?? '')
}

/** 只更改指定运行实例，回读固定项或实际出口，不触发订阅选择的保存流程。 */
export async function changeRuntimeProxy(
  instance: string, name: string, automatic: boolean, choice?: string,
) {
  const traffic = useTraffic()
  if (choice === undefined) await coreApi('unfixProxy', { instance, name })
  else await coreApi('selectProxy', { instance, name, choice })
  await traffic.poll(true)
  const group = traffic.runtime?.instance === instance ? traffic.runtime.groups[name] : undefined
  const actual = automatic ? group?.fixed : group?.now
  if (!group || actual !== choice) {
    throw new Error(t('内核尚未确认该选择，请查看当前选中项。', 'The core has not confirmed this choice. Check the current selection.'))
  }
  if (choice === undefined) return t('已取消固定', 'Selection unpinned.')
  return automatic ? t('已固定节点', 'Proxy pinned.') : t('已临时切换节点', 'Proxy switched for this session.')
}
