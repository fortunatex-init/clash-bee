<script setup lang="ts">
import {
  FileLock2,
  FolderOpen,
  LoaderCircle,
  RefreshCw,
  X,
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
import {
  maintenance, resetPrompt, beginUpdate, updating, progress, progressText, updateError,
  portableSaved, usesInstaller, isPortable, updateAction, type Release,
} from './updates'
import type { UpdateSettings } from '@/types/globalConfig'

/** 确认只携带名称和本机文件指纹，订阅地址和配置不会回传前端。 */
interface Inspection {
  revision: string
  created: number
  profiles: { name: string; replace: boolean }[]
}
// 由全局布局按需挂载，设置页与启动提醒共用一个原生弹窗。
const request = maintenance.value!
const task = request.task
const { notify } = useNotice()
const store = useSubscriptionStore()
const traffic = useTraffic()
const native = isTauri()
const preferences = ref<UpdateSettings>()
const release = ref<Release | undefined>(request.release)
const modal = ref<HTMLDialogElement>()
const password = ref('')
const repeated = ref('')
const input = ref<File>()
const inspection = ref<Inspection>()
const error = ref('')
const pending = ref(false)
const locked = computed(() => pending.value || updating.value)
// 与原生更新进度约定一致。只在阶段变化时切换提示，下载数字更新不反复闪烁。
const updatePhase = computed(() => {
  if (progress.value > 100) return 'install'
  if (progress.value === 100) return 'verify'
  return progress.value ? 'download' : 'prepare'
})
const title = computed(
  () =>
    ({
      update: t('客户端更新', 'Client updates'),
      backup: t('创建加密备份', 'Create encrypted backup'),
      restore: t('恢复备份', 'Restore backup'),
    })[task],
)
const replaced = computed(() => inspection.value?.profiles.filter((p) => p.replace).length ?? 0)
// 仅桌面端且确有本机安装包时，才把主操作切换为更新。
const installable = computed(() => native && release.value?.available && !!release.value.asset)
const primary = computed(() => {
  if (task === 'update') {
    if (updateError.value) return t('重试', 'Retry')
    if (!preferences.value) return t('重新加载', 'Reload')
    if (installable.value && release.value) return updateAction(release.value)
    return t('检查更新', 'Check for updates')
  }
  if (task === 'backup') return t('导出备份', 'Export backup')
  return inspection.value ? t('确认恢复', 'Confirm restore') : t('预览备份', 'Preview backup')
})
const disabled = computed(() => {
  if (pending.value) return true
  if (task === 'update') return updating.value
  if (task === 'backup') return !password.value || !repeated.value
  return !input.value || !password.value || (!!inspection.value && (traffic.on || store.busy))
})

/** 查询本地版本和更新偏好时不发起网络请求。 */
async function readInfo() {
  preferences.value = await store.config.get('updateSettings')
}
onMounted(async () => {
  modal.value?.showModal()
  if (task !== 'update') return
  pending.value = true
  try {
    await readInfo()
    if (request.release) await beginUpdate(request.release)
  } catch {
    error.value = t('无法读取本地配置')
  } finally {
    pending.value = false
  }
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
  maintenance.value = undefined
  if (task === 'update') resetPrompt()
  reset()
}

/** 用户更改输入后，旧确认不能被复用。 */
function invalidate() {
  error.value = ''
  inspection.value = undefined
  release.value = undefined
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

/** 手动检查不受启动开关限制。没有新版本时留在弹窗内显示结果。 */
async function check() {
  if (!preferences.value) return readInfo()
  if (installable.value && release.value) {
    return beginUpdate(release.value)
  }
  resetPrompt()
  release.value = undefined
  release.value = await client<Release>({ action: 'checkUpdate' })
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
    if (task === 'update') await check()
    else if (task === 'backup') await backup()
    else await restore()
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('本机操作失败')
  } finally {
    pending.value = false
  }
}
</script>
<template>
  <dialog
    ref="modal"
    aria-labelledby="maintenance-title"
    @close="onClosed"
    @cancel="locked && $event.preventDefault()"
  >
    <form @submit.prevent="submit">
      <header>
        <RefreshCw v-if="task === 'update'" /><FileLock2 v-else />
        <h2 id="maintenance-title">{{ title }}</h2>
        <button
          type="button"
          class="dismiss"
          :aria-label="t('关闭', 'Close')"
          :disabled="locked"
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
              <p>{{ preferences.platform }} · {{ preferences.arch }}<template v-if="preferences.portable"> · {{ t('便携版', 'Portable') }}</template></p>
            </div>
          </div>
          <div class="update-row">
            <label for="auto-check">{{ t('自动检查更新', 'Automatically check for updates') }}</label>
            <Switch id="auto-check" :model-value="preferences.automatic" :disabled="locked"
              @update:model-value="saveUpdate({ automatic: $event })" />
          </div>
          <div class="update-row">
            <label for="update-channel">{{ t('更新渠道', 'Update channel') }}</label>
            <select id="update-channel" :value="preferences.channel" :disabled="locked" @change="selectChannel">
              <option value="stable">{{ t('正式版', 'Stable') }}</option>
              <option value="preview">{{ t('预发行版', 'Pre-release') }}</option>
            </select>
          </div>
          <p>{{ preferences.channel === 'preview'
            ? t('接收正式版和预发行版，预发行版可能不稳定。', 'Includes stable and pre-release builds. Pre-releases may be unstable.')
            : t('仅接收正式版。', 'Only stable releases are included.') }}</p>
        </template>
        <p v-else-if="pending">{{ t('正在读取…', 'Loading…') }}</p>
        <div v-if="release" class="result">
          <strong
            >{{
              release.available
                ? t('发现新版本', 'Update available')
                : t('没有可用更新', 'No update available')
            }}
            · {{ release.tag }} · {{ release.prerelease ? t('预发行版', 'Pre-release') : t('正式版', 'Stable') }}</strong
          >
          <div v-if="updating" class="update-progress" role="status" :data-phase="updatePhase">
            <span :key="updatePhase">{{ progressText }}</span>
            <div class="update-track" :style="{ '--percent': Math.min(100, progress) + '%' }">
              <progress :value="progress ? Math.min(100, progress) : undefined" max="100" :aria-label="progressText" />
            </div>
          </div>
          <p v-else-if="portableSaved" role="status">{{ t('便携版已保存。请从托盘退出 Clash Bee，再解压覆盖原目录，保留 data 文件夹。', 'Portable ZIP saved. Quit Clash Bee from the tray, then extract over the old folder. Keep the data folder.') }}</p>
          <p v-else-if="updateError" class="alert" role="alert">{{ updateError }}</p>
          <p v-else-if="release.available">
            {{ !native ? t('请通过 Clash Bee 桌面端打开')
              : installable && isPortable(release) ? t('下载并验证 ZIP 后，请退出客户端再解压覆盖，保留 data 文件夹。', 'After verification, quit and extract the ZIP over the old folder. Keep the data folder.')
              : installable && usesInstaller(release) ? t('验签通过后自动打开安装向导。点击「覆盖安装」更新到原目录。', 'Clash Bee will exit after verification. Select Replace in setup to update in the same folder.')
              : installable ? t('更新完成后将自动重启 Clash Bee。', 'Clash Bee will restart after the update.')
              : t('此版本暂无适用于当前设备的更新包。', 'No update package is available for this device.') }}
          </p>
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
                '仅覆盖相同 ID 的订阅，保留其余订阅。恢复后不会自动启动内核。',
                'Only matching profile IDs are replaced. Other profiles are kept. The core stays stopped.',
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
          <p v-if="traffic.on" class="alert">{{ t('请先在运行概览中停止内核，再恢复备份') }}</p>
        </div>
      </template>
      <p v-if="error" class="alert" role="alert">{{ error }}</p>
      <!-- 仅客户端更新弹窗使用实心底按钮，备份和恢复仍保持原来的描边样式。 -->
      <footer v-if="!updating" :class="{ 'update-actions': task === 'update' }">
        <Button type="button" variant="outline" :disabled="pending" @click="modal?.close()">{{
          t('关闭', 'Close')
        }}</Button>
        <Button v-if="!portableSaved" type="submit" :disabled="disabled"
          ><LoaderCircle v-if="pending" class="spinning" />{{ primary }}</Button
        >
      </footer>
    </form>
  </dialog>
</template>
<style scoped>
header,
footer,
.picker,
h2,
li {
  display: flex;
  align-items: center;
  gap: 10px;
}
p {
  color: var(--quiet);
}
.update-progress {
  display: grid;
  gap: 8px;
  color: var(--brand);
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
.update-progress progress {
  display: block;
  width: 100%;
  height: 8px;
  border: 0;
  border-radius: 999px;
  overflow: hidden;
  accent-color: var(--brand);
}
.update-progress progress::-webkit-progress-bar { background: var(--line); }
.update-progress progress::-webkit-progress-value {
  border-radius: inherit;
  background: linear-gradient(90deg, var(--brand), #43acff);
}
/* 保留原生进度语义和未确定进度样式。验签只使用满条流光，不延迟真实状态切换。 */
@media (prefers-reduced-motion: no-preference) {
  .update-progress span { animation: phase-enter .18s ease-out; }
  .update-track {
    position: relative;
    background: var(--line);
    border-radius: 999px;
    overflow: hidden;
  }
  .update-track::before {
    content: '';
    position: absolute;
    inset: 0 auto 0 0;
    width: var(--percent);
    background: linear-gradient(90deg, var(--brand), #43acff);
    border-radius: inherit;
  }
  [data-phase='download'] .update-track::before { transition: width .17s linear; }
  .update-track progress[value] { opacity: 0; }
  [data-phase='verify'] .update-track::after {
    content: '';
    position: absolute;
    inset: 0;
    background: linear-gradient(105deg, transparent 32%, #ffffff99, transparent 68%);
    animation: verify-sweep .8s ease-in-out infinite alternate;
  }
}
@keyframes phase-enter { from { opacity: .35; transform: translateY(2px); } }
@keyframes verify-sweep {
  from { transform: translateX(-65%); }
  to { transform: translateX(65%); }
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
header svg {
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
.update-actions :deep([data-slot='button']) {
  border-radius: 10px;
  font-weight: 600;
}
.update-actions :deep([data-variant='outline']) {
  background: color-mix(in srgb, var(--tint) 82%, var(--card));
  border-color: color-mix(in srgb, var(--brand) 26%, var(--line));
  color: var(--ink);
  box-shadow: none;
}
.update-actions :deep([data-variant='outline']:hover) {
  background: color-mix(in srgb, var(--tint) 70%, var(--brand) 12%);
  border-color: color-mix(in srgb, var(--brand) 40%, var(--line));
  color: var(--ink);
}
/* 盖过 .shell 里把所有按钮刷成白底的规则，主按钮保持品牌蓝。 */
.update-actions :deep([data-slot='button']:not([data-variant])),
.update-actions :deep([data-variant='default']) {
  background: var(--brand);
  border-color: color-mix(in srgb, var(--brand) 82%, #000);
  color: #fff;
  box-shadow:
    0 1px 0 #ffffff33 inset,
    0 6px 14px color-mix(in srgb, var(--brand) 28%, transparent);
}
.update-actions :deep([data-slot='button']:not([data-variant]):hover),
.update-actions :deep([data-variant='default']:hover) {
  background: color-mix(in srgb, var(--brand) 88%, #000);
  color: #fff;
}
:global(.shell.dark) .update-actions :deep([data-variant='outline']) {
  background: color-mix(in srgb, var(--tint) 70%, var(--card));
  border-color: color-mix(in srgb, var(--brand) 34%, var(--line));
  color: var(--ink);
}
:global(.shell.dark) .update-actions :deep([data-variant='outline']:hover) {
  background: color-mix(in srgb, var(--tint) 88%, var(--brand) 12%);
  color: var(--ink);
}
:global(.shell.dark) .update-actions :deep([data-slot='button']:not([data-variant])),
:global(.shell.dark) .update-actions :deep([data-variant='default']) {
  background: var(--brand);
  border-color: color-mix(in srgb, var(--brand) 78%, #fff);
  color: #0d1730;
  box-shadow: 0 6px 14px color-mix(in srgb, var(--brand) 28%, transparent);
}
:global(.shell.dark) .update-actions :deep([data-slot='button']:not([data-variant]):hover),
:global(.shell.dark) .update-actions :deep([data-variant='default']:hover) {
  background: color-mix(in srgb, var(--brand) 86%, #fff);
  color: #0d1730;
}
</style>
