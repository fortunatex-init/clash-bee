<script setup lang="ts">
import { computed, ref } from 'vue'
import { Eye, EyeOff, Plus, RotateCcw, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import GroupMembers from './GroupMembers.vue'

type Fields = Record<string, unknown>
const props = defineProps<{
  data: Fields
  original?: Fields
  group: boolean
  policies: string[]
  providers?: string[]
}>()
const emit = defineEmits<{ change: [] }>()
// 编辑只替换字段，不修改快照的嵌套对象。未触及的值保留原始类型和精度。
const draft = ref<Fields>({ ...props.data })
const visible = ref(new Set<string>())
const protocols = [
  'ss',
  'ssr',
  'vmess',
  'vless',
  'trojan',
  'hysteria',
  'hysteria2',
  'tuic',
  'anytls',
  'wireguard',
  'socks5',
  'http',
  'ssh',
  'snell',
  'mieru',
  'naive',
  'direct',
]
const groupTypes = ['select', 'url-test', 'fallback', 'load-balance', 'relay']
const credentials: Record<string, string[]> = {
  ss: ['cipher', 'password'],
  ssr: ['cipher', 'password', 'protocol', 'obfs'],
  vmess: ['uuid', 'alterId', 'cipher', 'network', 'servername', 'tls'],
  vless: ['uuid', 'flow', 'network', 'servername', 'tls'],
  trojan: ['password', 'network', 'sni'],
  hysteria: ['auth-str', 'sni'],
  hysteria2: ['password', 'sni', 'obfs', 'obfs-password'],
  tuic: ['uuid', 'password', 'token', 'sni'],
  anytls: ['password', 'sni'],
  wireguard: ['private-key', 'public-key', 'ip'],
  socks5: ['username', 'password', 'tls'],
  http: ['username', 'password', 'tls'],
  ssh: ['username', 'password', 'private-key'],
  snell: ['psk', 'version'],
  mieru: ['username', 'password'],
}
const numbers = ['port', 'interval', 'timeout', 'alterId', 'version']
const booleans = [
  'udp',
  'tls',
  'skip-cert-verify',
  'include-all',
  'include-all-providers',
  'include-all-proxies',
  'disable-udp',
  'lazy',
]
const secrets = ['password', 'uuid', 'token', 'auth-str', 'private-key', 'psk', 'obfs-password']
const groupFields = [
  'url',
  'interval',
  'timeout',
  'filter',
  'use',
  'icon',
  'include-all',
  'include-all-providers',
  'include-all-proxies',
  'disable-udp',
  'lazy',
]
const known = new Set(
  props.group
    ? ['name', 'type', 'proxies', ...groupFields]
    : [
        'name',
        'type',
        'server',
        'port',
        'udp',
        'skip-cert-verify',
        ...Object.values(credentials).flat(),
      ],
)
// 嵌套结构不可强制转换为文本，包括协议自定义对象。
for (const [key, val] of Object.entries(props.data)) {
  if (
    val !== null &&
    typeof val === 'object' &&
    !(['proxies', 'use'].includes(key) && props.group && Array.isArray(val))
  )
    known.delete(key)
}
const extra = ref(
  Object.entries(props.data)
    .filter(([key]) => !known.has(key))
    .map(([key, val]) => ({
      key,
      text: typeof val === 'string' ? val : JSON.stringify(val, null, 2),
      json: typeof val !== 'string',
      hidden: true,
    })),
)
const fields = computed(() => {
  if (props.group) return groupFields.filter((key) => known.has(key))
  const protocol = String(draft.value.type ?? '').toLowerCase()
  const common = Object.hasOwn(credentials, protocol) ? credentials[protocol] : ['username', 'password']
  const allKeys = new Set([
    ...common,
    'udp',
    ...([
      'vmess',
      'vless',
      'trojan',
      'hysteria',
      'hysteria2',
      'tuic',
      'anytls',
      'socks5',
      'http',
    ].includes(protocol)
      ? ['skip-cert-verify']
      : []),
    ...Object.keys(props.data),
    ...Object.keys(draft.value),
  ])
  return [...allKeys].filter((key) => {
    // 自带 TLS 的协议没有显式开关，只有提供开关且未开启时才隐藏证书选项。
    if (['skip-cert-verify', 'servername'].includes(key) && common.includes('tls') && draft.value.tls !== true)
      return false
    return known.has(key) && !['name', 'type', 'server', 'port'].includes(key)
  })
})
const labels = computed<Record<string, string>>(() => ({
  name: t('名称', 'Name'),
  type: props.group ? t('组类型', 'Group type') : t('协议', 'Protocol'),
  server: t('服务器地址', 'Server'),
  port: t('端口', 'Port'),
  username: t('用户名', 'Username'),
  password: t('密码', 'Password'),
  uuid: 'UUID',
  cipher: t('加密方式', 'Cipher'),
  network: t('传输协议', 'Transport'),
  url: t('健康检查地址', 'Health check URL'),
  interval: t('检测间隔（秒）', 'Interval (s)'),
  timeout: t('超时（毫秒）', 'Timeout (ms)'),
  filter: t('成员筛选表达式', 'Member filter'),
  icon: t('图标地址', 'Icon URL'),
  use: t('引用代理集合', 'Proxy providers'),
  'include-all-providers': t('包含全部代理集合', 'Include all providers'),
  'include-all-proxies': t('包含全部静态节点', 'Include all static proxies'),
  'include-all': t('包含全部节点与集合', 'Include all proxies and providers'),
  'disable-udp': t('禁用 UDP', 'Disable UDP'),
  lazy: t('按需检测', 'Lazy testing'),
  'skip-cert-verify': t('跳过证书验证', 'Skip certificate verification'),
  udp: 'UDP',
  tls: 'TLS',
  sni: 'SNI',
  'private-key': t('私钥', 'Private key'),
  'public-key': t('公钥', 'Public key'),
}))
const basic = props.group ? ['name', 'type'] : ['name', 'type', 'server', 'port']
const members = computed(() =>
  Array.isArray(draft.value.proxies) ? draft.value.proxies.map(String) : [],
)

/** 仅明确清空时删除字段。保留显式 false，避免自动写入内核默认值。 */
function set(key: string, value: unknown) {
  if (value === undefined || value === '') delete draft.value[key]
  else draft.value[key] = value
  emit('change')
}

/** 类型转换只针对用户实际修改过的字段。 */
function change(key: string, input: string) {
  if (!input) return set(key, undefined)
  if (booleans.includes(key)) return set(key, input === 'true')
  if (numbers.includes(key) && /^\d+$/.test(input)) return set(key, Number(input))
  set(key, input)
}

/** 同一字段可以恢复订阅值，而不影响本条的其他增强。 */
function changed(key: string) {
  return props.original && JSON.stringify(props.original[key]) !== JSON.stringify(draft.value[key])
}

/** 仅当前编辑器允许按需查看凭据，切换条目后恢复隐藏。 */
function reveal(key: string) {
  if (visible.value.has(key)) visible.value.delete(key)
  else visible.value.add(key)
}

/** 高级参数只存在于草稿中，提交前统一检查键名和格式。 */
function editExtra(index?: number) {
  if (index === undefined) extra.value.push({ key: '', text: '', json: false, hidden: true })
  else extra.value.splice(index, 1)
  emit('change')
}

/** JSON 允许保留数组、对象与布尔值，错误信息不回显任何凭据或原文。 */
function value(): Fields {
  const base = Object.entries(draft.value).filter(([key]) => known.has(key))
  const values = new Map<string, unknown>(base)
  for (const row of extra.value) {
    const key = row.key
    if (!key.trim() || values.has(key))
      throw new Error(t('高级参数的名称不能为空或重复', 'Advanced keys must be unique and non-empty.'))
    try {
      values.set(key, row.json ? JSON.parse(row.text) : row.text)
    } catch {
      throw new Error(t('高级参数的 JSON 格式无效', 'Invalid JSON in advanced parameters.'))
    }
  }
  if (!String(values.get('name') ?? '').trim() || !String(values.get('type') ?? '').trim())
    throw new Error(t('请填写名称和类型', 'Enter a name and type.'))
  return Object.fromEntries(values)
}
defineExpose({ value })
</script>

<template>
  <div class="ce-grid">
    <template v-for="key in [...basic, 'members', ...fields]" :key="key">
      <GroupMembers
        v-if="key === 'members' && group && known.has('proxies')"
        :members
        :policies
        :excluded="[String(data.name ?? ''), String(draft.name ?? '')]"
        @update="set('proxies', $event)"
      />
      <div
        v-else-if="known.has(key)"
        class="field"
        :class="{ 'ce-wide': ['url', 'use', 'icon', 'filter'].includes(key) }"
      >
        <div class="ce-row">
          <label :for="'ce-' + key">{{ labels[key] ?? key }}</label>
          <button
            v-if="changed(key)"
            type="button"
            class="ce-icon revert"
            :title="t('恢复订阅值', 'Restore subscription value')"
            :aria-label="t('恢复订阅值', 'Restore subscription value') + ' ' + key"
            @click="set(key, original?.[key])"
          >
            <RotateCcw :size="13" />
          </button>
        </div>
        <select
          v-if="booleans.includes(key)"
          :id="'ce-' + key"
          :value="String(draft[key] ?? '')"
          @change="change(key, ($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ t('未指定', 'Not set') }}</option>
          <option value="true">{{ t('开启', 'On') }}</option>
          <option value="false">{{ t('关闭', 'Off') }}</option>
        </select>
        <GroupMembers
          v-else-if="key === 'use'"
          provider
          :members="Array.isArray(draft.use) ? draft.use.map(String) : []"
          :policies="providers ?? []"
          :excluded="[]"
          @update="set('use', $event)"
        />
        <div class="ce-secret" v-else>
          <input
            :id="'ce-' + key"
            :type="secrets.includes(key) && !visible.has(key) ? 'password' : 'text'"
            :list="key === 'type' ? 'ce-types' : undefined"
            :autocomplete="secrets.includes(key) ? 'new-password' : 'off'"
            spellcheck="false"
            :inputmode="numbers.includes(key) ? 'numeric' : 'text'"
            :value="String(draft[key] ?? '')"
            @input="change(key, ($event.target as HTMLInputElement).value)"
          />
          <button
            type="button"
            v-if="secrets.includes(key)"
            class="ce-icon"
            :aria-label="
              visible.has(key) ? t('隐藏凭据', 'Hide credential') : t('显示凭据', 'Show credential')
            "
            @click="reveal(key)"
          >
            <component :is="visible.has(key) ? EyeOff : Eye" :size="15" />
          </button>
        </div>
      </div>
    </template>
    <datalist id="ce-types">
      <option v-for="type in group ? groupTypes : protocols" :key="type" :value="type" />
    </datalist>
    <details class="ce-wide">
      <summary>{{ t('高级参数', 'Advanced parameters') }} · {{ extra.length }}</summary>
      <p class="ce-muted">
        {{
          t(
            '文本保留原值，数字、布尔值和嵌套参数请选择 JSON。',
            'Use Text for strings and JSON for numbers, booleans and nested options.',
          )
        }}
      </p>
      <div class="extra ce-row" v-for="(row, index) in extra" :key="index">
        <input
          v-model="row.key"
          :aria-label="t('参数名', 'Key')"
          :placeholder="t('参数名', 'Key')"
          @input="emit('change')"
        />
        <select v-model="row.json" :aria-label="t('值类型', 'Value type')" @change="emit('change')">
          <option :value="false">{{ t('文本', 'Text') }}</option>
          <option :value="true">JSON</option>
        </select>
        <div class="ce-secret ce-grow">
          <input
            v-if="row.hidden || !row.json"
            v-model="row.text"
            :type="row.hidden ? 'password' : 'text'"
            autocomplete="new-password"
            spellcheck="false"
            :aria-label="t('参数值', 'Value')"
            @input="emit('change')"
          />
          <button
            type="button"
            class="ce-icon"
            :aria-label="row.hidden ? t('显示参数', 'Show value') : t('隐藏参数', 'Hide value')"
            @click="row.hidden = !row.hidden"
          >
            <component :is="row.hidden ? Eye : EyeOff" :size="15" />
          </button>
        </div>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('删除参数', 'Remove parameter')"
          @click="editExtra(index)"
        >
          <X :size="15" />
        </button>
        <textarea
          v-if="row.json && !row.hidden"
          class="ce-code"
          rows="5"
          v-model="row.text"
          spellcheck="false"
          :aria-label="t('参数值', 'Value')"
          @input="emit('change')"
        />
      </div>
      <button type="button" class="ce-btn" @click="editExtra()">
        <Plus :size="14" />{{ t('添加参数', 'Add parameter') }}
      </button>
    </details>
  </div>
</template>

<style scoped>
.field {
  display: grid;
  gap: 6px;
  align-content: start;
}
.field > .ce-row {
  min-height: 20px;
}
.ce-icon.revert {
  width: 20px;
  height: 20px;
  color: var(--brand);
}
.ce-secret {
  position: relative;
}
.ce-secret:has(button) input {
  padding-right: 36px;
}
.ce-secret button {
  position: absolute;
  top: 50%;
  right: 3px;
  transform: translateY(-50%);
}
.extra {
  flex-wrap: wrap;
  margin: 9px 0;
  gap: 6px;
}
.extra > input {
  width: 29%;
}
.extra > select {
  width: 22%;
}
.extra textarea {
  flex-basis: 100%;
}
</style>
