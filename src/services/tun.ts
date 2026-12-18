import { ref, computed } from 'vue'
import { t } from '@/lib/i18n'

/** 服务状态独立于系统代理、TUN 偏好及内核进程。 */
export interface ServiceInfo {
  supported: boolean
  installed: boolean
  running: boolean
  update: boolean
}
export type ServiceAction = 'serviceInstall' | 'serviceRestart' | 'serviceUninstall'
export const serviceInfo = ref<ServiceInfo>()
export const promptAction = ref<ServiceAction>()
export const serviceBusy = ref(false)
export const serviceFailure = ref('')
export const serviceLabel = computed(() => {
  const info = serviceInfo.value
  return !info?.installed
    ? t('安装服务')
    : info.update
      ? t('更新服务')
      : info.running
        ? t('重启服务')
        : t('启动服务')
})
let finish: ((confirmed: boolean) => void) | undefined

/** 用户确认之前不提交维护命令，也不暂存会改变当前转发的配置。 */
export function askForService(action: ServiceAction) {
  if (finish) return Promise.resolve(false)
  serviceFailure.value = ''
  promptAction.value = action
  return new Promise<boolean>((resolve) => {
    finish = resolve
  })
}

/** 对话框关闭时回到触发此次操作的控件。 */
export function settleService(ok: boolean) {
  if (serviceBusy.value) return
  promptAction.value = undefined
  finish?.(ok)
  finish = undefined
}
