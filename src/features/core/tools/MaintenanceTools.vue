<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { ArrowDownToLine, HardDrive, LoaderCircle, Search, Trash2 } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useTraffic } from '@/features/traffic/store'
import { coreApi } from './api'
import ToolPrompt from './ToolPrompt.vue'

/** DNS 应答、授权及附加记录的结构一致。空应答也要显示返回码。 */
interface RecordRow {
  name: string
  type: number | string
  TTL: number
  data: string
}
/** 分组显示各类资源记录，原始应答保留完整状态信息。 */
interface DnsReply {
  Status: number
  Answer?: RecordRow[]
  Authority?: RecordRow[]
  Additional?: RecordRow[]
}
const props = defineProps<{ section: 'dns' | 'updates' | 'storage' | 'debug' }>()
const prompt = ref<InstanceType<typeof ToolPrompt>>()
const traffic = useTraffic()
let disposed = false
onScopeDispose(() => {
  disposed = true
})
const pending = ref('')
const error = ref('')
const success = ref('')
const domain = ref('')
const record = ref('A')
const reply = ref<DnsReply>()
const records = computed(() =>
  [
    { label: t('应答', 'Answer'), rows: reply.value?.Answer },
    { label: t('授权', 'Authority'), rows: reply.value?.Authority },
    { label: t('附加记录', 'Additional'), rows: reply.value?.Additional },
  ].filter((group) => group.rows?.length),
)
const key = ref('')
const draft = ref('')
const debug = ref<boolean>()
const profile = ref('')
const report = ref('')

/** 只保留当前输入对应的结果。 */
function reset() {
  error.value = ''
  success.value = ''
}
watch([domain, record], () => {
  reset()
  reply.value = undefined
})
watch(profile, () => {
  reset()
  report.value = ''
})
watch(key, reset)
watch(draft, () => {
  if (!pending.value) reset()
})

/** 将业务动作与反馈保持在同一个面板内，避免原生弹窗挡住全局通知。 */
async function run(op: string, task: () => Promise<void>, message = '') {
  if (pending.value) return
  pending.value = op
  reset()
  try {
    await task()
    success.value = message
  } catch (e) {
    error.value =
      e instanceof Error ? e.message : t('操作失败，请重试', 'Operation failed. Please try again.')
  } finally {
    pending.value = ''
  }
}

/** 域名查询使用当前转发内核的 DNS 配置，不向其他服务发送请求。 */
function lookup() {
  if (!domain.value.trim()) return
  reply.value = undefined
  return run('dns', async () => {
    reply.value = await coreApi<DnsReply>('dns', { name: domain.value.trim(), type: record.value })
  })
}

/** 更新与清理操作由用户主动发起，不在打开面板时自动运行。 */
async function maintain(op: 'flushFakeip' | 'flushDns' | 'upgradeGeo' | 'configsGeo' | 'gc') {
  const messages = {
    flushFakeip: t('Fake-IP 缓存已清除', 'Fake-IP cache cleared'),
    flushDns: t('DNS 缓存已清除', 'DNS cache cleared'),
    upgradeGeo: t('GEO 数据已更新', 'GEO data updated'),
    configsGeo: t('GEO 数据已更新', 'GEO data updated'),
    gc: t('已完成垃圾回收', 'Garbage collection completed'),
  }
  if (
    op === 'flushFakeip' &&
    !(await prompt.value?.ask(
      t('清除 Fake-IP 缓存', 'Clear Fake-IP cache'),
      t(
        '缓存清除后，已有的域名与虚拟 IP 映射可能失效。',
        'Existing domain and virtual IP mappings may stop working.',
      ),
    ))
  )
    return
  return run(
    op,
    async () => {
      await coreApi(op)
    },
    messages[op],
  )
}

/** 存储值与订阅配置无关。确认覆盖或删除时明确显示对应键名。 */
async function storage(op: 'getStorage' | 'putStorage' | 'deleteStorage') {
  const name = key.value
  if (!name) return
  let value: unknown
  if (op === 'putStorage') {
    reset()
    try {
      value = JSON.parse(draft.value)
    } catch {
      error.value = t('请输入有效的 JSON 值。', 'Enter a valid JSON value.')
      return
    }
    if (new TextEncoder().encode(JSON.stringify(value)).length > 1024 * 1024) {
      error.value = t('存储值不能超过 1 MB。', 'The value cannot exceed 1 MB.')
      return
    }
    if (
      !(await prompt.value?.ask(
        t('写入存储', 'Write value'),
        t('如已存在，此键的原值将被覆盖。', 'This will replace any existing value for this key.') +
          ' ' +
          name,
      ))
    )
      return
  }
  if (
    op === 'deleteStorage' &&
    !(await prompt.value?.ask(
      t('删除存储值', 'Delete value'),
      t('删除后无法恢复。', 'This action cannot be undone.') + ' ' + name,
    ))
  )
    return
  return run(
    op,
    async () => {
      const result = await coreApi(op, op === 'putStorage' ? { key: name, value } : { key: name })
      if (op === 'getStorage') draft.value = JSON.stringify(result, null, 2)
      if (op === 'deleteStorage') draft.value = ''
    },
    op === 'getStorage'
      ? t('已读取。键不存在时内核也会返回 null。', 'Read complete. Missing keys also return null.')
      : op === 'putStorage'
        ? t('已写入', 'Value written')
        : t('已删除', 'Value deleted'),
  )
}

/** 调试接口能否使用取决于内核启动时的日志级别，不能只看运行时修改过的值。 */
async function checkDebug() {
  debug.value = (await coreApi<{ beeDebug: boolean }>('configs')).beeDebug
}
/** 启停调试会重启当前实例，确认后回读实际启动状态。 */
async function toggleDebug() {
  const enabled = !debug.value
  if (
    !(await prompt.value?.ask(
      enabled
        ? t('开启调试并重启', 'Restart in debug mode')
        : t('退出调试并重启', 'Restart without debugging'),
      t(
        '重启会中断当前连接。调试仅用于本次会话，本机其他进程可能读取调试信息。',
        'Restarting interrupts active connections. Debugging is temporary. Other local processes may read diagnostic data.',
      ),
    ))
  )
    return
  await run('debugMode', async () => {
    report.value = ''
    await coreApi('debugMode', { enabled })
    await traffic.poll(true)
    if (!disposed && traffic.on) await checkDebug()
  })
}
/** 报告使用普通文本展示，不将内核返回内容作为 HTML 执行。 */
function inspect() {
  report.value = ''
  return run('pprof', async () => {
    report.value = await coreApi<string>('pprof', { profile: profile.value })
  })
}
onMounted(() => {
  if (props.section === 'debug') void run('configs', checkDebug)
})
</script>
<template>
  <div class="tool-stack">
    <div v-if="pending || success || error" class="notice">
      <span v-if="pending" role="status" class="tool-row tool-note"
        ><LoaderCircle class="spinning" :size="14" />{{ t('正在处理', 'Working…') }}</span
      >
      <p v-else-if="error" class="tool-error" role="alert">{{ error }}</p>
      <p v-else class="tool-ok" role="status">{{ success }}</p>
    </div>
    <template v-if="section === 'dns'">
      <section class="tool-card tool-stack">
        <h3>{{ t('域名查询', 'DNS lookup') }}</h3>
        <form class="tool-row" @submit.prevent="lookup">
          <input
            v-model="domain"
            class="tool-grow"
            placeholder="example.com"
            :aria-label="t('域名', 'Domain')"
            autocapitalize="off"
            spellcheck="false"
            :disabled="!!pending"
            required
          />
          <select v-model="record" :aria-label="t('记录类型', 'Record type')" :disabled="!!pending">
            <option
              v-for="name in [
                'A',
                'AAAA',
                'CNAME',
                'MX',
                'NS',
                'TXT',
                'PTR',
                'SRV',
                'SOA',
                'HTTPS',
                'SVCB',
                'CAA',
              ]"
              :key="name"
            >
              {{ name }}
            </option>
          </select>
          <button type="submit" class="tool-primary" :disabled="!!pending || !domain.trim()">
            <Search :size="15" />{{ t('查询', 'Look up') }}
          </button>
        </form>
        <template v-if="reply">
          <p class="dns-response" :class="reply.Status === 0 ? 'tool-ok' : 'tool-error'">
            {{ t('响应码', 'Response code') }} · {{ reply.Status }}
          </p>
          <div v-for="group in records" :key="group.label">
            <h3>{{ group.label }}</h3>
            <table>
              <thead>
                <tr>
                  <th>{{ t('名称', 'Name') }}</th>
                  <th>{{ t('类型', 'Type') }}</th>
                  <th>TTL</th>
                  <th>{{ t('记录值', 'Data') }}</th>
                </tr>
              </thead>
              <tbody class="dns-answers">
                <tr v-for="(row, i) in group.rows" :key="i">
                  <td>{{ row.name }}</td>
                  <td>{{ row.type }}</td>
                  <td>{{ row.TTL }}</td>
                  <td>{{ row.data }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <p v-if="!records.length" class="tool-note dns-empty">{{ t('未返回记录', 'No records returned') }}</p>
          <details>
            <summary>{{ t('完整响应', 'Full response') }}</summary>
            <pre class="tool-code">{{ JSON.stringify(reply, null, 2) }}</pre>
          </details>
        </template>
      </section>
      <div class="tool-card tool-row">
        <div class="tool-grow">
          <h3>{{ t('DNS 缓存', 'DNS cache') }}</h3>
          <p class="tool-note">
            {{ t('下次请求时重新解析域名。', 'Resolve names again on the next request.') }}
          </p>
        </div>
        <button class="tool-button" :disabled="!!pending" @click="maintain('flushDns')">
          {{ t('清除 DNS 缓存', 'Clear DNS cache') }}
        </button>
      </div>
      <div class="tool-card tool-row">
        <div class="tool-grow">
          <h3>{{ t('Fake-IP 缓存', 'Fake-IP cache') }}</h3>
          <p class="tool-note">
            {{ t('清除域名与虚拟 IP 的映射。', 'Remove domain and virtual IP mappings.') }}
          </p>
        </div>
        <button class="tool-button" :disabled="!!pending" @click="maintain('flushFakeip')">
          {{ t('清除 Fake-IP 缓存', 'Clear Fake-IP cache') }}
        </button>
      </div>
    </template>
    <template v-else-if="section === 'updates'">
      <section class="tool-card tool-stack">
        <h3>{{ t('GEO 数据库', 'GEO database') }}</h3>
        <p class="tool-note">
          {{
            t(
              '使用当前内核配置的数据源更新地理与站点规则数据。两种方式执行同一更新，任选其一即可。',
              'Refresh geographic and site data using the sources configured in the core. Both options perform the same update.',
            )
          }}
        </p>
        <div class="tool-row">
          <button class="tool-primary" :disabled="!!pending" @click="maintain('upgradeGeo')">
            <ArrowDownToLine :size="15" />{{ t('更新 GEO 数据', 'Update GEO data') }}
          </button>
          <button class="tool-button" :disabled="!!pending" @click="maintain('configsGeo')">
            {{ t('通过配置接口更新', 'Update via configuration') }}
          </button>
        </div>
      </section>
      <div class="tool-card tool-row">
        <div class="tool-grow">
          <h3>{{ t('Mihomo 内核', 'Mihomo core') }}</h3>
          <p class="tool-note">
            {{
              t(
                '使用随 Clash Bee 发布的正式版，内核随客户端更新。',
                'The bundled stable core updates with Clash Bee.',
              )
            }}
          </p>
        </div>
        <span class="tool-note">{{ t('随包更新', 'Bundled') }}</span>
      </div>
      <div class="tool-card tool-row">
        <div class="tool-grow">
          <h3>{{ t('外部 Web 面板', 'External dashboard') }}</h3>
          <p class="tool-note">
            {{ t('当前未配置外部面板，无需更新。', 'No external dashboard is configured.') }}
          </p>
        </div>
        <span class="tool-note">{{ t('未启用', 'Disabled') }}</span>
      </div>
    </template>
    <section v-else-if="section === 'storage'" class="tool-card tool-stack">
      <h3 class="tool-row"><HardDrive :size="16" />{{ t('内核键值存储', 'Core key-value storage') }}</h3>
      <form class="tool-row" @submit.prevent="storage('getStorage')">
        <input
          v-model="key"
          class="tool-grow"
          :aria-label="t('键名', 'Key')"
          :placeholder="t('键名', 'Key')"
          :disabled="!!pending"
          required
        />
        <button class="tool-button" type="submit" :disabled="!!pending || !key">
          {{ t('读取', 'Read') }}
        </button>
        <button
          class="tool-danger"
          type="button"
          :disabled="!!pending || !key"
          @click="storage('deleteStorage')"
        >
          <Trash2 :size="14" />{{ t('删除', 'Delete') }}
        </button>
      </form>
      <textarea
        class="tool-code"
        rows="11"
        v-model="draft"
        :aria-label="t('JSON 值', 'JSON value')"
        :placeholder="t('输入 JSON 值，或先读取指定键。', 'Enter a JSON value or read a key first.')"
        :disabled="!!pending"
        spellcheck="false"
      />
      <div class="tool-row">
        <p class="tool-grow tool-note">
          {{
            t(
              '单个值最大 1 MB。此处仅操作内核存储，不更改订阅文件。',
              'Up to 1 MB per value. This only changes core storage and leaves subscription files intact.',
            )
          }}
        </p>
        <button
          class="tool-primary"
          @click="storage('putStorage')"
          :disabled="!!pending || !key || !draft.trim()"
        >
          {{ t('写入存储', 'Write value') }}
        </button>
      </div>
    </section>
    <template v-else>
      <section class="tool-card tool-stack">
        <div class="tool-row">
          <h3 class="tool-grow">{{ t('调试模式', 'Debug mode') }}</h3>
          <span v-if="debug !== undefined" :class="debug ? 'tool-ok' : 'tool-note'">{{
            debug ? t('已开启', 'On') : t('未开启', 'Off')
          }}</span>
        </div>
        <p class="tool-note">
          {{
            t(
              '仅在诊断时开启。本机其他进程可能读取调试信息，切换模式会重启当前内核。',
              'Enable only for troubleshooting. Other local processes may read diagnostic data. Switching modes restarts the core.',
            )
          }}
        </p>
        <div class="tool-row">
          <button
            v-if="debug === undefined"
            class="tool-button"
            :disabled="!!pending"
            @click="run('configs', checkDebug)"
          >
            {{ t('读取调试状态', 'Check debug status') }}
          </button>
          <button v-else class="tool-button" :disabled="!!pending" @click="toggleDebug">
            {{
              debug
                ? t('退出调试并重启', 'Restart without debugging')
                : t('开启调试并重启', 'Restart in debug mode')
            }}
          </button>
          <button class="tool-button" :disabled="!!pending || !debug" @click="maintain('gc')">
            {{ t('执行垃圾回收', 'Run garbage collection') }}
          </button>
        </div>
      </section>
      <section class="tool-card tool-stack">
        <div class="tool-row">
          <h3 class="tool-grow">{{ t('性能诊断', 'Performance profiles') }}</h3>
          <select
            v-model="profile"
            :aria-label="t('诊断类型', 'Profile type')"
            :disabled="!!pending || !debug"
          >
            <option value="">{{ t('概览', 'Overview') }}</option>
            <option value="heap">{{ t('堆内存', 'Heap') }}</option>
            <option value="allocs">{{ t('内存分配', 'Allocations') }}</option>
            <option value="goroutine">{{ t('协程', 'Goroutines') }}</option>
            <option value="block">{{ t('阻塞', 'Blocking') }}</option>
            <option value="mutex">{{ t('互斥锁', 'Mutex contention') }}</option>
            <option value="threadcreate">{{ t('线程创建', 'Thread creation') }}</option>
          </select>
          <button class="tool-primary" :disabled="!!pending || !debug" @click="inspect">
            {{ t('读取报告', 'Read profile') }}
          </button>
        </div>
        <pre v-if="report" class="tool-code">{{ report }}</pre>
        <p v-else class="tool-note">
          {{
            debug
              ? t('选择要读取的 pprof 报告。', 'Select a pprof report to inspect.')
              : t('请先开启调试模式。', 'Enable debug mode first.')
          }}
        </p>
      </section>
    </template>
  </div>
  <ToolPrompt ref="prompt" />
</template>
<style scoped>
/* 应答到达后只错开前三行，大量记录不延迟阅读。 */
@media (prefers-reduced-motion: no-preference) {
  .dns-response, .dns-empty { animation: dns-fade .2s ease-out; }
  .dns-answers tr:nth-child(-n+3) { animation: dns-answer .16s .02s ease-out backwards; }
  .dns-answers tr:nth-child(2) { animation-delay: .055s; }
  .dns-answers tr:nth-child(3) { animation-delay: .09s; }
}
@keyframes dns-fade { from { opacity: .2; } }
@keyframes dns-answer { from { opacity: 0; transform: translateY(4px); } }
.notice {
  padding: 9px 12px;
  border-radius: 10px;
  background: var(--subtle);
}
table {
  width: 100%;
  margin-top: 8px;
  table-layout: fixed;
  font-size: 12px;
  line-height: 1.55;
  color: var(--body);
  user-select: text;
}
th,
td {
  text-align: left;
  padding: 9px;
  border-bottom: 1px solid var(--divider);
  overflow-wrap: anywhere;
}
th {
  color: var(--quiet);
  font-weight: 550;
  background: var(--subtle);
}
th:first-child {
  width: 30%;
}
th:nth-child(2),
th:nth-child(3) {
  width: 14%;
}
textarea {
  resize: vertical;
  min-height: 130px;
}
pre {
  max-height: 380px;
  color: var(--body);
}
</style>
