<script setup lang="ts">
import { computed, nextTick } from 'vue'
import { Star } from '@lucide/vue'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'

/** 卡片、右键菜单与质量分析使用同一份收藏状态，始终传入节点原名。 */
const props = defineProps<{ name: string; menu?: boolean }>()
const store = useSubscriptionStore()
const active = computed(() => store.favorites.has(props.name))
const label = computed(() => active.value
  ? t('取消收藏', 'Remove from favorites') : t('收藏节点', 'Add to favorites'))

/** 仅点击星标时记录当前组的卡片位置。列表仍按原排序更新，测速和搜索不触发位移。 */
async function toggle(event: MouseEvent) {
  const button = event.currentTarget as HTMLButtonElement
  const previous = active.value
  const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
  const positions = new Map<Element, DOMRect>()
  if (!reduced) {
    button.closest('.members')?.querySelectorAll('.node-card').forEach(card => {
      const rect = card.getBoundingClientRect()
      if (rect.bottom >= 0 && rect.top <= window.innerHeight) positions.set(card, rect)
    })
  }
  void store.toggleFavorite(props.name)
  await nextTick()
  if (reduced || active.value === previous) return
  button.querySelector('svg')?.animate([
    { transform: 'scale(.72)' }, { transform: 'scale(1.25) rotate(12deg)' }, { transform: 'none' },
  ], { duration: 280, easing: 'ease-out' })
  positions.forEach((before, card) => {
    if (!card.isConnected) return
    const after = card.getBoundingClientRect()
    const x = before.left - after.left, y = before.top - after.top
    if (x || y) card.animate([
      { translate: x + 'px ' + y + 'px' }, { translate: '0px 0px' },
    ], { duration: 300, easing: 'cubic-bezier(.2,.7,.25,1)' })
  })
}
</script>

<template>
  <button
    type="button"
    class="node-favorite"
    :aria-label="label + ' · ' + name"
    :role="menu ? 'menuitemcheckbox' : undefined"
    :aria-checked="menu ? active : undefined"
    :aria-pressed="menu ? undefined : active"
    :title="label"
    @click.stop="toggle"
  >
    <Star :size="16" :fill="active ? 'currentColor' : 'none'" />
    <template v-if="menu">{{ label }}</template>
  </button>
</template>

<style scoped>
.node-favorite {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  min-width: 28px;
  min-height: 32px;
  border-radius: 8px;
  color: var(--quiet);
}
.node-favorite:is([aria-pressed=true], [aria-checked=true], :hover) svg { color: #e6a013; }
.node-favorite:hover { background: var(--tint); }
</style>
