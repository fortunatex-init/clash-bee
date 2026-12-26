import { createApp } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { installContextMenuGuard } from '@/lib/contextMenu'
import '@/styles/main.css'
import '@/styles/pages.css'

// 桌面窗口与本机开发预览共用同一个入口，订阅和设置由 Rust 读取。
installContextMenuGuard()
// 面板不挂载主应用，避免重复执行启动恢复、轮询和订阅更新。
const label = isTauri() ? getCurrentWindow().label : 'main'
if (label === 'probe') {
  void import('./features/probe/ProxyProbe.vue').then(({ default: probe }) => createApp(probe).mount('#app'))
} else if (label === 'panel') {
  void import('./features/desktop/TrayPanel.vue').then(({ default: panel }) => createApp(panel).mount('#app'))
} else {
  void import('./app/start').then(({ start }) => start())
}
