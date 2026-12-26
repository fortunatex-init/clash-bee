import { invoke, isTauri } from '@tauri-apps/api/core'
import { t } from '@/lib/i18n'

/** 后端只接受已知应用标识，不从辅助窗口接收可执行程序路径。 */
type ProbeAction =
  | { kind: 'read'; selected?: string; capture?: { instance: string; from: number; until?: number; after: number } }
  | { kind: 'begin'; instance: string; selected: string }
  | { kind: 'finish'; instance: string; from: number }
  | { kind: 'pick' | 'windows' }
  | { kind: 'resize'; mini: boolean }
  | { kind: 'route'; id: string; instance: string }
  | { kind: 'icons'; ids: string[]; known?: number }

/** 首页和托盘共享入口，浏览器开发桥没有跨窗口能力。 */
export async function openProbe() {
  if (!isTauri()) throw new Error(t('请通过 Clash Bee 桌面端打开'))
  await invoke('open_probe')
}

/** 探针专用命令不通过通用配置队列。 */
export function probeAction<T>(action: ProbeAction) {
  return invoke<T>('probe_action', { action })
}
