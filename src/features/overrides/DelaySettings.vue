<script setup lang="ts">
import { computed, ref } from 'vue'
import { Zap } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import type { DelaySettings } from '@/types/subscription'
import type { Setting } from './settingsSchema'
import SettingRow from './SettingRow.vue'

const store = useSubscriptionStore()
const { notify } = useNotice()
const pending = ref<keyof DelaySettings>()

/** 缺省值只作占位提示。实际地址和超时由测速时选中的策略组或代理集合决定。 */
const fields = computed(() => {
  const follow = t('跟随策略组或代理集合', 'Group or provider')
  return [
    {
      key: 'url',
      path: 'delay.url',
      label: t('测速地址', 'Test URL'),
      kind: 'text',
      inherit: follow,
      mask: true,
      example: 'https://www.gstatic.com/generate_204',
    },
    {
      key: 'timeout',
      path: 'delay.timeout',
      label: t('超时时间', 'Timeout'),
      kind: 'number',
      inherit: follow,
      unit: 'ms',
      example: '5000',
      min: 1,
      max: 32767,
    },
    {
      key: 'batchSize',
      path: 'delay.batchSize',
      label: t('每批节点数', 'Proxies per batch'),
      kind: 'number',
      inherit: t('应用默认', 'App default'),
      example: '16',
      min: 1,
      max: 128,
    },
  ] satisfies (Setting & { key: keyof DelaySettings })[]
})

/** 每次只保存一个字段。恢复传递 undefined，不能将当前组的配置或占位值写回订阅。 */
async function save(key: keyof DelaySettings, input?: unknown) {
  if (pending.value) return false
  let value: string | number | undefined
  if (input !== undefined) {
    if (key === 'url') {
      const url = String(input).trim()
      const target = URL.canParse(url) ? new URL(url) : undefined
      if (
        !target ||
        !['https:', 'http:'].includes(target.protocol) ||
        target.username ||
        target.password
      ) {
        notify(
          t(
            '请输入不含账号密码的 HTTP 或 HTTPS 地址',
            'Enter an HTTP or HTTPS URL without credentials.',
          ),
        )
        return false
      }
      value = url
    } else {
      // 数值范围由表单和原生端分别校验，避免传递文本或非整数。
      if (typeof input !== 'number' || !Number.isInteger(input)) return false
      value = input
    }
  }
  const id = store.activeId
  pending.value = key
  try {
    return await store.setDelay(key, value)
  } catch {
    // 不将含有自定义地址的底层错误显示在通知中。
    if (store.activeId === id) notify(t('无法保存测速设置', 'Could not save latency test settings.'))
    return false
  } finally {
    pending.value = undefined
  }
}
</script>

<template>
  <section class="panel settings-group delay-settings" aria-labelledby="delay-title">
    <h2 id="delay-title" class="settings-heading">
      <Zap aria-hidden="true" fill="currentColor" fill-opacity="0.23" />{{ t('节点测速', 'Latency tests') }}
    </h2>
    <SettingRow
      v-for="field in fields"
      :key="field.key"
      :field
      :value="store.delaySettings[field.key]"
      :cloud="undefined"
      :local="store.delaySettings[field.key] != null"
      :blocked="!!pending"
      :busy="pending === field.key"
      error=""
      :save="(value) => save(field.key, value)"
    />
    <p class="settings-note">
      {{
        t(
          '本地设置优先，策略组或代理集合未指定时使用默认值。',
          'Local values take priority, then group or provider values, then defaults.',
        )
      }}
    </p>
  </section>
</template>
