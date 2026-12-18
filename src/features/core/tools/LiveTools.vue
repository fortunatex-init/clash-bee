<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ArrowDown, ArrowUp, Cpu, LoaderCircle, MemoryStick, RotateCw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { bytes } from '@/features/traffic/store'
import { coreApi } from './api'

/** 每个点来自同一次轮询。Mihomo 上报的累计值是本次内核会话的总量。 */
interface Sample {
  up: number
  down: number
  upTotal: number
  downTotal: number
  inuse: number
}
const version = ref('')
const samples = ref<Sample[]>([])
const current = computed(() => samples.value.at(-1))
const retry = ref(0)
const error = ref('')
const loading = ref(true)
/** 两条速度曲线共用刻度，未采到数据时保持空白。 */
const scale = computed(() => Math.max(1, ...samples.value.flatMap((s) => [s.up, s.down])))
/** 将最近采样映射到图形坐标并与低速率、零速率兼容。 */
function points(field: 'up' | 'down') {
  return samples.value
    .map((s, i) =>
      [(100 * i) / Math.max(1, samples.value.length - 1), 100 - (96 * s[field]) / scale.value].join(','),
    )
    .join(' ')
}

/** 只请求当前可见面板，用完成后的定时器替代并发轮询，离开面板时丢弃旧响应。 */
watch(
  retry,
  (_, _old, onCleanup) => {
    let valid = true
    let timer: number | undefined
    onCleanup(() => {
      valid = false
      window.clearTimeout(timer)
    })
    error.value = ''
    loading.value = true
    /** 仅在面板可见时请求数据，服务响应较慢时等待它完成后再取下一次。 */
    async function sample() {
      if (!valid) return
      if (document.hidden) {
        timer = window.setTimeout(sample, 1000)
        return
      }
      const started = Date.now()
      try {
        if (!version.value) {
          const info = await coreApi<{ version: string }>('version')
          if (!valid) return
          version.value = info.version
        }
        const [speed, mem] = await Promise.all([
          coreApi<Omit<Sample, 'inuse'>>('traffic'),
          coreApi<{ inuse: number }>('memory'),
        ])
        if (!valid) return
        samples.value = [...samples.value.slice(-59), { ...speed, inuse: mem.inuse }]
        timer = window.setTimeout(sample, Math.max(100, 1000 - (Date.now() - started)))
      } catch (e) {
        if (valid)
          error.value = e instanceof Error ? e.message : t('读取失败', 'Could not read the core.')
      } finally {
        if (valid) loading.value = false
      }
    }
    void sample()
  },
  { immediate: true },
)
</script>
<template>
  <div class="tool-stack">
    <div v-if="error" class="tool-row">
      <span class="tool-error tool-grow" role="alert">{{ error }}</span>
      <button class="tool-button" @click="retry++">
        <RotateCw :size="14" />{{ t('重试', 'Retry') }}
      </button>
    </div>

    <div class="tool-row">
      <Cpu :size="18" /><strong>Mihomo {{ version }}</strong>
      <span class="tool-grow"></span>
      <span v-if="loading" class="tool-row tool-note" role="status"
        ><LoaderCircle class="spinning" :size="15" />{{
          t('正在读取内核状态', 'Reading core status')
        }}</span
      >
      <span v-else-if="!error" class="tool-ok live-marker">{{ t('实时采样', 'Live') }}</span>
    </div>
    <div class="metric-grid">
      <article class="tool-card">
        <h3><ArrowDown :size="16" class="download-ink" />{{ t('下载速率', 'Download') }}</h3>
        <strong>{{ current ? bytes(current.down) + '/s' : '—' }}</strong>
        <p class="tool-note">
          {{ t('累计下载', 'Received') }} · {{ current ? bytes(current.downTotal) : '—' }}
        </p>
      </article>
      <article class="tool-card">
        <h3><ArrowUp :size="16" class="upload-ink" />{{ t('上传速率', 'Upload') }}</h3>
        <strong>{{ current ? bytes(current.up) + '/s' : '—' }}</strong>
        <p class="tool-note">
          {{ t('累计上传', 'Sent') }} · {{ current ? bytes(current.upTotal) : '—' }}
        </p>
      </article>
      <article class="tool-card">
        <h3><MemoryStick :size="16" />{{ t('内存占用', 'Memory') }}</h3>
        <strong>{{ current ? bytes(current.inuse) : '—' }}</strong>
        <p class="tool-note">{{ t('当前内核进程', 'Core process') }}</p>
      </article>
    </div>
    <article class="tool-card tool-stack">
      <div class="tool-row">
        <h3 class="tool-grow">{{ t('实时速率', 'Transfer rates') }}</h3>
        <span class="download-ink live-marker">{{ t('下载', 'Download') }}</span>
        <span class="upload-ink live-marker">{{ t('上传', 'Upload') }}</span>
      </div>
      <div class="graph" aria-hidden="true">
        <span v-if="samples.length" class="tool-note">{{ bytes(scale) }}/s</span>
        <svg viewBox="0 0 100 100" preserveAspectRatio="none">
          <path
            v-for="line in [0, 25, 50, 75, 100]"
            :key="line"
            :d="'M0 ' + line + ' H100'"
            stroke="var(--line)"
            stroke-dasharray="4 4"
            vector-effect="non-scaling-stroke"
          />
          <polyline :points="points('down')" class="download-ink" />
          <polyline :points="points('up')" class="upload-ink" />
        </svg>
        <span class="tool-note">0</span>
      </div>
      <div class="tool-row tool-note">
        <span class="tool-grow">{{ t('最近 60 次采样', 'Last 60 samples') }}</span>{{ t('现在', 'Now') }}
      </div>
    </article>
  </div>
</template>

<style scoped>
.metric-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
}
.metric-grid h3 {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--body);
  font-size: 13px;
  font-weight: 520;
}
.metric-grid strong {
  display: block;
  font-size: clamp(17px, 1.9vw, 24px);
  font-weight: 620;
  font-variant-numeric: tabular-nums;
  letter-spacing: -0.4px;
  margin: 12px 0 4px;
  overflow-wrap: anywhere;
}
.live-marker {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
}
.live-marker:before {
  content: '';
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
}
.download-ink {
  color: var(--blue);
}
.upload-ink {
  color: var(--positive);
}
.graph {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  grid-template-rows: 1fr 1fr;
  height: clamp(130px, 25vh, 245px);
  column-gap: 12px;
  padding: 8px 0;
}
.graph svg {
  grid-column: 2;
  grid-row: 1/3;
  height: 100%;
  width: 100%;
  overflow: visible;
}
.graph polyline {
  vector-effect: non-scaling-stroke;
  fill: none;
  stroke: currentColor;
  stroke-width: 2;
  stroke-linejoin: round;
}
.graph span {
  grid-column: 1;
  grid-row: 1;
  transform: translateY(-8px);
}
.graph span:last-child {
  grid-row: 2;
  align-self: end;
  transform: translateY(8px);
}
</style>
