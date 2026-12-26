<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  ArrowDown,
  ArrowUp,
  Cable,
  ChevronDown,
  ChevronRight,
  ChevronsUpDown,
  ChevronUp,
  GitFork,
  List,
  LoaderCircle,
  MemoryStick,
  Pause,
  Play,
  Power,
  RefreshCw,
  Search,
  Unplug,
  Waypoints,
  X,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import { bytes, useTraffic } from '@/features/traffic/store'
import ToolPrompt from '@/features/core/tools/ToolPrompt.vue'
import '@/features/core/tools/tools.css'
import { details, duration, speed } from './snapshot'
import { useConnections } from './useConnections'
import ListPager from '@/components/ListPager.vue'
import AppIcon from '@/components/AppIcon.vue'
import ConnectionFlow from './ConnectionFlow.vue'
import RuleExplanation from './RuleExplanation.vue'
import ConnectionHistory from './ConnectionHistory.vue'
import RetentionDialog from '@/components/RetentionDialog.vue'
import type { Direction } from './flow'
import { useAppRouting } from './useAppRouting'
import AppRoutingDialog from './AppRoutingDialog.vue'

const traffic = useTraffic()
// 两种视图共用当前快照和筛选条件，切换时不重启采样，也不写入全局配置。
const flow = ref(true)
const history = ref(false)
const flowDirection = ref<Direction>('both')
const {
  instance,
  frame,
  memory,
  interval,
  paused,
  loading,
  error,
  result,
  failed,
  prompt,
  busy,
  blocked,
  query,
  protocol,
  route,
  selected,
  expanded,
  page,
  list,
  total,
  last,
  start,
  rows,
  filtered,
  sortField,
  descending,
  sortBy,
  checks,
  checkPage,
  refresh,
  disconnect,
} = useConnections(history)
// 读取失败时不能把上一份快照当作活动会话，也不能误报代理已关闭。
const syncError = computed(() =>
  !instance.value ? traffic.failure || traffic.live?.syncError : undefined,
)
const status = computed(() => {
  if (error.value || syncError.value) return t('刷新失败', 'Refresh failed')
  if (traffic.coreState === 'failed') return t('内核异常', 'Core error')
  if (traffic.coreState !== 'running') return t('内核未运行', 'Core not running')
  if (!instance.value) return t('同步中', 'Syncing')
  if (paused.value) return t('已暂停', 'Paused')
  return frame.value ? t('实时更新', 'Live') : t('读取中', 'Loading')
})
const { app, view, busy: saving, error: routeError, undo, selectApp, load, apply, revert } =
  useAppRouting(frame)
const filters = computed(() => !!(query.value.trim() || protocol.value || route.value))
const closeAll = computed(() => t('全部断开', 'Disconnect all'))
const toggleLabel = computed(() => (paused.value ? t('继续刷新', 'Resume') : t('暂停刷新', 'Pause')))
const search = computed(() =>
  t('搜索域名、IP、应用、进程、规则或节点', 'Search hosts, IPs, apps, rules or proxies'),
)

// 表头上下两行与每个单元格的实时速率、累计流量逐一对应。
const sortColumns = computed(
  () =>
    [
      [
        { field: 'down', label: t('下载速率', 'Down rate') },
        { field: 'download', label: t('累计下载', 'Received') },
      ],
      [
        { field: 'up', label: t('上传速率', 'Up rate') },
        { field: 'upload', label: t('累计上传', 'Sent') },
      ],
      [{ field: 'duration', label: t('持续时间', 'Duration') }],
    ] as const,
)
const direction = computed(() => (descending.value ? 'descending' : 'ascending'))

/** 同时清空文本和两个筛选条件，回到全部活动连接。 */
function reset() {
  query.value = protocol.value = route.value = ''
}
</script>

<template>
  <Teleport to="#page-actions">
    <RetentionDialog scope="connectionRetentionDays" />
    <div class="segments source-switch" role="group" :aria-label="t('连接来源', 'Connection source')">
      <button type="button" :disabled="busy" :aria-pressed="!history" @click="history = false">
        {{ t('实时', 'Live') }}
      </button>
      <button type="button" :disabled="busy" :aria-pressed="history" @click="history = true">
        {{ t('历史', 'History') }}
      </button>
    </div>
    <div class="segments view-switch" role="group" :aria-label="t('连接视图', 'Connection view')">
      <button type="button" :aria-pressed="flow" :aria-label="t('流向', 'Flow')" @click="flow = true">
        <GitFork :size="16" style="transform: rotate(90deg)" /><span>{{ t('流向', 'Flow') }}</span>
      </button>
      <button type="button" :aria-pressed="!flow" :aria-label="t('列表', 'List')" @click="flow = false">
        <List :size="16" /><span>{{ t('列表', 'List') }}</span>
      </button>
    </div>
  </Teleport>
  <div class="routing-host">
    <AppRoutingDialog
      v-if="app"
      :key="app.id"
      :app="app"
      :rows="frame?.rows ?? []"
      :view="view"
      :busy="saving"
      :error="routeError"
      @close="selectApp()"
      @retry="load"
      @save="apply"
    />
    <div v-if="undo || (routeError && !app)" class="route-notice" role="status">
      <template v-if="undo">
        <span>{{ undo.app.name }} · {{ view?.routes[undo.app.id]?.policy === 'DIRECT'
          ? t('直连', 'Direct') : view?.routes[undo.app.id]?.policy || t('跟随规则', 'Follow rules') }}</span>
        <button type="button" @click="revert">{{ t('撤销', 'Undo') }}</button>
      </template>
      <template v-else>
        <span>{{ routeError }}</span>
        <button type="button" @click="load">{{ t('重试', 'Retry') }}</button>
      </template>
    </div>
    <ConnectionHistory v-if="history" :flow="flow" v-model:direction="flowDirection"
      :routing="app?.id" :routes="view?.routes" :saving="saving" @route="selectApp" />
    <div v-else class="connections bee-tools">
    <section class="summary panel" :aria-label="t('当前会话', 'Current session')">
      <article>
        <div><Cable :size="16" />{{ t('活动连接', 'Active connections') }}</div>
        <strong>{{ frame?.rows.length ?? '—' }}</strong>
        <span class="state" :class="{ live: instance && frame && !error && !paused }">{{ status }}</span>
      </article>
      <article>
        <div><ArrowDown :size="16" class="down" />{{ t('下载速率', 'Download') }}</div>
        <strong>{{ speed(frame?.down) }}</strong>
        <span
          >{{ t('本次下载', 'Received') }} · {{ frame ? bytes(frame.total.downloadTotal) : '—' }}</span
        >
      </article>
      <article>
        <div><ArrowUp :size="16" class="up" />{{ t('上传速率', 'Upload') }}</div>
        <strong>{{ speed(frame?.up) }}</strong>
        <span>{{ t('本次上传', 'Sent') }} · {{ frame ? bytes(frame.total.uploadTotal) : '—' }}</span>
      </article>
      <article>
        <div><MemoryStick :size="16" />{{ t('内存占用', 'Memory') }}</div>
        <strong>{{ memory != null ? bytes(memory) : '—' }}</strong>
        <span>{{ t('当前内核进程', 'Core process') }}</span>
      </article>
    </section>
    <section
      class="panel records"
      :aria-label="flow ? t('连接流向', 'Connection flow') : t('连接列表', 'Connection list')"
    >
      <div v-if="syncError" class="vacant" role="alert">
        <Cable :size="26" />
        <h2>{{ t('无法读取连接状态', 'Unable to read connection status') }}</h2>
        <p>{{ syncError }}</p>
        <button class="tool-button" @click="traffic.poll(true)">{{ t('重试', 'Retry') }}</button>
      </div>
      <div v-else-if="!traffic.on" class="vacant">
        <Power :size="26" />
        <h2>{{ t('内核尚未启动', 'Core not running') }}</h2>
        <p>
          {{
            t(
              '在运行概览中启动内核后，可在这里查看和管理活动连接。',
              'Start the core in Overview to view and manage active connections here.',
            )
          }}
        </p>
        <button class="tool-button" @click="$router.push('/')">
          {{ t('前往概览', 'Go to Overview') }} <ChevronRight :size="14" />
        </button>
      </div>
      <template v-else>
        <div class="tool-row toolbar">
          <label class="tool-grow connection-search"
            ><Search :size="16" /><input
              type="search"
              v-model="query"
              autocomplete="off"
              spellcheck="false"
              :aria-label="search"
              :placeholder="search"
          /></label>
          <select v-model="protocol" :aria-label="t('网络协议', 'Protocol')">
            <option value="">{{ t('全部协议', 'All protocols') }}</option>
            <option value="TCP">TCP</option>
            <option value="UDP">UDP</option>
          </select>
          <select v-model="route" :aria-label="t('出口类型', 'Route')">
            <option value="">{{ t('全部出口', 'All routes') }}</option>
            <option value="proxy">{{ t('代理', 'Proxy') }}</option>
            <option value="direct">{{ t('直连', 'Direct') }}</option>
            <option value="other">{{ t('其他', 'Other') }}</option>
          </select>
          <div class="sampling">
            <select
              v-model.number="interval"
              :aria-label="t('刷新间隔', 'Refresh interval')"
              :disabled="busy"
            >
              <option v-for="s in [1, 2, 5, 10]" :key="s" :value="s * 1000">
                {{ t('每 ' + s + ' 秒', 'Every ' + s + ' s') }}
              </option>
            </select>
            <button
              type="button"
              class="tool-button"
              :aria-pressed="paused"
              :aria-label="toggleLabel"
              :title="toggleLabel"
              :disabled="busy"
              @click="paused = !paused"
            >
              <component :is="paused ? Play : Pause" :size="15" />
            </button>
            <button
              type="button"
              class="tool-button"
              :aria-label="t('刷新', 'Refresh')"
              :title="t('刷新', 'Refresh')"
              :disabled="loading || busy || !instance"
              @click="refresh"
            >
              <RefreshCw :size="15" />
            </button>
          </div>
          <button
            type="button"
            class="tool-danger"
            :disabled="blocked || !frame?.rows.length"
            @click="disconnect('all')"
          >
            <Unplug :size="15" />{{ closeAll }}
          </button>
        </div>
        <div class="tool-row feedback" v-if="error || result">
          <span
            class="tool-grow"
            :class="error || failed ? 'tool-error' : 'tool-ok'"
            :role="error || failed ? 'alert' : 'status'"
            >{{ error || result }}</span
          >
          <button v-if="!error" class="iconbtn" :aria-label="t('关闭', 'Dismiss')" @click="result = ''">
            <X :size="15" />
          </button>
        </div>
        <div v-if="!rows.length" class="vacant" role="status">
          <LoaderCircle v-if="!frame && loading" class="spinning" :size="25" />
          <Search v-else-if="filters" :size="25" />
          <Cable v-else :size="25" />
          <h2>
            {{
              !frame
                ? status
                : filters
                  ? t('没有匹配的连接', 'No matching connections')
                  : t('暂无活动连接', 'No active connections')
            }}
          </h2>
          <button v-if="filters" class="tool-button" @click="reset">
            {{ t('清除筛选', 'Clear filters') }}
          </button>
          <p v-else-if="frame && !paused && !error">
            {{
              t(
                '应用通过 Clash Bee 发起连接后会显示在这里。',
                'Connections will appear here when an app uses Clash Bee.',
              )
            }}
          </p>
        </div>
        <div v-else v-show="!flow" class="scroll" ref="list">
          <table>
            <colgroup>
              <col class="check-col" />
              <col />
              <col class="route-col" />
              <col class="rate-col" />
              <col class="rate-col" />
              <col class="age-col" />
              <col class="action-col" />
            </colgroup>
            <thead>
              <tr>
                <th scope="col">
                  <input
                    type="checkbox"
                    :aria-label="t('选择当前页', 'Select this page')"
                    :checked="checks === rows.length"
                    :indeterminate="checks > 0 && checks < rows.length"
                    :disabled="blocked"
                    @change="checkPage(($event.target as HTMLInputElement).checked)"
                  />
                </th>
                <th scope="col">{{ t('目标与应用', 'Target and app') }}</th>
                <th scope="col">{{ t('出口与规则', 'Route and rule') }}</th>
                <th
                  v-for="column in sortColumns"
                  :key="column[0].field"
                  scope="col"
                  class="numeric sortable"
                  :aria-sort="
                    column.some((option) => option.field === sortField) ? direction : undefined
                  "
                >
                  <button
                    v-for="option in column"
                    :key="option.field"
                    type="button"
                    class="sort-button"
                    :aria-pressed="sortField === option.field"
                    :title="
                      option.label +
                      ' · ' +
                      (sortField === option.field && descending
                        ? t('点击升序排列', 'Sort ascending')
                        : t('点击降序排列', 'Sort descending'))
                    "
                    @click="sortBy(option.field)"
                  >
                    {{ option.label }}
                    <component
                      :is="
                        sortField !== option.field
                          ? ChevronsUpDown
                          : descending
                            ? ChevronDown
                            : ChevronUp
                      "
                      :size="13"
                      aria-hidden="true"
                    />
                  </button>
                </th>
                <th scope="col">
                  <span class="sr-only">{{ t('操作', 'Actions') }}</span>
                </th>
              </tr>
            </thead>
            <tbody
              v-for="row in rows"
              :key="row.item.id"
              :class="{ marked: selected.has(row.item.id) || expanded === row.item.id }"
            >
              <tr>
                <td>
                  <input
                    type="checkbox"
                    v-model="selected"
                    :value="row.item.id"
                    :aria-label="t('选择', 'Select') + ' ' + row.target"
                    :disabled="blocked"
                  />
                </td>
                <td>
                  <button
                    class="target"
                    :aria-expanded="expanded === row.item.id"
                    @click="expanded = expanded === row.item.id ? '' : row.item.id"
                  >
                    <ChevronDown :size="15" />
                    <span
                      ><b :title="row.target">{{ row.target }}</b
                      ><small :title="row.item.metadata.process || row.item.metadata.processPath"
                        ><em v-if="row.protocol">{{ row.protocol }}</em
                        ><AppIcon :app-id="row.app.id" :name="row.app.name" compact />{{ row.app.name }}</small
                      ></span
                    >
                  </button>
                </td>
                <td>
                  <b :title="row.item.chains?.slice().reverse().join(' → ')">{{
                    row.item.chains?.[0] === 'DIRECT' ? t('直连', 'Direct') : row.item.chains?.[0] || '—'
                  }}</b>
                  <small :title="row.item.rulePayload">{{
                    [row.item.rule, row.item.rulePayload].filter(Boolean).join(' · ') || '—'
                  }}</small>
                </td>
                <td class="numeric">
                  <b>{{ speed(row.down) }}</b><small>{{ bytes(row.item.download) }}</small>
                </td>
                <td class="numeric">
                  <b>{{ speed(row.up) }}</b><small>{{ bytes(row.item.upload) }}</small>
                </td>
                <td class="numeric elapsed">{{ duration(row.started, frame!.wallTime) }}</td>
                <td class="row-actions">
                  <button
                    class="iconbtn quick-route"
                    :disabled="saving || !row.app.id || !row.app.process"
                    :title="row.app.process ? t('应用分流', 'App routing') : row.app.name"
                    :aria-label="t('应用分流', 'App routing') + ' ' + row.app.name"
                    :aria-pressed="app?.id === row.app.id"
                    @click="selectApp(row.app.id)"
                  >
                    <Waypoints :size="15" />
                  </button>
                  <button
                    class="iconbtn unplug"
                    :disabled="blocked"
                    :title="t('断开连接', 'Disconnect')"
                    :aria-label="t('断开', 'Disconnect') + ' ' + row.target"
                    @click="disconnect(row)"
                  >
                    <Unplug :size="15" />
                  </button>
                </td>
              </tr>
              <tr v-if="expanded === row.item.id">
                <td colspan="7" class="detail">
                  <RuleExplanation :item="row.item" />
                  <dl>
                    <div v-for="[label, text] in details(row)" :key="label">
                      <dt>{{ label }}</dt>
                      <dd>{{ text }}</dd>
                    </div>
                  </dl>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <ConnectionFlow
          v-if="flow && filtered.length"
          v-model:direction="flowDirection"
          :rows="filtered"
          :paused="paused || busy || !!error"
          :routing="app?.id"
          :routes="view?.routes"
          :saving="saving"
          @route="selectApp"
        />
        <footer v-if="frame && !flow" class="tool-row">
          <span class="tool-note"
            >{{ total ? start + 1 + '–' + (start + rows.length) + ' / ' : '' }}{{ total }}</span
          >
          <button
            class="tool-danger selection"
            v-if="selected.size"
            :disabled="blocked"
            @click="disconnect('selected')"
          >
            <Unplug :size="14" />{{ t('断开所选', 'Disconnect selected') }} ({{ selected.size }})
          </button>
          <button v-if="selected.size" class="clear" @click="selected.clear()">
            {{ t('取消选择', 'Deselect') }}
          </button>
          <span class="tool-grow" />
          <ListPager v-if="last > 1" v-model:page="page" :last="last" />
        </footer>
      </template>
    </section>
    <ToolPrompt :key="instance" ref="prompt" />
    </div>
  </div>
</template>
<style src="./connections.css"></style>
<style scoped>
.source-switch,
.view-switch {
  background: color-mix(in srgb, var(--line) 75%, var(--back));
}
.source-switch button,
.view-switch button {
  display: flex;
  justify-content: center;
  align-items: center;
  height: 29px;
  padding: 0 13px;
  gap: 6px;
  white-space: nowrap;
}
@media (max-width: 700px) {
  .source-switch button,
  .view-switch button {
    padding: 0 8px;
  }
  .view-switch span {
    display: none;
  }
}
.routing-host {
  position: relative;
  min-width: 0;
  font-size: 13px;
}
.route-notice {
  position: absolute;
  z-index: 5;
  display: flex;
  align-items: center;
  gap: 14px;
  bottom: 14px;
  left: 50%;
  transform: translateX(-50%);
  max-width: 90%;
  border: 1px solid var(--line);
  border-radius: 12px;
  padding: 10px 15px;
  background: var(--card);
  box-shadow: 0 4px 20px #14326c24;
}
.route-notice span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.route-notice button {
  flex: none;
  color: var(--brand);
  font-weight: 600;
}
</style>
