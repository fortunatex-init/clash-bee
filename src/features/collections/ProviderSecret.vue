<script setup lang="ts">
import { ref } from 'vue'
import { Eye, EyeOff } from '@lucide/vue'
import { t } from '@/lib/i18n'

/** 敏感值只在用户操作当前字段时显示，销毁表单后不保留可见状态。 */
defineProps<{ label: string; id?: string; text: string; multiline?: boolean; placeholder?: string }>()
defineEmits<{ edit: [value: string] }>()
const visible = ref(false)
</script>
<template>
  <div class="secret ce-grow">
    <textarea
      v-if="multiline && visible"
      :id
      :aria-label="label"
      rows="5"
      spellcheck="false"
      class="ce-code"
      autocomplete="off"
      :value="text"
      @input="$emit('edit', ($event.target as HTMLTextAreaElement).value)"
    />
    <input
      v-else
      type="text"
      :class="{ 'masked-value': !visible }"
      :id
      :aria-label="label"
      :placeholder
      autocomplete="off"
      spellcheck="false"
      :value="text"
      :readonly="multiline"
      @input="$emit('edit', ($event.target as HTMLInputElement).value)"
    />
    <button
      type="button"
      class="ce-icon"
      :aria-label="(visible ? t('隐藏', 'Hide') : t('显示', 'Show')) + ' ' + label"
      :aria-pressed="visible"
      @click="visible = !visible"
    >
      <component :is="visible ? EyeOff : Eye" :size="15" />
    </button>
  </div>
</template>
<style scoped>
.secret {
  position: relative;
}
.secret :is(input, textarea) {
  padding-right: 36px;
}
/* 与应用设置一致，视觉遮挡不触发 WebView 账号密码管理器。 */
input.masked-value {
  -webkit-text-security: disc;
}
.secret button {
  position: absolute;
  top: 3px;
  right: 3px;
}
</style>
