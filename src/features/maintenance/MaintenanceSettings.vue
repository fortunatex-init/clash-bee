<script setup lang="ts">
import {
  Archive,
  Download,
  FileLock2,
  FolderOpen,
  LoaderCircle,
  RefreshCw,
  RotateCcw,
  X,
  ExternalLink,
} from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { Switch } from '@/components/ui/switch'
import { Button } from '@/components/ui/button'
import { useNotice } from '@/composables/useNotice'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTraffic } from '@/features/traffic/store'
import { eventTime } from '@/features/logs/useLogHistory'
import { t, count } from '@/lib/i18n'
import { client } from '@/services/client'
import { resetPrompt, openReleasePage, type Release } from './updates'
import type { UpdateSettings } from '@/types/globalConfig'

/** 确认只携带名称和本机文件指纹，订阅地址和配置不会回传前端。 */
interface Inspection {
  revision: string
  created: number
  profiles: { name: string; replace: boolean }[]
}
type Task = 'update' | 'backup' | 'restore'
const { notify } = useNotice()
const store = useSubscriptionStore()
const traffic = useTraffic()
const native = isTauri()
const preferences = ref<UpdateSettings>()
const release = ref<Release>()
const modal = ref<HTMLDialogElement>()
const visible = ref(false)
const task = ref<Task>('update')
const password = ref('')
const repeated = ref('')
const input = ref<File>()
const inspection = ref<Inspection>()
const error = ref('')
const pending = ref(false)
const title = computed(
  () =>
    ({
      update: t('客户端更新', 'Client updates'),
      backup: t('创建加密备份', 'Create encrypted backup'),
      restore: t('恢复备份', 'Restore backup'),
    })[task.value],
)
const replaced = computed(() => inspection.value?.profiles.filter((p) => p.replace).length ?? 0)
const published = computed(() =>
  release.value
    ? 'https://github.com/' +
      release.value.repository +
      '/releases/tag/' +
      encodeURIComponent(release.value.tag)
    : '',
)
const primary = computed(() => {
  if (task.value === 'update') {
    if (!preferences.value) return t('重新加载', 'Reload')
    return t('检查更新', 'Check for updates')
  }
  if (task.value === 'backup') return t('导出备份', 'Export backup')
  return inspection.value ? t('确认恢复', 'Confirm restore') : t('预览备份', 'Preview backup')
})
const disabled = computed(() => {
  if (pending.value) return true
  if (task.value === 'update') return false
  if (task.value === 'backup') return !password.value || !repeated.value
  return !input.value || !password.value || (!!inspection.value && (traffic.on || store.busy))
})

/** 查询本地版本和更新偏好时不发起网络请求。 */
async function readInfo() {
  preferences.value = await store.config.get('updateSettings')
}
onMounted(() => {
  void readInfo().catch(() => {
    error.value = t('无法读取本地配置')
  })
})

/** 关闭或更换操作时清空密码、文件引用和预览，不在全局状态保留凭据。 */
function reset() {
  password.value = ''
  repeated.value = ''
  input.value = undefined
  inspection.value = undefined
  error.value = ''
  release.value = undefined
}
/** 清理关闭的弹窗，并撤销输入变化前的版本检查或备份预览。 */
function onClosed() {
  visible.value = false
  reset()
}

/** 用户更改输入后，旧确认不能被复用。 */
function invalidate() {
  error.value = ''
  inspection.value = undefined
  release.value = undefined
}

/** 每次打开弹窗时清空上次操作留下的结果。 */
function show(next: Task) {
  reset()
  task.value = next
  visible.value = true
  modal.value?.showModal()
}

/** 单项改动立即落盘，失败时保留后端上次确认的值。 */
async function saveUpdate(change: Partial<Pick<UpdateSettings, 'automatic' | 'channel'>>) {
  if (pending.value || !preferences.value) return
  pending.value = true
  error.value = ''
  try {
    preferences.value = await store.config.set('updateSettings', change)
    release.value = undefined
    resetPrompt()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('本机操作失败')
  } finally {
    pending.value = false
  }
}

/** 下拉框在写入成功后再应用新选项，避免写入失败时显示错误的渠道。 */
function selectChannel(event: Event) {
  const select = event.target as HTMLSelectElement
  const channel = select.value
  if (!preferences.value || (channel !== 'stable' && channel !== 'preview')) return
  select.value = preferences.value.channel
  void saveUpdate({ channel })
}

/** 手动检查不受启动开关限制。 */
async function check() {
  if (!preferences.value) return readInfo()
  resetPrompt()
  release.value = undefined
  release.value = await client<Release>({ action: 'checkUpdate' })
}

/** 桌面端只允许打开后端验证过的 GitHub 发布页，用户自行选择安装包。 */
async function openRelease() {
  const item = release.value
  if (!item || pending.value) return
  pending.value = true
  try {
    await openReleasePage(item)
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('本机操作失败')
  } finally {
    pending.value = false
  }
}

/** 桌面端原生另存为，网页调试只接收已加密的字符串。 */
async function backup() {
  if (password.value !== repeated.value)
    throw new Error(t('两次输入的密码不一致', 'The passwords do not match.'))
  const result = await client<string | boolean>({ action: 'backup', password: password.value })
  if (!result) return
  if (typeof result === 'string') {
    const link = document.createElement('a')
    link.href = URL.createObjectURL(new Blob([result], { type: 'application/octet-stream' }))
    link.download = 'Clash-Bee-' + new Date().toISOString().slice(0, 10) + '.cbbackup'
    link.click()
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }
  modal.value?.close()
  notify(t('已导出加密备份', 'Encrypted backup exported'))
}

/** 文件或密码改变后作废上次确认。预览和恢复使用同一份用户选择的密文。 */
function choose(ev: Event) {
  input.value = (ev.currentTarget as HTMLInputElement).files?.[0]
  inspection.value = undefined
  error.value = ''
}
/** 预览通过后再次验证同一份文件，确保提交前没有其他改动。 */
async function restore() {
  if (!input.value) return
  const content = await input.value.text()
  const request = { action: 'restore' as const, password: password.value, content }
  if (!inspection.value) {
    inspection.value = await client<Inspection>(request)
    return
  }
  try {
    await client({ ...request, confirmation: inspection.value.revision })
  } catch (e) {
    inspection.value = undefined
    throw e
  }
  reset()
  modal.value?.close()
  await store.load()
  if (!store.failure) notify(t('配置已恢复', 'Configuration restored'))
}

/** 只从表单提交当前操作，待确认阶段禁止隐式重复提交。 */
async function submit() {
  if (pending.value || disabled.value) return
  pending.value = true
  error.value = ''
  try {
    if (task.value === 'update') await check()
    else if (task.value === 'backup') await backup()
    else await restore()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('本机操作失败')
  } finally {
    pending.value = false
  }
}
</script>
<template>
  <section class="panel maintenance-settings" :aria-label="t('更新与备份', 'Updates and backups')">
    <div class="manage-row">
      <h2 class="settings-heading">
        <RefreshCw aria-hidden="true" />
        <span>{{ t('客户端更新', 'Client updates') }}
          <small v-if="preferences">{{ t('当前版本', 'Installed') }} v{{ preferences.current }}</small>
        </span>
      </h2>
      <Button variant="outline" @click="show('update')">
        {{ t('检查更新', 'Check for updates') }}
      </Button>
    </div>
    <div class="manage-row">
      <h2 class="settings-heading"><Archive aria-hidden="true" />{{ t('备份与恢复', 'Backups') }}</h2>
      <div class="backup-actions">
        <Button variant="outline" @click="show('backup')"><Download />{{ t('备份', 'Back up') }}</Button>
        <Button variant="outline" @click="show('restore')"><RotateCcw />{{ t('恢复', 'Restore') }}</Button>
      </div>
    </div>
  </section>
  <dialog
    ref="modal"
    aria-labelledby="maintenance-title"
    @close="onClosed"
    @cancel="pending && $event.preventDefault()"
  >
    <form v-if="visible" @submit.prevent="submit">
      <header>
        <RefreshCw v-if="task === 'update'" /><FileLock2 v-else />
        <h2 id="maintenance-title">{{ title }}</h2>
        <button
          type="button"
          class="dismiss"
          :aria-label="t('关闭', 'Close')"
          :disabled="pending"
          @click="modal?.close()"
        >
          <X :size="20" />
        </button>
      </header>
      <template v-if="task === 'update'">
        <template v-if="preferences">
          <div class="update-version">
            <img src="/bee.svg" width="36" height="36" alt="" />
            <div>
              <strong>Clash Bee v{{ preferences.current }}</strong>
              <p>{{ preferences.platform }} · {{ preferences.arch }}</p>
            </div>
          </div>
          <div class="update-row">
            <label for="auto-check">{{ t('自动检查更新', 'Automatically check for updates') }}</label>
            <Switch id="auto-check" :model-value="preferences.automatic" :disabled="pending"
              @update:model-value="saveUpdate({ automatic: $event })" />
          </div>
          <div class="update-row">
            <label for="update-channel">{{ t('更新渠道', 'Update channel') }}</label>
            <select id="update-channel" :value="preferences.channel" :disabled="pending" @change="selectChannel">
              <option value="stable">{{ t('稳定版', 'Stable') }}</option>
              <option value="preview">{{ t('预发行版', 'Pre-release') }}</option>
            </select>
          </div>
          <p>{{ preferences.channel === 'preview'
            ? t('接收稳定版和预发行版，预发行版可能不稳定。', 'Includes stable and pre-release builds. Pre-releases may be unstable.')
            : t('仅接收稳定版。', 'Only stable releases are included.') }}</p>
        </template>
        <p v-else>{{ t('无法读取本地配置') }}</p>
        <div v-if="release" class="result">
          <strong
            >{{
              release.available
                ? t('发现新版本', 'Update available')
                : t('没有可用更新', 'No update available')
            }}
            · {{ release.tag }} · {{ release.prerelease ? t('预发行版', 'Pre-release') : t('稳定版', 'Stable') }}</strong
          >
          <p v-if="release.available">
            {{
              release.asset ??
              t(
                '未匹配到此设备的安装包，请在发布页核对。',
                'No matching installer found. Check the release page.',
              )
            }}
          </p>
          <button v-if="native" type="button" class="link" :disabled="pending" @click="openRelease">
            {{ t('前往发布页下载', 'Open release page') }}<ExternalLink :size="14" />
          </button>
          <a v-else class="link" :href="published" target="_blank" rel="noopener noreferrer"
            >{{ t('前往发布页下载', 'Open release page') }}<ExternalLink :size="14"
          /></a>
        </div>
      </template>
      <template v-else>
        <p>
          {{
            t(
              '包含订阅原文、更新地址、本地增强、节点选择和界面偏好。系统代理、桌面集成、日志和流量历史保留本机状态。',
              'Includes profile files, URLs, overrides, proxy choices and display preferences. System proxy, desktop integration, logs and traffic history stay on this device.',
            )
          }}
        </p>
        <template v-if="task === 'restore'">
          <label class="picker"
            ><FolderOpen :size="18" /><span>{{
              input?.name ?? t('选择备份文件', 'Choose a backup file')
            }}</span
            ><input type="file" accept=".cbbackup" :disabled="pending" @change="choose"
          /></label>
        </template>
        <label
          >{{ t('备份密码', 'Backup password') }}
          <input
            v-model="password"
            :disabled="pending"
            type="password"
            autocomplete="new-password"
            @input="invalidate"
          />
        </label>
        <template v-if="task === 'backup'">
          <label
            >{{ t('确认密码', 'Confirm password')
            }}<input
              v-model="repeated"
              :disabled="pending"
              type="password"
              autocomplete="new-password"
              @input="error = ''"
          /></label>
          <p>
            {{
              t(
                '请妥善保管密码，遗失后无法解密备份。',
                'Keep your password safe. It cannot be recovered.',
              )
            }}
          </p>
        </template>
        <div v-else-if="inspection" class="result">
          <small>{{ t('备份时间', 'Created') }} · {{ eventTime(inspection.created * 1000) }}</small>
          <strong
            >{{ count(inspection.profiles.length, '订阅') }} · {{ t('覆盖', 'Replace') }}
            {{ replaced }} · {{ t('新增', 'Add') }} {{ inspection.profiles.length - replaced }}</strong
          >
          <p>
            {{
              t(
                '仅覆盖相同 ID 的订阅，保留其余订阅。恢复后不会自动连接。',
                'Only matching profile IDs are replaced. Other profiles are kept. The proxy stays off.',
              )
            }}
          </p>
          <ul>
            <li v-for="(row, i) in inspection.profiles" :key="i">
              <span>{{ row.name }}</span><b>{{
                row.replace ? t('覆盖', 'Replace') : t('新增', 'Add')
              }}</b>
            </li>
          </ul>
          <p v-if="traffic.on" class="alert">{{ t('请先关闭 Clash Bee 代理再恢复备份') }}</p>
        </div>
      </template>
      <p v-if="error" class="alert" role="alert">{{ error }}</p>
      <footer>
        <Button type="button" variant="outline" :disabled="pending" @click="modal?.close()">{{
          t('关闭', 'Close')
        }}</Button>
        <Button type="submit" :disabled="disabled"
          ><LoaderCircle v-if="pending" class="spinning" />{{ primary }}</Button
        >
      </footer>
    </form>
  </dialog>
</template>
<style scoped>
.manage-row,
.backup-actions,
header,
footer,
.picker,
.link,
h2,
li {
  display: flex;
  align-items: center;
  gap: 10px;
}
.maintenance-settings {
  grid-column: 1 / -1;
  display: grid;
  grid-template-columns: subgrid;
  padding: 11px 0;
}
.manage-row {
  padding-inline: var(--settings-pad);
  position: relative;
  justify-content: space-between;
  flex-wrap: wrap;
}
.manage-row + .manage-row::before {
  content: '';
  position: absolute;
  left: calc(var(--settings-gap) / -2);
  width: 1px;
  height: 100%;
  background: var(--divider);
}
.manage-row small {
  display: block;
  font-weight: 450;
}
@container settings (max-width: 760px) {
  .maintenance-settings {
    row-gap: 12px;
  }
  .manage-row + .manage-row {
    border-top: 1px solid var(--divider);
    padding-top: 12px;
  }
  .manage-row + .manage-row::before {
    display: none;
  }
}
small,
p {
  color: var(--quiet);
}
small {
  font-size: 12px;
}
dialog {
  width: 485px;
  max-width: 92vw;
  max-height: 92vh;
  margin: auto;
  border: 1px solid var(--line);
  border-radius: var(--r);
  background: var(--card);
  color: var(--ink);
  box-shadow: 0 12px 48px #13235625;
}
dialog::backdrop {
  background: #111a374d;
  backdrop-filter: blur(3px);
}
form {
  padding: 24px;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 16px;
  font-size: 14px;
}
header svg,
.link {
  color: var(--brand);
}
header h2 {
  font-size: 18px;
}
.dismiss {
  margin-left: auto;
  padding: 5px;
}
.dismiss svg {
  color: var(--quiet);
}
p {
  font-size: 13px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
label {
  display: grid;
  gap: 7px;
}
.update-version, .update-row {
  display: flex;
  align-items: center;
  gap: 12px;
}
.update-version {
  padding: 14px;
  background: var(--subtle);
  border-radius: 12px;
}
.update-version p { text-transform: capitalize; }
.update-row { justify-content: space-between; min-height: 32px; }
.update-row select {
  min-width: 128px;
  padding: 7px 10px;
  border-radius: 9px;
  background: var(--subtle);
  color: var(--ink);
  border: 1px solid var(--line);
}
input,
.result,
.picker {
  width: 100%;
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 10px 12px;
  background: var(--subtle);
  color: var(--ink);
}
select:focus-visible,
input:focus-visible,
.picker:focus-within {
  outline: 2px solid var(--brand);
  outline-offset: 1px;
}
.picker {
  position: relative;
  color: var(--brand);
}
.picker input {
  position: absolute;
  inset: 0;
  opacity: 0;
  cursor: pointer;
}
.picker span,
li span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.result {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 8px;
  overflow-wrap: anywhere;
}
ul {
  overflow: auto;
  max-height: 138px;
}
li {
  justify-content: space-between;
  line-height: 26px;
  font-size: 13px;
}
li b {
  color: var(--brand);
  font-weight: 500;
  flex-shrink: 0;
}
.alert {
  color: #dc455b;
}
footer {
  justify-content: flex-end;
}
</style>
