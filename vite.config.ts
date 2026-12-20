import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { localClient } from './dev-client.ts'
import tailwindcss from '@tailwindcss/vite'

// 前端可单独启动。路径别名与 tsconfig.json、shadcn-vue 保持一致。
export default defineConfig({
  plugins: [vue(), tailwindcss(), localClient()],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  server: { cors: false, watch: { ignored: ['**/src-tauri/**'] } },
})
