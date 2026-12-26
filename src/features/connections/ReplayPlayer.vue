<script setup lang="ts">
import { computed, onScopeDispose, ref } from 'vue'
import { History, Info, Pause, Play, RotateCcw, RotateCw, SkipBack, SkipForward } from '@lucide/vue'
import { count, t } from '@/lib/i18n'
import { eventTime } from '@/features/logs/useLogHistory'
import type { ReplayOverview } from './replay'

/** 两种视图共用同一个播放时钟，切换视图不重置位置或倍速。 */
const props = defineProps<{
  overview: ReplayOverview
  detail?: { first: number; counts: number[] }
  waiting: boolean
  failed: boolean
  flow: boolean
}>()
const position = defineModel<number>({ required: true })
const speed = defineModel<number>('speed', { required: true })
const last = computed(() => Math.ceil((props.overview.end - props.overview.start) / 1000) - 1)
const crossDay = computed(() => time(0).slice(0, 10) !== time(last.value).slice(0, 10))
const progress = computed(() => position.value / (last.value || 1))
const playing = ref(false)
const cursor = ref<HTMLElement>()
const hover = ref<number>()
const playLabel = computed(() => playing.value ? t('暂停', 'Pause') :
  position.value === last.value ? t('重新播放', 'Replay') : t('播放', 'Play'))
let frame = 0
let origin = 0
let offset = 0

/** 以全局起点为基准，换段时不重置时间和进度。 */
function time(index: number) {
  return eventTime(props.overview.start + index * 1000)
}

/** 使用整段概览的有限柱子，不在前端展开跨天的秒数组。 */
const bars = computed(() => {
  const { step, peaks } = props.overview
  const max = Math.max(1, ...peaks)
  return peaks.map((value, i) => ({
    height: value / max * 100, seconds: Math.min(step, last.value + 1 - i * step),
  }))
})
/** 本段可预览精确到秒的连接数，其他位置明确标记柱内峰值，不为悬停加载新段。 */
const tip = computed(() => {
  if (hover.value == null) return ''
  const { start, step, peaks } = props.overview
  const index = hover.value
  const exact = props.detail?.counts[index + (start - props.detail.first) / 1000]
  return time(index) + ' · ' + (exact == null
    ? t('峰值 ', 'Peak ') + count(peaks[Math.floor(index / step)], '连接')
    : count(exact, '连接'))
})
/** 跨夜显示日期，超过多日后按日标注，短范围保留秒。 */
const ticks = computed(() => {
  const parts = Math.min(crossDay.value ? 4 : 5, last.value)
  return Array.from({ length: parts + 1 }, (_, i) => {
    const text = time(Math.round(last.value * i / (parts || 1)))
    if (last.value >= 5 * 86400) return text.slice(5, 10)
    if (crossDay.value) return text.slice(5, last.value < 300 ? 19 : 16)
    if (last.value >= 3600) return text.slice(11, 16)
    return text.slice(11)
  })
})

/** 跳转时直接使用新位置，避免父组件尚未回传 v-model 时读到旧秒数。 */
function anchor(index: number) {
  origin = performance.now()
  offset = index
}

/** 拖动、结束或关闭时立即取消调度。 */
function pause() {
  playing.value = false
  cancelAnimationFrame(frame)
}

/** 只在回放秒发生变化时刷新视图，避免帧率影响播放速度。 */
function tick(now: number) {
  if (!playing.value) return
  if (props.failed) return pause()
  // 预读尚未完成时冻结时钟，恢复后从目标秒继续，不跨过未显示的区间。
  if (props.waiting) {
    anchor(position.value)
    frame = requestAnimationFrame(tick)
    return
  }
  const next = offset + Math.floor(Math.max(0, now - origin) * speed.value / 1000)
  if (position.value !== next) position.value = Math.min(last.value, next)
  if (next >= last.value) pause()
  else frame = requestAnimationFrame(tick)
}

/** 末尾按播放从头开始，暂停后恢复则保留原位置。 */
function toggle() {
  if (playing.value) return pause()
  const start = position.value === last.value ? 0 : position.value
  position.value = start
  anchor(start)
  playing.value = true
  frame = requestAnimationFrame(tick)
}

/** 快进、后退保留播放状态，拖动或键盘定位则暂停。 */
function seek(index: number, stop = false) {
  if (stop) pause()
  const next = Math.min(last.value, Math.max(0, index))
  position.value = next
  if (next === last.value) pause()
  anchor(next)
}

/** 十秒跳转只转动箭头，数字保持朝上；读秒和拖动进度条不触发脉冲。 */
function skip(event: MouseEvent, seconds: -10 | 10) {
  seek(position.value + seconds)
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const icon = (event.currentTarget as HTMLButtonElement).querySelector('svg')
  icon?.animate([{ rotate: '0deg' }, { rotate: seconds > 0 ? '48deg' : '-48deg' }, { rotate: '0deg' }],
    { duration: 330, easing: 'ease-out' })
  cursor.value?.animate([
    { boxShadow: '0 0 0 0 color-mix(in srgb, var(--brand) 48%, transparent)' },
    { boxShadow: '0 0 0 13px transparent' },
  ], { pseudoElement: '::before', duration: 440, easing: 'ease-out' })
}

/** 悬停预读对应秒的连接数，不改变当前播放位置。 */
function preview(event: PointerEvent) {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  hover.value = Math.round(Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * last.value)
}
onScopeDispose(pause)
</script>

<template>
  <section class="player" :aria-label="t('网络时光机', 'Time machine')">
    <div class="transport">
      <div class="clock">
        <History :size="19" />
        <strong :title="time(position)"><span v-if="crossDay">{{ time(position).slice(5, 10) }} </span>{{ time(position).slice(11) }}</strong>
        <small>{{ waiting ? t('读取中', 'Loading') : playing ? t('播放中', 'Playing') : position === last ? t('已结束', 'Ended') : t('已暂停', 'Paused') }}</small>
      </div>
      <div class="controls">
        <button :disabled="!position" :title="t('回到起点', 'Go to start')" @click="seek(0)"><SkipBack :size="16" /></button>
        <button :disabled="!position" :title="t('后退 10 秒', 'Back 10 seconds')" @click="skip($event, -10)">
          <RotateCcw :size="21" /><b>10</b>
        </button>
        <button class="play" :disabled="!last || failed" :title="playLabel" :aria-label="playLabel" @click="toggle">
          <Pause v-if="playing" :size="17" fill="currentColor" /><Play v-else :size="17" fill="currentColor" />
        </button>
        <button :disabled="position === last" :title="t('前进 10 秒', 'Forward 10 seconds')" @click="skip($event, 10)">
          <RotateCw :size="21" /><b>10</b>
        </button>
        <button :disabled="position === last" :title="t('跳到终点', 'Go to end')" @click="seek(last)"><SkipForward :size="16" /></button>
      </div>
      <div class="pace">
        <span>{{ t('连接数', 'Connections') }}</span>
        <select v-model.number="speed" :aria-label="t('播放倍速', 'Playback speed')" @change="anchor(position)">
          <option v-for="n in [1, 2, 4, 8, 16, 32]" :key="n" :value="n">{{ n }}×</option>
        </select>
      </div>
    </div>
    <div class="track" :style="{ '--progress': progress * 100 + '%' }"
      @pointermove="preview" @pointerleave="hover = undefined" @pointerup="hover = undefined">
      <div v-for="(bar, i) in bars" :key="i" class="bar" :class="{ past: i * overview.step <= position }"
        :style="{ height: bar.height + '%', flexGrow: bar.seconds }" />
      <div ref="cursor" class="cursor" />
      <output v-if="hover != null" :style="{ left: 'clamp(103px,' + hover / (last || 1) * 100 + '%,100% - 103px)' }">
        {{ tip }}
      </output>
      <input type="range" min="0" :max="last" step="1" :value="position" :disabled="!last"
        :aria-label="t('回放时间', 'Playback time')" :aria-valuetext="time(position)"
        @input="seek(($event.target as HTMLInputElement).valueAsNumber, true)" />
    </div>
    <div class="ticks"><span v-for="(text, i) in ticks" :key="i">{{ text }}</span></div>
    <div class="note"><Info :size="13" />{{ t('按连接开始至最后观测时间回放', 'From connection start to last observation') }}
      <span v-if="flow">{{ t('· 线宽表示连接数', '· Width shows connection count') }}</span>
    </div>
  </section>
</template>

<style scoped>
.player {
  flex: none;
  padding: 11px 20px 8px;
  color: var(--quiet);
  border-top: 1px solid var(--line);
  background: linear-gradient(var(--subtle), var(--card));
}
.transport {
  display: grid;
  grid-template-columns: 1fr auto 1fr;
  align-items: center;
}
.clock, .controls, .pace, .note, button {
  display: flex;
  align-items: center;
  gap: 8px;
}
.clock { color: var(--brand); }
.clock strong { font-size: 19px; font-weight: 650; white-space: nowrap; }
.clock strong span { margin-right: 6px; font-size: 13px; font-weight: 550; }
.clock small { color: var(--quiet); font-size: 11px; }
button {
  position: relative;
  justify-content: center;
  width: 32px;
  height: 32px;
  border-radius: 50%;
}
button:enabled:hover { background: var(--tint); color: var(--brand); }
button b { position: absolute; font-size: 8px; top: 11px; }
.play, .play:enabled:hover {
  background: var(--brand);
  color: var(--card);
  width: 37px;
  height: 37px;
  box-shadow: 0 3px 9px color-mix(in srgb, var(--brand) 24%, transparent);
}
.play:enabled:hover { filter: brightness(.92); }
.pace { justify-content: flex-end; font-size: 12px; }
.pace span::before {
  content: '';
  display: inline-block;
  margin: 0 6px 1px 0;
  background: var(--brand);
  width: 7px;
  height: 7px;
  border-radius: 2px;
}
.pace select { min-height: 29px; padding: 3px 6px; background: var(--card); }
.track {
  position: relative;
  display: flex;
  align-items: flex-end;
  gap: 2px;
  height: clamp(32px, 6vh, 58px);
  margin: 13px 0 5px;
  border-bottom: 1px solid var(--line);
}
.bar {
  flex: 1;
  background: color-mix(in srgb, var(--brand) 25%, var(--card));
  border-radius: 2px 2px 0 0;
}
.bar.past { background: color-mix(in srgb, var(--brand) 77%, var(--card)); }
.cursor {
  pointer-events: none;
  position: absolute;
  left: var(--progress);
  width: 2px;
  transform: translateX(-50%);
  top: -1px;
  bottom: -3px;
  background: var(--brand);
  box-shadow: 0 0 0 1px var(--card);
}
.cursor::before {
  content: '';
  position: absolute;
  transform: translate(-5px, -6px);
  background: var(--brand);
  border: 2px solid var(--card);
  width: 12px;
  height: 12px;
  box-shadow: var(--shadow);
  border-radius: 50%;
}
.track input {
  position: absolute;
  inset: -6px -8px;
  max-width: none;
  width: calc(100% + 16px);
  height: calc(100% + 12px);
  padding: 0;
  opacity: 0;
  cursor: ew-resize;
}
.track:has(input:focus-visible) { outline: 2px solid var(--brand); outline-offset: 3px; }
output {
  position: absolute;
  bottom: 86%;
  transform: translateX(-50%);
  padding: 4px 8px;
  border-radius: 5px;
  background: var(--ink);
  color: var(--card);
  white-space: nowrap;
  font-size: 12px;
  pointer-events: none;
}
.ticks { display: flex; justify-content: space-between; font-size: 11px; }
.ticks span { width: 0; display: flex; justify-content: center; white-space: nowrap; }
.ticks span:first-child { justify-content: start; }
.ticks span:last-child:not(:first-child) { justify-content: end; }
.note { font-size: 11px; gap: 5px; margin-top: 5px; }
@container (max-width: 700px) {
  .clock small, .pace span { display: none; }
  .controls { gap: 2px; }
  .player { padding-inline: 12px; }
  .ticks span:nth-child(even):not(:last-child) { visibility: hidden; }
}
@container (max-width: 520px) {
  .transport { grid-template-columns: 1fr auto; }
  .controls { grid-area: 2 / 1 / 3 / 3; justify-content: center; }
  .ticks span:not(:first-child, :last-child) { visibility: hidden; }
}
</style>
