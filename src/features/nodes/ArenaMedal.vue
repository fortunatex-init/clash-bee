<script setup lang="ts">
import { useId } from 'vue'

/** 奖牌只作装饰，名次由卡片标题提供。渐变 ID 独立，避免切换排序时互相串色。 */
defineProps<{ place: number }>()
const id = useId()
</script>

<template>
  <svg class="medal" viewBox="0 0 100 110" aria-hidden="true">
    <defs>
      <linearGradient :id="id + '-ribbon'" x2="1" y2=".6">
        <stop stop-color="var(--deep)" />
        <stop offset=".42" stop-color="var(--mid)" />
        <stop offset="1" stop-color="var(--rim)" />
      </linearGradient>
      <linearGradient :id="id + '-ring'" x2=".8" y2="1">
        <stop stop-color="var(--mid)" />
        <stop offset=".23" stop-color="var(--shine)" />
        <stop offset=".45" stop-color="var(--lit)" />
        <stop offset=".64" stop-color="var(--rim)" />
        <stop offset=".86" stop-color="var(--lit)" />
        <stop offset="1" stop-color="var(--mid)" />
      </linearGradient>
      <linearGradient :id="id + '-face'" x2=".6" y2="1">
        <stop stop-color="var(--mid)" />
        <stop offset=".38" stop-color="var(--pale)" />
        <stop offset="1" stop-color="var(--lit)" />
      </linearGradient>
    </defs>
    <path :fill="'url(#' + id + '-ribbon)'" d="M34 59 12 100 30 96 39 108 54 66Z M66 59 88 100 70 96 61 108 46 66Z" />
    <path d="M38 62 20 97M62 62 80 97" stroke="var(--pale)" stroke-width="2.6" opacity=".8" />
    <circle cx="50" cy="48" r="39" fill="var(--rim)" />
    <circle cx="50" cy="45" r="39" :fill="'url(#' + id + '-ring)'" stroke="var(--mid)" />
    <circle cx="50" cy="45" r="35.6" fill="none" stroke="var(--shine)" stroke-opacity=".88" stroke-dasharray="1 2.6" stroke-width="2" />
    <circle cx="50" cy="45" r="32" :fill="'url(#' + id + '-face)'" stroke="var(--rim)" stroke-width="1.5" />
    <circle cx="50" cy="46" r="31" fill="none" stroke="var(--shine)" stroke-width="1.2" />
    <g v-for="side in 2" :key="side" :transform="side === 2 ? 'translate(100 0) scale(-1 1)' : undefined">
      <path v-for="leaf in 6" :key="leaf" d="M25 55 Q17 51 18 42 Q26 48 25 55" fill="var(--rim)" opacity=".65"
        :transform="'rotate(' + (-81 + leaf * 14) + ' 50 45)'" />
    </g>
    <path fill="var(--rim)" d="M50 18l1.5 3.4 3.9.4-3 2.6.9 3.8-3.3-2-3.3 2 .9-3.8-3-2.6 3.9-.4z" />
    <text x="50" y="61" fill="var(--shine)">{{ place }}</text>
    <text x="50" y="59" :fill="'url(#' + id + '-ribbon)'" stroke="var(--rim)" stroke-width=".7">{{ place }}</text>
    <path fill="var(--shine)" d="M77 7 79 16 88 18 79 20 77 29 75 20 66 18 75 16Z" />
  </svg>
</template>

<style scoped>
text { font: 900 41px Arial, sans-serif; text-anchor: middle; }
.medal { filter: drop-shadow(0 6px 6px color-mix(in srgb, var(--deep) 18%, transparent)); }
.place-1 .medal { --pale: #ffef9d; --mid: #eea018; --rim: #b7670e; --lit: #ffdb56; --shine: #fffbea; --deep: #713407; }
.place-2 .medal { --pale: #f5faff; --mid: #a3b6d2; --rim: #617899; --lit: #d1dff2; --shine: #fff; --deep: #405879; }
.place-3 .medal { --pale: #ffe2c5; --mid: #d98750; --rim: #99401c; --lit: #ffb47b; --shine: #fff5e0; --deep: #733219; }
</style>
