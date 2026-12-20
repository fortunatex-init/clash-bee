<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { displayValue, fields } from './fields'
import type { FieldId, SettingValue } from '@/types/subscription'

const props = defineProps<{ field: FieldId; editing?: boolean }>()
const store = useSubscriptionStore()
// 快捷模式显示内核实际值，设置编辑器只显示订阅或用户主动保存的值。
const current = computed(() =>
  props.field === 'mode' && !props.editing ? store.mode : store.read(props.field),
)

/** 仅在本地编辑器中允许显式固定与订阅相同的值，查看或点击当前快捷模式不产生覆盖。 */
function choose(value: SettingValue) {
  if (current.value !== value || (props.editing && !store.isLocal(props.field))) {
    void store.setLocal(props.field, value)
  }
}
</script>

<template>
  <div class="segments" role="group" :aria-label="t(fields[field].name)">
    <button
      v-for="value in fields[field].options"
      :key="String(value)"
      :aria-pressed="current === value"
      @click="choose(value)"
    >
      {{ displayValue(value) }}
    </button>
  </div>
</template>
