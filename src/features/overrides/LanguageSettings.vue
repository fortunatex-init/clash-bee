<script setup lang="ts">
import { ChevronDown } from '@lucide/vue'
import { computed } from 'vue'
import { t, type Language } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'

const store = useSubscriptionStore()
/** 仅保存用户选择的模式。自动模式继续跟随设备，不把解析后的语言写回。 */
const selected = computed<Language>({
  get: () => store.config.get('language'),
  set: (value) => {
    void store.config.set('language', value)
  },
})
</script>
<template>
  <div class="pref-row">
    <div>
      <label for="ui-language">{{ t('界面语言') }}</label>
      <small>{{ t('自动模式跟随系统语言', 'Auto uses the system language') }}</small>
    </div>
    <div class="pref-picker">
      <select
        id="ui-language"
        v-model="selected"
        :title="selected === 'auto' ? t('自动跟随设备语言') : undefined"
      >
        <option value="auto">{{ t('自动') }}</option>
        <option value="zh" lang="zh-Hans">简体中文</option>
        <option value="en" lang="en">English</option>
      </select>
      <ChevronDown :size="16" aria-hidden="true" />
    </div>
  </div>
</template>
