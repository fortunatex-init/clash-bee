import { ref } from 'vue'
import { createSharedComposable, useTimeoutFn } from '@vueuse/core'

/** 页面切换时共享一条反馈，最后一个使用者离开时释放定时器。 */
export const useNotice = createSharedComposable(() => {
  const notice = ref('')
  const { start } = useTimeoutFn(
    () => {
      notice.value = ''
    },
    2300,
    { immediate: false },
  )

  /** 连续操作时用最新消息替换旧消息并重新计时。 */
  function notify(message: string) {
    notice.value = message
    start()
  }

  return { notice, notify }
})
