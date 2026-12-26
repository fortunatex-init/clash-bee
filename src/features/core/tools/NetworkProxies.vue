<script setup lang="ts">
import { computed, onScopeDispose, reactive, ref, shallowRef } from 'vue'
import { Activity, ArrowLeft, ChevronRight, Database, Download, Globe, PinOff, Zap } from '@lucide/vue'
import { t } from '@/lib/i18n'
import GroupIcon from '@/features/nodes/GroupIcon.vue'
import { describeGroup } from '@/features/nodes/groupIcon'
import { describeNode } from '@/features/nodes/regions'
import { canPin, changeRuntimeProxy, type RuntimeTarget } from '@/features/nodes/runtimeProxy'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { useTraffic } from '@/features/traffic/store'
import NetworkList from './NetworkList.vue'
import { coreApi } from './api'
import { canUpdateProvider, proxyProviderEntries } from './providers'

/** 代理和策略组共享响应结构。成员列表为原始名称，包含对其他组的引用。 */
interface ProxyInfo {
  name: string
  type?: string
  icon?: string
  all?: string[]
  now?: string
  fixed?: string
  history?: { delay: number }[]
  alive?: boolean
}
/** 代理集合内可能有重名节点，测试和详情必须带上所属集合。 */
interface Entry extends ProxyInfo {
  vehicleType?: string
  proxies?: ProxyInfo[]
}
const props = defineProps<{
  mode: RuntimeTarget['mode'] | 'proxyProviders'
  initialName?: string
  busy: boolean
  execute: (task: () => Promise<string | void>) => Promise<void>
}>()
const store = useSubscriptionStore()
const traffic = useTraffic()
// 节点详情始终绑定打开时的实例，避免重连后对同名策略组执行旧操作。
const instance = store.runtime?.instance
const isProvider = props.mode === 'proxyProviders'
const entries = shallowRef<Entry[]>([])
const opened = shallowRef<Entry>()
let initialName = props.initialName
const details = shallowRef<ProxyInfo>()
const results = reactive(new Map<string, number>())
const confirmGroupTest = ref(false)
const url = ref('https://www.gstatic.com/generate_204')
const timeout = ref(5000)
const expected = ref('')
let disposed = false
onScopeDispose(() => {
  disposed = true
})

const members = computed<ProxyInfo[]>(
  () => opened.value?.proxies ?? opened.value?.all?.map((name) => ({ name })) ?? [],
)
const automatic = computed(() => canPin(opened.value?.type))
const selector = computed(() => opened.value?.type?.toLowerCase() === 'selector')

/** 仅当前层使用的字典需要展开，不递归构造整个代理图。 */
async function refresh() {
  if (disposed) return
  const name = opened.value?.name ?? initialName
  if (name) {
    opened.value = await fetchEntry(name)
    initialName = undefined
    details.value = undefined
  } else if (isProvider) {
    const data = await coreApi<{ providers: Record<string, Entry> }>('proxyProviders', { instance })
    entries.value = proxyProviderEntries(data.providers ?? {})
  } else if (props.mode === 'groups') {
    const data = await coreApi<{ proxies: ProxyInfo[] }>('groups', { instance })
    entries.value = data.proxies ?? []
  } else {
    const data = await coreApi<{ proxies: Record<string, ProxyInfo> }>('proxies', { instance })
    entries.value = Object.entries(data.proxies ?? {}).map(([name, info]) => ({ ...info, name }))
  }
  confirmGroupTest.value = false
}
defineExpose({ refresh })

/** 三类资源的同名项不能混用详情接口。 */
async function fetchEntry(name: string) {
  const item = isProvider
    ? await coreApi<Entry>('proxyProvider', { provider: name, instance })
    : await coreApi<Entry>(props.mode === 'groups' ? 'group' : 'proxy', { name, instance })
  return { ...item, name }
}

/** 进入详情先取新快照，返回时保留搜索位置并回读更新后的列表。 */
function navigate(item?: Entry) {
  void props.execute(async () => {
    opened.value = item ? await fetchEntry(item.name) : undefined
    details.value = undefined
    results.clear()
    confirmGroupTest.value = false
    if (!item) await refresh()
  })
}

/** 点击成员只读取详情，避免误改选择。 */
function inspect(name: string) {
  void props.execute(async () => {
    if (details.value?.name === name) details.value = undefined
    else
      details.value = isProvider
        ? await coreApi<ProxyInfo>('providerProxy', { provider: opened.value!.name, name, instance })
        : await coreApi<ProxyInfo>('proxy', { name, instance })
  })
}

/** 内核运行时选点与取消固定均不写回订阅。 */
function select(choice?: string) {
  if (!instance) return
  const name = opened.value!.name
  void props.execute(async () => {
    const message = await changeRuntimeProxy(instance, name, automatic.value, choice)
    await refresh()
    return message
  })
}

/** 健康检查沿用集合声明的配置，单节点测试才提交自定义参数。 */
function update(provider: string, health: boolean) {
  void props.execute(async () => {
    await coreApi(health ? 'healthProvider' : 'updateProxyProvider', { provider, instance })
    if (disposed || store.runtime?.instance !== instance) return
    // 代理集合更新可能改变节点清单，立即刷新，避免多个页面暂时显示不同数量。
    await store.refreshNodes()
    results.clear()
    await refresh()
    return health
      ? t('已触发健康检查', 'Health check triggered.')
      : t('代理集合已更新', 'Proxy provider updated.')
  })
}

/** 默认地址沿用项目已有测速目标。测试参数只在当前界面有效。 */
function parameters(group: boolean) {
  const address = url.value.trim()
  const target = URL.canParse(address) ? new URL(address) : undefined
  if (!target || !['https:', 'http:'].includes(target.protocol) || target.username || target.password) {
    throw new Error(
      t('请输入不含账号密码的 HTTP 或 HTTPS 地址', 'Enter an HTTP or HTTPS URL without credentials.'),
    )
  }
  if (!Number.isInteger(timeout.value) || timeout.value < 1 || timeout.value > 60000) {
    throw new Error(t('超时应为 1 到 60000 之间的整数毫秒', 'Enter an integer timeout of 1–60000 ms.'))
  }
  if (!group && timeout.value > 32767) {
    throw new Error(t('单节点测速最长支持 32767 毫秒', 'Single-proxy tests support up to 32767 ms.'))
  }
  const status = isProvider ? '' : expected.value.trim()
  if (
    status &&
    !status.split('/').every((part) => {
      const range = /^([1-5]\d\d)(?:-([1-5]\d\d))?$/.exec(part)
      return range && (!range[2] || range[1] <= range[2])
    })
  ) {
    throw new Error(
      t(
        '期望状态码应在 100–599 之间，可填写 200/204 或 200-299。',
        'Use codes from 100 to 599, for example 200/204 or 200-299.',
      ),
    )
  }
  return { url: address, timeout: timeout.value, ...(status ? { expected: status } : {}) }
}

/** 只有点击「继续测速」才传入已确认的固定项，重复点击整组测速不能跳过确认。 */
function test(name: string, group = false, confirmed?: string) {
  void props.execute(async () => {
    const args = { name, ...parameters(group) }
    if (group) {
      // 确认期间可能已切换固定项。只对用户刚确认的成员执行会取消固定的内核测速。
      if (automatic.value) {
        const latest = await fetchEntry(name)
        if (disposed) return
        opened.value = latest
        if (latest.fixed && latest.fixed !== confirmed) {
          confirmGroupTest.value = true
          return
        }
      }
      confirmGroupTest.value = false
      const values = await coreApi<Record<string, number>>('groupDelay', { ...args, instance })
      if (disposed) return
      results.clear()
      for (const [member, delay] of Object.entries(values)) results.set(member, delay)
      await Promise.all([refresh(), traffic.poll(true)])
      return t('组内测速完成', 'Group test complete.')
    }
    results.delete(name)
    const result = isProvider
      ? await coreApi<{ delay: number }>('providerDelay', { ...args, provider: opened.value!.name, instance })
      : await coreApi<{ delay: number }>('proxyDelay', { ...args, instance })
    results.set(name, result.delay)
    return name + ' · ' + delayText({ name })
  })
}

/** 区分没有测过、不可用和实际延迟，优先使用当前视图最新结果。 */
function delayText(item: ProxyInfo) {
  const delay = results.get(item.name) ?? item.history?.at(-1)?.delay
  if (delay === undefined) return item.alive === false ? t('不可用', 'Unavailable') : ''
  return delay > 0 ? delay + ' ms' : t('超时', 'Timeout')
}

/** 复用节点页的图标和旗帜回退规则。 */
function display(item: Entry) {
  return describeGroup({
    name: item.name,
    type: item.type === 'Selector' ? 'select' : '',
    icon: item.icon,
    proxies: [],
    use: [],
  })
}

/** 原始成员在下方单独展示，避免详情 JSON 重复渲染成千上万项。 */
const metadata = computed(() => {
  const { proxies, all, ...info } = opened.value ?? {}
  return JSON.stringify(info, null, 2)
})
/** 允许按组名、当前选点和协议检索。 */
function search(item: Entry) {
  return [item.name, item.now, item.type, item.vehicleType].join(' ')
}
</script>

<template>
  <details v-if="!isProvider || opened" class="settings">
    <summary>
      {{ isProvider ? t('单节点测速参数', 'Single-proxy test settings') : t('测速参数', 'Latency test settings') }}
      · {{ timeout }} ms
    </summary>
    <div class="tool-row">
      <label class="tool-grow">{{ t('测试地址', 'Test URL') }}<input v-model="url" type="url" /></label>
      <label
        >{{ t('超时', 'Timeout') }} (ms)<input
          v-model.number="timeout"
          type="number"
          min="1"
          :max="isProvider ? 32767 : 60000"
      /></label>
      <label v-if="!isProvider"
        >{{ t('期望状态码', 'Expected status') }}<input v-model="expected" placeholder="200/204"
      /></label>
    </div>
  </details>
  <NetworkList
    v-show="!opened"
    :items="entries"
    :search
    :placeholder="
      isProvider
        ? t('搜索代理集合', 'Search proxy providers')
        : t('搜索名称或类型', 'Search names or types')
    "
    :empty="busy ? t('加载中…', 'Loading…') : isProvider
      ? t('当前订阅没有独立的代理集合。', 'This subscription has no separate proxy providers.')
      : t('内核中暂无数据', 'No data from the core.')"
    v-slot="{ rows }"
  >
    <div v-for="item in rows" :key="item.name" class="net-line">
      <span class="net-icon">
        <Database v-if="isProvider" :size="16" />
        <GroupIcon v-else-if="item.all" :display="display(item)" :size="18" />
        <img v-else-if="describeNode(item.name).src" :src="describeNode(item.name).src" alt="" />
        <Globe v-else :size="16" />
      </span>
      <button class="tool-grow text-left" :disabled="busy" @click="navigate(item)">
        <span class="net-name" :title="item.name">{{
          isProvider ? item.name : item.all ? display(item).label : describeNode(item.name).label
        }}</span>
        <span class="net-meta net-clip block">{{
          [item.vehicleType || item.type, item.proxies?.length ?? item.all?.length, item.now]
            .filter((v) => v != null && v !== '')
            .join(' · ')
        }}</span>
      </button>
      <template v-if="isProvider">
        <button class="net-link" :disabled="busy" @click="update(item.name, true)">
          <Activity :size="14" />{{ t('健康检查', 'Health check') }}
        </button>
        <button
          v-if="canUpdateProvider(item.vehicleType)"
          class="net-link"
          :disabled="busy"
          @click="update(item.name, false)"
        >
          <Download :size="14" />{{ t('更新', 'Update') }}
        </button>
      </template>
      <template v-else-if="!item.all">
        <span class="net-meta">{{ delayText(item) }}</span>
        <button class="net-link" :disabled="busy" @click="test(item.name)">
          <Zap :size="14" fill="currentColor" fill-opacity="0.23" />{{ t('测速', 'Test') }}
        </button>
      </template>
      <button class="net-link" :disabled="busy" @click="navigate(item)">
        {{ t('详情', 'Details') }}<ChevronRight :size="14" />
      </button>
    </div>
  </NetworkList>
  <template v-if="opened">
    <div class="tool-card tool-stack">
      <div class="tool-row">
        <button class="tool-button" :disabled="busy" @click="navigate()">
          <ArrowLeft :size="15" />{{ t('返回', 'Back') }}
        </button>
        <strong class="net-name tool-grow" :title="opened.name">{{ opened.name }}</strong>
        <template v-if="isProvider">
          <button class="tool-button" :disabled="busy" @click="update(opened.name, true)">
            {{ t('健康检查', 'Health check') }}
          </button>
          <button
            v-if="canUpdateProvider(opened.vehicleType)"
            class="tool-primary"
            :disabled="busy"
            @click="update(opened.name, false)"
          >
            {{ t('更新', 'Update') }}
          </button>
        </template>
        <template v-else>
          <button
            v-if="mode === 'proxies'"
            class="tool-button"
            :disabled="busy"
            @click="test(opened.name)"
          >
            <Zap :size="14" fill="currentColor" fill-opacity="0.23" />{{ t('代理测速', 'Test proxy') }}
          </button>
          <button
            v-if="opened.all"
            class="tool-primary"
            :disabled="busy"
            @click="test(opened.name, true)"
          >
            <Zap :size="14" fill="currentColor" fill-opacity="0.23" />{{ t('整组测速', 'Test group') }}
          </button>
        </template>
      </div>
      <div class="tool-row">
        <span class="tool-note tool-grow">{{
          [opened.vehicleType || opened.type, opened.now, delayText(opened)].filter(Boolean).join(' · ')
        }}</span>
        <button v-if="automatic && opened.fixed" class="net-link" :disabled="busy" @click="select()">
          <PinOff :size="14" />{{ t('取消固定', 'Unpin') }}
        </button>
      </div>
      <div v-if="confirmGroupTest" class="tool-row" role="alert">
        <span class="tool-note tool-grow">{{ opened.fixed }} · {{
          t(
            '整组测速会取消当前固定选择，是否继续？',
            'Testing the group will unpin the current selection. Continue?',
          )
        }}</span>
        <button class="tool-button" :disabled="busy" @click="confirmGroupTest = false">{{ t('取消', 'Cancel') }}</button>
        <button class="tool-primary" :disabled="busy" @click="test(opened.name, true, opened.fixed)">
          {{ t('继续测速', 'Continue') }}
        </button>
      </div>
      <details :open="!isProvider && !opened.all">
        <summary>{{ t('详细信息', 'Details') }}</summary>
        <pre>{{ metadata }}</pre>
      </details>
    </div>
    <NetworkList
      v-if="isProvider || opened.all"
      :items="members"
      :search
      :placeholder="t('搜索组内成员', 'Search members')"
      :empty="t('暂无成员', 'No members.')"
      v-slot="{ rows }"
    >
      <div v-for="member in rows" :key="member.name">
        <div class="net-line" :class="{ current: opened.now === member.name }">
          <img v-if="describeNode(member.name).src" :src="describeNode(member.name).src" alt="" />
          <button
            class="tool-grow net-name"
            :title="member.name"
            :disabled="busy"
            :aria-expanded="details?.name === member.name"
            @click="inspect(member.name)"
          >
            {{ describeNode(member.name).label }}
          </button>
          <span v-if="opened.fixed === member.name" class="tool-ok">{{ t('已固定', 'Pinned') }}</span>
          <span v-if="opened.now === member.name" class="tool-ok">{{ t('当前', 'Current') }}</span>
          <span class="net-meta">{{ delayText(member) }}</span>
          <button
            v-if="(automatic || selector) && (automatic ? opened.fixed : opened.now) !== member.name"
            class="net-link"
            :disabled="busy"
            @click="select(member.name)"
          >
            {{ automatic ? t('固定', 'Pin') : t('临时切换', 'Switch temporarily') }}
          </button>
          <button class="net-link" :disabled="busy" @click="test(member.name)">
            <Zap :size="14" fill="currentColor" fill-opacity="0.23" />{{ t('测速', 'Test') }}
          </button>
          <button class="net-link" :disabled="busy" @click="inspect(member.name)">
            {{ t('详情', 'Details') }}
          </button>
        </div>
        <div v-if="details?.name === member.name" class="net-expand">
          <pre>{{ JSON.stringify(details, null, 2) }}</pre>
        </div>
      </div>
    </NetworkList>
  </template>
</template>

<style scoped>
.settings label {
  color: var(--body);
  font-size: 12px;
}
.settings input {
  margin-top: 5px;
  display: block;
  width: 140px;
}
.settings .tool-grow input {
  width: 100%;
}
img {
  width: 18px;
  height: 18px;
  border-radius: 50%;
}
.current {
  background: var(--tint);
}
</style>
