import { client } from '@/services/client'

/** 仅传业务操作名和参数，控制器地址及认证信息始终留在原生进程。 */
export function coreApi<T = unknown>(op: string, args: Record<string, unknown> = {}): Promise<T> {
  return client<T>({ action: 'coreApi', call: { op, args } })
}
