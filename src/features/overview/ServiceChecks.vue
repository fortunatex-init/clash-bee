<script setup lang="ts">
import { computed, onScopeDispose, reactive, ref, watch } from 'vue'
import {
  Activity,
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
import { client } from '@/services/client'
import { useSubscriptionStore } from '@/features/subscriptions/store'

const store = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const instance = computed(() => store.runtime?.instance)
const sites = computed(
  () =>
    [
      ['bilibili', t('哔哩哔哩大陆', 'Bilibili Mainland')],
      ['bilibiliHmt', t('哔哩哔哩港澳台', 'Bilibili HK/MO/TW')],
      ['bahamut', 'Bahamut Anime'],
      ['chatgpt', 'ChatGPT Web'],
      ['claude', 'Claude'],
      ['disney', 'Disney+'],
      ['gemini', 'Gemini'],
      ['muse', 'Muse AI'],
      ['netflix', 'Netflix'],
      ['prime', 'Prime Video'],
      ['spotify', 'Spotify'],
      ['tiktok', 'TikTok'],
      ['youtube', 'YouTube Premium'],
      ['google', t('Google 搜索', 'Google Search')],
      ['github', 'GitHub'],
      ['telegram', 'Telegram Web'],
      ['discord', 'Discord'],
      ['x', 'X'],
    ] as const,
)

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
  const queue = sites.value.map(([site]) => site)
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

const items = computed(() => sites.value.map(([id, name]) => ({ id, name, ...state(id) })))
</script>

<template>
  <Teleport to="#page-actions">
    <Button class="service-entry" variant="outline" @click="dialog?.showModal()">
      <Activity :size="16" />{{ t('服务检测', 'Service checks') }}
    </Button>
  </Teleport>
  <dialog ref="dialog" aria-labelledby="services-title" @close="reset">
    <header>
      <span class="symbol"><Activity :size="21" /></span>
      <h2 id="services-title">{{ t('服务检测', 'Service checks') }}</h2>
      <button class="dismiss" :aria-label="t('关闭', 'Close')" @click="dialog?.close()">
        <X :size="19" />
      </button>
    </header>
    <div class="tools">
      <p v-if="instance">
        {{ t(store.runtime?.mode ?? '') }}{{ t('模式', ' mode') }}
        <span aria-live="polite"
          >{{ results.size }} / {{ sites.length }} {{ t('已检测', 'checked') }}</span
        >
      </p>
      <p v-else>{{ t('请先在运行概览中开启连接', 'Connect in Overview to run a check.') }}</p>
      <Button :disabled="!instance || batch || !!pending.size" @click="runAll">
        <RefreshCw :size="15" :class="{ spin: batch }" />{{
          batch
            ? t('检测中', 'Checking')
            : results.size === sites.length
              ? t('重新检测', 'Retest all')
              : t('全部检测', 'Check all')
        }}
      </Button>
    </div>
    <p v-if="failure" class="error" role="alert">{{ failure }}</p>
    <div class="grid-tests">
      <button
        v-for="item in items"
        :key="item.id"
        class="test"
        :disabled="!instance || batch || pending.size >= 3 || pending.has(item.id)"
        :aria-label="t('检测 ', 'Check ') + item.name + ' · ' + item.label + ' ' + (item.duration ?? '')"
        @click="check(item.id)"
      >
        <span class="name">{{ item.name }}<RefreshCw v-if="item.tone !== 'running'" :size="14" /></span>
        <span class="result" :class="item.tone">
          <component :is="item.icon" :size="14" :class="{ spin: item.tone === 'running' }" />
          {{ item.label }}<b>{{ item.duration ?? '—' }}</b>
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
header h2 {
  font-size: 17px;
  font-weight: 650;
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
dialog .tools button {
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
  justify-content: space-between;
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
