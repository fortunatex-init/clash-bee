<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from 'vue'
import {
  CircleAlert,
  CircleCheck,
  Cloud,
  Eye,
  EyeOff,
  FileCheck2,
  FileSearch,
  GitCompare,
  LoaderCircle,
  LockKeyhole,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  X,
} from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import { clientError, t } from '@/lib/i18n'
import { client } from '@/services/client'
import PreviewDocument from './PreviewDocument.vue'

type Tab = 'cloud' | 'local' | 'merged' | 'changes'
/** 内核只返回受控错误分类与位置。界面不显示原始日志或 stderr。 */
type Check = {
  status: 'passed' | 'failed'
  reason?: string
  message?: string
  key?: string
  tab?: Tab
  item?: number
  line?: number
  column?: number
}
/** 每次从相同快照返回三种视图和语义差异，避免订阅更新期间混用不同版本。 */
type Preview = {
  cloud: string
  local: string
  merged: string
  changes: { path: string; before: string | null; after: string | null }[]
  check: Check | null
}

const props = defineProps<{ id: string; standalone?: boolean }>()
const emit = defineEmits<{ close: [] }>()
const profiles = useSubscriptionStore()
const name = computed(() => profiles.profiles.find((item) => item.id === props.id)?.name)
const title = useId()
const dialog = ref<HTMLDialogElement>()
const documentView = ref<InstanceType<typeof PreviewDocument>>()
const snapshot = shallowRef<Preview>()
const reveal = ref(false)
const tab = ref<Tab>('merged')
const loading = ref(false)
const checking = ref(false)
const failure = ref('')
let sequence = 0

const tabs = computed(
  () =>
    [
      { id: 'cloud', label: t('订阅原文', 'Source'), icon: Cloud },
      { id: 'local', label: t('本地增强', 'Overrides'), icon: SlidersHorizontal },
      { id: 'merged', label: t('合并结果', 'Merged'), icon: FileCheck2 },
      { id: 'changes', label: t('差异对比', 'Changes'), icon: GitCompare },
    ] as const,
)
const content = computed(() => (tab.value === 'changes' ? '' : (snapshot.value?.[tab.value] ?? '')))
const hasContent = computed(() =>
  tab.value === 'changes' ? !!snapshot.value?.changes.length : !!content.value,
)
const report = computed(() => snapshot.value?.check)
const failed = computed(() => report.value?.status === 'failed')
const empty = computed(() => {
  if (failed.value && !snapshot.value?.merged) return t('此视图暂时不可用', 'This view is unavailable.')
  if (tab.value === 'changes')
    return t('合并结果与订阅配置一致', 'The merged configuration matches the subscription.')
  return t('当前订阅未设置本地增强', 'This subscription has no local overrides.')
})
const context = computed(() => {
  if (tab.value === 'cloud')
    return reveal.value
      ? t('本地保存的订阅原文，含注释与原始排版', 'Saved source, including comments and formatting')
      : t(
          '已隐藏敏感值和注释，显示敏感信息可查看原文',
          'Values and comments are masked. Reveal to see the original file.',
        )
  if (tab.value === 'local')
    return t('仅显示本地保存的设置和集合修改', 'Only saved setting and collection overrides are shown.')
  if (tab.value === 'changes')
    return t(
      '− 原始值　+ 合并后新值　·　忽略格式和注释',
      '− Original   + Merged   ·   Formatting and comments ignored',
    )
  return t(
    '订阅叠加本地增强后的配置，不含运行时控制器和选点',
    'Subscription with overrides, before runtime controller and node selection',
  )
})

/** 错误分类使用本地文案。原生层已屏蔽受保护字段，位置按用户可读的序号展示。 */
const diagnostic = computed(() => {
  const result = report.value
  if (!result) return ''
  if (result.status === 'passed') return t('已通过 Mihomo 离线配置校验', 'Mihomo offline check passed')
  const labels: Record<string, string> = {
    resource: t('离线资源不足，未能完成校验', 'The check needs data unavailable offline.'),
    duplicate: t('名称重复', 'Duplicate name'),
    missing: t('找不到引用项', 'Referenced item not found'),
    cycle: t('存在循环引用', 'Circular reference'),
    type: t('字段类型错误', 'Incorrect field type'),
    timeout: t('内核校验超时', 'Core validation timed out'),
    core: t('无法执行内核校验', 'Could not run the core check.'),
    invalid: t('请检查该配置的格式与参数', 'Check the format and values in this section.'),
  }
  const location = [
    result.tab && tabs.value.find((item) => item.id === result.tab)?.label,
    result.key && result.key + (result.item ? '[' + result.item + ']' : ''),
    result.line &&
      !result.message?.includes('第 ') &&
      t(
        '第 ' + result.line + ' 行，第 ' + result.column + ' 列',
        'Line ' + result.line + ', column ' + result.column,
      ),
  ]
    .filter(Boolean)
    .join(' · ')
  const explanation =
    result.message && result.message !== '无法执行内核校验'
      ? clientError(result.message)
      : labels[result.reason ?? 'invalid']
  return [location, explanation].filter(Boolean).join(' · ')
})

/** 仅在用户主动显示时向后端请求明文。切换为遮挡时立即释放明文，不等待下一次请求完成。 */
async function load(validate = false, exposed = reveal.value) {
  const current = ++sequence
  if (reveal.value !== exposed) snapshot.value = undefined
  reveal.value = exposed
  loading.value = true
  checking.value = validate
  failure.value = ''
  try {
    const data = await client<Preview>({ action: 'preview', id: props.id, validate, reveal: exposed })
    if (current !== sequence) return
    snapshot.value = data
    if (!data.merged && data.check?.tab) tab.value = data.check.tab
  } catch (reason) {
    if (current !== sequence) return
    snapshot.value = undefined
    failure.value =
      reason instanceof Error && reason.message !== '无法生成配置预览'
        ? reason.message
        : t('无法生成配置预览', 'Could not generate the preview.')
  } finally {
    if (current === sequence) {
      loading.value = false
      checking.value = false
    }
  }
}

/** 高级设置中的按钮和订阅菜单的独立模式复用同一弹窗。 */
function open() {
  if (!dialog.value?.open) dialog.value?.showModal()
  tab.value = 'merged'
  snapshot.value = undefined
  void load(false, false)
}

/** 关闭时丢弃快照与所有在途响应，不将含凭据的文档放入全局状态。 */
function clear() {
  sequence++
  snapshot.value = undefined
  reveal.value = false
  loading.value = false
  checking.value = false
  failure.value = ''
}

/** 所有退出动作共用同一清理路径，兼顾菜单入口和页内按钮。 */
function close() {
  clear()
  dialog.value?.close()
  emit('close')
}
/** 把浏览器的全文搜索快捷键交给虚拟文档，不遗漏屏幕外的行。 */
function shortcut(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
    e.preventDefault()
    documentView.value?.focusSearch()
  }
}
watch(
  () => props.id,
  () => {
    if (dialog.value?.open) open()
  },
)
onMounted(() => {
  if (props.standalone) open()
})
onBeforeUnmount(clear)
</script>

<template>
  <Button v-if="!standalone" variant="outline" class="pv-open" @click="open">
    <FileSearch />{{ t('配置预览', 'Configuration preview') }}
  </Button>
  <dialog
    ref="dialog"
    class="pv-dialog"
    :aria-labelledby="title"
    @cancel.prevent="close"
    @keydown="shortcut"
  >
    <div class="pv-layout">
      <header class="pv-head">
        <span class="pv-logo"><FileSearch :size="21" /></span>
        <div class="pv-title">
          <h2 :id="title">{{ t('配置预览', 'Configuration preview') }}</h2>
          <div :title="name">{{ name }}</div>
        </div>
        <button
          class="pv-icon"
          :aria-label="t('重新加载', 'Reload')"
          :title="t('重新加载', 'Reload')"
          :disabled="loading"
          @click="load()"
        >
          <RefreshCw :size="16" :class="{ spinning: loading && !checking }" />
        </button>
        <Button size="sm" :disabled="loading || !snapshot?.merged" @click="load(true)">
          <LoaderCircle v-if="checking" class="spinning" /><ShieldCheck v-else />
          {{ checking ? t('正在校验…', 'Checking…') : t('校验配置', 'Validate') }}
        </Button>
        <button class="pv-icon" :aria-label="t('关闭', 'Close')" @click="close"><X :size="18" /></button>
      </header>

      <div class="pv-tools">
        <nav :aria-label="t('预览视图', 'Preview views')">
          <button
            v-for="item in tabs"
            :key="item.id"
            :aria-pressed="tab === item.id"
            @click="tab = item.id"
          >
            <component :is="item.icon" :size="15" />{{ item.label }}
          </button>
        </nav>
        <button
          class="pv-reveal"
          :aria-pressed="reveal"
          :disabled="loading && !reveal"
          @click="load(false, !reveal)"
        >
          <EyeOff v-if="reveal" :size="15" /><Eye v-else :size="15" />
          {{ reveal ? t('隐藏敏感信息', 'Hide secrets') : t('显示敏感信息', 'Reveal secrets') }}
        </button>
      </div>

      <div v-if="failure" class="pv-blank error" role="alert">
        <CircleAlert :size="24" />{{ failure }}
        <Button variant="outline" size="sm" @click="load()">{{ t('重新加载', 'Retry') }}</Button>
      </div>
      <div v-else-if="!snapshot" class="pv-blank" role="status">
        <LoaderCircle class="spinning" :size="22" />{{ t('正在读取配置…', 'Reading configuration…') }}
      </div>
      <PreviewDocument
        v-else-if="hasContent"
        :key="tab"
        ref="documentView"
        :text="content"
        :comparison="tab === 'changes'"
        :changes="snapshot.changes"
      />
      <div v-else class="pv-blank"><GitCompare :size="24" />{{ empty }}</div>

      <footer>
        <div v-if="report && !loading" class="pv-check" :class="{ error: failed }" role="status">
          <CircleAlert v-if="failed" :size="16" /><CircleCheck v-else :size="16" class="passed" />
          <span>{{ diagnostic }}</span>
        </div>
        <div class="pv-status">
          <LockKeyhole v-if="!reveal" :size="13" /><CircleAlert v-else :size="14" class="error" />
          <span>{{ context }}</span>
          <small>{{
            t('使用内置 GEO，不下载资源或测试端口', 'Bundled GEO · No downloads or port checks')
          }}</small>
        </div>
      </footer>
    </div>
  </dialog>
</template>

<style scoped>
.pv-open {
  color: var(--brand);
  border-radius: 10px;
}
.pv-dialog {
  --pv-red: #b93556;
  position: fixed;
  inset: 0;
  width: min(1050px, 94vw);
  height: min(760px, 91dvh);
  max-width: none;
  max-height: none;
  padding: 0;
  margin: auto;
  overflow: hidden;
  color: var(--ink);
  text-align: left;
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 20px;
  box-shadow: 0 24px 80px #09133233;
  font: inherit;
  font-size: 13px;
}
:global(.dark .pv-dialog) {
  --pv-red: #ff93ae;
}
.pv-dialog::backdrop {
  background: #0c19355e;
  backdrop-filter: blur(4px);
}
.pv-layout {
  display: grid;
  height: 100%;
  grid-template-rows: auto auto minmax(0, 1fr) auto;
}
.pv-head,
.pv-tools,
.pv-tools nav,
.pv-tools button,
.pv-status,
.pv-check,
.pv-icon {
  display: flex;
  align-items: center;
  gap: 8px;
}
.pv-head {
  padding: 17px 20px 14px;
  gap: 12px;
}
.pv-logo {
  display: grid;
  place-items: center;
  background: var(--tint);
  color: var(--brand);
  width: 42px;
  height: 42px;
  border-radius: 13px;
}
.pv-title {
  min-width: 0;
  flex: 1;
}
.pv-title h2 {
  font-size: 16px;
  font-weight: 650;
  color: var(--ink);
}
.pv-title div {
  color: var(--quiet);
  font-size: 12px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.pv-icon {
  width: 31px;
  height: 31px;
  color: var(--body);
  justify-content: center;
  border-radius: 8px;
}
.pv-tools {
  justify-content: space-between;
  padding: 0 20px 15px;
  border-bottom: 1px solid var(--line);
  flex-wrap: wrap;
}
.pv-tools nav {
  padding: 4px;
  background: var(--subtle);
  border-radius: 11px;
  gap: 3px;
  flex-wrap: wrap;
}
.pv-tools button {
  padding: 7px 12px;
  border-radius: 8px;
  color: var(--body);
  line-height: 18px;
  font-weight: 550;
  gap: 6px;
}
.pv-tools nav button[aria-pressed='true'] {
  background: var(--card);
  color: var(--brand);
  box-shadow: 0 1px 5px #17236412;
}
.pv-tools button:hover,
.pv-icon:hover {
  background: var(--tint);
  color: var(--brand);
}
.pv-tools .pv-reveal {
  font-weight: 500;
  color: var(--quiet);
}
.pv-tools .pv-reveal[aria-pressed='true'] {
  color: var(--pv-red);
}
.pv-blank {
  display: flex;
  flex-direction: column;
  justify-content: center;
  align-items: center;
  gap: 12px;
  color: var(--quiet);
}
.pv-check,
.pv-status {
  padding: 11px 20px;
  border-top: 1px solid var(--line);
  font-size: 12px;
}
.pv-check {
  color: var(--positive);
  font-weight: 550;
  background: color-mix(in srgb, currentColor 6%, var(--card));
}
.pv-dialog .error {
  color: var(--pv-red);
}
/* 结果条由本次校验报告创建，失败时只淡入原因，不绘制勾选。 */
@media (prefers-reduced-motion: no-preference) {
  .pv-check { animation: report-in .22s ease-out; }
  .pv-check:not(.error) { animation-name: passed-in; }
  .passed :deep(circle) { stroke-dasharray: 64; animation: check-ring .3s ease-out backwards; }
  .passed :deep(path) { stroke-dasharray: 16; animation: check-mark .2s .19s ease-out backwards; }
}
@keyframes report-in { from { opacity: 0; } }
@keyframes passed-in { from { opacity: 0; transform: translateY(6px); } }
@keyframes check-ring { from { stroke-dashoffset: 64; } }
@keyframes check-mark { from { stroke-dashoffset: 16; } }
.pv-status {
  color: var(--quiet);
}
.pv-status small {
  font-size: inherit;
  margin-left: auto;
  text-align: right;
}
</style>
