<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useDocumentVisibility, useElementSize } from '@vueuse/core'
import {
  ArrowLeft,
  ArrowLeftRight,
  ArrowRight,
  ArrowUpRight,
  Boxes,
  ChartNoAxesColumn,
  ChevronRight,
  Pin,
  Server,
  Waypoints,
} from '@lucide/vue'
import { count, t } from '@/lib/i18n'
import AppIcon from '@/components/AppIcon.vue'
import { speed, type Row } from './snapshot'
import { bytes } from '@/features/traffic/store'
import { buildFlow, traceFlow, visibleFlow, type Direction, type FlowNode } from './flow'

import type { AppRoute } from '@/services/enhancements'

const props = defineProps<{
  rows: Row[]
  paused: boolean
  history?: boolean
  /** 回放只允许追踪路径，不展示字节数、方向切换或编辑入口。 */
  replay?: boolean
  routing?: string
  routes?: Record<string, AppRoute>
  saving?: boolean
}>()
const emit = defineEmits<{ route: [id?: string] }>()
/** 历史流带表示所选连接累计字节，不能把它们展示为当前速率。 */
function amount(value?: number) {
  return props.history && value != null ? bytes(value) : speed(value)
}
const direction = defineModel<Direction>('direction', { required: true })
const canvas = ref<HTMLElement>()
const { width, height } = useElementSize(canvas)
const visibility = useDocumentVisibility()
const graph = computed(() =>
  buildFlow(props.rows, props.replay ? 'connections' : direction.value, width.value, height.value),
)
/** 两侧独立滚动，只重绘可见分支，统计仍使用所有筛选结果。 */
const scroll = ref({ app: 0, host: 0 })
const viewport = computed(() => visibleFlow(graph.value, scroll.value.app, scroll.value.host))
/** 滚动时清理离开视口的悬停项，保留用户点击锁定的路径。 */
function onScroll(event: Event, column: 'app' | 'exit' | 'host') {
  if (column === 'exit') return
  scroll.value[column] = (event.currentTarget as HTMLElement).scrollTop
  hover.value = ''
}
const directions = computed(() =>
  direction.value === 'both' ? (['down', 'up'] as const) : [direction.value],
)
const pinned = ref('')
const hover = ref('')
const active = computed(() => pinned.value || hover.value)
const focus = computed(() => (active.value ? traceFlow(graph.value, active.value) : undefined))
const selected = computed(() => graph.value.nodes.find((n) => n.id === active.value))
const cardBody = ref<HTMLElement>()
const { height: cardHeight } = useElementSize(cardBody)

/** 明细只有在需要滚动时才接收鼠标，避免挡住相邻行的悬停操作。 */
function leaveNode(event: MouseEvent) {
  if (event.relatedTarget instanceof Element && event.relatedTarget.closest('.process-card')) return
  hover.value = ''
}

/** 悬停明细只占用应用列，避免挡住正在追踪的出口和连线。 */
const processCard = computed(() => {
  const node = viewport.value.app.nodes.find((n) => n.id === hover.value)
  if (!node?.processes || node.processes.size < 2 || props.routing === node.appId) return
  const center = node.y - scroll.value.app
  const above = center > height.value / 2
  const offset = (above ? height.value - center : center) + 20
  const available = height.value - offset
  return {
    node,
    entries: [...node.processes].sort(([a], [b]) => a.localeCompare(b)),
    scrollable: cardHeight.value + 18 > available,
    style: { [above ? 'bottom' : 'top']: offset + 'px', maxHeight: available + 'px' },
  }
})

/** 上下行共用一条流带，反向粒子各占一条轨迹。 */
function particleStyle(key: 'up' | 'down', rate: number, paired: boolean) {
  const offset = paired ? (key === 'down' ? -2.6 : 2.6) : 0
  return {
    transform: `translateY(${offset}px)`,
    '--period': 4.8 - 2.7 * Math.sqrt(rate / graph.value.peak) + 's',
  }
}

/** 长名称和窄窗口省略的数值可通过悬停查看。 */
function nodeTitle(node: FlowNode) {
  const title = node.processes
    ? label(node) + ' (' + [...node.processes.keys()].join(', ') + ')'
    : label(node)
  if (props.replay) return title + ' · ' + count(node.count, '连接')
  return [title, count(node.count, '连接'), '↓ ' + amount(node.down), '↑ ' + amount(node.up)].join(' · ')
}

// 快照、筛选或窗口尺寸变化后，已消失的路径不能继续压暗其余流带。
watch(graph, ({ nodes }) => {
  if (!nodes.some((n) => n.id === pinned.value)) pinned.value = ''
  if (!nodes.some((n) => n.id === hover.value)) hover.value = ''
})

/** 实时和历史应用共用入口，未知进程、出口和目标只固定路径。 */
function editable(node: FlowNode) {
  return !props.replay && node.column === 'app' && !!node.appId && !!node.processes?.size
}

/** 面板关闭时解除对应的路径高亮，保留单独选中的出口和目标。 */
watch(() => props.routing, (id, previous) => {
  if (!id && previous && graph.value.nodes.some((n) => n.appId === previous && n.id === pinned.value))
    pinned.value = ''
})

/** 面板与流向图共用选择，不修改列表选中集和断开范围。 */
function toggle(node?: FlowNode) {
  if (props.saving) return
  const id = node?.id ?? ''
  pinned.value = pinned.value === id ? '' : id
  hover.value = ''
  if (!props.replay) emit('route', node && editable(node) && pinned.value ? node.appId : undefined)
}

/** 长域名优先保留末两段以方便辨认，分段仅用于省略显示，不参与流量归并。 */
function hostParts(host: string) {
  const cut = host.lastIndexOf('.', host.lastIndexOf('.') - 1) + 1
  return [host.slice(0, cut), host.slice(cut)]
}

/** 使用内核给出的名称，缺失和长尾分组分别标注。 */
function label(node: FlowNode) {
  if (node.folded) {
    const other = {
      app: t('其他应用', 'Other apps'),
      exit: t('其他出口', 'Other routes'),
      host: t('其他目标', 'Other targets'),
    }
    return other[node.column] + ' (' + node.folded + ')'
  }
  if (node.column === 'exit' && node.name === 'DIRECT') return t('直连', 'Direct')
  if (node.name) return node.name
  return {
    app: t('未知进程', 'Unknown process'),
    exit: t('未知出口', 'Unknown route'),
    host: t('未知目标', 'Unknown target'),
  }[node.column]
}

/** 页脚与图使用同一份筛选结果，顶部总速率仍来自内核的全局计数器。 */
const summary = computed(() => {
  const { apps, exits, hosts } = graph.value
  const total = props.history
    ? props.rows.reduce((n, r) => n + (r.connections ?? 1), 0)
    : props.rows.length
  return t(
    `${total} 条连接 · ${apps} 个应用 · ${exits} 个出口 · ${hosts} 个目标`,
    `Connections ${total} · Apps ${apps} · Routes ${exits} · Targets ${hosts}`,
  )
})
</script>

<template>
  <div
    class="flow"
    :class="{
      frozen: paused || visibility !== 'visible',
      replay,
      both: !replay && direction === 'both',
      dense: graph.dense,
    }"
    @keydown.esc="toggle()"
  >
    <div class="flow-scroll">
      <div v-if="!replay" class="flow-bar">
        <h2>
          <ChartNoAxesColumn :size="17" />{{
            history ? t('历史流向', 'Historical flow') : t('流量分布', 'Traffic flow')
          }}
        </h2>
        <div class="segments" role="group" :aria-label="t('流量方向', 'Traffic direction')">
          <button type="button" :aria-pressed="direction === 'both'" @click="direction = 'both'">
            <ArrowLeftRight :size="15" />{{ t('双向', 'Both') }}
          </button>
          <button type="button" :aria-pressed="direction === 'down'" @click="direction = 'down'">
            <ArrowLeft :size="15" />{{ t('下载', 'Download') }}
          </button>
          <button type="button" :aria-pressed="direction === 'up'" @click="direction = 'up'">
            <ArrowRight :size="15" />{{ t('上传', 'Upload') }}
          </button>
        </div>
      </div>
      <div class="diagram">
        <div
          ref="canvas"
          class="flow-canvas"
          :style="{ '--app-width': graph.sizes.app + 'px', '--host-width': graph.sizes.host + 'px' }"
        >
          <div class="columns">
            <span
              >{{ t('应用', 'Apps') }}
              <span v-if="graph.apps > viewport.app.nodes.length" class="range"
                >{{ viewport.app.start + 1 }}–{{ viewport.app.end }} / {{ graph.apps }}</span
              >
            </span>
            <span>{{ t('路由出口', 'Route') }}</span>
            <span
              >{{ t('目标域名 / IP', 'Host / IP') }}
              <span v-if="graph.hosts > viewport.host.nodes.length" class="range"
                >{{ viewport.host.start + 1 }}–{{ viewport.host.end }} / {{ graph.hosts }}</span
              >
            </span>
          </div>
          <svg width="100%" height="100%" aria-hidden="true">
            <g
              v-for="(link, i) in viewport.links"
              :key="link.id"
              :class="{ dimmed: focus && !focus.has(link.id) }"
              :style="{
                color: (link.from.column === 'exit' ? link.from : link.to).color,
                '--lag': -(i % 7) * 0.53 + 's',
              }"
            >
              <template v-if="link.rate">
                <path class="ribbon" :d="link.path" :stroke-width="link.thickness" />
                <path class="spine" :d="link.path" />
                <template v-for="key in directions" :key="key">
                  <g
                    v-if="!history && link[key]"
                    :class="key"
                    :style="
                      particleStyle(key, link[key], direction === 'both' && !!link.down && !!link.up)
                    "
                  >
                    <path class="particle halo" :d="link.path" pathLength="100" />
                    <path class="particle" :d="link.path" pathLength="100" />
                  </g>
                </template>
              </template>
              <path v-else class="idle" :d="link.path" />
            </g>
          </svg>
          <div
            v-for="(nodes, column) in viewport.columns"
            :key="column"
            :class="column + '-list'"
            @scroll="onScroll($event, column)"
          >
            <div v-if="column !== 'exit'" :style="{ height: graph.heights[column] + 'px' }" />
            <button
              v-for="node in nodes"
              :key="node.id"
              type="button"
              class="flow-node"
              :class="[node.column, { dimmed: focus && !focus.has(node.id) }]"
              :style="{
                left: column === 'exit' ? node.x - node.width / 2 + 'px' : undefined,
                top: node.y + 'px',
                width: node.width + 'px',
                '--tone': node.color,
              }"
              :aria-pressed="pinned === node.id"
              :aria-label="nodeTitle(node) + (editable(node) ? ' · ' + t('应用分流', 'App routing') : '')"
              :title="(node.processes?.size ?? 0) > 1 ? undefined : nodeTitle(node)"
              @mouseenter="hover = node.id"
              @mouseleave="leaveNode"
              @focus="hover = node.id"
              @blur="hover = ''"
              @click="toggle(node)"
            >
              <span v-if="node.column !== 'host'" class="symbol">
                <Boxes v-if="node.folded" :size="17" />
                <AppIcon v-else-if="node.column === 'app'" :app-id="node.appId" :name="node.name" />
                <ArrowUpRight v-else-if="node.name === 'DIRECT'" :size="19" />
                <Server v-else :size="17" />
              </span>
              <span class="caption">
                <b
                  v-if="
                    node.column === 'host' &&
                    node.name &&
                    node.name.length > 22 &&
                    !node.name.includes(':')
                  "
                  class="hostname"
                >
                  <span v-for="(part, index) in hostParts(node.name)" :key="index">{{ part }}</span>
                </b>
                <b v-else>{{ label(node) }}</b>
                <small v-if="!replay" :class="{ inactive: !node.rate }">
                  <span v-for="key in directions" :key="key" :class="key">
                    <i>{{ key === 'down' ? '↓' : '↑' }}</i> {{ amount(node[key]) }}
                  </span>
                </small>
              </span>
              <span v-if="replay" class="node-count">{{ node.count }}</span>
              <template v-else-if="editable(node)">
                <Pin v-if="routes?.[node.appId!]" class="route-mark pinned" :size="13" />
                <ChevronRight v-else class="route-mark" :size="14" />
              </template>
            </button>
          </div>
          <aside
            v-if="processCard"
            :key="processCard.node.id"
            role="tooltip"
            class="process-card"
            :class="{ scrollable: processCard.scrollable }"
            :style="processCard.style"
            @mouseleave="hover = ''"
          >
            <section ref="cardBody">
              <header>
                <b>{{ label(processCard.node) }}</b>
                <span>{{
                  t(
                    processCard.entries.length + ' 个进程名',
                    processCard.entries.length + ' process names',
                  )
                }}</span>
              </header>
              <div v-for="[name, total] in processCard.entries" :key="name">
                <span>{{ name }}</span>
                <small>{{ count(total, '连接') }}</small>
              </div>
            </section>
          </aside>
        </div>
      </div>
    </div>
    <div v-if="!replay" class="flow-footer">
      <Waypoints :size="16" />
      <span v-if="selected" class="selection">
        <b>{{ label(selected) }}</b> · {{ count(selected.count, '连接') }} · ↓
        {{ amount(selected.down) }} ↑ {{ amount(selected.up) }}
      </span>
      <span v-else>{{ summary }}</span>
      <span v-if="history" class="legend">{{
        t('线宽表示累计流量', 'Width shows cumulative bytes')
      }}</span>
      <span v-else-if="direction === 'both'" class="legend">
        <span class="down">← {{ t('下载', 'Download') }}</span>
        <span class="up">→ {{ t('上传', 'Upload') }}</span>
        {{ t('线宽表示合计速率', 'Width shows combined speed') }}
      </span>
      <span v-else class="legend">
        {{
          direction === 'down'
            ? t('线宽表示下载速率', 'Width shows download speed')
            : t('线宽表示上传速率', 'Width shows upload speed')
        }}
      </span>
    </div>
  </div>
</template>

<style scoped src="./flow.css"></style>
