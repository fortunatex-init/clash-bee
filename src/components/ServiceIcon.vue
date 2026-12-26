<script setup lang="ts">
import { Globe2 } from '@lucide/vue'
import { useServiceIcon } from '@/composables/useServiceIcon'
import type { ServiceSite } from '@/types/globalConfig'

/** 首页服务卡片、竞技场选择框和表头共用等宽图标，加载前后不挤动文字。 */
const props = defineProps<{ site?: ServiceSite; instance?: string; size?: number }>()
const src = useServiceIcon(props)
</script>

<template>
  <span class="service-icon" aria-hidden="true">
    <img v-if="src" :src="src" alt="" :width="size ?? 17" :height="size ?? 17" @error="src = undefined" />
    <Globe2 v-else :size="size ?? 17" />
  </span>
</template>

<style scoped>
.service-icon { display: inline-grid; place-items: center; flex: none; color: var(--quiet); }
/* 深色主题为透明底的深色标志提供浅色衬底，保留网站原始配色。 */
.dark .service-icon img { background: #f5f8ff; border-radius: 22%; }
</style>
