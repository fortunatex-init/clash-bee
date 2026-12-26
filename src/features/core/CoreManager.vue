<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Cpu, LoaderCircle, RotateCw, X } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { client } from '@/services/client'
import { useTraffic } from '@/features/traffic/store'
import { t } from '@/lib/i18n'

/** 除运行状态外均来自随包内核的版本信息。 */
interface CoreStatus {
  /** 仅重启请求返回，区分离线测速实例与转发内核。 */
  probeOnly?: boolean
  version: string
  running: boolean
  os: string
  arch: string
  go: string
  builtAt: string
}
const traffic = useTraffic()
const dialog = ref<HTMLDialogElement>()
const status = ref<CoreStatus>()
const busy = ref(false)
const error = ref('')
/** 侧栏和内核信息复用流量快照。版本读取失败只影响详情，不单独改写运行灯。 */
const state = computed(() => traffic.coreState)
const label = computed(() =>
  state.value === 'failed'
    ? t('内核异常', 'Core error')
    : state.value === 'running'
      ? t('运行中', 'Running')
      : t('已停止', 'Stopped'),
)
const restarted = ref(false)
/** 把 Go 的 UTC 构建时间格式化成固定的年月日和 24 小时制，避免不同 WebView 的日期解析差异。 */
function buildTime(value: string) {
  const match = /^\w+ (\w+)\s+(\d{1,2}) (\d{2}:\d{2}:\d{2}) UTC (\d{4})$/.exec(value)
  if (!match) return value
  const month = 'Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec'.split(' ').indexOf(match[1]) + 1
  if (!month) return value
  return `${match[4]}-${String(month).padStart(2, '0')}-${match[2].padStart(2, '0')} ${match[3]}`
}

const details = computed(() => {
  const info = status.value
  if (!info) return []
  const system =
    ({ windows: 'Windows', linux: 'Linux', darwin: 'macOS' } as Record<string, string>)[info.os] ??
    info.os
  return [
    [t('内核版本', 'Core version'), info.version],
    [t('系统架构', 'Platform'), system + ' · ' + info.arch],
    [t('编译器', 'Compiler'), info.go],
    [t('构建时间 (UTC)', 'Build time (UTC)'), buildTime(info.builtAt)],
  ]
})

/** 打开时重新核对进程。重启不会让原本关闭的代理端口自动开启。 */
async function refresh(restart = false) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  restarted.value = false
  try {
    status.value = await client<CoreStatus>({ action: restart ? 'coreRestart' : 'coreStatus' })
    restarted.value = restart
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('内核状态不可用')
    if (restart) status.value = await client<CoreStatus>({ action: 'coreStatus' }).catch(() => undefined)
  } finally {
    // 重启后立即读取实际模式、端口和选点，失败回退时也要更新当前界面。
    if (restart) await traffic.poll(true)
    busy.value = false
  }
}

/** 侧栏显示实际版本，常驻过程只在用户操作后启动。 */
function open() {
  void refresh()
  dialog.value?.showModal()
}
onMounted(() => refresh())
</script>

<template>
  <div class="sidefoot">
    <button
      class="version"
      aria-haspopup="dialog"
      :aria-label="t('内核管理', 'Core manager')"
      :title="'Mihomo · ' + label"
      @click="open"
    >
      <span class="chip"
        ><Cpu :size="19" /><i
          class="state-light"
          :class="state"
          role="img"
          :aria-label="label"
          :title="label"
      /></span>
      <div>
        <b>Mihomo</b
        ><span>{{ status?.version ?? (busy ? t('读取状态', 'Checking') : t('内核状态不可用')) }}</span>
      </div>
    </button>
  </div>
  <dialog ref="dialog" class="core-dialog" aria-labelledby="core-title">
    <header>
      <span class="core-symbol"><Cpu :size="22" /></span>
      <div>
        <h2 id="core-title">{{ t('内核信息', 'Core information') }}</h2>
        <p>{{ t('随客户端更新', 'Updated with Clash Bee') }}</p>
      </div>
      <button class="iconbtn" :aria-label="t('关闭', 'Close')" @click="dialog?.close()">
        <X :size="19" />
      </button>
    </header>
    <div class="summary">
      <div>
        <b>Mihomo</b><span>{{ t('内置正式版', 'Bundled stable') }}</span>
      </div>
      <span class="core-state" :class="state"><i />{{ label }}</span>
    </div>
    <dl>
      <div v-for="[key, value] in details" :key="key">
        <dt>{{ key }}</dt>
        <dd>{{ value }}</dd>
      </div>
    </dl>
    <p v-if="error" role="alert">{{ error }}</p>
    <p class="legal">
      {{ t('Clash Bee 按 GNU GPL 第 3 版发布，不提供任何担保。', 'Clash Bee is released under GNU GPL version 3, without any warranty.') }}
      {{ t('安装包内的 LICENSE、SOURCE.txt 和 licenses 目录提供许可文本与对应源码说明。', 'LICENSE, SOURCE.txt and the licenses folder in the package provide the license texts and corresponding source notice.') }}
      {{ t('项目源码：', 'Project source: ') }}https://github.com/fortunatex-init/clash-bee
    </p>
    <footer>
      <span role="status" v-if="restarted && status?.probeOnly === !traffic.on">{{
        status.probeOnly
          ? t('测速内核已就绪，转发内核未启动。', 'Test core ready. The forwarding core is stopped.')
          : t('内核已重启', 'Core restarted')
      }}</span>
      <Button :disabled="busy" @click="refresh(true)"
        ><LoaderCircle v-if="busy" class="spinning" /><RotateCw v-else />{{
          traffic.on ? t('重启内核', 'Restart core') : t('重启测速内核', 'Restart test core')
        }}</Button
      >
    </footer>
  </dialog>
</template>
<style scoped>
.version {
  width: 100%;
  text-align: left;
}
.chip {
  position: relative;
}
.state-light {
  position: absolute;
  right: -2px;
  bottom: -2px;
  width: 13px;
  height: 13px;
  border: 2px solid var(--sidebar);
  border-radius: 50%;
  background: #a2abbc;
}
.state-light.running {
  background: var(--green);
}
.state-light.failed {
  background: #ed5263;
}
.summary .failed {
  color: #ed5263;
}
.version:hover .chip,
.core-symbol {
  color: var(--brand);
  background: var(--tint);
}
.legal {
  margin: 16px 0 0;
  font-size: 12px;
  line-height: 1.55;
  color: var(--quiet);
  overflow-wrap: anywhere;
}
.core-dialog {
  margin: auto;
  padding: 24px;
  width: 460px;
  max-width: 92vw;
  color: var(--ink);
  background: var(--card);
  border-radius: var(--r);
  border: 1px solid var(--line);
  box-shadow: 0 12px 48px #13235625;
}
.core-dialog::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
header,
.summary,
footer,
.core-state {
  display: flex;
  align-items: center;
  gap: 10px;
}
header .iconbtn {
  margin-left: auto;
}
.core-symbol {
  width: 42px;
  height: 42px;
  display: grid;
  place-items: center;
  border-radius: 12px;
}
header p,
.summary span,
[role='status'],
[role='alert'] {
  font-size: 13px;
  color: var(--quiet);
}
.summary {
  justify-content: space-between;
  margin: 20px 0;
  padding: 16px;
  background: var(--subtle);
  border-radius: 12px;
}
.summary b {
  margin-right: 8px;
}
.core-state i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
}

.summary .running,
[role='status'] {
  color: var(--positive);
}
dl > div {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
  gap: 12px;
  padding: 8px 0;
  font-size: 13px;
}
dt {
  color: var(--quiet);
  flex: none;
}
dd {
  text-align: right;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
footer {
  justify-content: flex-end;
  margin-top: 24px;
}
footer span {
  margin-right: auto;
}
[role='alert'] {
  color: #e15161;
  margin-top: 12px;
}
</style>
