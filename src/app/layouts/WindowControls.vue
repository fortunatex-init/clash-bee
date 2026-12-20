<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useDebounceFn, useEventListener } from '@vueuse/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Copy, Minus, Square, X } from '@lucide/vue'
import { useNotice } from '@/composables/useNotice'
import { t } from '@/lib/i18n'

const appWindow = getCurrentWindow()
const { notify } = useNotice()
const maximized = ref(false)
const maximizeLabel = computed(() =>
  maximized.value ? t('还原窗口', 'Restore') : t('最大化', 'Maximize'),
)

/** 双击、快捷键和系统贴靠都能改变窗口状态，以系统回读结果决定还原图标。 */
async function syncMaximized() {
  try {
    maximized.value = await appWindow.isMaximized()
  } catch {
    notify(t('无法读取窗口状态', 'Unable to read window state'))
  }
}

// 连续拖动边缘时只在尺寸稳定后查询一次，避免每帧跨进程调用。
const syncAfterResize = useDebounceFn(syncMaximized, 80)
onMounted(syncMaximized)
useEventListener(window, 'resize', syncAfterResize)
onUnmounted(() => syncAfterResize.cancel())

/** close 沿用原生关闭请求，交由现有托盘设置决定隐藏还是退出。 */
async function run(action: 'minimize' | 'toggleMaximize' | 'close') {
  try {
    await appWindow[action]()
  } catch {
    notify(t('窗口操作失败', 'Window action failed'))
  }
}
</script>

<template>
  <div class="window-controls">
    <button
      :title="t('最小化', 'Minimize')"
      :aria-label="t('最小化', 'Minimize')"
      @click="run('minimize')"
    >
      <Minus :size="16" aria-hidden="true" />
    </button>
    <button :title="maximizeLabel" :aria-label="maximizeLabel" @click="run('toggleMaximize')">
      <component :is="maximized ? Copy : Square" :size="14" aria-hidden="true" />
    </button>
    <button
      class="close"
      :title="t('关闭窗口', 'Close window')"
      :aria-label="t('关闭窗口', 'Close window')"
      @click="run('close')"
    >
      <X :size="17" aria-hidden="true" />
    </button>
  </div>
</template>

<style scoped>
.window-controls {
  display: flex;
  color: var(--body);
}
button {
  display: grid;
  place-items: center;
  width: clamp(32px, 3.6vw, 44px);
  height: 36px;
  border-radius: 10px;
}
button:hover {
  background: var(--line);
  color: var(--ink);
}
.close:hover {
  background: #d32b3e;
  color: white;
}
button:active {
  transform: scale(0.94);
}
</style>
