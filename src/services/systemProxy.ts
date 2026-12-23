import { ref } from 'vue'

/** 弹窗选择只作用于当前这次连接或开关，不写入本地偏好。 */
export type SystemProxyChoice = 'auto' | 'manual'
export const systemProxyPrompt = ref(false)
let finish: ((choice: SystemProxyChoice) => void) | undefined

/** 同时出现的冲突复用同一个弹窗，确认前不改系统代理。 */
export function askSystemProxy() {
  if (finish) return Promise.resolve<SystemProxyChoice>('manual')
  systemProxyPrompt.value = true
  return new Promise<SystemProxyChoice>((resolve) => {
    finish = resolve
  })
}

/** 关闭弹窗后把选择交回触发此次操作的请求。 */
export function settleSystemProxy(choice: SystemProxyChoice) {
  systemProxyPrompt.value = false
  finish?.(choice)
  finish = undefined
}
