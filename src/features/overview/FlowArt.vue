<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useDocumentVisibility, usePreferredReducedMotion, useRafFn } from '@vueuse/core'

const props = defineProps<{ running: boolean }>()
const canvas = ref<HTMLCanvasElement>()
const visibility = useDocumentVisibility()
const motion = usePreferredReducedMotion()
const active = computed(() => props.running && visibility.value === 'visible' && motion.value !== 'reduce')

// 坐标与地球原图一致。右上、右下分支延伸至电源按钮外侧，回程沿同一弧线反向移动。
const routes = [
  'M410 170 C532 54 720 0 862 244 Q989 132 1086 99 Q1215 44 1316 94',
  'M282 222 Q472 49 644 94 Q777 119 862 244 Q928 184 997 184 C1080 184 1152 259 1215 378',
  'M330 430 Q693 119 862 244 Q928 184 997 184 C1080 184 1152 259 1215 378',
  'M1316 94 Q1215 44 1086 99 Q989 132 862 244 Q693 119 330 430',
  'M951 56 C1102 29 1282 25 1282 121 C1282 239 1078 352 848 444',
  'M1215 378 C1152 259 1080 184 997 184 Q928 184 862 244 Q777 119 644 94 Q472 49 282 222'
]
const nodes = [[410, 170], [644, 94], [862, 244], [1042, 144], [536, 298], [1120, 262], [706, 419]]

/** 按弧长预采样，绘制时只查坐标，不逐帧请求浏览器测量曲线。 */
function sample(d: string) {
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path')
  path.setAttribute('d', d)
  const length = path.getTotalLength()
  const points = Array.from({ length: 601 }, (_, i) => path.getPointAtLength(i * length / 600))
  const hits: { x: number; y: number; at: number }[] = []
  for (const [x, y] of nodes) {
    let distance = 38
    let at = 0
    points.forEach((p, i) => {
      const gap = Math.hypot(p.x - x, p.y - y)
      if (gap < distance) { distance = gap; at = i / 600 }
    })
    if (distance < 38) hits.push({ x, y, at })
  }
  return { points, hits, span: 179 / length }
}

const paths: ReturnType<typeof sample>[] = []
let elapsed = 0
let startup: number | undefined
let switched: { start: number; route: number } | undefined

/** 启动扩散只播一次。选点仅加亮该组航线，不重置其他流星。 */
function trace(index?: number) {
  if (index == null) startup = elapsed
  else if (active.value) switched = { start: elapsed, route: index }
}
defineExpose({ trace })

/** 光头使用白色亮心和透明边缘，不对整张画布做模糊。 */
function spark(ctx: CanvasRenderingContext2D, x: number, y: number, radius: number, alpha: number) {
  const glow = ctx.createRadialGradient(x, y, 0, x, y, radius)
  glow.addColorStop(0, '#fff')
  glow.addColorStop(.14, '#efffff')
  glow.addColorStop(.32, '#7cffffbc')
  glow.addColorStop(1, '#29bdff00')
  ctx.globalAlpha = alpha
  ctx.fillStyle = glow
  ctx.fillRect(x - radius, y - radius, radius * 2, radius * 2)
}

/** 光点被经过时向外扩散一次。 */
function pulse(ctx: CanvasRenderingContext2D, x: number, y: number, t: number, radius: number) {
  if (t < 0 || t > 1) return
  spark(ctx, x, y, 53, 1 - t)
  ctx.strokeStyle = '#adffff'
  ctx.lineWidth = 3
  ctx.beginPath()
  ctx.arc(x, y, 9 + radius * (1 - (1 - t) ** 2), 0, Math.PI * 2)
  ctx.stroke()
}

/** 按进度依次绘制由细到粗的尾迹和到达节点时的反馈。 */
function meteor(ctx: CanvasRenderingContext2D, index: number, age: number, duration: number) {
  if (age < 0 || age > duration + .6) return
  const { points, hits, span } = paths[index]
  const t = age / duration
  if (t < 1.04) {
    const alpha = Math.min(1, t * 16, (1.04 - t) * 10)
    ctx.strokeStyle = '#c9ffff'
    ctx.lineCap = 'round'
    let previous = points[Math.max(0, Math.round((t - span) * 600))]
    for (let i = 1; i <= 36; i++) {
      const u = i / 36
      const p = points[Math.max(0, Math.min(600, Math.round((t - span + span * u) * 600)))]
      ctx.globalAlpha = alpha * u * u
      ctx.lineWidth = 1 + 5 * u
      ctx.beginPath()
      ctx.moveTo(previous.x, previous.y)
      ctx.lineTo(p.x, p.y)
      ctx.stroke()
      previous = p
    }
    spark(ctx, previous.x, previous.y, 36, alpha)
  }
  for (const hit of hits) pulse(ctx, hit.x, hit.y, (age - hit.at * duration) / .59, 44)
}

// 常驻航线错峰往返，隐藏窗口、停止内核或开启减少动态效果时不占用绘制帧。
const order = [3, 0, 2, 4, 1, 5]
const { pause, resume } = useRafFn(({ delta }) => {
  const ctx = canvas.value?.getContext('2d')
  if (!ctx) return
  elapsed += Math.min(delta, 100) / 1000
  ctx.clearRect(0, 0, 1320, 448)
  if (startup != null) {
    for (const [x, y] of nodes) {
      pulse(ctx, x, y, (elapsed - startup - .12 - Math.hypot(x - 1215, y - 201) / 655) / .88, 69)
    }
    if (elapsed - startup > 2.4) startup = undefined
  }
  order.forEach((route, i) => meteor(ctx, route, (elapsed - .68 - i * 1.36) % (order.length * 1.36), 2.65))
  if (switched) {
    meteor(ctx, switched.route, elapsed - switched.start, 1.55)
    if (elapsed - switched.start > 2.2) switched = undefined
  }
}, { immediate: false, fpsLimit: 36 })

watch(active, enabled => {
  if (enabled) {
    if (!paths.length) paths.push(...routes.map(sample))
    resume()
  } else {
    pause()
    startup = switched = undefined
    elapsed = 0
  }
}, { immediate: true })
</script>

<template>
  <div class="flow-art" aria-hidden="true">
    <img src="@/assets/ocean-routes.webp" alt="" draggable="false" />
    <canvas v-if="active" ref="canvas" width="1320" height="448" />
  </div>
</template>

<style scoped>
/* 底图和动画共用等比裁切及定位。给右侧两条弧线留出空间，避开电源按钮。 */
.flow-art {
  position: absolute;
  inset: 0 7.5% 0 auto;
  width: 72%;
  pointer-events: none;
  z-index: -1;
  transition: opacity .52s;
}
.flow-art img, .flow-art canvas {
  position: absolute;
  width: 100%;
  height: 100%;
  object-fit: cover;
  object-position: 56% 15%;
  mask-image: linear-gradient(90deg, transparent 1%, #000 42%, #000 97%, transparent),
    linear-gradient(#000 57%, transparent);
  mask-composite: intersect;
}
.flow-art canvas {
  opacity: .95;
  mix-blend-mode: screen;
  mask-image: linear-gradient(90deg, transparent 10%, #000 38%, #000 97%, transparent),
    linear-gradient(#000 79%, transparent);
}
.dark .flow-art { opacity: .78; }
.hero.offline .flow-art { opacity: .52; filter: saturate(.34); }
</style>
