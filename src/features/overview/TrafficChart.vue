<script setup lang="ts">
import { count, t } from '@/lib/i18n'
import { bytes, useTraffic } from '@/features/traffic/store'
import { computed, ref, watch } from 'vue'
import { ArrowDown, ArrowUp, Activity, Cable, ChevronRight } from '@lucide/vue'
const traffic = useTraffic()
const samples = ref<{ up: number; down: number }[]>([])
// 断开后仍可查看今日用量。未连接或连接数未知时只保留入口，避免把 0 显示成一次失败的统计。
const today = computed(() => traffic.live?.stats?.today)
const connections = computed(() =>
  !traffic.on || traffic.failure ? null : traffic.live?.connectionCount,
)
/** 仅用真实的实时速率绘制曲线，不把今日累计量混入采样。 */
watch(
  () => traffic.live,
  (live) => {
    if (!traffic.on) samples.value = []
    else if (live?.stats && !live.stats.failed)
      samples.value = [...samples.value.slice(-39), { up: live.stats.up, down: live.stats.down }]
  },
  { immediate: true },
)
const peak = computed(() => Math.max(1, ...samples.value.flatMap((s) => [s.up, s.down])))
/** 曲线穿过真实采样点，控制点与相邻端点等高，避免平滑时产生虚假峰值。 */
function series(key: 'up' | 'down') {
  const start = (40 - samples.value.length) * 10
  let line = ''
  let previous = 0
  samples.value.forEach((sample, i) => {
    const x = start + i * 10
    const y = 94 - (88 * sample[key]) / peak.value
    line += i ? ` C${x - 5} ${previous} ${x - 5} ${y} ${x} ${y}` : `M${x} ${y}`
    previous = y
  })
  // 只填充已有采样的时间区间，断开后不留下色块。
  return {
    key,
    line,
    area: samples.value.length > 1 ? `${line} V94 H${start} Z` : '',
    color: key === 'down' ? 'var(--brand)' : 'var(--mint)',
  }
}
const curves = computed(() => [series('down'), series('up')])
const speeds = computed(() =>
  [traffic.live?.stats?.down, traffic.live?.stats?.up].map((n) =>
    n == null || !traffic.on || traffic.live?.stats?.failed ? ['—', 'B'] : bytes(n).split(' '),
  ),
)
</script>
<template>
  <section class="panel traffic">
    <div class="section-title">
      <h2>{{ t('实时流量') }}</h2>
      <button class="go-link" @click="$router.push('/traffic')">
        {{ t('流量统计') }}<ChevronRight :size="15" />
      </button>
    </div>
    <div v-if="traffic.on" class="speeds">
      <div
        v-for="(label, i) in [t('下载'), t('上传')]"
        :key="label"
        :class="['speed', i ? 'upload' : 'download']"
      >
        <div>
          <span class="arr"><component :is="i ? ArrowUp : ArrowDown" :size="14" /></span>{{ label }}
        </div>
        <p>
          <b>{{ speeds[i][0] }}</b
          ><span>{{ speeds[i][1] }}/s</span>
        </p>
      </div>
    </div>
    <svg
      v-if="traffic.on && !traffic.live?.stats?.failed"
      class="stream"
      viewBox="0 0 390 100"
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <path
        v-for="line in [6, 28, 50, 72, 94]"
        :key="line"
        :d="'M0 ' + line + ' H390'"
        stroke="var(--line)"
        stroke-dasharray="3 4"
      />
      <defs>
        <linearGradient
          v-for="curve in curves"
          :id="'stream-' + curve.key"
          :key="curve.key"
          x2="0"
          y2="1"
        >
          <stop :stop-color="curve.color" stop-opacity=".29" />
          <stop offset="1" :stop-color="curve.color" stop-opacity=".015" />
        </linearGradient>
      </defs>
      <g v-for="curve in curves" :key="curve.key">
        <path :d="curve.area" :fill="`url(#stream-${curve.key})`" />
        <path
          :d="curve.line"
          fill="none"
          stroke-width="2"
          :stroke="curve.color"
          vector-effect="non-scaling-stroke"
        />
      </g>
    </svg>
    <div v-else-if="traffic.on" class="no-traffic">{{ t('流量统计不可用') }}</div>
    <div v-else class="no-traffic">
      <Activity :size="24" />{{ t('当前未连接，暂无实时速率', 'Disconnected. No live speeds.') }}
    </div>
    <div class="traffic-footer">
      <button class="daily-totals" :title="t('流量统计')" @click="$router.push('/traffic')">
        <span>
          {{ t('今日下载', 'Downloaded today') }}
          <strong>{{ today ? bytes(today.down) : '—' }}</strong>
        </span>
        <span>
          {{ t('今日上传', 'Uploaded today') }}
          <strong>{{ today ? bytes(today.up) : '—' }}</strong>
        </span>
      </button>
      <button class="go-link connection-link" :title="t('连接管理')" @click="$router.push('/connections')">
        <Cable :size="15" />
        {{ connections == null ? t('连接管理') : count(connections, '连接') }}
        <ChevronRight :size="15" />
      </button>
    </div>
  </section>
</template>
<style scoped>
.stream {
  /* 让图表填充卡片剩余空间，避免 SVG 的固有宽高比在连接后挤下订阅卡片。 */
  margin-top: 12px;
  height: 0;
  flex: 1 1 0;
  min-height: 68px;
  max-height: 174px;
  width: 100%;
}
.no-traffic {
  flex: 1;
  display: grid;
  justify-items: center;
  align-content: center;
  gap: 8px;
  color: var(--quiet);
  font-size: 13px;
  margin-top: 18px;
  border-top: 1px dashed var(--line);
}
.traffic-footer,
.daily-totals {
  display: flex;
  align-items: center;
  gap: clamp(16px, 3vw, 46px);
}
.traffic-footer {
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--divider);
  font-variant-numeric: tabular-nums;
}
.daily-totals {
  text-align: left;
  font-size: 12px;
  color: var(--quiet);
}
.daily-totals strong {
  display: block;
  color: var(--ink);
  font-size: 14px;
  font-weight: 600;
}
.daily-totals:hover strong {
  color: var(--brand);
}
.connection-link {
  min-height: 32px;
  color: var(--brand);
}
.connection-link:hover {
  text-decoration: underline;
}
</style>
