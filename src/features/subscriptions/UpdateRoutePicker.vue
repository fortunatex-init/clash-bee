<script setup lang="ts">
import { computed } from 'vue'
import { ArrowUpRight, Waypoints } from '@lucide/vue'
import { t } from '@/lib/i18n'
import type { UpdateRoute } from '@/types/subscription'

/** 链接、二维码和现有订阅设置共用同一组更新方式。 */
const route = defineModel<UpdateRoute>({ required: true })
defineProps<{ disabled: boolean }>()
const choices = [
  { id: 'direct', label: '直连', icon: ArrowUpRight, hint: '不使用系统代理，直接请求订阅地址。' },
  { id: 'bee', label: 'Bee 代理', icon: Waypoints, hint: '通过 Bee 的本机 HTTP 或混合端口下载，按当前规则或模式分流。端口不可用时不会改用直连。' },
] as const
const selected = computed(() => choices.find((item) => item.id === route.value))
</script>

<template>
  <fieldset class="update-route" :disabled="disabled">
    <legend>{{ t('更新方式') }}</legend>
    <div class="segments" :class="{ via: route === 'bee' }">
      <button
        v-for="item in choices"
        :key="item.id"
        type="button"
        :aria-pressed="route === item.id"
        @click="route = item.id"
      >
        <component :is="item.icon" :size="15" />{{ t(item.label) }}
      </button>
    </div>
    <p v-if="selected" aria-live="polite">
      <Transition name="route-hint"><span :key="route">{{ t(selected.hint) }}</span></Transition>
    </p>
  </fieldset>
</template>

<style scoped>
.update-route {
  min-width: 0;
  margin-top: 17px;
  container-type: inline-size;
}
legend {
  margin-bottom: 7px;
  font-weight: 550;
}
.route-hint-leave-active { display: none; }
/* 沿用分段按钮的 4px 内边距、2px 间距和阴影，底片不参与布局。 */
@media (prefers-reduced-motion: no-preference) {
  .segments { position: relative; }
  .segments::before {
    content: '';
    position: absolute;
    inset: 4px auto 4px 4px;
    width: calc(50% - 5px);
    border-radius: 8px;
    background: var(--card);
    box-shadow: 0 1px 5px #25357817, 0 1px 1px #28305408;
    transition: transform .18s ease-out;
  }
  .segments.via::before { transform: translateX(calc(100% + 2px)); }
  .segments button { position: relative; }
  .segments button[aria-pressed=true] { background: transparent; box-shadow: none; }
  .segments button[aria-pressed=true] svg { animation: route-icon .22s ease-out; }
  .route-hint-enter-active { animation: route-hint .2s ease-out; }
}
@keyframes route-icon { from { transform: rotate(-15deg); } }
@keyframes route-hint { from { opacity: 0; } }
.segments button {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
}
p {
  margin-top: 8px;
  font-size: 12px;
  color: var(--quiet);
}
@container (max-width: 330px) {
  .segments svg {
    display: none;
  }
}
</style>
