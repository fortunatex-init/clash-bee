<script setup lang="ts">
import { ref } from 'vue'
import { initial } from '@/lib/appLogo'
import { useAppIcon } from '@/composables/useAppIcon'

/** 列表行内只补充成功读取的图标。流向图和排行保留原来的首字占位。 */
const props = defineProps<{ appId?: string; name: string | null; compact?: boolean }>()
const src = useAppIcon(() => props.appId)
const broken = ref<string>()
</script>

<template>
  <img
    v-if="src && src !== broken"
    :src="src"
    :class="{ compact }"
    alt=""
    @error="broken = src"
  />
  <span v-else-if="!compact" aria-hidden="true">{{ initial(name) }}</span>
</template>

<style scoped>
img {
  width: 20px;
  height: 20px;
  object-fit: contain;
}
img.compact {
  display: inline-block;
  vertical-align: -2px;
  width: 13px;
  height: 13px;
  margin-right: 4px;
}
</style>
