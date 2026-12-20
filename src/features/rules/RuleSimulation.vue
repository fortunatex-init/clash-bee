<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { CircleCheck, CircleX, Cloud, FlaskConical, Globe, Info, LocateFixed, Play, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import type { Rule, Subscription } from '@/types/subscription'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import ProcessPicker from './ProcessPicker.vue'

/** 不确定时返回阻挡判断的首条规则，不能展示为已命中。 */
interface Simulation {
  status: 'match' | 'unknown' | 'none' | 'invalid'
  reason?: 'path' | 'target' | 'dns' | 'runtime' | 'invalidTarget' | 'empty' | 'error' | 'changed'
  rule?: Rule
  position?: number
  local?: boolean
  /** 同时匹配、但排在进程规则之后的域名规则。 */
  later?: number
}

const props = defineProps<{ profile: Subscription }>()
const emit = defineEmits<{ close: []; locate: [position: number] }>()
const store = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const process = ref('')
const target = ref('')
const busy = ref(false)
const result = ref<Simulation>()
const matched = computed(() => result.value?.status === 'match')
const policy = computed(() => matched.value ? result.value?.rule?.policy : undefined)
const direct = computed(() => policy.value === 'DIRECT')
const reject = computed(() => ['REJECT', 'REJECT-DROP'].includes(policy.value ?? ''))
const ready = computed(() => !!(target.value.trim() || process.value.trim()))

onMounted(() => dialog.value?.showModal())
onBeforeUnmount(() => dialog.value?.close())
watch([process, target, () => props.profile.rules], () => { result.value = undefined })

/** 异步返回时核对输入和规则表，防止订阅刷新后跳转到同序号的其他规则。 */
async function simulate() {
  if (busy.value || !ready.value) return
  const rules = props.profile.rules
  const request = { action: 'simulateRule', id: props.profile.id, process: process.value, target: target.value } as const
  busy.value = true
  try {
    const data = await client<Simulation>(request)
    if (request.process !== process.value || request.target !== target.value) return
    const row = data.position && rules[data.position - 1]
    if (rules !== props.profile.rules || (data.rule && (!row || row.type !== data.rule.type ||
      row.pattern !== data.rule.pattern || row.policy !== data.rule.policy || !!row.local !== data.local))) {
      result.value = { status: 'unknown', reason: 'changed' }
    } else result.value = data
  } catch {
    result.value = { status: 'unknown', reason: 'error' }
  } finally {
    busy.value = false
  }
}

/** 策略组可能指向其他组或直连，不推断具体出口。 */
const heading = computed(() => {
  if (matched.value) {
    if (direct.value) return t('预计直连', 'Direct')
    if (reject.value) return t('预计拒绝', 'Blocked')
    return t('预计使用策略', 'Expected policy')
  }
  if (result.value?.status === 'none') return t('没有匹配的规则', 'No matching rule')
  if (result.value?.status === 'invalid') return t('请检查输入', 'Check your input')
  return t('暂时无法确定', 'Inconclusive')
})

/** 明确缺失的上下文，避免用户把离线推演当作一次真实连接。 */
const explanation = computed(() => {
  const data = result.value
  switch (data?.reason) {
    case 'empty': return t('请填写目标或进程', 'Enter a destination or process.')
    case 'invalidTarget': return t('请输入域名或 IP，不要包含协议、端口或路径。', 'Enter a domain or IP without a scheme, port or path.')
    case 'path': return t('这条规则需要完整路径，请在进程栏输入可执行文件路径。', 'Enter the full executable path to check this rule.')
    case 'target': return t('这条规则需要目标域名或 IP 才能判断。', 'Enter a destination domain or IP to check this rule.')
    case 'dns': return t('这条规则需要 DNS 解析结果。可改用目标 IP 测试。', 'This rule requires DNS. Try testing the destination IP.')
    case 'runtime': return t('这条规则需要内核判断，请在连接管理中查看实际命中结果。', 'Check the actual match in Connections. This rule requires the core.')
    case 'changed': return t('规则已变化，请刷新后重试。', 'Rules changed. Refresh and try again.')
    case 'error': return t('读取订阅规则失败，请重试。', 'Could not read the subscription rules. Try again.')
  }
  if (data?.later) return t('进程规则优先，后面的域名规则 #', 'The process rule takes priority over domain rule #') +
    String(data.later).padStart(2, '0') + t(' 不再执行。', '.')
  if (!process.value.trim()) return t('未指定应用，已跳过进程规则。', 'Process rules were skipped because no app was specified.')
  if (data?.rule?.type === 'MATCH') return t('前面的规则未命中，使用兜底策略。', 'No earlier rule matched. Using the fallback policy.')
  return t('按当前订阅的规则顺序匹配。', 'Evaluated in subscription order.')
})
</script>

<template>
  <Teleport to=".shell">
    <dialog ref="dialog" aria-labelledby="sim-title" @cancel.prevent="emit('close')">
      <form @submit.prevent="simulate">
        <div class="content">
          <header>
            <span class="badge"><FlaskConical :size="18" /></span>
            <h2 id="sim-title">{{ t('规则模拟测试', 'Rule simulation') }}</h2>
            <button type="button" :aria-label="t('关闭', 'Close')" @click="emit('close')"><X :size="18" /></button>
          </header>
          <div class="subscription">
            <Cloud :size="16" />{{ t('当前订阅', 'Subscription') }}
            <strong :title="profile.name">{{ profile.name }}</strong> ·
            {{ store.mode && store.mode !== '规则' ? t('仅模拟规则模式', 'Simulating rule mode only') : t('规则模式', 'Rule mode') }}
          </div>
          <label for="sim-process">{{ t('应用 / 进程', 'App / process') }} <small>{{ t('选填', 'Optional') }}</small></label>
          <ProcessPicker v-model="process" />
          <label for="sim-target">{{ t('目标域名 / IP', 'Destination domain / IP') }}</label>
          <div class="field">
            <Globe :size="16" />
            <input id="sim-target" v-model="target" autofocus autocomplete="off" spellcheck="false"
              :placeholder="t('例如 github.com 或 1.1.1.1', 'e.g. github.com or 1.1.1.1')" />
            <button v-if="target" type="button" :aria-label="t('清空目标', 'Clear destination')" @click="target = ''"><CircleX :size="16" /></button>
          </div>
          <div aria-live="polite">
            <section v-if="result" class="result" :class="{ 'is-direct': direct, warning: !matched || reject }">
              <div class="outcome">
                <component :is="matched ? CircleCheck : Info" :size="20" />
                <h3>{{ heading }}</h3>
                <span>{{ policy }}</span>
                <button v-if="result.position" type="button" @click="emit('locate', result.position)">
                  <LocateFixed :size="15" />{{ t('定位规则', 'Locate rule') }}
                </button>
              </div>
              <div v-if="result.rule" class="details">
                <strong>{{ matched ? t('命中', 'Matched') : t('待确认', 'Check') }} #{{ String(result.position).padStart(2, '0') }}</strong>
                <span class="origin" :class="{ local: result.local }">{{ result.local ? t('本地增强', 'Local override') : t('配置文件', 'Config file') }}</span>
                <span>{{ result.rule.type }}</span>
                <b v-if="result.rule.type !== 'MATCH'">{{ result.rule.pattern }}</b>
              </div>
              <p>{{ explanation }}</p>
            </section>
            <p v-else class="hint">{{ t('只填目标即可测试。未指定应用时跳过进程规则。', 'A destination alone is enough. Leave the app blank to skip process rules.') }}</p>
          </div>
        </div>
        <footer>
          <span><Info :size="15" />{{ t('仅本地模拟，不发送网络请求', 'Offline simulation only') }}</span>
          <Button type="button" variant="outline" @click="emit('close')">{{ t('关闭', 'Close') }}</Button>
          <Button type="submit" :disabled="!ready || busy"><Play fill="currentColor" />
            {{ busy ? t('测试中', 'Testing') : result ? t('重新测试', 'Test again') : t('开始测试', 'Run test') }}
          </Button>
        </footer>
      </form>
    </dialog>
  </Teleport>
</template>

<style scoped>
dialog {
  margin: auto;
  padding: 0;
  width: min(520px, 94vw);
  max-height: 92dvh;
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: var(--r);
  box-shadow: 0 16px 54px #10285530;
  color: var(--ink);
  font-size: 13px;
  scrollbar-width: thin;
}
dialog::backdrop { background: #0c193e45; backdrop-filter: blur(2px); }
.content { padding: 21px 24px; }
header, .subscription, .outcome, .details, .field, footer, footer span, button {
  display: flex;
  align-items: center;
  gap: 9px;
}
header button, .field button { color: var(--quiet); margin-left: auto; padding: 4px; }
button:not([data-slot]):hover { color: var(--brand); }
.badge { padding: 8px; border-radius: 10px; background: var(--tint); color: var(--brand); }
h2 { font-size: 18px; font-weight: 650; }
.subscription, p, footer span { color: var(--quiet); font-size: 12px; }
.subscription { margin: 13px 0 20px; white-space: nowrap; gap: 7px; }
.subscription strong { overflow: hidden; text-overflow: ellipsis; color: var(--body); font-weight: 500; }
label { display: block; font-weight: 600; margin: 16px 0 7px; }
small { color: var(--quiet); font-size: 12px; font-weight: 400; margin-left: 4px; }
.field { padding: 0 12px; height: 42px; border: 1px solid var(--line); background: var(--subtle); border-radius: 10px; color: var(--quiet); }
.field:focus-within { border-color: var(--brand); }
.field input { flex: 1; min-width: 0; outline: none; color: var(--ink); }
.hint { margin: 16px 0 4px; }
.result {
  --accent: var(--brand);
  margin-top: 20px;
  padding: 16px;
  border-radius: 12px;
  background: linear-gradient(140deg, color-mix(in srgb, var(--accent) 6%, var(--card)), var(--card));
  border: 1px solid color-mix(in srgb, var(--accent) 28%, var(--card));
  overflow-wrap: anywhere;
}
.is-direct { --accent: var(--positive); }
.warning { --accent: var(--warning); }
.outcome { color: var(--accent); flex-wrap: wrap; }
.outcome button { margin-left: auto; color: var(--brand); gap: 5px; font-size: 12px; }
h3 { font-weight: 650; font-size: 16px; }
.details { margin: 12px 0 8px; flex-wrap: wrap; font-size: 12px; color: var(--quiet); }
.details strong, b { color: var(--ink); font-weight: 550; }
.details strong { font-size: 13px; }
.origin { border-radius: 6px; padding: 3px 7px; background: var(--subtle); }
.local { color: var(--brand); background: var(--tint); }
.result p { margin-top: 8px; line-height: 1.6; }
footer { border-top: 1px solid var(--line); padding: 16px 24px; flex-wrap: wrap; }
footer span { margin-right: auto; gap: 6px; }
dialog footer button[type=submit][data-slot] {
  color: #fff;
  background: var(--ocean-blue);
  box-shadow: 0 3px 8px #215ef62b;
}
dialog footer button[type=submit]:enabled:hover { filter: brightness(1.08); }
dialog footer button:disabled { cursor: default; }
</style>
