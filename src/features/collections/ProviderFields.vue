<script setup lang="ts">
import { computed, ref, shallowRef } from 'vue'
import { RotateCcw } from '@lucide/vue'
import { t } from '@/lib/i18n'
import ProviderMap from './ProviderMap.vue'
import ProviderPayload from './ProviderPayload.vue'
import ProviderSecret from './ProviderSecret.vue'

type Fields = Record<string, unknown>
const props = defineProps<{
  section: 'proxy-providers' | 'rule-providers'
  value: Fields
  original?: Fields
  policies: string[]
  payloadOrigins?: (string | null)[]
  adding: boolean
}>()
const emit = defineEmits<{ change: [] }>()
// 外层每次切换提供者都重建表单。只在显式修改时替换目标键，不把界面占位值写入订阅。
const proxy = props.section === 'proxy-providers'
const baseline = props.original ?? props.value
const draft = shallowRef<Fields>({ ...props.value })
const headers = ref<InstanceType<typeof ProviderMap>>()
const extra = ref<InstanceType<typeof ProviderMap>>()
const proxies = ref<InstanceType<typeof ProviderPayload>>()
const payloadDirty = ref(false)
const payloadEpoch = ref(0)
const headerDirty = ref(false)
const headerEpoch = ref(0)
const secretEpoch = ref(0)

const flags = ['health-check.enable', 'health-check.lazy']
const numbers = ['size-limit', 'interval', 'health-check.interval', 'health-check.timeout']
const secrets = ['url', 'age-secret-key', 'health-check.url']
const choices: Record<string, string[]> = {
  type: ['http', 'file', 'inline'],
  behavior: ['domain', 'ipcidr', 'classical'],
  format: ['yaml', 'text', 'mrs'],
}
/** 选项使用界面语言，传回内核时保留标准枚举值。 */
const options = computed<Record<string, string>>(() => ({
  http: t('HTTP 下载', 'HTTP download'),
  file: t('本地文件', 'Local file'),
  inline: t('内联内容', 'Inline content'),
  domain: t('域名（domain）', 'Domain'),
  ipcidr: t('IP 网段（ipcidr）', 'IP CIDR'),
  classical: t('完整规则（classical）', 'Classical'),
  yaml: 'YAML',
  text: t('纯文本', 'Plain text'),
  mrs: 'MRS',
}))
const main = ['name', 'type', ...(proxy ? [] : ['behavior', 'format'])]
const download = [
  'url',
  'path',
  'interval',
  'proxy',
  'size-limit',
  proxy ? 'age-secret-key' : 'path-in-bundle',
]
const filters = ['filter', 'exclude-filter', 'exclude-type']
const health = [
  'health-check.enable',
  'health-check.lazy',
  'health-check.url',
  'health-check.interval',
  'health-check.timeout',
  'health-check.expected-status',
]
const known = [...main, ...download, 'header', 'payload', ...(proxy ? [...filters, 'health-check'] : [])]
const labels = computed<Record<string, string>>(() => ({
  name: t('集合名称', 'Provider name'),
  type: t('来源类型', 'Source type'),
  url: t('下载地址', 'Download URL'),
  path:
    draft.value.type === 'file'
      ? t('文件相对路径', 'Relative file path')
      : t('缓存相对路径', 'Relative cache path'),
  interval: t('更新间隔（秒）', 'Update interval (s)'),
  proxy: t('下载代理', 'Download via'),
  'size-limit': t('大小限制（字节）', 'Size limit (bytes)'),
  'age-secret-key': t('age 私钥', 'age private key'),
  'path-in-bundle': t('BundleMRS 内路径', 'Path in BundleMRS'),
  behavior: t('规则类型', 'Rule behavior'),
  format: t('文件格式', 'File format'),
  filter: t('保留名称（正则）', 'Include names (regex)'),
  'exclude-filter': t('排除名称（正则）', 'Exclude names (regex)'),
  'exclude-type': t('排除协议（用 | 分隔）', 'Exclude types (use |)'),
  'health-check.enable': t('启用健康检查', 'Health checks'),
  'health-check.url': t('检测地址', 'Test URL'),
  'health-check.interval': t('检测间隔（秒）', 'Check interval (s)'),
  'health-check.timeout': t('超时（毫秒）', 'Timeout (ms)'),
  'health-check.lazy': t('按需检测', 'Lazy testing'),
  'health-check.expected-status': t('预期状态码', 'Expected HTTP status'),
}))
const hints: Record<string, string> = {
  path: proxy ? './providers/proxies.yaml' : './providers/rules.yaml',
  url: 'https://…',
  'health-check.url': 'https://…',
  'health-check.expected-status': '204',
  'exclude-type': 'ss|http',
  filter: '(?i)Hong Kong|HK',
}

const http = computed(() => draft.value.type === 'http')
const inline = computed(() => draft.value.type === 'inline')
const checking = computed(() => field(draft.value, 'health-check.enable') === true)

/** 仅筛选编辑入口，切换来源时不清空已有地址、路径、请求头或内联内容。 */
function applicable(key: string) {
  if (key === 'format') return !inline.value
  if (key === 'path' || key === 'age-secret-key') return http.value || draft.value.type === 'file'
  if (key === 'path-in-bundle') return (http.value || draft.value.type === 'file') && draft.value.format === 'mrs'
  if (download.includes(key) || key === 'header') return http.value
  if (key === 'payload') return proxy || inline.value
  if (key.startsWith('health-check.')) return key === 'health-check.enable' || checking.value
  return true
}

/** MRS 不支持 classical。保留导入时已有的选中值，便于手动纠正。 */
function available(key: string) {
  return choices[key].filter((option) => {
    if (option === draft.value[key]) return true
    if (key === 'format' && option === 'mrs') return draft.value.behavior !== 'classical'
    // 内联时本次没有提交文件格式，兼容性判断须与 read() 保留的原值一致。
    if (key === 'behavior' && option === 'classical')
      return (inline.value ? props.value.format : draft.value.format) !== 'mrs'
    return true
  })
}
const blocks = computed(() => [
  { title: '', fields: main.filter(applicable) },
  {
    title: t('来源与更新', 'Source & updates'),
    fields: download.filter(applicable),
  },
  ...(proxy
    ? [
        { title: t('节点筛选', 'Proxy filters'), fields: filters },
        { title: t('健康检查', 'Health checks'), fields: health.filter(applicable) },
      ]
    : []),
])
const restoreLabel = computed(() =>
  props.original ? t('恢复订阅值', 'Restore subscription value') : t('恢复原值', 'Restore saved value'),
)

/** 原始扩展单独处理，避免把协议自定义对象转换为字符串。 */
function extensions(source: Fields) {
  return Object.fromEntries(Object.entries(source).filter(([k]) => !known.includes(k)))
}
function object(value: unknown): Fields {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
}
function list(value: unknown): Fields[] {
  return Array.isArray(value) ? value : []
}

/** 健康检查只读写指定子项，其他键包括当前版本未知的键均原样保留。 */
function field(source: Fields, key: string) {
  const [head, sub] = key.split('.')
  return sub ? object(source[head])[sub] : source[head]
}
function set(key: string, value: unknown) {
  const [head, sub] = key.split('.')
  const copy = { ...draft.value }
  const target = sub ? { ...object(copy[head]) } : copy
  if (value === undefined) delete target[sub ?? head]
  else target[sub ?? head] = value
  if (sub) {
    if (Object.keys(target).length) copy[head] = target
    else if (JSON.stringify(baseline[head]) === '{}') copy[head] = {}
    else delete copy[head]
  }
  draft.value = copy
  emit('change')
}

/** 只转换手动输入，未设置、显式关闭和数值 0 保持可区分。 */
function change(key: string, text: string) {
  if (!text.trim()) return set(key, undefined)
  if (flags.includes(key)) return set(key, text === 'true')
  if (numbers.includes(key) && /^\d+$/.test(text) && Number.isSafeInteger(Number(text)))
    return set(key, Number(text))
  set(key, text)
}

/** 嵌套表单按需导出，未编辑的数组和映射不参与重建。 */
function mark(kind: 'header' | 'payload') {
  if (kind === 'header') headerDirty.value = true
  else payloadDirty.value = true
  emit('change')
}
/** 保留输入过程中的空行，保存时再忽略空白行。 */
function editRules(raw: string) {
  payloadDirty.value = true
  set('payload', raw.split('\n'))
}
/** 子编辑器恢复时同步销毁未提交的凭据草稿。 */
function restore(key: string) {
  if (key === 'payload') {
    payloadDirty.value = false
    payloadEpoch.value++
  }
  if (key === 'header') {
    headerDirty.value = false
    headerEpoch.value++
  }
  if (secrets.includes(key)) secretEpoch.value++
  set(key, field(baseline, key))
}
function changed(key: string) {
  return (
    !props.adding &&
    ((key === 'payload' && payloadDirty.value) ||
      (key === 'header' && headerDirty.value) ||
      JSON.stringify(field(baseline, key)) !== JSON.stringify(field(draft.value, key)))
  )
}

/** 仅保存按钮调用，返回完整提供者供后端与云端逐项比较。错误提示不回显用户内容。 */
function read(): Fields {
  const result = { ...draft.value }
  // 不提交已隐藏的临时输入，避免无效的草稿拦截保存。原配置按原样保留。
  for (const key of [...main, ...download, 'payload']) {
    if (applicable(key)) continue
    if (Object.hasOwn(props.value, key)) result[key] = props.value[key]
    else delete result[key]
  }
  if (proxy && !checking.value && result['health-check'] !== props.value['health-check']) {
    const saved = { ...object(props.value['health-check']) }
    const enable = field(result, 'health-check.enable')
    if (enable === undefined) delete saved.enable
    else saved.enable = enable
    if (Object.keys(saved).length || props.value['health-check']) result['health-check'] = saved
    else delete result['health-check']
  }
  if (!String(result.name ?? '').trim() || !result.type)
    throw new Error(t('请填写集合名称并选择来源类型', 'Enter a name and choose a source type.'))
  for (const key of numbers) {
    const value = field(result, key)
    if (
      value !== undefined &&
      value !== field(props.value, key) &&
      (!Number.isSafeInteger(value) || Number(value) < 0)
    )
      throw new Error(t('请输入非负整数', 'Enter a non-negative integer') + ' · ' + labels.value[key])
  }
  if (http.value && headerDirty.value && headers.value) {
    const values = headers.value.value()
    if (Object.keys(values).length) result.header = values
    else delete result.header
  }
  if (applicable('payload') && payloadDirty.value) {
    const values = proxy
      ? proxies.value?.value()
      : Array.isArray(result.payload)
        ? result.payload.filter((s) => String(s).trim())
        : []
    if (values?.length) result.payload = values
    else if (!proxy || values !== result.payload) delete result.payload
  }
  return {
    ...Object.fromEntries(Object.entries(result).filter(([k]) => known.includes(k))),
    ...extra.value?.value(),
  }
}
/** 内联节点的原始位置只随编辑操作传输，不混进提供者配置。 */
function payloadIndices() {
  if (proxy && payloadDirty.value) return proxies.value?.indices()
}
defineExpose({ value: read, payloadIndices })
</script>
<template>
  <div class="ce-grid provider">
    <datalist id="provider-policies">
      <option v-for="name in policies" :key="name" :value="name" />
    </datalist>
    <template v-for="(block, index) in blocks" :key="index">
      <h3 v-if="block.title && block.fields.length" class="ce-wide">{{ block.title }}</h3>
      <div
        v-for="key in block.fields"
        :key="key"
        class="field"
        :class="{ 'ce-wide': ['url', 'path', 'health-check.url', 'exclude-type'].includes(key) }"
      >
        <div class="ce-row">
          <label :for="'provider-' + key">{{ labels[key] }}</label>
          <button
            type="button"
            class="ce-icon revert"
            v-if="changed(key)"
            :aria-label="restoreLabel + ' ' + labels[key]"
            :title="restoreLabel"
            @click="restore(key)"
          >
            <RotateCcw :size="13" />
          </button>
        </div>
        <select
          v-if="choices[key] || flags.includes(key)"
          :id="'provider-' + key"
          :value="String(field(draft, key) ?? '')"
          @change="change(key, ($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ t('未指定', 'Not set') }}</option>
          <template v-if="flags.includes(key)">
            <option value="true">{{ t('开启', 'On') }}</option>
            <option value="false">{{ t('关闭', 'Off') }}</option>
          </template>
          <template v-else>
            <option v-if="draft[key] && !choices[key].includes(String(draft[key]))" :value="draft[key]">
              {{ draft[key] }}
            </option>
            <option v-for="opt in available(key)" :key="opt" :value="opt">
              {{ options[opt] ?? opt }}
            </option>
          </template>
        </select>
        <ProviderSecret
          v-else-if="secrets.includes(key)"
          :key="key + '-' + secretEpoch"
          :id="'provider-' + key"
          :label="labels[key]"
          :text="String(field(draft, key) ?? '')"
          :placeholder="hints[key]"
          @edit="change(key, $event)"
        />
        <input
          v-else
          :id="'provider-' + key"
          :value="String(field(draft, key) ?? '')"
          :inputmode="numbers.includes(key) ? 'numeric' : 'text'"
          autocomplete="off"
          spellcheck="false"
          :list="key === 'proxy' ? 'provider-policies' : undefined"
          :placeholder="hints[key]"
          @input="change(key, ($event.target as HTMLInputElement).value)"
        />
        <small v-if="key === 'path' && draft.type === 'file'" class="ce-muted">
          {{
            t(
              '相对于当前订阅的内核工作目录，可使用已缓存的集合文件。',
              'Relative to this subscription’s core directory. You can use a cached provider file.',
            )
          }}
        </small>
      </div>
    </template>
    <details v-show="http" class="ce-wide">
      <summary>{{ t('请求头', 'HTTP headers') }}</summary>
      <ProviderMap
        :key="headerEpoch"
        ref="headers"
        :data="object(draft.header)"
        :original="object(baseline.header)"
        headers
        @change="mark('header')"
      />
      <button
        v-if="changed('header')"
        type="button"
        class="ce-btn revert-all"
        @click="restore('header')"
      >
        <RotateCcw :size="14" />{{ restoreLabel }}
      </button>
    </details>
    <section v-if="applicable('payload')" class="ce-wide">
      <div class="ce-row payload-label">
        <h3>
          {{
            proxy
              ? inline
                ? t('内联节点', 'Inline proxies')
                : t('备用节点', 'Fallback proxies')
              : t('内联规则（每行一条）', 'Inline rules (one per line)')
          }}
        </h3>
        <button
          v-if="changed('payload')"
          type="button"
          class="ce-icon revert"
          :title="restoreLabel"
          :aria-label="restoreLabel + ' payload'"
          @click="restore('payload')"
        >
          <RotateCcw :size="13" />
        </button>
      </div>
      <ProviderPayload
        v-if="proxy"
        :key="payloadEpoch"
        ref="proxies"
        :data="list(draft.payload)"
        :original="list(baseline.payload)"
        :origins="draft.payload === baseline.payload ? undefined : payloadOrigins"
        :policies
        @change="mark('payload')"
      />
      <textarea
        v-else
        rows="6"
        class="ce-code"
        :aria-label="t('内联规则', 'Inline rules')"
        :value="Array.isArray(draft.payload) ? draft.payload.join('\n') : ''"
        spellcheck="false"
        @input="editRules(($event.target as HTMLTextAreaElement).value)"
      />
    </section>
    <details class="ce-wide">
      <summary>{{ t('高级参数', 'Advanced parameters') }}</summary>
      <p class="ce-muted">
        {{
          t(
            '文本保留原值，数字、布尔值和嵌套参数请选择 JSON。',
            'Use Text for strings and JSON for numbers, booleans and nested options.',
          )
        }}
      </p>
      <ProviderMap
        ref="extra"
        :data="extensions(value)"
        :original="extensions(baseline)"
        :reserved="known"
        @change="emit('change')"
      />
    </details>
  </div>
</template>
<style scoped>
.field {
  display: grid;
  align-content: start;
  gap: 6px;
}
.field > .ce-row {
  min-height: 20px;
}
.ce-icon.revert {
  width: 20px;
  height: 20px;
  color: var(--brand);
}
.provider > h3,
.provider > section {
  border-top: 1px solid var(--line);
  padding-top: 14px;
}
.provider h3 {
  font-size: 13px;
  font-weight: 600;
  color: var(--body);
}
.payload-label {
  margin-bottom: 10px;
}
.revert-all {
  margin-top: 8px;
}
</style>
