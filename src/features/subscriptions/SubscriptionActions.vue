<script setup lang="ts">
import { t } from '@/lib/i18n'
import { computed, defineAsyncComponent, nextTick, ref } from 'vue'
import {
  CheckCircle2,
  Eye,
  EyeOff,
  RefreshCw,
  Settings2,
  FileCode2,
  FileSearch,
  Share2,
  Trash2,
  X,
} from '@lucide/vue'
import { Button } from '@/components/ui/button'
import UpdateRoutePicker from './UpdateRoutePicker.vue'
import { client } from '@/services/client'
import type { Subscription } from '@/types/subscription'
import { useSubscriptionStore } from './store'
import SubscriptionFiles from './SubscriptionFiles.vue'

// 首页也挂载订阅菜单，只有点击预览才需要解析配置对比界面。
const ConfigPreview = defineAsyncComponent(() => import('@/features/preview/ConfigPreview.vue'))
const previewId = ref('')
/** 弹窗固定到打开菜单时的订阅，不受之后切换当前订阅影响。 */
function preview() {
  if (target.value) previewId.value = target.value.id
  menu.value?.hidePopover()
}

const store = useSubscriptionStore()
const menu = ref<HTMLElement>()
const files = ref<InstanceType<typeof SubscriptionFiles>>()
const dialog = ref<HTMLDialogElement>()
const id = ref('')
const target = computed(() => store.profiles.find((p) => p.id === id.value))
const route = ref<Subscription['route']>('direct')
/** 跟随、关闭与自定义三种状态独立保存，切换选项不清空本次输入。 */
const periods = [
  { id: 'follow', label: '跟随订阅' },
  { id: 'custom', label: '自定义' },
  { id: 'off', label: '关闭' },
] as const
const period = ref<(typeof periods)[number]['id']>('follow')
const minutes = ref<number | string>('')
const saving = ref(false)
const error = ref('')
const name = ref('')
const link = ref('')
const original = ref('')
const visible = ref(false)
const pending = ref(false)
let session = 0
const draftMinutes = computed(() => {
  if (period.value === 'follow') return null
  return period.value === 'off' ? 0 : Number(minutes.value)
})
const nameChanged = computed(
  () => !!name.value.trim() && name.value.trim() !== target.value?.name,
)
const addressChanged = computed(
  () => !!original.value && link.value.trim() !== original.value,
)
const scheduleChanged = computed(() => {
  const profile = target.value
  if (profile?.source !== 'url') return false
  if (period.value === 'custom' && !minutes.value) return true
  return draftMinutes.value !== profile.customMinutes
})
const routeChanged = computed(() => target.value?.source === 'url' && route.value !== target.value.route)
const changed = computed(
  () => nameChanged.value || addressChanged.value || scheduleChanged.value || routeChanged.value,
)
/** 服务商响应头以小时为单位，旧数据不足整小时时仍按实际分钟展示。 */
const recommendation = computed(() => {
  const value = target.value?.serverMinutes
  if (!value) return ''
  if (value % 60) return t(`服务商建议每 ${value} 分钟更新一次。`, `Suggested interval: ${value} min.`)
  return t(`服务商建议每 ${value / 60} 小时更新一次。`, `Suggested interval: ${value / 60} h.`)
})

/** 右键、键盘和更多按钮定位同一菜单。在视口边界处优先向左或向上展开。 */
async function open(event: MouseEvent | KeyboardEvent, profile: Subscription) {
  if (store.busy) return
  id.value = profile.id
  const anchor = (event.currentTarget as HTMLElement).getBoundingClientRect()
  const byPointer = event instanceof MouseEvent && event.type === 'contextmenu' && event.clientX > 0
  const x = byPointer ? event.clientX : anchor.right
  const y = byPointer ? event.clientY : anchor.bottom
  const panel = menu.value!
  await nextTick()
  panel.showPopover()
  panel.style.left =
    Math.max(8, Math.min(x, document.documentElement.clientWidth - panel.offsetWidth - 8)) + 'px'
  panel.style.top = Math.max(8, Math.min(y, window.innerHeight - panel.offsetHeight - 8)) + 'px'
  requestAnimationFrame(() => panel.querySelector<HTMLButtonElement>('button:enabled')?.focus())
}

/** 在菜单里的可用项之间循环移动键盘焦点。 */
function move(step: number) {
  const items = Array.from(menu.value!.querySelectorAll<HTMLButtonElement>('button:enabled'))
  if (!items.length) return
  const index = items.findIndex((item) => item === document.activeElement)
  items[(index + step + items.length) % items.length].focus()
}

/** 关闭窗口时丢掉链接，过期的读取结果不再填回输入框。 */
function clearSecret() {
  session++
  link.value = ''
  original.value = ''
  visible.value = false
  pending.value = false
}

/** 打开订阅时重置网络和周期草稿。地址按需读取，取消不写回。 */
async function configure(profile: Subscription) {
  menu.value?.hidePopover()
  clearSecret()
  const current = session
  id.value = profile.id
  name.value = profile.name
  route.value = profile.route
  period.value = profile.customMinutes === null ? 'follow' : profile.customMinutes ? 'custom' : 'off'
  // 仅作为主动选择自定义时的初始输入，不给跟随模式添加默认周期。
  minutes.value = profile.customMinutes || profile.serverMinutes || 60
  error.value = ''
  pending.value = profile.source === 'url'
  dialog.value?.showModal()
  await nextTick()
  dialog.value?.querySelector<HTMLInputElement>('#profile-name')?.focus()
  if (profile.source !== 'url') return
  try {
    const url = await client<string>({ action: 'shareLink', id: profile.id })
    if (current !== session) return
    link.value = url
    original.value = url
  } catch (e) {
    if (current === session) error.value = e instanceof Error ? e.message : t('读取失败')
  } finally {
    if (current === session) pending.value = false
  }
}

/** 仅提交变更的字段，更新方式和周期可以单独修改，不重发原链接。 */
async function save() {
  const profile = target.value
  if (!profile || saving.value || pending.value) return
  const nextName = name.value.trim()
  if (!nextName) {
    error.value = t('请填写订阅名称')
    return
  }
  const nextAddress = link.value.trim()
  if (addressChanged.value && !nextAddress) {
    error.value = t('请粘贴订阅链接')
    return
  }
  const interval = draftMinutes.value
  if (
    profile.source === 'url' &&
    period.value === 'custom' &&
    interval !== null &&
    (!Number.isSafeInteger(interval) || interval < 1)
  ) {
    error.value = t('请输入正整数分钟数')
    return
  }
  if (!changed.value) {
    dialog.value?.close()
    return
  }
  saving.value = true
  try {
    await store.updateProfile({
      id: profile.id,
      ...(nameChanged.value ? { name: nextName } : {}),
      ...(addressChanged.value ? { original: original.value, address: nextAddress } : {}),
      ...(routeChanged.value ? { route: route.value } : {}),
      ...(scheduleChanged.value ? { minutes: interval } : {}),
    })
    dialog.value?.close()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('保存失败，请重试')
  } finally {
    saving.value = false
  }
}

/** 立即关闭浮层，避免后续点击触发卡片的双击切换。 */
function run(action: 'activate' | 'refresh') {
  menu.value?.hidePopover()
  if (!target.value) return
  if (action === 'activate') void store.config.set('activeProfile', target.value.id)
  else void store.refresh(target.value.id)
}

/** 使用右键或更多菜单锁定的订阅，不依赖当前激活的卡片。 */
function fileAction(mode: 'edit' | 'delete' | 'share') {
  menu.value?.hidePopover()
  if (target.value) void files.value?.open(mode, target.value)
}

/** 异常项不能打开普通菜单，仍通过原有确认弹窗删除本机副本。 */
function removeUnavailable(row: Pick<Subscription, 'id' | 'name' | 'source'>) {
  void files.value?.open('delete', row)
}

defineExpose({ open, configure, removeUnavailable })
</script>
<template>
  <div
    ref="menu"
    popover="auto"
    class="subscription-menu"
    role="menu"
    :aria-label="t('订阅操作')"
    @keydown.down.prevent="move(1)"
    @keydown.up.prevent="move(-1)"
  >
    <template v-if="target">
      <!-- 菜单锁定当前右键的订阅，避免多份订阅时点错。 -->
      <p class="menu-name" :title="target.name">{{ target.name }}</p>
      <button
        v-if="target.id !== store.activeId"
        role="menuitem"
        @click="run('activate')"
      >
        <CheckCircle2 />{{ t('切换到此订阅') }}
      </button>
      <hr v-if="target.id !== store.activeId" />
      <template v-if="target.source === 'url'">
        <button role="menuitem" @click="run('refresh')"><RefreshCw />{{ t('立即更新') }}</button>
        <hr />
      </template>
      <button role="menuitem" @click="configure(target)"><Settings2 />{{ t('订阅设置') }}</button>
      <button role="menuitem" @click="preview">
        <FileSearch />{{ t('配置预览', 'Configuration preview') }}
      </button>
      <button role="menuitem" @click="fileAction('edit')"><FileCode2 />{{ t('编辑本地 YAML') }}</button>
      <button role="menuitem" @click="fileAction('share')"><Share2 />{{ t('分享订阅') }}</button>
      <hr />
      <button class="remove" role="menuitem" @click="fileAction('delete')">
        <Trash2 />{{ t('删除订阅') }}
      </button>
    </template>
  </div>
  <SubscriptionFiles ref="files" />
  <ConfigPreview v-if="previewId" :id="previewId" standalone @close="previewId = ''" />
  <dialog
    ref="dialog"
    aria-labelledby="settings-heading"
    class="schedule-dialog"
    @close="clearSecret"
    @cancel="saving && $event.preventDefault()"
  >
    <form v-if="target" @submit.prevent="save">
      <header>
        <Settings2 :size="21" />
        <h2 id="settings-heading">{{ t('订阅设置') }}</h2>
        <button type="button" class="iconbtn" :aria-label="t('关闭窗口')" @click="dialog?.close()">
          <X :size="19" />
        </button>
      </header>
      <label class="stack" for="profile-name"
        >{{ t('订阅名称') }}
        <input
          id="profile-name"
          v-model="name"
          autocomplete="off"
          :readonly="saving"
          @input="error = ''"
        />
      </label>
      <template v-if="target.source === 'url'">
        <label class="caption" for="profile-update-url">{{ t('订阅链接') }}</label>
        <div v-if="original" class="link-line">
          <input
            id="profile-update-url"
            v-model="link"
            :type="visible ? 'text' : 'password'"
            :readonly="saving"
            :placeholder="t('请粘贴订阅链接')"
            autocomplete="off"
            autocorrect="off"
            autocapitalize="off"
            spellcheck="false"
            @input="error = ''"
          />
          <button
            type="button"
            class="iconbtn"
            :aria-label="visible ? t('隐藏链接') : t('显示链接')"
            @click="visible = !visible"
          >
            <component :is="visible ? EyeOff : Eye" :size="17" />
          </button>
        </div>
        <p v-else-if="pending" role="status">{{ t('正在读取…') }}</p>
        <p v-if="addressChanged" class="note">
          {{ t('下次更新将使用新地址，当前配置和本地增强保持不变。') }}
        </p>
        <UpdateRoutePicker v-model="route" :disabled="saving" @update:model-value="error = ''" />
        <fieldset class="update-period" :disabled="saving">
          <legend>{{ t('自动更新') }}</legend>
          <div class="segments">
            <button
              v-for="item in periods"
              :key="item.id"
              type="button"
              :aria-pressed="period === item.id"
              @click="period = item.id; error = ''"
            >
              {{ t(item.label) }}
            </button>
          </div>
          <Transition name="bee-fold">
            <div v-show="period === 'custom'" :inert="period !== 'custom'">
              <div>
                <label for="auto-interval">
                  {{ t('自动更新间隔') }}
                  <span class="interval">
                    <input
                      id="auto-interval"
                      v-model="minutes"
                      type="number"
                      step="1"
                      min="1"
                      :disabled="period !== 'custom'"
                      required
                      @input="error = ''"
                    />
                    {{ t('分钟') }}
                  </span>
                </label>
              </div>
            </div>
          </Transition>
          <p class="hint" aria-live="polite">
            <span :key="period">
              <template v-if="period === 'off'">{{ t('仅在手动点击更新时下载订阅。') }}</template>
              <template v-else-if="period === 'follow' && !target.serverMinutes">
                {{ t('订阅未指定周期，暂不自动更新。') }}
              </template>
              <template v-else>
                {{ recommendation }}
                {{
                  route === 'bee'
                    ? t('到期时若 Bee 代理不可用，待内核运行且本机 HTTP 或混合端口可用后补更新一次。')
                    : t('应用运行时自动更新，启动时检查是否已到期。')
                }}
              </template>
            </span>
          </p>
        </fieldset>
      </template>
      <p v-if="error" role="alert">{{ error }}</p>
      <footer>
        <Button type="button" variant="outline" @click="dialog?.close()">{{ t('取消') }}</Button>
        <button
          class="save"
          type="submit"
          :disabled="saving || pending || !name.trim() || !changed"
        >
          {{ t('保存') }}
        </button>
      </footer>
    </form>
  </dialog>
</template>
<style scoped>
.subscription-menu,
.schedule-dialog {
  color: var(--ink);
  background: var(--card);
  border: 1px solid var(--line);
  box-shadow:
    0 12px 48px #13235625,
    0 2px 6px #13235610;
}
.subscription-menu {
  position: fixed;
  inset: auto;
  margin: 0;
  padding: 5px;
  border-radius: 12px;
  width: max-content;
  min-width: 186px;
}
.subscription-menu button,
header,
label,
footer,
.interval {
  display: flex;
  align-items: center;
  gap: 9px;
}
.menu-name {
  margin: 4px 12px 6px;
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--quiet);
  font-size: 12px;
  font-weight: 600;
}
.subscription-menu button {
  width: 100%;
  padding: 9px 12px;
  border-radius: 8px;
  font-size: 13px;
  color: var(--body);
}
.subscription-menu svg {
  width: 16px;
  height: 16px;
}
.subscription-menu button:enabled:is(:hover, :focus-visible) {
  background: var(--tint);
  color: var(--brand);
  outline: none;
}
.subscription-menu hr {
  margin: 4px 8px;
  border-color: var(--line);
}
.subscription-menu .remove,
.subscription-menu .remove:enabled:is(:hover, :focus-visible) {
  color: #e15161;
}
.schedule-dialog {
  margin: auto;
  width: 460px;
  max-width: 90vw;
  border-radius: var(--r);
  padding: 24px;
}
.schedule-dialog::backdrop {
  background: #111a373f;
  backdrop-filter: blur(3px);
}
header > svg {
  color: var(--brand);
}
.iconbtn {
  margin-left: auto;
}
label,
.link-line {
  justify-content: space-between;
}
label.stack {
  align-items: stretch;
  flex-direction: column;
  gap: 8px;
  margin: 17px 0 4px;
}
.note {
  margin: 8px 0 0;
  color: var(--quiet);
  font-size: 12px;
}
label.caption {
  margin-top: 17px;
}
.link-line {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
}
.link-line input {
  flex: 1;
  min-width: 0;
  width: auto;
}
.link-line .iconbtn {
  flex: none;
  margin-left: 0;
}
label.stack input,
.link-line input {
  text-align: left;
}
label.stack input {
  width: 100%;
}
.interval {
  color: var(--quiet);
  font-size: 13px;
}
input {
  width: 98px;
  background: var(--subtle);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: 8px;
  text-align: right;
  padding: 7px 10px;
}
[role='status'] {
  color: var(--quiet);
  font-size: 12px;
}
input:disabled {
  opacity: 0.45;
}
.update-period {
  --fold-time: .18s;
  min-width: 0;
  margin-top: 17px;
}
label.stack, label.caption, legend {
  font-weight: 550;
}
legend {
  margin-bottom: 7px;
}
.update-period label {
  margin-top: 13px;
  font-size: 13px;
}
.hint {
  color: var(--quiet);
  font-size: 12px;
  margin-top: 8px;
}
@media (prefers-reduced-motion: no-preference) {
  .update-period .hint > span { display: block; animation: period-hint .2s ease-out; }
}
@keyframes period-hint { from { opacity: 0; transform: translateY(3px); } }
footer {
  justify-content: flex-end;
  margin-top: 22px;
}
.save {
  padding: 8px 21px;
  color: #fff;
  background: #525ff1;
  border-radius: 10px;
  font-size: 13px;
}
[role='alert'] {
  color: #e15161;
}
</style>
