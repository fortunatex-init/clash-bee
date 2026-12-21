import { createApp } from 'vue'
import { createPinia } from 'pinia'
import { router } from '@/app/router'
import { installContextMenuGuard } from '@/lib/contextMenu'
import StartupGate from './app/StartupGate.vue'
import '@/styles/main.css'
import '@/styles/pages.css'

// 桌面窗口与本机开发预览共用同一个入口，订阅和设置由 Rust 读取。
installContextMenuGuard()
createApp(StartupGate).use(createPinia()).use(router).mount('#app')
