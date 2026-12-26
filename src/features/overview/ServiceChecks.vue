<script setup lang="ts">
import { computed, defineAsyncComponent, onScopeDispose, reactive, ref, watch } from 'vue'
import {
  Activity,
  Pencil,
  Info,
  CircleCheck,
  CircleDashed,
  CircleAlert,
  LoaderCircle,
  RefreshCw,
  X,
} from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import type { ServiceSite, ServiceSites } from '@/types/globalConfig'
import { serviceItems } from './serviceSites'
import ServiceIcon from '@/components/ServiceIcon.vue'
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'

const store = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const ServiceEditor = defineAsyncComponent(() => import('./ServiceEditor.vue'))
const NetworkDiagnosis = defineAsyncComponent(() => import('./NetworkDiagnosis.vue'))
// 同一弹窗内切换时保留两个页面的结果。关闭时卸载诊断面板，停止接收迟到的结果。
const diagnostics = ref(false)
const visited = ref(false)
const immediate = ref(false)

/** 首页错误旁的入口明确发起诊断，普通页签只展示检查项。 */
function diagnose() {
  immediate.value = true
  diagnostics.value = visited.value = true
  open()
}
defineExpose({ diagnose })

/** 再次打开时保留原有的服务检测默认页。 */
function close() {
  reset()
  editing.value = false
  loadRevision++
  list.value = undefined
  diagnostics.value = visited.value = immediate.value = false
}
const instance = computed(() => store.runtime?.instance)
const list = ref<ServiceSites>()
const editing = ref(false)
const saving = ref(false)
const editError = ref('')
const loadError = ref('')
let loadRevision = 0

/** 列表按需加载，不在进入首页时读取用户自定义网址。 */
async function open() {
  const token = ++loadRevision
  if (!dialog.value?.open) dialog.value?.showModal()
  loadError.value = editError.value = ''
  try {
    const data = await store.config.get('serviceSites')
    if (token === loadRevision) list.value = data
  } catch (e) {
    if (token === loadRevision) loadError.value = e instanceof Error ? e.message : t('无法读取设置')
  }
}

/** 保存成功才更新卡片。未修改网址的项目在排序、改名后保留本轮检测结果。 */
async function save(sites: ServiceSite[]) {
  if (saving.value) return
  saving.value = true
  editError.value = ''
  try {
    const saved = await store.config.set('serviceSites', sites)
    const previous = new Map(list.value?.sites.map(site => [site.id, site.url]))
    const same = new Set(saved.sites.filter(site => previous.get(site.id) === site.url).map(site => site.id))
    for (const id of results.keys()) if (!same.has(id)) results.delete(id)
    list.value = saved
    editing.value = false
    failure.value = ''
  } catch (e) {
    editError.value = e instanceof Error ? e.message : t('无法保存全局设置')
  } finally {
    saving.value = false
  }
}

/** 只翻译未改名的内置服务，用户输入的标题原样展示。 */
const sites = computed(() => serviceItems(list.value))

/** 收到响应时才有耗时。网络错误与站点已响应但拒绝访问分开呈现。 */
type Result = { status: number; ms: number } | { error: 'timeout' | 'unreachable' }
const results = reactive(new Map<string, Result>())
const pending = reactive(new Set<string>())
const batch = ref(false)
const failure = ref('')
let generation = 0

/** 切换实例、模式或关闭弹窗后，丢弃上一轮结果并停止派发剩余请求。 */
function reset() {
  generation++
  results.clear()
  pending.clear()
  failure.value = ''
  batch.value = false
}
watch([() => store.runtime, () => store.activeId], reset)
onScopeDispose(reset)

/** 仅在用户操作后发起请求，不在进入首页时自动访问外部网站。 */
async function check(site: string) {
  const id = instance.value
  if (!id || pending.has(site) || pending.size >= 3) return
  if (!batch.value) failure.value = ''
  const token = generation
  pending.add(site)
  results.delete(site)
  try {
    const data = await client<Result>({ action: 'checkService', site, instance: id })
    if (token === generation) results.set(site, data)
  } catch (error) {
    if (token === generation)
      failure.value = error instanceof Error ? error.message : t('检测失败', 'Check failed')
  } finally {
    if (token === generation) pending.delete(site)
  }
}

/** 最多并发三项，单项失败不阻塞其他服务，内核不可用则停止提交。 */
async function runAll() {
  if (!instance.value || batch.value || pending.size) return
  const token = generation
  batch.value = true
  failure.value = ''
  results.clear()
  const queue = sites.value.map(site => site.id)
  /** 三个工作循环从同一队列取任务，避免单个慢站点拖住整批。 */
  async function next() {
    while (token === generation && !failure.value && queue.length) {
      const site = queue.shift()
      if (site) await check(site)
    }
  }
  await Promise.all([next(), next(), next()])
  if (token === generation) batch.value = false
}

/** HTTP 拒绝或限流也说明已收到响应，保留原始状态码。 */
function state(site: string) {
  const result = results.get(site)
  if (pending.has(site)) return { icon: LoaderCircle, label: t('检测中', 'Checking'), tone: 'running' }
  if (!result) return { icon: CircleDashed, label: t('待检测', 'Pending'), tone: 'idle' }
  if ('error' in result)
    return {
      icon: CircleAlert,
      label: result.error === 'timeout' ? t('超时', 'Timed out') : t('连接失败', 'Failed'),
      tone: 'failed',
    }
  const ok = result.status < 400
  const warning = result.status === 403 ? t('访问受限 (403)', 'Restricted (403)') : 'HTTP ' + result.status
  return {
    icon: ok ? CircleCheck : CircleAlert,
    tone: ok ? 'ok' : 'warning',
    label: ok ? t('可达', 'Reachable') : warning,
    duration: result.ms === 0 ? '<1 ms' : result.ms + ' ms',
  }
}

const items = computed(() => sites.value.map(site => ({ ...site, ...state(site.id) })))
</script>

<template>
  <Teleport to="#page-actions">
    <Button class="service-entry" variant="outline" @click="open">
      <Activity :size="16" />{{ t('服务检测', 'Service checks') }}
    </Button>
  </Teleport>
  <dialog ref="dialog" aria-labelledby="services-title" @close="close" @cancel="saving && $event.preventDefault()">
    <header>
      <span class="symbol"><Activity :size="21" /></span>
      <h2 id="services-title" class="sr-only">{{ t('服务检测与网络诊断', 'Service checks and network diagnostics') }}</h2>
      <div class="pages" role="group" :aria-label="t('检测类型', 'Check type')">
        <button :aria-pressed="!diagnostics" @click="diagnostics = false">{{ t('服务检测', 'Service checks') }}</button>
        <button :disabled="saving" :aria-pressed="diagnostics" @click="diagnostics = visited = true">{{ t('网络诊断', 'Network diagnostics') }}</button>
      </div>
      <button class="dismiss" :disabled="saving" :aria-label="t('关闭', 'Close')" @click="dialog?.close()">
        <X :size="19" />
      </button>
    </header>
    <NetworkDiagnosis v-if="visited" v-show="diagnostics" :immediate="immediate" @close="dialog?.close()" />
    <div v-show="!diagnostics">
      <p v-if="loadError" role="alert" class="error">{{ loadError }} <button @click="open">{{ t('重试', 'Retry') }}</button></p>
      <p v-else-if="!list" class="detail">{{ t('正在读取本机配置', 'Loading settings…') }}</p>
      <ServiceEditor v-else-if="editing" :sites="list.sites" :defaults="list.defaults"
        :saving="saving" :error="editError" @cancel="editing = false" @save="save" />
      <template v-else>
        <div class="tools">
          <p v-if="instance">
            {{ t(store.runtime?.mode ?? '') }}{{ t('模式', ' mode') }}
            <span aria-live="polite"
              >{{ results.size }} / {{ sites.length }} {{ t('已检测', 'checked') }}</span
            >
          </p>
          <p v-else>{{
            t(
              '请先在运行概览中启动内核，并启用本机 HTTP 或混合端口。',
              'Start the core in Overview and enable a local HTTP or mixed port.',
            )
          }}</p>
          <Button variant="outline" class="edit-sites" :disabled="batch || !!pending.size" @click="editing = true; editError = ''">
            <Pencil :size="14" />{{ t('编辑', 'Edit') }}
          </Button>
          <Button class="run" :disabled="!instance || batch || !!pending.size || !sites.length" @click="runAll">
            <RefreshCw :size="15" :class="{ spin: batch }" />{{
              batch
                ? t('检测中', 'Checking')
                : sites.length && results.size === sites.length
                  ? t('重新检测', 'Retest all')
                  : t('全部检测', 'Check all')
            }}
          </Button>
        </div>
        <p v-if="failure" class="error" role="alert">{{ failure }}</p>
        <p v-if="!items.length" class="empty">{{ t('暂无检测网站，点击编辑添加网站或恢复默认。', 'No sites yet. Edit to add sites or restore defaults.') }}</p>
        <div v-else class="grid-tests">
          <button
            v-for="item in items"
            :key="item.id"
            class="test"
            :disabled="!instance || batch || pending.size >= 3 || pending.has(item.id)"
            :aria-label="t('检测 ', 'Check ') + item.name + ' · ' + item.label + ' ' + (item.duration ?? '')"
            @click="check(item.id)"
          >
            <span class="name">
              <ServiceIcon v-if="!diagnostics" :site="item" :instance="instance" />
              <span class="site-name" :title="item.name">{{ item.name }}</span>
              <RefreshCw v-if="item.tone !== 'running'" :size="14" />
            </span>
            <span class="result" :class="item.tone">
              <Transition name="verdict">
                <component :is="item.icon" :size="14" :class="{ spin: item.tone === 'running' }" />
              </Transition>
              {{ item.label }}
              <Transition name="elapsed">
                <b :key="item.tone">{{ item.duration ?? '—' }}</b>
              </Transition>
            </span>
          </button>
          <p class="detail">
            <Info :size="16" />{{
              t(
                '耗时为收到首次响应的时间，不代表地区可用性、账号或播放权限。',
                'Measures time to the first HTTP response. Region, account and playback access are not tested.',
              )
            }}
          </p>
        </div>
      </template>
    </div>
  </dialog>
</template>

<style scoped>
.service-entry {
  border: 1px solid var(--line);
  background: var(--card);
  color: var(--body);
  border-radius: 10px;
}
.service-entry:hover,
.dismiss:hover {
  color: var(--brand);
  background: var(--tint);
}
dialog {
  margin: auto;
  width: min(810px, 94vw);
  max-height: 92vh;
  padding: 22px 24px;
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: var(--r);
  color: var(--ink);
  box-shadow: 0 16px 58px #0a214733;
  font-size: 13px;
}
dialog::backdrop {
  background: #111a374d;
  backdrop-filter: blur(3px);
}
header,
.tools,
.name,
.result,
.dismiss,
.symbol {
  display: flex;
  align-items: center;
  gap: 10px;
}
.pages { display: flex; padding: 3px; border-radius: 10px; background: var(--subtle); }
.pages button { padding: 7px 17px; font-size: 14px; font-weight: 550; color: var(--quiet); border-radius: 8px; }
.pages button[aria-pressed=true] {
  color: var(--brand);
  background: var(--card);
  box-shadow: 0 1px 4px #1625531a;
}
.symbol,
.dismiss {
  width: 34px;
  height: 34px;
  justify-content: center;
  border-radius: 10px;
}
.symbol {
  background: var(--tint);
  color: var(--brand);
}
.dismiss {
  margin-left: auto;
  color: var(--quiet);
}
.tools {
  margin: 16px 0;
  justify-content: space-between;
  color: var(--body);
}
.tools span {
  margin-left: 12px;
  color: var(--quiet);
  font-variant-numeric: tabular-nums;
}
.tools .edit-sites { margin-left: auto; color: var(--brand); }
.site-name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin-right: auto; }
.name svg { flex: none; }
.empty { padding: 45px 0; text-align: center; color: var(--quiet); }
dialog .tools .run {
  background: var(--ocean-blue);
  color: white;
  border-radius: 9px;
}
.grid-tests {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(204px, 100%), 1fr));
  gap: 10px;
}
.test {
  border: 1px solid var(--line);
  border-radius: 13px;
  padding: 12px 14px;
  text-align: left;
  background: linear-gradient(115deg, var(--card), color-mix(in srgb, var(--subtle) 55%, var(--card)));
}
.test:has(.ok) {
  border-color: color-mix(in srgb, var(--mint) 14%, var(--line));
}
.test:has(.running) {
  background: var(--tint);
}
.test:not(:disabled):hover {
  background: var(--tint);
  border-color: var(--brand);
}
.name {
  color: var(--ink);
  font-size: 14px;
  font-weight: 600;
  gap: 7px;
}
.name svg {
  color: var(--brand);
}
.test:disabled .name svg {
  color: var(--weak);
}
.result {
  font-size: 12px;
  margin-top: 9px;
  gap: 6px;
  color: var(--quiet);
}
.result b {
  font-size: 14px;
  margin-left: auto;
  font-weight: 550;
  font-variant-numeric: tabular-nums;
}
.ok {
  color: var(--positive);
}
.failed,
.error {
  color: #e15364;
}
.warning {
  color: var(--warning);
}
.running {
  color: var(--brand);
}
/* 扫光只跟随正在请求的站点，排队中的站点保持静止。 */
@media (prefers-reduced-motion: no-preference) {
  .test:has(.running) {
    position: relative;
    overflow: clip;
  }
  .test:has(.running)::after {
    content: '';
    pointer-events: none;
    position: absolute;
    bottom: 0;
    left: 0;
    width: 50%;
    height: 2px;
    background: linear-gradient(90deg, transparent, var(--brand), transparent);
    animation: service-scan 1s linear infinite;
  }
  :is(.ok, .warning, .failed) .verdict-enter-active {
    animation: service-verdict .34s ease-out;
  }
  :is(.ok, .warning) .elapsed-enter-active {
    animation: show-elapsed .28s ease-out;
  }
}
@keyframes service-scan {
  from { transform: translateX(-100%); }
  to { transform: translateX(200%); }
}
@keyframes service-verdict {
  from { opacity: .3; transform: scale(.65); }
  60% { transform: scale(1.13); }
}
@keyframes show-elapsed {
  from { opacity: 0; transform: translateY(3px); }
}
.error {
  margin-bottom: 12px;
}
.detail {
  display: flex;
  align-items: center;
  gap: 9px;
  grid-column: 1 / -1;
  padding: 4px 0 0;
  color: var(--quiet);
  font-size: 12px;
  line-height: 1.75;
}
@media (max-height: 780px) {
  .test {
    padding-block: 8px;
  }
  .result {
    margin-top: 5px;
  }
}
.spin {
  animation: turn 1s linear infinite;
}
/* 在结果出现的同一帧移除旧图标和耗时，避免等待转圈动画结束。 */
.verdict-leave-active,
.elapsed-leave-active {
  display: none;
  animation: none;
}
@keyframes turn {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .spin {
    animation: none;
  }
}
</style>
