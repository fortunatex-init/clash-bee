import { createApp } from 'vue'
import { createPinia } from 'pinia'
import StartupGate from './StartupGate.vue'
import { router } from './router'

/** 仅主窗口创建业务仓库和路由，浏览器开发预览也使用此入口。 */
export function start() {
  createApp(StartupGate).use(createPinia()).use(router).mount('#app')
}
