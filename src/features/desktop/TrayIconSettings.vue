<script setup lang="ts">
import { computed, ref } from 'vue'
import { ChevronRight, ImagePlus, LoaderCircle, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { t } from '@/lib/i18n'
import type { DesktopView, TrayIcon, TrayIcons } from '@/types/globalConfig'
import { desktop } from './desktop'

const props = defineProps<{ view?: DesktopView; pending: boolean }>()
const emit = defineEmits<{ saved: [view: DesktopView] }>()
const { config } = useSubscriptionStore()
const modal = ref<HTMLDialogElement>()
const fileInput = ref<HTMLInputElement>()
/** 同一选择器由两行共用，文件返回时只替换发起选择的那一行。 */
const target = ref<keyof TrayIcons>('running')
const draft = ref<TrayIcons>()
const busy = ref(false)
const error = ref('')
const states = ['running', 'stopped'] as const
const styles = ['original', 'purple', 'gray', 'black', 'white'] as const
const labels = computed(() => ({
  running: t('内核已启动', 'Core running'),
  stopped: t('内核未启动', 'Core stopped'),
  original: t('原色', 'Original'),
  purple: t('紫色', 'Purple'),
  gray: t('灰色', 'Gray'),
  black: t('黑色', 'Black'),
  white: t('白色', 'White'),
  custom: t('本地图片', 'Local image'),
}))

/** 两种状态的选项只在确认后一起保存，取消时保留原来的托盘图标。 */
function open() {
  if (!props.view?.tray) return
  draft.value = { ...props.view.trayIcons }
  error.value = ''
  modal.value?.showModal()
}

/** 按原始比例居中绘制到透明画布，生成跨平台通用的 64 像素 PNG。 */
async function choose(event: Event) {
  const state = target.value
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file || !draft.value) return
  busy.value = true
  error.value = ''
  const url = URL.createObjectURL(file)
  try {
    const image = new Image()
    image.src = url
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 64
    const context = canvas.getContext('2d')
    if (!context || !image.naturalWidth || !image.naturalHeight) throw new Error()
    const scale = 64 / Math.max(image.naturalWidth, image.naturalHeight)
    const w = image.naturalWidth * scale
    const h = image.naturalHeight * scale
    context.imageSmoothingQuality = 'high'
    context.drawImage(image, (64 - w) / 2, (64 - h) / 2, w, h)
    draft.value[state] = { style: 'custom', png: canvas.toDataURL('image/png').split(',')[1] }
  } catch {
    error.value = t('无法读取图片，请换一张重试。', 'Could not read the image. Try another file.')
  } finally {
    URL.revokeObjectURL(url)
    busy.value = false
  }
}

/** 自定义图标只显示内嵌的 PNG，内置图标复用应用标志。 */
function source(icon: TrayIcon) {
  return icon.style === 'custom' ? 'data:image/png;base64,' + icon.png : '/bee.svg'
}

/** 以桌面端回读结果更新设置摘要，失败时保留未提交的选项。 */
async function save() {
  if (busy.value || !draft.value) return
  busy.value = true
  error.value = ''
  try {
    const view = await config.set('desktop', { kind: 'trayIcons', icons: draft.value })
    emit('saved', view)
    modal.value?.close()
  } catch (reason) {
    error.value = reason === 'trayImage'
      ? t('图片无效，请重新选择。', 'Invalid image. Choose a different file.')
      : t('无法保存托盘图标，请重试。', 'Could not save tray icons. Please retry.')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="pref-row">
    <div>
      <h3>{{ t('托盘图标样式', 'Tray icon style') }}</h3>
      <small v-if="!desktop">{{ t('仅桌面端可用', 'Desktop only') }}</small>
      <small v-else-if="view && !view.tray">{{ t('系统托盘不可用', 'Tray unavailable') }}</small>
      <small v-else-if="view">
        {{ t('已启动', 'Running') }} · {{ labels[view.trayIcons.running.style] }}
        / {{ t('未启动', 'Stopped') }} · {{ labels[view.trayIcons.stopped.style] }}
      </small>
    </div>
    <Button
      variant="outline"
      aria-haspopup="dialog"
      :aria-label="t('设置托盘图标样式', 'Configure tray icons')"
      :disabled="pending || !view?.tray"
      @click="open"
    >
      {{ t('设置', 'Configure') }}<ChevronRight :size="15" />
    </Button>
  </div>
  <dialog ref="modal" aria-labelledby="tray-icon-title" @cancel="busy && $event.preventDefault()" @close="draft = undefined">
    <header>
      <h2 id="tray-icon-title">{{ t('托盘图标样式', 'Tray icon style') }}</h2>
      <Button variant="ghost" size="icon-sm" :disabled="busy" :aria-label="t('关闭', 'Close')" @click="modal?.close()">
        <X />
      </Button>
    </header>
    <template v-if="draft">
      <fieldset v-for="state in states" :key="state" :disabled="busy">
        <legend>{{ labels[state] }}</legend>
        <div class="icon-options">
          <button
            v-for="style in styles" :key="style" type="button"
            :aria-pressed="draft[state].style === style"
            @click="draft[state] = { style }; error = ''"
          >
            <img src="/bee.svg" :class="style" alt="" />
            {{ labels[style] }}
          </button>
          <button type="button" :aria-pressed="draft[state].style === 'custom'" @click="target = state; fileInput?.click()">
            <img v-if="draft[state].style === 'custom'" :src="source(draft[state])" alt="" />
            <ImagePlus v-else :size="24" />
            {{ labels.custom }}
          </button>
        </div>
      </fieldset>
      <input ref="fileInput" type="file" hidden accept="image/*,.ico" @change="choose" />
    </template>
    <p v-if="error" role="alert">{{ error }}</p>
    <footer>
      <Button variant="outline" :disabled="busy" @click="modal?.close()">{{ t('取消', 'Cancel') }}</Button>
      <Button :disabled="busy" @click="save"><LoaderCircle v-if="busy" class="spinning" />{{ t('保存', 'Save') }}</Button>
    </footer>
  </dialog>
</template>

<style scoped>
dialog {
  margin: auto;
  padding: 18px 22px 22px;
  width: min(616px, 94vw);
  max-height: 90vh;
  background: var(--card);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: var(--r);
  box-shadow: 0 16px 70px #11204b32;
}
dialog::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
header, footer {
  display: flex;
  align-items: center;
  gap: 10px;
}
h2 {
  margin-right: auto;
  font-size: 16px;
  font-weight: 650;
}
fieldset {
  margin-top: 16px;
  min-width: 0;
}
legend {
  margin-bottom: 8px;
  font-size: 14px;
  font-weight: 560;
}
.icon-options {
  display: grid;
  grid-template-columns: repeat(6, minmax(0, 1fr));
  gap: 8px;
}
.icon-options button {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 12px 0 8px;
  font-size: 12px;
  color: var(--body);
  background: var(--subtle);
  border: 1px solid var(--line);
  border-radius: 10px;
}
.icon-options button:hover, .icon-options button[aria-pressed=true] {
  border-color: var(--brand);
  background: var(--tint);
  color: var(--brand);
}
.icon-options img { width: 24px; height: 24px; }
.gray { filter: grayscale(1); }
.purple { filter: hue-rotate(25deg); }
.black { filter: brightness(0); }
.white { filter: brightness(0) invert(1) drop-shadow(0 0 2px #334155aa); }
p { color: #d34b60; font-size: 13px; margin-top: 12px; }
footer { justify-content: flex-end; margin-top: 22px; }
footer [data-slot="button"]:last-child {
  background: var(--brand);
  color: var(--card);
}
footer [data-slot="button"]:last-child:hover {
  background: color-mix(in srgb, var(--brand) 88%, var(--ink));
}
@media (max-width: 580px) {
  .icon-options { grid-template-columns: repeat(3, minmax(0, 1fr)); }
}
</style>
