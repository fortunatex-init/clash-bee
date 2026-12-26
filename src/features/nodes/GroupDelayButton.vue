<script setup lang="ts">
import { computed } from 'vue'
import { LoaderCircle, Square, Zap } from '@lucide/vue'
import { count, t } from '@/lib/i18n'
import { useDelay } from './useDelay'

/** 首页和节点页共用分批测速。组名用于请求，显示名只用于无障碍提示。 */
const props = defineProps<{
  group: string
  label: string
  /** 节点页筛选收藏时传入限定范围，首页默认测试整组。 */
  batch?: string[]
  testLabel?: string
  /** 首页在按钮内显示文字和进度，节点页沿用工具栏的进度位置。 */
  withLabel?: boolean
}>()
const controls = useDelay()
const targets = computed(() => props.batch ?? controls.targets.get(props.group) ?? [])
const progress = computed(() => controls.progress?.group === props.group ? controls.progress : undefined)
const action = computed(() => props.testLabel ?? t('全部测速'))
const disabled = computed(() => progress.value?.canStop
  ? progress.value.stopping
  : !!controls.progress || controls.pending.size > 0 || !targets.value.length)

/** 仅当前组可以停止自己的待发批次，最后一批提交后等待结果。 */
function toggle() {
  if (progress.value?.canStop) controls.stop()
  else void controls.measure(targets.value, props.group, true)
}
</script>

<template>
  <button
    type="button"
    :disabled="disabled"
    :title="progress?.canStop ? t('当前批次完成后停止', 'Stop after the current batch')
      : progress ? t('正在测速') : action + ' · ' + count(targets.length, '节点')"
    :aria-label="(progress?.canStop ? t('停止后续批次', 'Stop remaining batches') : action) + ' · ' + label"
    @click="toggle"
  >
    <Zap v-if="!progress" :size="17" fill="currentColor" fill-opacity="0.23" />
    <Square v-else-if="progress.canStop && !progress.stopping" :size="13" fill="currentColor" />
    <LoaderCircle v-else class="spinning" :size="17" />
    <template v-if="withLabel">{{ progress ? progress.done + ' / ' + progress.total : action }}</template>
  </button>
</template>
