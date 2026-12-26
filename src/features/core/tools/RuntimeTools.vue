<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref } from 'vue'
import { FileClock, LoaderCircle, RefreshCw, RotateCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { coreApi } from './api'
import ToolPrompt from './ToolPrompt.vue'

/** 仅允许修改受控参数。未从内核读到的值保持空白，避免写入界面默认值。 */
interface Field {
  key: string
  label: string
  options?: [string | boolean, string][]
  numeric?: boolean
}
const fields = computed<Field[]>(() => {
  const flags: [boolean, string][] = [
    [true, t('开启', 'On')],
    [false, t('关闭', 'Off')],
  ]
  return [
    {
      key: 'mode',
      label: t('代理模式', 'Mode'),
      options: [
        ['rule', t('规则', 'Rule')],
        ['global', t('全局', 'Global')],
        ['direct', t('直连', 'Direct')],
      ],
    },
    { key: 'mixed-port', label: t('混合端口', 'Mixed port'), numeric: true },
    { key: 'ipv6', label: 'IPv6', options: flags },
    { key: 'tun.enable', label: t('TUN 模式', 'TUN mode'), options: flags },
    {
      key: 'tun.stack',
      label: t('协议栈', 'TUN stack'),
      options: [
        ['mixed', 'Mixed'],
        ['system', 'System'],
        ['gvisor', 'gVisor'],
        ['mips', 'Mips'],
      ],
    },
    { key: 'tun.mtu', label: 'TUN MTU', numeric: true },
    {
      key: 'log-level',
      label: t('日志级别', 'Log level'),
      options: [
        ['silent', t('静默', 'Silent')],
        ['error', t('错误', 'Error')],
        ['warning', t('警告', 'Warning')],
        ['info', t('信息', 'Info')],
        ['debug', t('调试', 'Debug')],
      ],
    },
    { key: 'sniffing', label: t('域名嗅探', 'Sniffing'), options: flags },
    { key: 'tcp-concurrent', label: t('TCP 并发', 'TCP concurrency'), options: flags },
    { key: 'unified-delay', label: t('统一延迟', 'Unified delay'), options: flags },
    {
      key: 'find-process-mode',
      label: t('进程识别', 'Process matching'),
      options: [
        ['off', t('关闭', 'Off')],
        ['strict', t('严格', 'Strict')],
        ['always', t('始终', 'Always')],
      ],
    },
  ]
})
type Config = Record<string, unknown> & { tun?: Record<string, unknown>; beeDebug?: boolean }
const config = ref<Config>()
const editing = ref('')
const draft = ref<string | boolean | number>('')
const pending = ref('')
const success = ref('')
const error = ref('')
const prompt = ref<InstanceType<typeof ToolPrompt>>()
const traffic = useTraffic()
let disposed = false
onScopeDispose(() => {
  disposed = true
})

/** 只显示控制器已返回的运行值。本地草稿与这份只读快照相互独立。 */
function read(key: string) {
  const value = key.startsWith('tun.') ? config.value?.tun?.[key.slice(4)] : config.value?.[key]
  return typeof value === 'string'
    ? value.toLowerCase()
    : typeof value === 'number' || typeof value === 'boolean'
      ? value
      : ''
}
/** 使用服务端枚举对应的可读名称，未知值按原值展示。 */
function display(field: Field) {
  const value = read(field.key)
  return field.options?.find(([key]) => key === value)?.[1] ?? (value === '' ? '—' : String(value))
}

/** 只在用户明确点选时创建单项草稿。 */
function edit(field: Field) {
  error.value = ''
  success.value = ''
  editing.value = field.key
  draft.value = read(field.key)
}

/** 写操作完成后回读，避免把内核忽略的值显示为已应用。 */
async function run(
  op: 'configs' | 'patchConfigs' | 'reloadConfigs' | 'restart',
  args?: Record<string, unknown>,
) {
  if (pending.value) return
  pending.value = op
  success.value = ''
  error.value = ''
  try {
    if (op !== 'configs') {
      await coreApi(op, args)
      await traffic.poll(true)
      if (disposed || !traffic.on) return
      config.value = undefined
    }
    config.value = await coreApi<Config>('configs')
    if (op === 'patchConfigs' && String(read(editing.value)) !== String(draft.value)) {
      error.value = t(
        '当前值与提交值不同，请检查内核运行状态。',
        'The core returned a different value. Check its status.',
      )
      return
    }
    editing.value = ''
    if (op !== 'configs')
      success.value =
        op === 'restart'
          ? t('内核已重启', 'Core restarted')
          : op === 'reloadConfigs'
            ? t('配置已重载', 'Configuration reloaded')
            : t('已应用到当前会话', 'Applied to this session')
  } catch (e) {
    error.value =
      e instanceof Error ? e.message : t('操作失败，请重试', 'Operation failed. Please try again.')
  } finally {
    pending.value = ''
  }
}

/** 只构造一个配置项，TUN 子字段不连带修改 enable 或其他参数。 */
async function apply(field: Field) {
  const value = field.numeric ? Number(draft.value) : draft.value
  if (draft.value === '' || (field.numeric && !Number.isSafeInteger(value))) return
  const changes = field.key.startsWith('tun.')
    ? { tun: { [field.key.slice(4)]: value } }
    : { [field.key]: value }
  await run('patchConfigs', { changes })
}

/** 重载和重启都可能打断连接，用户确认后才发送请求。 */
async function confirmAction(restart: boolean) {
  const title = restart
    ? t('保留临时配置并重启', 'Restart with session settings')
    : t('恢复已保存的配置', 'Restore saved settings')
  if (
    await prompt.value?.ask(
      title,
      restart
        ? t(
            '重启将中断当前连接，继续使用本次运行配置。是否继续？',
            'Restarting will interrupt connections and keep the running configuration. Continue?',
          )
        : t(
            '重新读取订阅和本地设置将重置临时修改，当前连接可能中断。是否继续？',
            'Reloading your subscription and local settings resets temporary changes and may interrupt connections. Continue?',
          ),
    )
  ) {
    await run(restart ? 'restart' : 'reloadConfigs')
  }
}
onMounted(() => run('configs'))
</script>
<template>
  <div class="tool-stack">
    <div class="tool-row">
      <button class="tool-button" :disabled="!!pending" @click="run('configs')">
        <RefreshCw :size="14" :class="{ spinning: pending === 'configs' }" />{{ t('刷新', 'Refresh') }}
      </button>
      <span class="tool-grow" />
      <button class="tool-button" :disabled="!!pending" @click="confirmAction(false)">
        <FileClock :size="15" />{{ t('恢复已保存的配置', 'Restore saved settings') }}
      </button>
      <button class="tool-button" :disabled="!!pending" @click="confirmAction(true)">
        <RotateCw :size="15" />{{ t('保留临时配置并重启', 'Restart with session settings') }}
      </button>
    </div>
    <p class="tool-note">
      {{
        t(
          '修改仅在当前会话中生效。恢复已保存的配置会重新读取订阅和本地设置，清除临时修改。',
          'Changes apply to this session only. Restoring saved settings reloads the subscription and local settings and clears temporary changes.',
        )
      }}
    </p>
    <div v-if="error || success || pending" class="notice">
      <span v-if="pending" class="tool-row tool-note" role="status"
        ><LoaderCircle class="spinning" :size="14" />{{
          t('正在同步运行配置', 'Syncing running configuration')
        }}</span
      >
      <p v-else-if="error" class="tool-error" role="alert">{{ error }}</p>
      <p v-else class="tool-ok" role="status">{{ success }}</p>
    </div>
    <template v-if="config">
      <div class="config-list">
        <form v-for="field in fields" :key="field.key" class="tool-row" @submit.prevent="apply(field)">
          <div class="tool-grow">
            <strong>{{ field.label }}</strong>
            <code class="tool-note">{{ field.key }}</code>
          </div>
          <template v-if="editing === field.key">
            <input
              v-if="field.numeric"
              type="number"
              :min="field.key === 'tun.mtu' ? 1 : 0"
              max="65535"
              step="1"
              v-model="draft"
              :aria-label="field.label"
              :disabled="!!pending"
              required
            />
            <select v-else v-model="draft" :aria-label="field.label" :disabled="!!pending" required>
              <option disabled value="">{{ t('请选择', 'Choose') }}</option>
              <option v-for="[key, name] in field.options" :key="String(key)" :value="key">
                {{ name }}
              </option>
            </select>
            <button type="button" class="tool-button" :disabled="!!pending" @click="editing = ''">
              {{ t('取消', 'Cancel') }}
            </button>
            <button
              type="submit"
              class="tool-primary"
              :disabled="!!pending || draft === '' || draft === read(field.key)"
            >
              {{ t('应用', 'Apply') }}
            </button>
          </template>
          <template v-else>
            <span class="current">{{ display(field) }}</span>
            <button
              type="button"
              class="tool-button"
              :disabled="!!pending"
              :aria-label="t('修改', 'Edit') + ' ' + field.label"
              @click="edit(field)"
            >
              {{ t('修改', 'Edit') }}
            </button>
          </template>
        </form>
      </div>
      <details class="tool-card">
        <summary>{{ t('查看运行配置', 'Inspect running configuration') }}</summary>
        <pre class="tool-code">{{ JSON.stringify(config, null, 2) }}</pre>
      </details>
    </template>
  </div>
  <ToolPrompt ref="prompt" />
</template>
<style scoped>
.config-list {
  border: 1px solid var(--line);
  border-radius: 14px;
  padding: 0 16px;
}
.config-list form {
  min-height: 56px;
  padding: 8px 0;
}
.config-list form + form {
  border-top: 1px solid var(--divider);
}
.config-list strong {
  font-weight: 570;
  margin-right: 12px;
}
.current {
  color: var(--body);
  font-weight: 550;
  margin-right: 10px;
  font-variant-numeric: tabular-nums;
}
.config-list input,
.config-list select {
  width: 128px;
}
.notice {
  position: sticky;
  top: 0;
  padding: 8px 12px;
  background: var(--subtle);
  border-radius: 10px;
}
</style>
