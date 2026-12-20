<script setup lang="ts">
import { ref, watch } from 'vue'
import { Gauge, Layers } from '@lucide/vue'
import type { GroupDisplay } from './groupIcon'

const props = defineProps<{ display: GroupDisplay; size: number }>()
const failed = ref(false)
// 更换订阅或刷新图标地址后，重新尝试新地址。
watch(
  () => props.display.image,
  () => {
    failed.value = false
  },
)
</script>

<template>
  <span class="group-icon" aria-hidden="true" :style="{ fontSize: size + 'px' }">
    <img
      v-if="display.image && !failed"
      :key="display.image"
      :src="display.image"
      alt=""
      referrerpolicy="no-referrer"
      @error="failed = true"
    />
    <img v-else-if="display.flag" class="flag" :src="display.flag" alt="" />
    <span v-else-if="display.emoji" class="emoji">{{ display.emoji }}</span>
    <component v-else :is="display.type === 'select' ? Layers : Gauge" :size="size" />
  </span>
</template>

<style scoped>
.group-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  width: 1em;
  height: 1em;
  line-height: 1;
  color: var(--brand);
}
.group-icon img {
  width: 100%;
  height: 100%;
  object-fit: contain;
}
.group-icon .flag {
  border-radius: 50%;
}
.emoji {
  /* Windows 彩色字形的排版宽度可能超过字号，保留其固有宽度后再按中心线对齐。 */
  flex: none;
  font-size: 0.95em;
  line-height: 1;
  text-align: center;
  transform: translateY(-0.05em);
  font-family: 'Segoe UI Emoji', 'Apple Color Emoji', 'Noto Color Emoji', sans-serif;
}
</style>
