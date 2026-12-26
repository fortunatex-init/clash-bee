<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  Check,
  ChevronRight,
  Cloud,
  Eye,
  EyeOff,
  LoaderCircle,
  Pin,
  RotateCcw,
  Settings2,
  X,
} from '@lucide/vue'
import { Switch } from '@/components/ui/switch'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { displayValue, fields } from './fields'
import type { Setting } from './settingsSchema'
import SettingCollection from './SettingCollection.vue'

const props = defineProps<{
  field: Setting
  routeProviders?: string[]
  value: unknown
  cloud: unknown
  local: boolean
  blocked: boolean
  busy: boolean
  error: string
  save: (v?: unknown) => Promise<boolean>
}>()
const store = useSubscriptionStore()
const draft = ref('')
const editing = ref(false)
const revealed = ref(false)
const opening = ref(false)
const number = computed(() => props.field.kind === 'number')
const port = computed(() => ['mixed-port', 'port', 'socks-port', 'ntp.port'].includes(props.field.path))
const allowedChoices = computed(() => props.field.choices ?? [])
const placeholder = computed(() => props.field.example || t('未指定'))
const restoreLabel = computed(
  () =>
    props.field.label +
    ' · ' +
    (props.field.inherit
      ? t('恢复默认', 'Restore default') + ' · ' + props.field.inherit
      : t('恢复跟随订阅', 'Follow subscription')),
)
const pinLabel = computed(
  () =>
    props.field.label +
    ' · ' +
    (props.value == null && props.field.kind === 'flag'
      ? t('固定为关闭', 'Keep off')
      : t('固定当前值', 'Keep this value')),
)
const currentFlag = computed(() => props.value === true)
// 基础项会先乐观更新，保存期间沿用上一次确认的来源，回滚时不触发动效。
const originLocal = computed<boolean>(previous => props.busy ? previous ?? props.local : props.local)
const sensitive = computed(() =>
  props.field.mask
    ? !revealed.value
    : props.field.path.startsWith('geox-url.') && /[?@]/.test(draft.value),
)
const actual = computed(() => {
  const rt = store.runtime
  if (!rt) return null
  switch (props.field.path) {
    case 'mixed-port':
    case 'port':
    case 'socks-port':
      return rt.ports[props.field.path] ?? 0
    case 'mode':
      return rt.mode
    case 'ipv6':
      return rt.ipv6
    case 'tun.enable':
      return rt.tun
    default:
      return null
  }
})

/** 仅显示简单值或列表长度。URL 中的凭据、认证信息、映射内容不出现在来源摘要中。 */
function summary(value: unknown) {
  if (typeof value === 'object' && value !== null) {
    const count = Object.keys(value).length
    return count + t(' 项', count === 1 ? ' entry' : ' entries')
  }
  if (value == null) return t('未指定')
  if (value === '') return t('空值', 'Empty')
  if (typeof value === 'string' && value.includes('://')) return t('已设置', 'Configured')
  return displayValue(value as string | boolean | number)
}

/** 输入过程中仅更新本行草稿。刷新或恢复订阅后以新值覆盖旧草稿。 */
function resetDraft() {
  draft.value = ['text', 'number'].includes(props.field.kind) ? String(props.value ?? '') : ''
  editing.value = false
  revealed.value = false
}
watch(() => props.value, resetDraft, { immediate: true })

/** 仅标记用户手动编辑的草稿，防止订阅更新误触发保存。 */
function onInput(event: Event) {
  draft.value = (event.target as HTMLInputElement).value
  editing.value = true
}

/** 保存一个明确输入的数字或文本。保留用户显式输入的 0 和空文本。 */
async function submit() {
  if (props.blocked || (props.field.inherit && !editing.value) || (number.value && !draft.value.trim()))
    return
  const next = number.value ? Number(draft.value) : draft.value
  if (await props.save(next)) resetDraft()
}

/** 保存失败时下拉框回到实际生效值，避免浏览器保留未提交的选项。 */
async function choose(event: Event) {
  const select = event.target as HTMLSelectElement
  if (!(await props.save(select.value))) select.value = String(props.value ?? '')
}

/** 在相同值上主动固定，不需要先切换 TUN 或连接状态。 */
function pin() {
  if (props.field.kind === 'flag') void props.save(currentFlag.value)
  else if (props.value != null) void props.save(props.value)
}
</script>
<template>
  <div class="setting-row" :data-setting="field.path">
    <div class="caption">
      <div class="field-title">
        <b :title="field.path">{{ field.label }}</b>
        <LoaderCircle v-if="busy" class="spinning" :size="14" />
      </div>
      <div class="origin" :class="{ changed: originLocal }">
        <span class="origin-icon" aria-hidden="true"><Cloud :size="13" /><Settings2 :size="13" /></span>
        <span>{{ originLocal ? t('本地设置') : (field.inherit ?? t('跟随订阅')) }}</span>
        <span v-if="!field.inherit && (originLocal || cloud == null)" class="cloud-value"
          >· {{ originLocal ? t('订阅值', 'Profile') + ' ' : '' }}{{ summary(cloud) }}</span
        >
      </div>
      <p class="runtime" v-if="actual !== null && actual !== value">
        {{ t('内核当前值', 'Core value') }} ·
        {{ port && actual === 0 ? t('未监听', 'Not listening') : summary(actual) }}
      </p>
      <p v-if="field.hint" class="hint">{{ field.hint }}</p>
      <p class="warning" v-if="field.warning">{{ field.warning }}</p>
    </div>
    <div class="field-edit">
      <div class="segments" v-if="field.kind === 'mode'" role="group" :aria-label="field.label">
        <button
          v-for="mode in fields.mode.options"
          :key="mode"
          :disabled="blocked"
          :aria-pressed="value === mode"
          @click="save(mode)"
        >
          {{ displayValue(mode) }}
        </button>
      </div>
      <Switch
        v-else-if="field.kind === 'flag'"
        :aria-label="field.label"
        :disabled="blocked"
        :model-value="currentFlag"
        @update:model-value="save($event)"
      />
      <select
        v-else-if="field.kind === 'choice'"
        :aria-label="field.label"
        :value="value ?? ''"
        :disabled="blocked"
        @change="choose"
      >
        <option v-if="!allowedChoices.includes(String(value))" disabled :value="value ?? ''">
          {{ summary(value) }}
        </option>
        <option v-for="v in allowedChoices" :key="v" :value="v">{{ v }}</option>
      </select>
      <form
        v-else-if="field.kind === 'text' || number"
        @submit.prevent="submit"
        @keydown.esc="resetDraft"
      >
        <input
          :class="{ numeric: number, 'masked-address': field.mask && sensitive }"
          :type="number ? 'number' : sensitive && !field.mask ? 'password' : 'text'"
          :min="
            number
              ? (field.min ?? (field.path === 'tun.mtu' || field.path === 'ntp.port' ? 1 : 0))
              : undefined
          "
          :max="field.max ?? (port || field.path === 'tun.mtu' ? 65535 : undefined)"
          :value="draft"
          :aria-label="field.label"
          :placeholder="placeholder"
          :title="!draft ? field.example : undefined"
          @input="onInput"
          :required="number && (!field.inherit || editing)"
          :disabled="blocked"
          autocomplete="off"
          :spellcheck="field.mask ? false : undefined"
        />
        <button
          v-if="field.mask && draft"
          type="button"
          class="iconbtn"
          :disabled="blocked"
          :aria-label="(revealed ? t('隐藏', 'Hide') : t('显示', 'Show')) + ' ' + field.label"
          :aria-pressed="revealed"
          @click="revealed = !revealed"
        >
          <component :is="revealed ? EyeOff : Eye" :size="15" />
        </button>
        <small v-if="field.unit">{{ field.unit }}</small>
        <Transition name="delay-edit" :css="field.path.startsWith('delay.')" @before-leave="el => el.setAttribute('inert', '')">
          <span v-if="editing" class="edit-actions">
            <button
              type="submit"
              class="iconbtn apply"
              :disabled="blocked"
              :title="t('保存', 'Save')"
              :aria-label="t('保存', 'Save') + ' ' + field.label"
            >
              <Check :size="16" />
            </button>
            <button
              type="button"
              class="iconbtn"
              :disabled="blocked"
              @click="resetDraft"
              :aria-label="t('取消', 'Cancel')"
            >
              <X :size="15" />
            </button>
          </span>
        </Transition>
      </form>
      <button
        v-else
        class="edit-list"
        :disabled="blocked"
        :aria-label="t('编辑', 'Edit') + ' ' + field.label"
        @click="opening = true"
      >
        <span>{{ summary(value) }}</span>{{ t('编辑', 'Edit') }}<ChevronRight :size="14" />
      </button>
      <button
        v-if="local"
        class="iconbtn restore-one"
        :disabled="blocked"
        :aria-label="restoreLabel"
        :title="restoreLabel"
        @click="save()"
      >
        <RotateCcw :size="15" />
      </button>
      <button
        v-else-if="
          ['flag', 'choice', 'number', 'text'].includes(field.kind) &&
          !editing &&
          (field.kind === 'flag' || value != null)
        "
        class="iconbtn pin"
        :disabled="blocked"
        :aria-label="pinLabel"
        :title="pinLabel"
        @click="pin"
      >
        <Pin :size="14" />
      </button>
      <span class="reserve" v-else />
    </div>
    <SettingCollection
      v-if="opening"
      :field="field"
      :route-providers="routeProviders"
      :value="value"
      :busy="blocked"
      :error="error"
      :save="save"
      @close="opening = false"
    />
  </div>
</template>
<style scoped>
.setting-row,
.field-edit,
.field-title,
.origin,
form,
.edit-list {
  display: flex;
  align-items: center;
}
.setting-row {
  gap: 16px;
  justify-content: space-between;
  padding: 15px 0;
}
.setting-row + .setting-row {
  border-top: 1px solid var(--divider);
}
.caption {
  flex: 1;
  min-width: 0;
}
.field-title {
  gap: 8px;
  color: var(--ink);
  font-size: 14px;
}
.field-title b {
  font-weight: 560;
}
.origin {
  gap: 6px;
  color: var(--quiet);
  font-size: 12px;
  line-height: 1.55;
  margin-top: 3px;
  flex-wrap: wrap;
}
.origin-icon { display: grid; }
.origin-icon svg { grid-area: 1 / 1; }
.changed .origin-icon svg:first-child,
.origin:not(.changed) .origin-icon svg:last-child {
  opacity: 0;
  transform: scale(.4) rotate(-35deg);
}
@media (prefers-reduced-motion: no-preference) {
  .origin { transition: color .24s ease; }
  .origin-icon svg { transition: transform .24s ease, opacity .2s ease; }
}
.changed,
.field-title svg,
.runtime,
.restore-one {
  color: var(--brand);
}
.cloud-value {
  font-size: 12px;
  color: var(--quiet);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.hint,
.runtime,
.warning {
  font-size: 12px;
  margin-top: 4px;
}
.hint,
.warning {
  line-height: 1.55;
  color: var(--quiet);
  max-width: 440px;
}
.field-edit,
form,
.edit-list {
  gap: 7px;
  min-width: 0;
}
.field-edit {
  max-width: 60%;
  gap: 12px;
}
.field-edit .iconbtn,
.reserve {
  height: 30px;
  width: 30px;
  flex: none;
  border-radius: 8px;
}
.pin {
  color: var(--weak);
}
.field-edit .iconbtn:hover,
.field-edit .apply {
  color: var(--brand);
  background: var(--tint);
}
.edit-actions { display: contents; }
/* 测速行的两颗 30px 按钮共用 5px 间距，其余表单保留原始布局。 */
@media (prefers-reduced-motion: no-preference) {
  .delay-edit-enter-active, .delay-edit-leave-active {
    display: flex;
    flex: none;
    gap: inherit;
    width: 65px;
    overflow: hidden;
    transition: width .2s ease, opacity .16s ease;
  }
  .delay-edit-enter-from, .delay-edit-leave-to { width: 0; opacity: 0; }
  .delay-edit-enter-active button { animation: delay-action .15s ease-out backwards; }
  .delay-edit-enter-active button + button { animation-delay: .05s; }
}
@keyframes delay-action { from { opacity: 0; transform: translateX(8px); } }
.edit-list {
  font-size: 13px;
  font-weight: 550;
  color: var(--brand);
  padding: 7px 10px;
  border-radius: 9px;
}
.edit-list:hover {
  background: var(--tint);
}
.edit-list span,
.field-edit small {
  color: var(--quiet);
  white-space: nowrap;
  font-size: 12px;
}
.edit-list span {
  margin-right: 5px;
  font-weight: 450;
}
select,
input {
  font-size: 13px;
  min-width: 0;
  max-width: 100%;
  color: var(--ink);
  background: var(--subtle);
  border: 1px solid var(--line);
  border-radius: 9px;
  padding: 8px 11px;
}
input {
  width: clamp(170px, 22vw, 340px);
}
/* 测速地址仅做视觉遮挡，避免 WebView 将它交给账号密码管理器。 */
input.masked-address {
  -webkit-text-security: disc;
}
input.numeric {
  width: 125px;
  font-variant-numeric: tabular-nums;
}
select {
  min-width: 130px;
}
select:hover,
input:hover {
  border-color: var(--brand);
}
.segments {
  width: clamp(240px, 27vw, 350px);
}
button:disabled,
select:disabled,
input:disabled {
  opacity: 0.62;
}
</style>
