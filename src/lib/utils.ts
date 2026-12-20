import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'

/** 合并 shadcn-vue 组件的基础样式与调用方的样式。 */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}
