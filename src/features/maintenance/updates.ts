import { computed, ref } from 'vue'
import { t } from '@/lib/i18n'
import { client, installUpdate } from '@/services/client'

/** 后端校验过的版本信息。界面仅显示版本信息，不接收安装地址。 */
export interface Release {
  tag: string
  available: boolean
  prerelease: boolean
  asset: string | null
}

export const updatePrompt = ref<Release>()
/** 仅保存打开方式，密码、文件和备份预览留在弹窗内，关闭即释放。 */
export const maintenance = ref<{ task: 'update' | 'backup' | 'restore'; release?: Release }>()

/** 只有点击启动提醒中的更新按钮才带入已确认版本并直接开始下载。 */
export function openMaintenance(task: 'update' | 'backup' | 'restore', release?: Release) {
  if (maintenance.value) return
  if (task === 'update') resetPrompt()
  maintenance.value = { task, release }
}
/** 仅下载和验签均已完成的便携版显示手动覆盖说明。 */
export const portableSaved = ref(false)

/** 启动提醒和设置页根据原生端已匹配的更新文件决定操作文字。 */
export function isPortable(release: Release) {
  return release.asset?.endsWith('-portable.zip') === true
}

export function updateAction(release: Release) {
  return isPortable(release) ? t('下载 ZIP', 'Download ZIP') : t('立即更新', 'Update now')
}

/** 更新包由后端按平台选择，Windows 安装包需要用户在向导中确认。 */
export function usesInstaller(release: Release) {
  return release.asset?.endsWith('.exe') === true
}
let generation = 0

/** 手动检查或修改更新偏好时丢弃还在返回途中的启动检查结果。 */
export function resetPrompt() {
  if (updating.value) return
  generation++
  updatePrompt.value = undefined
  portableSaved.value = false
  updateError.value = ''
}

/** 启动检查不抢占焦点，网络异常只在用户手动检查时显示。 */
export async function checkOnStartup() {
  const request = ++generation
  try {
    const result = await client<Release>({ action: 'checkUpdate' })
    if (generation === request && maintenance.value?.task !== 'update' && result.available && result.asset) updatePrompt.value = result
  } catch {
    // 离线启动或 GitHub 限流不影响本地代理。
  }
}

/** 启动提醒和设置共用一次升级。切换页面不会丢失进度或中断下载。 */
export const updating = ref(false)
export const updateError = ref('')
export const progress = ref(0)
export const progressText = computed(() => {
  if (progress.value > 100) {
    if (updatePrompt.value && isPortable(updatePrompt.value)) return t('正在保存 ZIP…', 'Saving ZIP…')
    return updatePrompt.value && usesInstaller(updatePrompt.value)
      ? t('正在打开安装向导…', 'Opening setup…')
      : t('正在安装，即将重启…', 'Installing and restarting…')
  }
  if (progress.value === 100) return t('正在验证签名…', 'Verifying signature…')
  if (!progress.value) return t('正在准备下载…', 'Preparing download…')
  return t('正在下载', 'Downloading') + ' ' + progress.value + '%'
})

/** 点击前不下载。安装失败保留消息，让用户重试或重新检查版本。 */
export async function beginUpdate(item: Release) {
  if (updating.value || !item.available || !item.asset) return
  generation++
  updatePrompt.value = item
  portableSaved.value = false
  updateError.value = ''
  updating.value = true
  progress.value = 0
  try {
    const result = await installUpdate(item.tag, (value) => { progress.value = value })
    if (result !== 'installing') {
      updating.value = false
      portableSaved.value = result === 'saved'
    }
  } catch (e) {
    updateError.value = e instanceof Error ? e.message : t('本机操作失败')
    updating.value = false
  }
}
