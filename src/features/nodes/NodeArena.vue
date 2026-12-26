<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { Activity, ArrowLeft, ArrowUp, ChevronRight, Globe2, Info, LoaderCircle, Play, RotateCw, Server, Square, Trophy, X, Zap } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useNodeSearch, nodeTitle } from './useNodeSearch'
import { useArena } from './useArena'
import type { Cell } from './arena'
import ArenaIcon from './ArenaIcon.vue'
import trophy from './arena-trophy.svg'
import '@/features/core/tools/tools.css'

defineEmits<{ close: [] }>()
const store = useSubscriptionStore()
const { services, nodes, sites, selected, active, finished, tested, rows, column, fastest, winner,
  failure, list, load, start, stop } = useArena()
const { query, matchesMember, identities } = useNodeSearch(() => store.nodes, () => store.groups, store.nodeNote)
const dialog = ref<HTMLDialogElement>()
const choosingNodes = ref(false)
const draft = ref<string[]>([])
const detail = ref<{ name: string; site: string; cell: Cell }>()
const filtered = computed(() => choosingNodes.value
  ? store.nodes.map(n => n.name).filter(matchesMember)
  : [...services.value.keys()])
const ready = computed(() => !!nodes.value.length && !!sites.value.length)
const winnerLabel = computed(() => column.value < 0 ? t('综合最佳', 'Best overall') :
  t(services.value.get(sites.value[column.value]) + ' 最快', 'Fastest · ' + services.value.get(sites.value[column.value])))
const title = computed(() => detail.value
  ? label(detail.value.name) + ' · ' + services.value.get(detail.value.site)
  : choosingNodes.value ? t('选择节点', 'Select proxies') : t('选择服务', 'Select services'))

/** 仅用别名进行展示，选择、当前标识和测试始终使用节点原名。 */
function label(name: string) {
  return identities.value.get(name)?.label ?? name
}

/** 弹窗编辑使用副本，取消或未更改时保留本轮结果。 */
async function pick(proxies: boolean) {
  detail.value = undefined
  choosingNodes.value = proxies
  draft.value = [...(proxies ? nodes : sites).value]
  query.value = ''
  await nextTick()
  dialog.value?.showModal()
}

/** 按用户勾选顺序排列候选项，不对订阅或首页服务清单进行写入。 */
function apply() {
  const target = choosingNodes.value ? nodes : sites
  const next = draft.value.filter(key => choosingNodes.value ? store.nodeMap.has(key) : services.value.has(key))
  if (next.length !== target.value.length || next.some((key, i) => key !== target.value[i])) target.value = next
  dialog.value?.close()
}

/** 单元格详情只读本轮三次的原始结果，打开时不再次访问目标。 */
function inspect(name: string, site: string, cell?: Cell) {
  if (!cell) return
  detail.value = { name, site, cell }
  dialog.value?.showModal()
}

/** 毫秒以下响应不显示成真实零延迟。 */
function latency(ms: number) {
  return ms === 0 ? '<1' : String(ms)
}

/** 同时保留限流、超时和连接失败的差别。 */
function issue(error?: string) {
  if (error === 'timeout') return t('超时', 'Timeout')
  if (error === 'unreachable') return t('连接失败', 'Failed')
  return error ?? '—'
}
</script>

<template>
  <Teleport to=".topbar .headline">
    <span class="arena-title"><ChevronRight :size="18" />{{ t('节点竞技场', 'Proxy arena') }}</span>
  </Teleport>
  <Teleport to="#page-actions">
    <button class="back" @click="$emit('close')"><ArrowLeft :size="16" />{{ t('返回节点', 'Back to proxies') }}</button>
  </Teleport>
  <div class="arena bee-tools">
    <section class="arena-banner panel">
      <img class="art" :src="trophy" alt="" />
      <div class="leader">
        <div class="kicker"><component :is="active ? Activity : Trophy" :size="18" />
          {{ finished ? winnerLabel : t('节点竞技场', 'Proxy arena') }}
        </div>
        <h2 v-if="winner" :title="winner.name">
          <img v-if="identities.get(winner.name)?.src" :src="identities.get(winner.name)?.src" alt="" />
          <span>{{ label(winner.name) }}</span>
        </h2>
        <h2 v-else><span>{{ active ? t('正在测试', 'Testing') : finished ? t('暂无可达节点', 'No reachable proxy')
          : ready ? t('准备就绪', 'Ready') : t('等待选择', 'Set up test') }}</span></h2>
      </div>
      <div v-if="winner" class="metrics">
        <div>{{ column < 0 ? t('平均响应', 'Avg. response') : t('响应时间', 'Response') }}
          <strong>{{ latency(winner.ms) }} <small>ms</small></strong></div>
        <div>{{ t('服务可达', 'Reachable') }}<strong>{{ winner.reached }} <small>/ {{ sites.length }}</small></strong></div>
        <div :title="t('三轮均可达的服务中，最高与最低耗时之差的平均值', 'Mean range of services with three successful rounds')">
          {{ t('平均波动', 'Avg. variation') }}<strong>{{ winner.spread ?? '—' }} <small v-if="winner.spread != null">ms</small></strong>
        </div>
      </div>
      <div v-else class="metrics">
        <div>{{ t('参赛节点', 'Proxies') }}<strong>{{ nodes.length }}</strong></div>
        <div>{{ t('检测服务', 'Services') }}<strong>{{ sites.length }}</strong></div>
        <div>{{ t('测试轮数', 'Rounds') }}<strong>3</strong></div>
      </div>
    </section>
    <section class="panel matrix">
      <div class="heading">
        <div class="caption"><h2>{{ t('节点对比', 'Compare proxies') }}</h2>
          <span v-if="active" role="status">{{ tested.size }} / {{ nodes.length }} · {{ label(active) }}</span>
          <span v-else-if="finished">{{ t('3 轮测试', '3 rounds') }} · {{ finished }}</span>
          <span v-else-if="tested.size">{{ t('已停止测试') }}</span>
        </div>
        <div class="actions">
          <button class="tool-button" :disabled="!!active" @click="pick(true)">
            <Server :size="16" />{{ t('选择节点', 'Select proxies') }}<b>{{ nodes.length }}</b>
          </button>
          <button class="tool-button" :disabled="!!active || !list" @click="pick(false)">
            <Globe2 :size="16" />{{ t('选择服务', 'Select services') }}<b>{{ sites.length }}</b>
          </button>
          <button v-if="active" class="tool-danger" @click="stop"><Square :size="15" />{{ t('停止测试', 'Stop') }}</button>
          <button v-else class="tool-primary" :disabled="!ready" @click="start">
            <RotateCw v-if="tested.size" :size="16" /><Play v-else :size="16" />
            {{ tested.size ? t('重新测试', 'Retest') : t('开始测试', 'Start test') }}
          </button>
        </div>
      </div>
      <div v-if="active" class="progress"><div :style="{ width: tested.size / nodes.length * 100 + '%' }" /></div>
      <div v-if="failure" class="empty" role="alert">{{ failure }}<button class="tool-button" @click="load">{{ t('重试') }}</button></div>
      <div v-else-if="!ready" class="empty">
        <LoaderCircle v-if="!list" class="spinning" :size="25" /><Trophy v-else :size="29" />
        <p v-if="!store.nodes.length">{{ t('当前订阅暂无可用节点', 'No proxies available for this subscription.') }}</p>
        <p v-else-if="list && !services.size">{{ t('请先在首页「服务检测」中添加服务。', 'Add services in Overview → Service checks first.') }}</p>
        <p v-else>{{ t('选择节点和首页服务检测中的项目，比较各节点的响应时间。', 'Select proxies and services from Overview to compare response times.') }}</p>
      </div>
      <div v-else class="table-wrap">
        <table>
          <thead><tr>
            <th><button :class="{ sorted: column === -1 }" @click="column = -1">{{ t('排名', 'Rank') }}<ArrowUp v-if="column === -1" :size="13" /></button></th>
            <th>{{ t('节点', 'Proxy') }}</th>
            <th v-for="(id, i) in sites" :key="id">
              <button :disabled="!finished" :class="{ sorted: column === i }" :title="services.get(id)" @click="column = column === i ? -1 : i">
                <ArenaIcon :site="id" /><span>{{ services.get(id) }}</span><ArrowUp v-if="column === i" :size="13" />
              </button>
            </th>
            <th>{{ t('平均响应', 'Avg. response') }}</th><th>{{ t('可达', 'Reachable') }}</th>
          </tr></thead>
          <tbody>
            <tr v-for="(row, index) in rows" :key="row.name">
              <td><span v-if="finished && (column < 0 ? row.reached : row.cells[column]?.ms != null)"
                class="rank" :class="'place-' + (index + 1)">{{ index + 1 }}</span><span v-else>—</span></td>
              <td><div class="node" :title="nodeTitle(row.name, store.nodeNote(row.name))">
                <img v-if="identities.get(row.name)?.src" :src="identities.get(row.name)?.src" alt="" /><Globe2 v-else :size="16" />
                <span>{{ label(row.name) }}</span><small v-if="selected.has(row.name)">{{ t('当前', 'Current') }}</small>
              </div></td>
              <td v-if="row.error" :colspan="sites.length" class="problem">{{ row.error }}</td>
              <template v-else>
                <td v-for="(id, i) in sites" :key="id">
                  <button class="score" :disabled="!row.cells[i]" :class="{
                    pending: !row.cells[i], failed: row.cells[i]?.failure,
                    slow: (row.cells[i]?.ms ?? 0) > 150, fastest: finished && row.cells[i]?.ms === fastest[i],
                  }" :title="label(row.name) + ' · ' + services.get(id)" @click="inspect(row.name, id, row.cells[i])">
                    <LoaderCircle v-if="active === row.name" :size="15" class="spinning" />
                    <template v-else-if="row.cells[i]?.ms != null">
                      <Zap v-if="finished && row.cells[i].ms === fastest[i]" :size="14" fill="currentColor" />
                      {{ latency(row.cells[i].ms!) }}<small>ms</small>
                    </template>
                    <template v-else>{{ issue(row.cells[i]?.failure) }}</template>
                  </button>
                </td>
              </template>
              <td class="avg">{{ row.average == null ? '—' : latency(row.average) }} <small v-if="row.average != null">ms</small></td>
              <td :class="row.cells.length ? row.reached === sites.length ? 'ok' : 'problem' : ''">
                {{ row.cells.length ? row.reached + ' / ' + sites.length : '—' }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div class="bottom">
        <div class="legend">
          <span><Zap :size="14" fill="currentColor" />{{ t('单项最快', 'Fastest') }}</span>
          <span>≤ 150 ms</span><span>&gt; 150 ms</span><span>{{ t('未达', 'Failed') }}</span>
        </div>
        <span>{{ column < 0 ? t('可达服务多的优先，再按平均响应时间排名', 'Ranked by reachability, then average response time')
          : t('按所选服务响应时间排名', 'Ranked by the selected service') }}</span>
      </div>
    </section>
    <p class="hint"><Info :size="15" />{{ t('使用独立内核，不切换当前节点。取三轮首次响应耗时的中位数，失败轮排在最后。可达不代表账号或播放权限可用。',
      'An isolated core keeps your selection unchanged. Median of three first responses, failures last. Reachability does not verify account or playback access.') }}</p>
    <dialog ref="dialog" aria-labelledby="arena-title" class="arena-dialog">
      <header><h2 id="arena-title">{{ title }}</h2><button class="iconbtn" :aria-label="t('关闭')" @click="dialog?.close()"><X :size="17" /></button></header>
      <template v-if="detail">
        <div v-for="(attempt, i) in detail.cell.rounds" :key="i" class="round">
          <span>{{ t('第 ' + (i + 1) + ' 轮', 'Round ' + (i + 1)) }}</span>
          <span v-if="'status' in attempt">HTTP {{ attempt.status }} · {{ latency(attempt.ms) }} ms</span>
          <span v-else class="problem">{{ issue(attempt.error) }}</span>
        </div>
        <div class="round"><span>{{ t('中位数', 'Median') }}</span><b>{{ detail.cell.ms == null ? issue(detail.cell.failure) : latency(detail.cell.ms) + ' ms' }}</b></div>
      </template>
      <template v-else>
        <input v-if="choosingNodes" v-model="query" type="search" :placeholder="t('搜索节点', 'Search proxies')" :aria-label="t('搜索节点', 'Search proxies')" />
        <div class="choices">
          <label v-for="key in filtered" :key="key" :title="choosingNodes ? nodeTitle(key, store.nodeNote(key)) : services.get(key)">
            <template v-if="choosingNodes">
              <img v-if="identities.get(key)?.src" :src="identities.get(key)?.src" alt="" /><Globe2 v-else :size="16" />
              <span>{{ label(key) }}</span>
            </template>
            <template v-else><ArenaIcon :site="key" /><span>{{ services.get(key) }}</span></template>
            <input v-model="draft" type="checkbox" :value="key" />
          </label>
          <p v-if="!filtered.length">{{ t('没有匹配项') }}</p>
        </div>
        <footer><span>{{ t('已选', 'Selected') }} {{ draft.length }}</span>
          <button class="tool-button" @click="dialog?.close()">{{ t('取消') }}</button>
          <button class="tool-primary" :disabled="!draft.length" @click="apply">{{ t('确定', 'Confirm') }}</button>
        </footer>
      </template>
    </dialog>
  </div>
</template>

<style scoped src="./arena.css"></style>
