<script setup lang="ts">
import { t } from '@/lib/i18n'
import { ref, computed, nextTick } from 'vue'
import {
  CloudDownload,
  Info,
  Link2,
  Plus,
  X,
  QrCode,
  FileText,
  ImagePlus,
  FileUp,
  CircleCheck,
} from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from './store'
import type { UpdateRoute } from '@/types/subscription'
import UpdateRoutePicker from './UpdateRoutePicker.vue'

defineProps<{ compact?: boolean }>()
const modes = [
  { id: 'link', label: '链接', icon: Link2 },
  { id: 'qr', label: '二维码', icon: QrCode },
  { id: 'file', label: '文件', icon: FileText },
] as const
type Mode = (typeof modes)[number]['id']
const mode = ref<Mode>('link')
const store = useSubscriptionStore()
/** 仅根据订阅类型提示重复导入的影响，无需将已保存的链接解密到界面。 */
const showImportWarning = computed(() =>
  mode.value !== 'file' && (
    store.profiles.some((item) => item.source === 'url') ||
    store.unavailableProfiles.some((item) => item.source === 'url')
  ),
)
const dialog = ref<HTMLDialogElement>()
/** 保存成功但未切换时保留操作说明，避免误报链接错误或重复提交。 */
const needsInbound = ref(false)
const confirmImport = ref<HTMLButtonElement>()
const addressInput = ref<HTMLInputElement>()
const picker = ref<HTMLInputElement>()
const name = ref('')
/** 只在本次导入窗口中共享网络选择，本地文件不提交该字段。 */
const route = ref<UpdateRoute>('direct')
const error = ref('')
const chosen = ref<File>()
const decoded = ref('')
const scanning = ref(false)
const sourceName = computed(() =>
  mode.value === 'file' ? chosen.value?.name.replace(/\.ya?ml$/i, '') : undefined,
)
const pending = computed(() => scanning.value || store.busy)
let scanId = 0

/** 切换导入方式时清空上一次的敏感内容，并丢弃未完成的图像识别。 */
function resetSource(next: Mode) {
  scanId++
  scanning.value = false
  if (addressInput.value) addressInput.value.value = ''
  if (picker.value) picker.value.value = ''
  mode.value = next
  chosen.value = undefined
  decoded.value = ''
  error.value = ''
}

/** 关闭后不保留任何表单内容。 */
function closeForm() {
  needsInbound.value = false
  resetSource('link')
  name.value = ''
  route.value = 'direct'
}

/** 只接受订阅 URL，不执行二维码中可能携带的其他协议。 */
function hostname(value: string) {
  if (!/^https?:\/\/[^/\s?#]/i.test(value) || /\s/.test(value) || !URL.canParse(value)) return ''
  return new URL(value).hostname
}

/** 图片解码在本地内存中完成，只显示识别出的域名，由用户点击后才访问。 */
async function selectFile(file?: File) {
  if (!file || store.busy) return
  const token = ++scanId
  error.value = ''
  decoded.value = ''
  chosen.value = undefined
  if (mode.value === 'file') {
    if (!/\.ya?ml$/i.test(file.name)) {
      error.value = t('请选择 .yml 或 .yaml 配置文件')
      return
    }
    chosen.value = file
    return
  }
  scanning.value = true
  try {
    const { default: jsQR } = await import('jsqr')
    const image = await createImageBitmap(file)
    try {
      if (token !== scanId) return
      const canvas = document.createElement('canvas')
      const scale = Math.min(1, 2400 / Math.max(image.width, image.height))
      canvas.width = Math.max(1, Math.round(image.width * scale))
      canvas.height = Math.max(1, Math.round(image.height * scale))
      const context = canvas.getContext('2d')
      if (!context) throw new Error()
      context.drawImage(image, 0, 0, canvas.width, canvas.height)
      const pixels = context.getImageData(0, 0, canvas.width, canvas.height)
      const value = jsQR(pixels.data, pixels.width, pixels.height)?.data.trim() ?? ''
      if (!hostname(value)) {
        error.value = t('未识别到订阅链接，请选择清晰的订阅二维码')
        return
      }
      decoded.value = value
      chosen.value = file
    } finally {
      image.close()
    }
  } catch {
    if (token === scanId) error.value = t('无法识别这张图片，请重新选择')
  } finally {
    if (token === scanId) scanning.value = false
  }
}

/** 仅处理用户在二维码页主动粘贴的图片，不读取系统剪贴板的其他内容。 */
function paste(event: ClipboardEvent) {
  if (needsInbound.value || mode.value !== 'qr') return
  const file = event.clipboardData?.files[0]
  if (file?.type.startsWith('image/')) {
    event.preventDefault()
    void selectFile(file)
  }
}

/** 本地文件传入文本，链接和二维码走同一下载与校验流程。 */
async function submit() {
  if (pending.value) return
  error.value = ''
  try {
    let result
    if (mode.value === 'file') {
      if (!chosen.value) {
        error.value = t('请选择 YAML 文件')
        return
      }
      result = await store.importSubscription({
        action: 'importFile',
        content: await chosen.value.text(),
        name: name.value.trim() || sourceName.value || t('本地配置'),
      })
    } else {
      const address = mode.value === 'qr' ? decoded.value : (addressInput.value?.value.trim() ?? '')
      if (!hostname(address)) {
        error.value =
          mode.value === 'qr'
            ? t('请选择或粘贴订阅二维码')
            : address
              ? t('请输入完整的 HTTP 或 HTTPS 订阅链接')
              : t('请粘贴订阅链接')
        addressInput.value?.focus()
        return
      }
      result = await store.importSubscription({
        action: 'import',
        address,
        name: name.value.trim(),
        route: route.value,
      })
    }
    if (result === 'needsInbound') {
      needsInbound.value = true
      await nextTick()
      confirmImport.value?.focus()
    } else {
      dialog.value?.close()
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('订阅导入失败')
  }
}
</script>

<template>
  <button
    type="button"
    class="import-trigger"
    :class="{ compact }"
    aria-haspopup="dialog"
    :disabled="store.busy"
    @click="dialog?.showModal()"
  >
    <Plus :size="compact ? 15 : 17" />{{ t('导入订阅') }}
  </button>
  <dialog
    ref="dialog"
    class="import-dialog"
    aria-labelledby="import-title"
    :aria-describedby="needsInbound ? 'import-result' : showImportWarning ? 'import-tip import-warning' : 'import-tip'"
    @paste="paste"
    @close="closeForm"
    @cancel="store.busy && $event.preventDefault()"
  >
    <form v-if="needsInbound" method="dialog">
      <div class="import-title">
        <span class="cloudbox"><CircleCheck :size="23" /></span>
        <h2 id="import-title">{{ t('订阅已导入，当前连接保持不变', 'Imported without switching profiles') }}</h2>
      </div>
      <p id="import-result" role="status">
        {{ t(
          '新订阅未配置代理端口，也未启用 TUN。请先停止内核，切换到新订阅，再到「普通设置」配置代理端口或启用 TUN，然后重新连接。',
          'The new profile has no proxy port or TUN enabled. Stop the core, switch to the new profile, then configure a proxy port or enable TUN in General settings before reconnecting.',
        ) }}
      </p>
      <div class="import-actions">
        <button ref="confirmImport" type="submit" class="import-submit">{{ t('知道了', 'Got it') }}</button>
      </div>
    </form>
    <form v-else method="dialog" novalidate autocomplete="off" @submit.prevent="submit">
      <div class="import-title">
        <span class="cloudbox"><CloudDownload :size="23" /></span>
        <h2 id="import-title">{{ t('导入订阅') }}</h2>
        <button
          type="button"
          class="iconbtn"
          :aria-label="t('关闭窗口')"
          :disabled="store.busy"
          @click="dialog?.close()"
        >
          <X :size="19" />
        </button>
      </div>
      <div role="group" :aria-label="t('导入方式')" class="segments import-modes">
        <button
          v-for="item of modes"
          type="button"
          :key="item.id"
          :disabled="store.busy"
          :aria-pressed="mode === item.id"
          @click="mode !== item.id && resetSource(item.id)"
        >
          <component :is="item.icon" :size="16" />{{ t(item.label) }}
        </button>
      </div>
      <template v-if="mode === 'link'">
        <label for="subscription-url">{{ t('订阅链接') }}</label>
        <div class="import-field" :class="{ invalid: error }">
          <Link2 :size="17" />
          <input
            ref="addressInput"
            id="subscription-url"
            type="url"
            required
            autofocus
            spellcheck="false"
            placeholder="https://example.com/subscribe"
            :aria-invalid="!!error"
            :readonly="store.busy"
            @input="error = ''"
          />
        </div>
      </template>
      <template v-else>
        <input
          ref="picker"
          hidden
          type="file"
          :accept="mode === 'qr' ? 'image/*' : '.yml,.yaml'"
          @change="selectFile(picker?.files?.[0])"
        />
        <button class="file-picker" type="button" :disabled="pending" @click="picker?.click()"
          :class="{ scanning, recognized: mode === 'qr' && chosen }">
          <CircleCheck v-if="chosen" :size="26" /><ImagePlus
            v-else-if="mode === 'qr'"
            :size="26"
          /><FileUp v-else :size="26" />
          <strong>{{
            scanning
              ? t('正在识别…')
              : chosen
                ? mode === 'qr'
                  ? hostname(decoded)
                  : chosen.name
                : mode === 'qr'
                  ? t('选择二维码图片')
                  : t('选择 YAML 文件')
          }}</strong>
          <span>{{
            chosen
              ? t('点击重新选择')
              : mode === 'qr'
                ? t('也可以在这里粘贴截图')
                : t('支持 .yml 和 .yaml')
          }}</span>
        </button>
      </template>
      <p v-if="error" id="import-error" role="alert">{{ error }}</p>
      <label for="subscription-name"
        >{{ t('订阅名称') }} <span>{{ t('选填') }}</span></label
      >
      <div class="import-field">
        <input
          id="subscription-name"
          v-model="name"
          :readonly="store.busy"
          :placeholder="
            mode === 'file' ? sourceName || t('默认使用文件名') : t('默认使用服务端名称或域名')
          "
        />
      </div>
      <UpdateRoutePicker
        v-if="mode !== 'file'"
        v-model="route"
        :disabled="pending"
        @update:model-value="error = ''"
      />
      <p id="import-tip">
        <Info :size="15" />{{
          mode === 'file'
            ? t('仅导入本地副本，原文件保持不变。')
            : t('使用 Clash.Meta 客户端标识请求 YAML 配置。')
        }}
      </p>
      <p v-if="showImportWarning" id="import-warning">
        {{ t(
          '重复导入同一链接会覆盖已有订阅的原文、名称和更新方式，并尝试切换到该订阅。',
          'Importing the same link again replaces its contents, name and update route, then attempts to activate it.',
        ) }}
      </p>
      <div class="import-actions">
        <Button type="button" variant="outline" :disabled="store.busy" @click="dialog?.close()">{{
          t('取消')
        }}</Button>
        <button type="submit" class="import-submit" :disabled="pending">
          {{ store.busy ? t('正在导入…') : t('导入并使用') }}
        </button>
      </div>
    </form>
  </dialog>
</template>

<style scoped>
.import-trigger,
.import-submit {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 36px;
  padding-inline: 15px;
  border-radius: 10px;
  color: white;
  font-size: 13px;
  font-weight: 550;
  background: #525ff1;
  box-shadow: 0 2px 6px #525ff12b;
  white-space: nowrap;
}
.import-trigger:hover,
.import-submit:hover {
  background: #424fdd;
}
.import-trigger.compact {
  color: var(--brand);
  background: transparent;
  padding: 0;
  min-height: 26px;
  gap: 3px;
  box-shadow: none;
}
.import-trigger.compact:hover {
  text-decoration: underline;
  text-underline-offset: 4px;
}
.import-dialog {
  width: min(450px, calc(100vw - 32px));
  margin: auto;
  padding: 0;
  border-radius: var(--r);
  border: 1px solid var(--line);
  background: var(--card);
  color: var(--ink);
  box-shadow: 0 22px 80px #111c4b33;
}
.import-dialog::backdrop {
  background: rgb(17 26 55 / 32%);
  backdrop-filter: blur(3px);
}
form {
  padding: clamp(18px, 4vw, 26px);
}
.import-title,
.import-field,
.import-actions,
#import-tip {
  display: flex;
  align-items: center;
  gap: 10px;
}
.import-title .cloudbox {
  width: 40px;
  height: 40px;
  border-radius: 12px;
}
.import-title h2 {
  font-size: 19px;
}
#import-result {
  margin-top: 16px;
  line-height: 1.7;
  color: var(--body);
}
.iconbtn {
  margin-left: auto;
  margin-right: -6px;
  color: var(--quiet);
}
label {
  display: block;
  margin: 21px 0 8px;
  font-weight: 550;
}
label span {
  color: var(--quiet);
  font-size: 12px;
  font-weight: 400;
  margin-left: 5px;
}
.import-field {
  height: 43px;
  color: var(--quiet);
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding-inline: 13px;
}
.import-field:focus-within {
  border-color: var(--brand);
  box-shadow: 0 0 0 3px var(--tint);
}
.import-field.invalid {
  border-color: #e85c69;
}
.import-field input {
  width: 100%;
  min-width: 0;
  height: 100%;
  font-size: 14px;
  color: var(--ink);
  outline: none;
}
input::placeholder {
  color: var(--weak);
}
#import-error {
  margin-top: 6px;
  font-size: 12px;
  color: #e15161;
}
#import-tip {
  align-items: flex-start;
  gap: 6px;
  color: var(--quiet);
  font-size: 12px;
  margin-top: 15px;
}
#import-tip svg {
  margin-top: 2px;
}
#import-warning {
  margin-top: 8px;
  font-size: 12px;
  color: var(--body);
}
.import-actions {
  justify-content: flex-end;
  margin-top: 25px;
}

.import-modes {
  margin-top: 20px;
}
.import-modes button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
}
.file-picker {
  display: grid;
  justify-items: center;
  gap: 6px;
  border: 1px dashed var(--brand);
  border-radius: 14px;
  width: 100%;
  margin-top: 20px;
  padding: 20px;
  background: color-mix(in srgb, var(--tint) 48%, var(--card));
  color: var(--brand);
}
.file-picker:hover {
  background: var(--tint);
}
/* 识别到订阅地址即停止扫光，后续导入仍需用户确认。 */
@media (prefers-reduced-motion: no-preference) {
  .file-picker.scanning { position: relative; overflow: hidden; }
  .file-picker.scanning::after {
    content: '';
    position: absolute;
    inset: 0 7%;
    background: linear-gradient(transparent 46%, var(--brand) 50%, transparent 51%);
    pointer-events: none;
    animation: qr-scan .82s linear infinite;
  }
  .file-picker.recognized svg { animation: qr-found .3s ease-out; }
}
@keyframes qr-scan {
  from { transform: translateY(-52%); }
  to { transform: translateY(52%); }
}
@keyframes qr-found {
  from { opacity: .3; transform: scale(.65); }
  65% { transform: scale(1.12); }
}
.file-picker strong {
  overflow-wrap: anywhere;
  font-weight: 550;
}
.file-picker span {
  font-size: 12px;
  color: var(--quiet);
}
</style>
