<script setup lang="ts">
import RetentionDialog from '@/components/RetentionDialog.vue'
import { computed, nextTick, ref } from 'vue'
import {
  Cpu,
  Monitor,
  Search,
  Download,
  Trash2,
  Pause,
  Play,
  CalendarDays,
  FileText,
  LoaderCircle,
  RotateCw,
  X,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { eventTime, useLogHistory } from './useLogHistory'
import ListPager from '@/components/ListPager.vue'
import '@/features/core/tools/tools.css'

const traffic = useTraffic()
const liveDot = ref<HTMLElement>()
const {
  source,
  query,
  level,
  structured,
  date,
  days,
  paused,
  list,
  head,
  rows,
  page,
  pageSize,
  label,
  current,
  loading,
  error,
  saving,
  clearing,
  busy,
  clearError,
  confirm,
  reset,
  step,
  toggle,
  save,
  ask,
  clear,
} = useLogHistory()
const offline = computed(() => source.value === 'core' && traffic.coreState !== 'running')
const filtered = computed(() => !!(query.value.trim() || date.value || level.value))
const status = computed(() => {
  if (!current.value) return paused.value ? t('已暂停显示', 'Paused') : t('历史记录', 'History')
  if (source.value === 'core' && traffic.coreState === 'failed') return t('内核异常', 'Core error')
  return offline.value ? t('内核未运行', 'Core not running') : t('实时更新', 'Live')
})
/** 只标出暂停期间新增的前几行，普通轮询、搜索和翻页不重播。 */
async function toggleDisplay() {
  const snapshot = await toggle()
  if (snapshot === undefined || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  await nextTick()
  if (!current.value || !list.value) return
  const records = list.value.querySelectorAll('.record')
  rows.value.slice(0, 5).forEach((row, i) => {
    if (row.id > snapshot) records[i]?.animate([
      { translate: '0 -4px', opacity: .25 }, { translate: '0 0', opacity: 1 },
    ], { duration: 240, delay: i * 36, fill: 'backwards', easing: 'ease-out' })
  })
  if (liveDot.value?.classList.contains('live')) liveDot.value.animate([
    { boxShadow: '0 0 0 0 var(--green)' }, { boxShadow: '0 0 0 7px transparent' },
  ], { duration: 460, easing: 'ease-out' })
}

/** 仅翻译日志级别，消息和字段按内核返回内容显示。 */
function severity(value: string) {
  switch (value) {
    case 'debug':
      return t('调试', 'Debug')
    case 'warning':
      return t('警告', 'Warning')
    case 'error':
      return t('错误', 'Error')
    default:
      return t('信息', 'Info')
  }
}
</script>

<template>
  <div class="log-bar bee-tools">
    <div class="tabs" role="group" :aria-label="t('日志来源', 'Log source')">
      <button :disabled="busy" :aria-pressed="source === 'core'" @click="source = 'core'">
        <Cpu :size="17" />{{ t('内核日志', 'Core logs') }}
      </button>
      <button :disabled="busy" :aria-pressed="source === 'client'" @click="source = 'client'">
        <Monitor :size="17" />{{ t('客户端日志', 'Client logs') }}
      </button>
    </div>
    <div class="log-actions">
      <RetentionDialog scope="logRetentionDays" />
      <button
        class="tool-button"
        :title="t('导出当前筛选的全部记录', 'Export all matching entries')"
        :disabled="busy || loading || !rows.length || !!error"
        @click="save"
      >
        <LoaderCircle v-if="saving" class="spinning" :size="16" /><Download v-else :size="16" />{{
          t('导出日志', 'Export logs')
        }}
      </button>
      <button
        class="tool-danger"
        :disabled="busy || loading || (!rows.length && !filtered)"
        @click="ask"
      >
        <Trash2 :size="15" />{{ t('清除日志', 'Clear logs') }}
      </button>
    </div>
  </div>
  <section class="panel bee-tools journal" :aria-label="label">
    <div class="filters">
      <label class="log-query">
        <Search :size="16" />
        <input
          type="search"
          v-model="query"
          :placeholder="t('搜索日志', 'Search logs')"
          :aria-label="t('搜索日志', 'Search logs')"
        />
      </label>
      <label class="date">
        <CalendarDays :size="15" />
        <select v-model="date" :aria-label="t('日志日期', 'Log date')">
          <option value="">{{ t('全部日期', 'All dates') }}</option>
          <option v-for="d in days" :key="d.date" :value="d.date">{{ d.date }}</option>
        </select>
      </label>
      <select v-model="level" :aria-label="t('日志级别', 'Log level')">
        <option value="">{{ t('全部级别', 'All levels') }}</option>
        <option v-for="item in ['debug', 'info', 'warning', 'error']" :key="item" :value="item">
          {{ severity(item) }}
        </option>
      </select>
      <select v-if="source === 'core'" v-model="structured" :aria-label="t('日志格式', 'Log format')">
        <option :value="true">{{ t('结构化', 'Structured') }}</option>
        <option :value="false">{{ t('标准', 'Standard') }}</option>
      </select>
      <button
        class="tool-button pause"
        :disabled="loading || busy"
        :title="
          current
            ? t('仅暂停显示，后台继续记录', 'Pause the view while logging continues')
            : t('返回最新记录', 'Show latest logs')
        "
        @click="toggleDisplay"
      >
        <component :is="current ? Pause : Play" :size="14" />{{
          current ? t('暂停', 'Pause') : paused ? t('继续', 'Resume') : t('最新', 'Latest')
        }}
      </button>
    </div>
    <div v-if="error || head?.failed" class="problem" role="alert">
      <span>{{
        error ||
        t('部分日志未能保存，请检查本机存储。', 'Some logs could not be saved. Check local storage.')
      }}</span>
      <button class="tool-button" @click="reset()">
        <RotateCw :size="14" />{{ t('重试', 'Retry') }}
      </button>
    </div>
    <div ref="list" class="entries" :aria-busy="loading">
      <div class="line heading">
        <span>{{ t('时间', 'Time') }}</span>
        <span>{{ t('级别', 'Level') }}</span>
        <span>{{ t('日志内容', 'Message') }}</span>
      </div>
      <div v-if="loading || (!rows.length && !error)" class="blank" role="status">
        <LoaderCircle v-if="loading" :size="24" class="spinning" />
        <template v-else>
          <div class="blank-icon"><FileText :size="24" /></div>
          <strong>{{
            filtered ? t('没有匹配的日志', 'No matching entries') : t('暂无日志', 'No log entries yet')
          }}</strong>
          <p v-if="filtered">
            {{ t('试试其他日期、级别或关键词。', 'Try another date, level or keyword.') }}
          </p>
          <p v-else-if="offline">
            {{ t('启动内核后，将在这里显示运行日志。', 'Start the core to see its logs here.') }}
          </p>
        </template>
      </div>
      <div v-for="entry in rows" v-else :key="entry.id" class="line record">
        <time>{{ eventTime(entry.at) }}</time>
        <span class="severity" :data-level="entry.level">{{ severity(entry.level) }}</span>
        <div class="log-content">
          {{ entry.message }}<Transition v-if="entry.fields" name="bee-fold">
            <div v-if="structured"><div><code>{{ entry.fields }}</code></div></div>
          </Transition>
        </div>
      </div>
    </div>
    <footer>
      <div class="state">
        <span ref="liveDot" :class="['dot', { live: current && !offline && !error && !head?.failed }]"></span
        >{{ status }}
      </div>
      <ListPager
        v-model:page-size="pageSize"
        :page="page"
        :more="head?.more"
        :disabled="busy || loading"
        :size-disabled="busy"
        :size-label="t('每页日志条数', 'Log entries per page')"
        @update:page="step($event > page)"
      />
    </footer>
    <dialog ref="confirm" aria-labelledby="clear-title" @cancel="clearing && $event.preventDefault()">
      <div class="confirm-top">
        <span class="trash"><Trash2 :size="19" /></span>
        <h3 id="clear-title">{{ t('清除' + label + '？', 'Clear ' + label.toLowerCase() + '?') }}</h3>
        <button
          class="close"
          :disabled="clearing"
          :aria-label="t('关闭', 'Close')"
          @click="confirm?.close()"
        >
          <X :size="17" />
        </button>
      </div>
      <p>
        {{
          source === 'core'
            ? t(
                '将永久删除全部内核日志，包括未显示的记录。客户端日志不受影响。',
                'All core logs will be permanently deleted, including hidden entries. Client logs will be kept.',
              )
            : t(
                '将永久删除全部客户端日志，包括未显示的记录。内核日志不受影响。',
                'All client logs will be permanently deleted, including hidden entries. Core logs will be kept.',
              )
        }}
      </p>
      <p v-if="clearError" class="tool-error" role="alert">{{ clearError }}</p>
      <div class="log-actions">
        <button class="tool-button" autofocus :disabled="clearing" @click="confirm?.close()">
          {{ t('取消', 'Cancel') }}
        </button>
        <button class="tool-danger delete" :disabled="clearing" @click="clear">
          {{ t('确认清除', 'Clear all') }}
        </button>
      </div>
    </dialog>
  </section>
</template>
<style scoped>
.log-bar,
.tabs,
.tabs button,
.log-actions,
.filters,
.problem,
footer,
.state,
.confirm-top,
.close,
.trash,
.blank-icon {
  display: flex;
  align-items: center;
}
.log-bar,
footer,
.problem {
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.tabs {
  gap: 4px;
  padding: 4px;
  border-radius: 13px;
  background: color-mix(in srgb, var(--line) 75%, var(--back));
}
.tabs button {
  gap: 8px;
  justify-content: center;
  min-height: 37px;
  min-width: 132px;
  padding: 8px 17px;
  border-radius: 10px;
  font-weight: 550;
  color: var(--quiet);
}
.tabs button[aria-pressed='true'] {
  color: var(--brand);
  background: var(--card);
  box-shadow: 0 2px 6px #26385c13;
}
.tabs button:hover {
  color: var(--brand);
}
.log-actions {
  gap: 10px;
  justify-content: flex-end;
}
.log-bar .log-actions button {
  min-height: 36px;
  padding: 7px 14px;
}
.journal {
  display: flex;
  flex-direction: column;
  padding: 0;
  overflow: hidden;
  height: max(410px, calc(100dvh - var(--topbar-height) - var(--gap) - var(--page-bottom) - 46px));
}
.filters {
  padding: 18px var(--pad);
  gap: 10px;
  flex-wrap: wrap;
}
.filters select,
.filters input,
.filters button {
  min-height: 36px;
  font-size: 13px;
}
.filters select {
  padding-inline: 10px 6px;
}
.log-query,
.date {
  position: relative;
  display: flex;
  align-items: center;
}
.log-query {
  flex: 1 1 152px;
  min-width: 142px;
}
.log-query svg,
.date svg {
  position: absolute;
  left: 11px;
  color: var(--quiet);
  pointer-events: none;
}
.filters .log-query input,
.filters .date select {
  width: 100%;
  padding-left: 34px;
}
.date select {
  min-width: 142px;
}
.problem {
  padding: 0 var(--pad) 12px;
  color: var(--tool-alert);
  font-size: 13px;
}
.entries {
  flex: 1;
  overflow: auto;
  min-height: 0;
  scrollbar-width: thin;
  scrollbar-color: var(--line) transparent;
  overscroll-behavior: contain;
}
.line {
  display: grid;
  grid-template-columns: 158px 76px minmax(0, 1fr);
  column-gap: 14px;
  align-items: start;
  padding: 13px var(--pad);
  font-size: 13px;
  line-height: 21px;
}
.heading {
  position: sticky;
  top: 0;
  z-index: 1;
  background: var(--subtle);
  color: var(--quiet);
  font-size: 12px;
  font-weight: 550;
  padding-block: 9px;
  border-block: 1px solid var(--divider);
}
.record {
  border-bottom: 1px solid var(--divider);
}
.record:hover {
  background: color-mix(in srgb, var(--tint) 34%, var(--card));
}
time {
  color: var(--quiet);
  font-size: 12.5px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  word-spacing: 3px;
}
.severity {
  display: inline-flex;
  justify-self: start;
  align-items: center;
  justify-content: center;
  min-width: 44px;
  padding: 1px 9px;
  border-radius: 6px;
  color: var(--brand);
  background: var(--tint);
  font-size: 12px;
  line-height: 19px;
  font-weight: 520;
}
.severity[data-level='warning'] {
  color: light-dark(#a35b05, #ffbc60);
  background: color-mix(in srgb, #ffa322 13%, var(--card));
}
.severity[data-level='error'],
.trash {
  color: var(--tool-alert);
  background: color-mix(in srgb, var(--tool-alert) 9%, var(--card));
}
.severity[data-level='debug'] {
  color: var(--quiet);
  background: var(--subtle);
}
.log-content {
  /* 过渡只响应已有记录的格式切换，新增记录随正文直接显示。 */
  --fold-time: .18s;
  color: var(--body);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}
.log-content code {
  display: block;
  color: var(--quiet);
  font-size: 12px;
  margin-top: 3px;
}
footer {
  padding: 12px var(--pad);
  border-top: 1px solid var(--line);
  font-size: 12px;
  color: var(--quiet);
}
.state {
  gap: 8px;
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--weak);
}
.dot.live {
  background: var(--green);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--green) 12%, transparent);
}
.close {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: 8px;
  border: 1px solid var(--line);
}
.close:hover {
  background: var(--tint);
  color: var(--brand);
}
.journal button:disabled {
  cursor: default;
}
.blank {
  height: calc(100% - 41px);
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  color: var(--quiet);
  gap: 7px;
  font-size: 13px;
}
.blank-icon,
.trash {
  justify-content: center;
  width: 44px;
  height: 44px;
  border-radius: 13px;
}
.blank-icon {
  background: var(--tint);
  color: var(--brand);
  margin-bottom: 5px;
}
.blank strong {
  font-size: 15px;
  color: var(--ink);
}
dialog {
  margin: auto;
  border: 1px solid var(--line);
  border-radius: var(--r);
  width: min(420px, 90vw);
  padding: 24px;
  color: var(--ink);
  background: var(--card);
  box-shadow: 0 20px 50px #0f172a18;
}
dialog::backdrop {
  background: #121c3b4a;
  backdrop-filter: blur(4px);
}
.confirm-top {
  gap: 12px;
  font-size: 17px;
  font-weight: 600;
}
.close {
  margin-left: auto;
  color: var(--quiet);
  border: 0;
}
dialog p {
  margin: 18px 0 24px;
  color: var(--body);
  line-height: 1.75;
  font-size: 14px;
}
dialog .delete {
  color: #fff;
  background: #d44151;
}
dialog .delete:hover:not(:disabled) {
  background: #b83344;
}
</style>
