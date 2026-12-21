<script setup lang="ts">
import { t } from '@/lib/i18n'
import { computed, nextTick, ref, shallowRef } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import {
  Copy,
  Download,
  Eye,
  EyeOff,
  FileCode2,
  FileText,
  Link2,
  QrCode,
  Share2,
  Trash2,
  X,
} from '@lucide/vue'
import { QrcodeCanvas } from 'qrcode.vue'
import { Button } from '@/components/ui/button'
import { client } from '@/services/client'
import type { Subscription } from '@/types/subscription'
import { useSubscriptionStore } from './store'

const store = useSubscriptionStore()
const actions = {
  address: { title: '修改订阅地址', icon: Link2 },
  edit: { title: '编辑本地 YAML', icon: FileCode2 },
  share: { title: '分享订阅', icon: Share2 },
  delete: { title: '删除订阅', icon: Trash2 },
}
const tabs = [
  { key: 'link', name: '链接', icon: Link2 },
  { key: 'qr', name: '二维码', icon: QrCode },
  { key: 'file', name: '文件', icon: FileText },
] as const
const dialog = ref<HTMLDialogElement>()
const profile = shallowRef<Subscription>()
const mode = ref<keyof typeof actions>('edit')
const tab = ref<(typeof tabs)[number]['key']>('link')
const original = ref('')
const content = ref('')
const link = ref('')
const visible = ref(false)
const message = ref('')
const error = ref('')
const pending = ref(false)
const submitting = ref(false)
const addressInput = ref<HTMLInputElement>()
const canSave = computed(() => {
  if (pending.value || submitting.value) return false
  if (mode.value === 'address') return !!original.value && !!link.value.trim() && link.value.trim() !== original.value
  if (mode.value === 'edit') return !!original.value && content.value !== original.value
  return mode.value === 'delete'
})
const nextName = computed(() => {
  const i = store.profiles.findIndex((p) => p.id === profile.value?.id)
  return store.profiles.length > 1 ? (store.profiles[i + 1] ?? store.profiles[0]).name : ''
})
let session = 0

/** 弹窗关闭即释放原文、链接和二维码，过期请求不得重新填入内容。 */
function reset() {
  session++
  profile.value = undefined
  original.value = ''
  content.value = ''
  link.value = ''
  visible.value = false
  pending.value = false
  submitting.value = false
  error.value = ''
  message.value = ''
}

/** 编辑和分享按需获取对应内容，删除确认界面无需读取任何节点密钥。 */
async function open(action: keyof typeof actions, row: Subscription) {
  reset()
  const current = session
  profile.value = row
  mode.value = action
  tab.value = row.source === 'file' ? 'file' : 'link'
  pending.value = action === 'edit' || action === 'address' || (action === 'share' && row.source === 'url')
  await nextTick()
  dialog.value?.showModal()
  if (!pending.value) return
  try {
    if (action === 'edit') {
      const raw = await store.readYaml(row.id)
      if (current === session) {
        original.value = raw
        content.value = raw
      }
    } else {
      const url = await client<string>({ action: 'shareLink', id: row.id })
      if (current !== session) return
      link.value = url
      if (action === 'address') {
        original.value = url
        await nextTick()
        if (current === session) {
          addressInput.value?.focus()
          addressInput.value?.select()
        }
      }
    }
  } catch (e) {
    if (current === session) error.value = e instanceof Error ? e.message : t('读取失败')
  } finally {
    if (current === session) pending.value = false
  }
}

/** 地址和 YAML 分别保存，原值由后端核对，失败时保留输入以便修正。 */
async function commit() {
  const row = profile.value
  if (!row || !canSave.value) return
  submitting.value = true
  error.value = ''
  try {
    if (mode.value === 'address') await store.updateAddress(row.id, original.value, link.value.trim())
    else if (mode.value === 'delete') await store.changeProfile({ action: 'delete', id: row.id })
    else
      await store.changeProfile({
        action: 'saveYaml',
        id: row.id,
        original: original.value,
        content: content.value,
      })
    dialog.value?.close()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('操作失败，请重试')
  } finally {
    submitting.value = false
  }
}

/** 分享方式切换时重新遮盖链接，清除上一次操作提示。 */
function selectTab(next: typeof tab.value) {
  tab.value = next
  visible.value = false
  message.value = ''
  error.value = ''
}

/** 由用户点击触发复制。浏览器未授权时仍可手动选中链接。 */
async function copy() {
  try {
    await navigator.clipboard.writeText(link.value)
    message.value = t('链接已复制')
  } catch {
    error.value = t('无法写入剪贴板，请手动复制链接')
  }
}

/** 桌面端使用系统保存窗口，浏览器开发环境使用本机 Blob，不经过上传服务。 */
async function download() {
  const row = profile.value
  if (!row || submitting.value) return
  submitting.value = true
  error.value = ''
  message.value = ''
  try {
    if (isTauri()) {
      if (await client<boolean>({ action: 'exportYaml', id: row.id })) message.value = t('文件已保存')
    } else {
      const file = await store.readYaml(row.id)
      const a = document.createElement('a')
      a.href = URL.createObjectURL(new Blob([file], { type: 'application/yaml' }))
      a.download = row.name.replace(/[\\/:*?"<>|]/g, '_') + '.yml'
      a.click()
      setTimeout(() => URL.revokeObjectURL(a.href), 1000)
      message.value = t('已开始下载')
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('无法导出文件')
  } finally {
    submitting.value = false
  }
}
defineExpose({ open })
</script>
<template>
  <dialog
    ref="dialog"
    class="file-dialog"
    :class="{ wide: mode === 'edit' }"
    aria-labelledby="file-heading"
    @close="reset"
    @cancel="submitting && $event.preventDefault()"
  >
    <template v-if="profile">
      <header>
        <component :is="actions[mode].icon" :size="21" />
        <h2 id="file-heading">{{ t(actions[mode].title) }}</h2>
        <button
          :aria-label="t('关闭窗口')"
          class="iconbtn"
          :disabled="submitting"
          @click="dialog?.close()"
        >
          <X :size="18" />
        </button>
      </header>
      <p class="file-name">{{ profile.name }}</p>
      <template v-if="mode === 'delete'">
        <p>
          {{ t('将删除此订阅的本机副本、节点选择和本地设置。')
          }}{{ profile.source === 'file' ? t('最初导入的文件会保留。') : t('不影响服务商端的订阅。') }}
        </p>
        <p v-if="profile.id === store.activeId" class="note">
          {{
            nextName
              ? t(
                  '删除后切换到「' + nextName + '」。',
                  'After deletion, the app will switch to “' + nextName + '”.',
                )
              : t('删除后将回到导入页。')
          }}
        </p>
      </template>
      <template v-else-if="mode === 'address'">
        <template v-if="original">
          <label for="profile-update-url">{{ t('订阅链接') }}</label>
          <div class="link-line address-line">
            <input
              id="profile-update-url"
              ref="addressInput"
              v-model="link"
              :type="visible ? 'text' : 'password'"
              :readonly="submitting"
              :placeholder="t('请粘贴订阅链接')"
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              spellcheck="false"
              @input="error = ''"
              @keydown.enter.prevent="commit"
            />
            <button type="button" class="iconbtn" :aria-label="visible ? t('隐藏链接') : t('显示链接')"
              @click="visible = !visible">
              <component :is="visible ? EyeOff : Eye" :size="17" />
            </button>
          </div>
          <p class="note">{{ t('下次更新将使用新地址，当前配置和本地增强保持不变。') }}</p>
        </template>
      </template>
      <template v-else-if="mode === 'edit'">
        <p class="note">
          {{
            profile.source === 'url'
              ? t('订阅更新会覆盖此处的直接修改。需要保留的选项请在“设置”里修改。')
              : t('仅编辑 Clash Bee 中的副本，原文件保持不变。')
          }}
        </p>
        <textarea
          v-if="!pending && original"
          v-model="content"
          :aria-label="t('本地 YAML 内容')"
          spellcheck="false"
          autocorrect="off"
          autocapitalize="off"
          autocomplete="off"
          wrap="off"
          :readonly="submitting"
        ></textarea>
      </template>
      <template v-else>
        <div class="segments" role="group" :aria-label="t('分享方式')">
          <button
            v-for="item of tabs"
            :key="item.key"
            :aria-pressed="tab === item.key"
            :disabled="(profile.source === 'file' && item.key !== 'file') || submitting"
            @click="selectTab(item.key)"
          >
            <component :is="item.icon" :size="15" />{{ t(item.name) }}
          </button>
        </div>
        <div v-if="tab === 'file'" class="export">
          <p v-if="profile.source === 'file'" class="note">
            {{ t('本地文件没有在线链接，可直接分享 YAML 文件。') }}
          </p>
          <p>{{ t('导出当前订阅原文，含节点凭据，不含单独保存的本地设置。') }}</p>
          <Button :disabled="submitting" @click="download"><Download />{{ t('导出 YAML 文件') }}</Button>
        </div>
        <template v-else-if="link">
          <div v-if="tab === 'qr'" class="qr">
            <QrcodeCanvas
              :value="link"
              :size="224"
              :margin="4"
              level="M"
              :aria-label="t('订阅二维码')"
            />
          </div>
          <div v-else class="link-line">
            <input
              :value="link"
              :type="visible ? 'text' : 'password'"
              readonly
              :aria-label="t('订阅链接')"
              autocomplete="off"
              @click="($event.target as HTMLInputElement).select()"
            />
            <button
              class="iconbtn"
              :aria-label="visible ? t('隐藏链接') : t('显示链接')"
              @click="visible = !visible"
            >
              <component :is="visible ? EyeOff : Eye" :size="17" />
            </button>
            <Button @click="copy"><Copy />{{ t('复制链接') }}</Button>
          </div>
          <p class="note">{{ t('链接和二维码都能访问订阅，请只分享给可信的人。') }}</p>
        </template>
      </template>
      <p v-if="pending" role="status">{{ t('正在读取…') }}</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-if="message" role="status">{{ message }}</p>
      <footer v-if="mode !== 'share'">
        <Button variant="outline" :disabled="submitting" @click="dialog?.close()">{{
          t('取消')
        }}</Button>
        <Button
          :class="{ danger: mode === 'delete', 'save-address': mode === 'address' }"
          :disabled="!canSave"
          @click="commit"
          >{{ mode === 'delete' ? t('确认删除') : mode === 'address' ? t('保存地址') : t('保存配置') }}</Button
        >
      </footer>
    </template>
  </dialog>
</template>
<style scoped>
.file-dialog {
  margin: auto;
  padding: 24px;
  width: 460px;
  max-width: 92vw;
  max-height: 92vh;
  color: var(--ink);
  background: var(--card);
  border-radius: var(--r);
  border: 1px solid var(--line);
  box-shadow: 0 12px 48px #13235625;
}
.file-dialog.wide {
  width: 860px;
}
.file-dialog::backdrop {
  background: #111a374d;
  backdrop-filter: blur(3px);
}
header,
footer,
.link-line,
.segments button {
  display: flex;
  align-items: center;
  gap: 9px;
}
header > svg {
  color: var(--brand);
}
header button {
  margin-left: auto;
}
footer {
  justify-content: flex-end;
  margin-top: 20px;
}
.file-name,
.note {
  color: var(--quiet);
  font-size: 13px;
  overflow-wrap: anywhere;
}
.file-name {
  margin: 4px 0 16px;
}
.note {
  margin: 10px 0;
}
textarea,
input {
  font:
    13px/1.65 Consolas,
    'Cascadia Mono',
    monospace;
  color: var(--ink);
  background: var(--subtle);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 12px;
}
textarea {
  width: 100%;
  height: 50vh;
  resize: vertical;
  tab-size: 2;
}
input {
  min-width: 0;
  flex: 1;
}
.segments button {
  justify-content: center;
  gap: 6px;
}
.segments button:disabled {
  opacity: 0.5;
  cursor: default;
}
.link-line,
.export,
.qr {
  margin: 20px 0;
}
.address-line {
  margin: 7px 0 12px;
}
.address-line input {
  padding: 9px 12px;
}
.file-dialog footer button.save-address {
  color: #fff;
  background: var(--ocean-blue);
}
.save-address:enabled:hover {
  filter: brightness(1.08);
}
.qr {
  display: grid;
  place-items: center;
}
.export button {
  margin-top: 16px;
}
.danger {
  background: #cc3548;
  color: white;
}
.danger:hover {
  background: #b22c3d;
}
[role='alert'] {
  color: #e15161;
  margin-top: 10px;
}
[role='status'] {
  color: var(--positive);
  margin-top: 10px;
}
</style>
