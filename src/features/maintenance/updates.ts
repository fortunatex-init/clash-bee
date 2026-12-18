import { ref } from 'vue'
import { client } from '@/services/client'

/** 后端校验过的版本信息。只接受仓库、版本号和包名，不执行远程返回的 URL。 */
export interface Release {
  repository: string
  tag: string
  available: boolean
  prerelease: boolean
  asset: string | null
}

export const updatePrompt = ref<Release>()
let generation = 0

/** 手动检查或修改更新偏好时丢弃还在返回途中的启动检查结果。 */
export function resetPrompt() {
  generation++
  updatePrompt.value = undefined
}

/** 启动检查不抢占焦点，网络异常只在用户手动检查时显示。 */
export async function checkOnStartup() {
  const request = ++generation
  try {
    const result = await client<Release>({ action: 'checkUpdate' })
    if (generation === request && result.available) updatePrompt.value = result
  } catch {
    // 离线启动或 GitHub 限流不影响本地代理。
  }
}

/** 在系统浏览器打开已校验的发布页，由用户确认下载。 */
export function openReleasePage(item: Release) {
  return client({ action: 'openRelease', tag: item.tag })
}
