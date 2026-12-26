<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { ArrowLeft, ArrowUp, Check, ChevronRight, CircleCheck, Globe2, Info, LoaderCircle, Play, RotateCw, Server, Square, X, Zap } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useNodeSearch, nodeTitle } from './useNodeSearch'
import { useArena } from './useArena'
import type { Cell } from './arena'
import ServiceIcon from '@/components/ServiceIcon.vue'
import ArenaMedal from './ArenaMedal.vue'
import trophy from './arena-trophy.svg'
import '@/features/core/tools/tools.css'

defineEmits<{ close: [] }>()
const store = useSubscriptionStore()
const { services, nodes, sites, selected, active, finished, tested, rows, column, fastest, leaders,
  failure, list, load, start, stop } = useArena()
const { query, matchesMember, identities } = useNodeSearch(() => store.nodes, () => store.groups, store.nodeNote)
const dialog = ref<HTMLDialogElement>()
/** 未打开服务选择框时不挂载整份列表，只为已显示的表头加载图标。 */
const picking = ref(false)
const choosingNodes = ref(false)
const draft = ref<string[]>([])
const detail = ref<{ name: string; site: string; cell: Cell }>()
const filtered = computed(() => choosingNodes.value
  ? store.nodes.map(n => n.name).filter(matchesMember)
  : [...services.value.keys()])
const ready = computed(() => !!nodes.value.length && !!sites.value.length)
/** 卡片和表格采用相同的服务列，单项排名时保留服务名称，避免误读为平均响应。 */
const rankedService = computed(() => services.value.get(sites.value[column.value])?.name)
const places = computed(() => [t('冠军', '1st place'), t('亚军', '2nd place'), t('季军', '3rd place')])
const title = computed(() => detail.value
  ? label(detail.value.name) + ' · ' + services.value.get(detail.value.site)?.name
  : choosingNodes.value ? t('选择节点', 'Select proxies') : t('选择服务', 'Select services'))

/** 仅用别名进行展示，选择、当前标识和测试始终使用节点原名。 */
function label(name: string) {
  return identities.value.get(name)?.label ?? name
}

/** 弹窗编辑使用副本，取消或未更改时保留本轮结果。 */
async function pick(proxies: boolean) {
  detail.value = undefined
  picking.value = true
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
    <section v-if="leaders.length" class="podium" :aria-label="rankedService ?? t('综合排名', 'Overall ranking')">
      <article v-for="(row, index) in leaders" :key="row.name" class="award" :class="'place-' + (index + 1)">
        <div class="tier">{{ places[index] }}<span v-if="rankedService" :title="rankedService"> · {{ rankedService }}</span></div>
        <h2 :title="nodeTitle(row.name, store.nodeNote(row.name))">
          <img v-if="identities.get(row.name)?.src" :src="identities.get(row.name)?.src" alt="" />
          <span>{{ label(row.name) }}</span>
        </h2>
        <div class="metrics">
          <span :title="rankedService ?? t('平均响应', 'Avg. response')"><strong>{{ latency(row.ms) }}</strong> ms</span>
          <span>{{ t('可达', 'Reached') }} {{ row.reached }} / {{ sites.length }}</span>
          <span :title="t('三轮均可达的服务中，最高与最低耗时之差的平均值', 'Mean range of services with three successful rounds')">
            {{ t('波动', 'Range') }} {{ row.spread ?? '—' }}<template v-if="row.spread != null"> ms</template>
          </span>
        </div>
        <ArenaMedal :place="index + 1" />
      </article>
    </section>
    <section class="panel matrix">
      <div class="heading">
        <div class="caption">
          <h2>{{ t('节点排名', 'Proxy ranking') }}</h2>
          <span v-if="active" role="status">{{ tested.size }} / {{ nodes.length }} · {{ label(active) }}</span>
          <template v-else-if="finished">
            <span v-if="leaders.length" class="done"><CircleCheck :size="14" />{{ t('测试完成', 'Completed') }}</span>
            <span v-else>{{ t('暂无可达节点', 'No reachable proxy') }}</span>
            <span>{{ t('3 轮', '3 rounds') }} · {{ finished }}</span>
          </template>
          <span v-else-if="tested.size">{{ t('已停止测试') }}</span>
          <span v-else>{{ t('3 轮测试', '3 rounds') }}</span>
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
        <LoaderCircle v-if="!list" class="spinning" :size="25" />
        <img v-else class="trophy" :src="trophy" alt="" />
        <h3 v-if="list && services.size && store.nodes.length">{{ t('准备参赛', 'Set up the test') }}</h3>
        <p v-if="!store.nodes.length">{{ t('当前订阅暂无可用节点', 'No proxies available for this subscription.') }}</p>
        <p v-else-if="list && !services.size">{{ t('请先在首页「服务检测」中添加服务。', 'Add services in Overview → Service checks first.') }}</p>
        <p v-else-if="list">{{ t('选择节点和服务，比较各节点的响应时间。', 'Select proxies and services to compare response times.') }}</p>
      </div>
      <div v-else class="table-wrap">
        <table>
          <thead><tr>
            <th><button :class="{ sorted: column === -1 }" @click="column = -1">{{ t('排名', 'Rank') }}<ArrowUp v-if="column === -1" :size="13" /></button></th>
            <th>{{ t('节点', 'Proxy') }}</th>
            <th v-for="(id, i) in sites" :key="id">
              <button :disabled="!finished" :class="{ sorted: column === i }" :title="services.get(id)?.name" @click="column = column === i ? -1 : i">
                <ServiceIcon :site="services.get(id)" :instance="store.runtime?.instance" />
                <span>{{ services.get(id)?.name }}</span><ArrowUp v-if="column === i" :size="13" />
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
                  }" :title="label(row.name) + ' · ' + services.get(id)?.name" @click="inspect(row.name, id, row.cells[i])">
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
      <div v-if="ready" class="bottom">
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
    <dialog ref="dialog" aria-labelledby="arena-title" class="arena-dialog" :class="{ picker: picking }" @close="picking = false">
      <header><h2 id="arena-title">{{ title }}</h2><button class="iconbtn" :aria-label="t('关闭')" @click="dialog?.close()"><X :size="17" /></button></header>
      <template v-if="detail">
        <div v-for="(attempt, i) in detail.cell.rounds" :key="i" class="round">
          <span>{{ t('第 ' + (i + 1) + ' 轮', 'Round ' + (i + 1)) }}</span>
          <span v-if="'status' in attempt">HTTP {{ attempt.status }} · {{ latency(attempt.ms) }} ms</span>
          <span v-else class="problem">{{ issue(attempt.error) }}</span>
        </div>
        <div class="round"><span>{{ t('中位数', 'Median') }}</span><b>{{ detail.cell.ms == null ? issue(detail.cell.failure) : latency(detail.cell.ms) + ' ms' }}</b></div>
      </template>
      <template v-else-if="picking">
        <input v-if="choosingNodes" v-model="query" type="search" :placeholder="t('搜索节点', 'Search proxies')" :aria-label="t('搜索节点', 'Search proxies')" />
        <div class="choices" :class="choosingNodes ? 'proxy-choices' : 'service-choices'">
          <label v-for="key in filtered" :key="key" :title="choosingNodes ? nodeTitle(key, store.nodeNote(key)) : services.get(key)?.name">
            <template v-if="choosingNodes">
              <img v-if="identities.get(key)?.src" :src="identities.get(key)?.src" alt="" /><Globe2 v-else :size="16" />
              <span>{{ label(key) }}</span>
            </template>
            <template v-else>
              <ServiceIcon :site="services.get(key)" :instance="store.runtime?.instance" :size="24" />
              <span>{{ services.get(key)?.name }}</span>
            </template>
            <input v-model="draft" type="checkbox" :value="key" />
            <Check class="tick" :size="16" aria-hidden="true" />
          </label>
          <p v-if="!filtered.length">{{ t('没有匹配项') }}</p>
        </div>
        <footer><span>{{ t('已选', 'Selected') }} <b>{{ draft.length }}</b> / {{ choosingNodes ? store.nodes.length : services.size }}</span>
          <button class="tool-button" @click="dialog?.close()">{{ t('取消') }}</button>
          <button class="tool-primary" :disabled="!draft.length" @click="apply">{{ t('确定', 'Confirm') }}</button>
        </footer>
      </template>
    </dialog>
  </div>
</template>

<style scoped src="./arena.css"></style>
