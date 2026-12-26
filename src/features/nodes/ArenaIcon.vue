<script setup lang="ts">
import { Globe2 } from '@lucide/vue'

/** 只使用本地标识，不为自定义服务发起图标请求。 */
defineProps<{ site: string }>()
</script>

<template>
  <svg v-if="['github','chatgpt','youtube','google','telegram','netflix','spotify'].includes(site)" aria-hidden="true" width="17" height="17" viewBox="0 0 24 24">
    <g v-if="site === 'github'"><path fill="currentColor" d="M12 1C6 1 1 6 1 12c0 5 3.2 9.2 7.6 10.6.6.1.8-.2.8-.5v-2.2c-3.1.7-3.8-1.3-3.8-1.3-.5-1.3-1.3-1.7-1.3-1.7-1-.7.1-.7.1-.7 1.1.1 1.7 1.2 1.7 1.2 1 1.7 2.5 1.2 3.2.9.1-.7.4-1.2.7-1.5-2.5-.3-5.1-1.2-5.1-5.5 0-1.2.4-2.2 1.2-3-.1-.3-.5-1.4.1-3 0 0 .9-.3 3.1 1.2a10.7 10.7 0 0 1 5.6 0c2.2-1.5 3.1-1.2 3.1-1.2.6 1.6.2 2.7.1 3 .8.8 1.2 1.8 1.2 3 0 4.3-2.6 5.2-5.1 5.5.4.4.8 1.1.8 2.2v3c0 .4.2.7.8.5A11 11 0 0 0 12 1Z"/></g>
    <g v-else-if="site === 'chatgpt'"><rect x=".3" y=".3" width="23.4" height="23.4" rx="6" fill="#10a37f"/><g stroke="white" fill="none" stroke-width="1.25" stroke-linejoin="round"><path v-for="i in 6" :key="i" :transform="'rotate('+60*i+' 12 12)'" d="M9 13.75V6.8a4.25 4.25 0 0 1 8.18-1.2M9 9.75l5.5-3.18"/></g></g>
    <g v-else-if="site === 'youtube'"><rect y="4" width="24" height="16" rx="5" fill="#f3232b"/><path d="M10 8v8l7-4Z" fill="white"/></g>
    <g v-else-if="site === 'google'"><path fill="#4285f4" d="M22.6 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.94a5.08 5.08 0 0 1-2.2 3.33v2.76h3.56c2.1-1.93 3.3-4.77 3.3-8.1Z"/><path fill="#34a853" d="M12 23c2.97 0 5.46-.98 7.3-2.65l-3.56-2.76c-.98.66-2.23 1.05-3.74 1.05-2.87 0-5.3-1.94-6.18-4.55H2.14v2.85A11 11 0 0 0 12 23Z"/><path fill="#fbbc04" d="M5.82 14.09a6.64 6.64 0 0 1 0-4.18V7.06H2.14a11 11 0 0 0 0 9.88Z"/><path fill="#ea4335" d="M12 5.36c1.62 0 3.07.56 4.21 1.65l3.15-3.16A10.58 10.58 0 0 0 12 1a11 11 0 0 0-9.86 6.06l3.68 2.85C6.7 7.3 9.13 5.36 12 5.36Z"/></g>
    <g v-else-if="site === 'telegram'"><circle cx="12" cy="12" r="11.5" fill="#249fda"/><path fill="white" d="m5 11 13-5q1-.4.8 1l-2.1 11q-.25 1-1.4.35l-4.6-3.48q-.8-.61.3-1.5l4.7-4.47q.4-.5-.2-.28l-6.9 4.4q-.5.3-1.4.03L5 12.2q-1.4-.43 0-1.2Z"/></g>
    <g v-else-if="site === 'netflix'"><path fill="#e50914" d="M6 2h4l4 10V2h4v20h-4L10 12v10H6Z"/></g>
    <g v-else-if="site === 'spotify'"><circle cx="12" cy="12" r="11" fill="#1db954"/><path d="M5 9q7-3 14 1M6 12q6-2 12 1M7 15q5-1.5 10 1" stroke="#10322c" stroke-width="1.7" fill="none" stroke-linecap="round"/></g>
  </svg>
  <Globe2 v-else :size="16" />
</template>
