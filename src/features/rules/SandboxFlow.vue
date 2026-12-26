<script setup lang="ts">
import { computed, ref } from 'vue'
import { ArrowUpRight, Boxes, Server } from '@lucide/vue'
import { t } from '@/lib/i18n'
import AppIcon from '@/components/AppIcon.vue'
import { bytes } from '@/features/traffic/store'
import type { SandboxRow } from './sandbox'

const props = defineProps<{ rows: SandboxRow[]; destination: string }>()
const emit = defineEmits<{ locate: [row: SandboxRow] }>()
const hover = ref<string>()

/** 大量节点和应用按字节数折叠尾部，折叠项仍计入全部路径和总量。 */
function column(key: (row: SandboxRow) => string) {
  const values = new Map<string, number>()
  for (const row of props.rows) {
    const name = key(row)
    values.set(name, (values.get(name) ?? 0) + row.sample.bytes)
  }
  const sorted = [...values.keys()].sort((a, b) => values.get(b)! - values.get(a)!)
  const ids = sorted.length <= 5 ? sorted : [...sorted.slice(0, 4), null]
  const nodes = ids.map((id) => ({
    id,
    amount: 0,
    count: 0,
    offset: 0,
    height: 0,
    row: undefined as SandboxRow | undefined,
  }))
  const index = (row: SandboxRow) => {
    const i = ids.indexOf(key(row))
    return i < 0 ? ids.length - 1 : i
  }
  for (const row of props.rows) {
    const node = nodes[index(row)]!
    node.amount += row.sample.bytes
    node.count += row.sample.count
    node.row ??= row
  }
  return { nodes, index }
}

/** 两端按同一组字节数分配流带宽度，零流量连接保留细线，避免被当成无连接。 */
const graph = computed(() => {
  const sources = column((row) => row.sample.node)
  const apps = column((row) => row.app.id)
  const height = 68 * Math.max(2, sources.nodes.length, apps.nodes.length)
  const total = props.rows.reduce((n, r) => n + r.sample.bytes, 0)
  const links = new Map<number, number>()
  for (const row of props.rows) {
    const key = sources.index(row) * apps.nodes.length + apps.index(row)
    links.set(key, (links.get(key) ?? 0) + row.sample.bytes)
  }
  const strokes = [...links]
    .sort(([a], [b]) => a - b)
    .map(([key, amount]) => {
      const from = Math.floor(key / apps.nodes.length)
      const to = key % apps.nodes.length
      // 多应用汇入同一出口时限制细线占位，保证合流处不超出出口卡片。
      const width = Math.min(2, 16 / links.size) + (32 * amount) / (total || 1)
      sources.nodes[from]!.height += width
      apps.nodes[to]!.height += width
      return { from, to, width }
    })
  const center = (i: number, n: number) => (height * (i + 0.5)) / n
  /** 按流带实际宽度错开分叉点，避免一条细线藏在粗线内部。 */
  function port(col: typeof sources, index: number, width: number) {
    const node = col.nodes[index]!
    node.offset += width
    return center(index, col.nodes.length) + node.offset - (node.height + width) / 2
  }
  const left = strokes.map(({ from, to, width }) => {
    const y = port(sources, from, width)
    const end = port(apps, to, width)
    return { from, to, width, path: 'M 22.8 ' + y + ' C 30 ' + y + ' 28 ' + end + ' 35.2 ' + end }
  })
  const span = apps.nodes.reduce((v, node) => v + node.height, 0)
  let offset = (height - span) / 2
  const right = apps.nodes.map((node, i) => {
    const y = center(i, apps.nodes.length)
    const end = offset + node.height / 2
    offset += node.height
    return { width: node.height, path: 'M 64.8 ' + y + ' C 72 ' + y + ' 70 ' + end + ' 77.2 ' + end }
  })
  return { height, left, right, sources: sources.nodes, apps: apps.nodes, total }
})

/** 直连和拒绝始终使用固定语义色，普通节点按列内次序区分。 */
function color(name: string | null, i = 0) {
  if (name === 'DIRECT') return 'var(--positive)'
  if (name?.startsWith('REJECT')) return 'var(--warning)'
  return ['var(--brand)', 'var(--sb-violet)', 'var(--mint)', 'var(--body)', 'var(--quiet)'][i]
}
</script>

<template>
  <div class="sb-columns labels">
    <span>{{ t('原出口', 'Original exit') }}</span><span>{{ t('受影响应用', 'Affected apps') }}</span>
    <span>{{ t('模拟出口', 'Simulated exit') }}</span>
  </div>
  <div class="sb-columns sb-chart" :style="{ height: graph.height + 'px' }">
    <svg :viewBox="'0 0 100 ' + graph.height" preserveAspectRatio="none" aria-hidden="true">
      <path
        v-for="(line, i) in graph.left"
        :key="i"
        :d="line.path"
        :stroke-width="line.width"
        :stroke="color(graph.sources[line.from]!.id, line.from)"
        :class="{ dim: hover && hover !== String(line.to) }"
      />
      <path
        v-for="(line, i) in graph.right"
        :key="'r' + i"
        :d="line.path"
        :stroke-width="line.width"
        :stroke="color(destination)"
        :class="{ dim: hover && hover !== String(i) }"
      />
    </svg>
    <div class="stack">
      <div
        v-for="(node, i) in graph.sources"
        :key="i"
        class="tile exit"
        :style="{ '--tone': color(node.id, i) }"
      >
        <component :is="node.id === 'DIRECT' ? ArrowUpRight : Server" :size="18" />
        <div>
          <b :title="node.id ?? ''">{{ node.id ?? t('其他出口', 'Other exits') }}</b
          ><small>{{ bytes(node.amount) }}</small>
        </div>
      </div>
    </div>
    <div class="stack">
      <button
        v-for="(node, i) in graph.apps"
        :key="i"
        class="tile"
        :disabled="node.id === null"
        @mouseenter="hover = String(i)"
        @mouseleave="hover = undefined"
        @focus="hover = String(i)"
        @blur="hover = undefined"
        @click="node.row && emit('locate', node.row)"
      >
        <Boxes v-if="node.id === null" :size="19" />
        <AppIcon v-else :app-id="node.id" :name="node.row!.app.name" />
        <div>
          <b :title="node.row?.app.name">{{
            node.id === null ? t('其他应用', 'Other apps') : node.row!.app.name
          }}</b>
          <small
            >{{ node.count.toLocaleString() }} {{ t('条', 'connections') }} · {{ bytes(node.amount) }}</small
          >
        </div>
      </button>
    </div>
    <div class="stack">
      <div class="tile exit" :style="{ '--tone': color(destination) }">
        <component :is="destination === 'DIRECT' ? ArrowUpRight : Server" :size="18" />
        <div>
          <b :title="destination">{{ destination }}</b
          ><small>{{ bytes(graph.total) }}</small>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.sb-columns {
  display: grid;
  grid-template-columns: 23% 30% 23%;
  justify-content: space-between;
}
.labels {
  color: var(--quiet);
  font-size: 12px;
  text-align: center;
  margin: 15px 0 6px;
}
.sb-chart {
  position: relative;
  isolation: isolate;
  --sb-violet: color-mix(in srgb, #8854ec 78%, var(--ink));
}
.sb-chart > svg {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  z-index: -1;
}
/* 仅挂载改道结果时沿两段流带展开。悬停高亮与箭头定位不重播。 */
@media (prefers-reduced-motion: no-preference) {
  .sb-chart > svg { animation: sandbox-route .52s ease-in-out; }
  .sb-chart button.tile { animation: sandbox-arrive .24s .18s ease-out; }
  .sb-chart .stack:last-child .tile { animation: sandbox-arrive .24s .42s ease-out; }
}
@keyframes sandbox-route {
  from { clip-path: inset(0 78% 0 0); }
  46% { clip-path: inset(0 64% 0 0); }
  54% { clip-path: inset(0 36% 0 0); }
  to { clip-path: inset(0 22% 0 0); }
}
@keyframes sandbox-arrive {
  50% { transform: scale(1.035); }
}
path {
  vector-effect: non-scaling-stroke;
  fill: none;
  stroke-opacity: 0.38;
}
.dim {
  opacity: 0.15;
}
.stack {
  display: flex;
  flex-direction: column;
  justify-content: space-around;
  min-width: 0;
}
.tile {
  display: flex;
  gap: 10px;
  align-items: center;
  text-align: left;
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 10px;
  height: 55px;
  box-shadow: var(--shadow);
  padding: 6px 11px;
  min-width: 0;
}
.tile > div {
  min-width: 0;
}
.tile :is(b, small) {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tile b {
  font-size: 13px;
  font-weight: 600;
}
.tile small {
  color: var(--quiet);
  font-size: 11px;
  margin-top: 3px;
}
.tile > :first-child {
  flex: none;
}
.tile > span {
  display: grid;
  place-items: center;
  background: var(--tint);
  color: var(--brand);
  border-radius: 6px;
  width: 23px;
  height: 23px;
}
.exit {
  color: var(--tone);
  border-color: color-mix(in srgb, var(--tone) 30%, var(--line));
  background: color-mix(in srgb, var(--tone) 6%, var(--card));
}
button.tile:enabled:hover {
  border-color: var(--brand);
}
button.tile:disabled {
  cursor: default;
}
@container (max-width:680px) {
  .tile {
    gap: 5px;
    padding-inline: 5px;
  }
  .tile b {
    font-size: 12px;
  }
  .tile > :first-child {
    display: none;
  }
}
</style>
