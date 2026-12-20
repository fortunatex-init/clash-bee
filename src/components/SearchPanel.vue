<script setup lang="ts">
import { t } from '@/lib/i18n'
import { nextTick, ref } from 'vue'
import { ListFilter, Search, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'

defineProps<{ title: string; summary: string; label: string; placeholder: string; empty: boolean }>()
const query = defineModel<string>({ required: true })
const input = ref<HTMLInputElement>()

/** 清空后把焦点交还输入框，方便继续搜索。 */
async function clear() {
  query.value = ''
  await nextTick()
  input.value?.focus()
}
</script>

<template>
  <section class="panel browser">
    <div class="section-title">
      <h2>
        {{ title }} <small>{{ summary }}</small>
      </h2>
      <div class="list-tools">
        <div class="search" role="search" :aria-label="label">
          <Search :size="16" />
          <input
            ref="input"
            v-model="query"
            type="text"
            :aria-label="label"
            :placeholder="placeholder"
            @keydown.esc="clear"
          />
          <button v-if="query" :aria-label="t('清空搜索')" @click="clear"><X :size="15" /></button>
        </div>
        <slot name="actions" />
      </div>
    </div>
    <div v-if="empty" class="empty">
      <ListFilter /><span role="status">{{ t('没有匹配项') }}</span>
      <Button variant="outline" @click="clear">{{ t('清空搜索') }}</Button>
    </div>
    <slot v-else />
    <slot name="footer" />
  </section>
</template>
