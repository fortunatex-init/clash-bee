<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue'
import { ChevronDown, Search, X } from '@lucide/vue'
import AppIcon from '@/components/AppIcon.vue'
import { appInfo } from '@/lib/appLogo'
import { t } from '@/lib/i18n'
import { client } from '@/services/client'
import { coreApi } from '@/features/core/tools/api'
import type { Snapshot } from '@/features/connections/snapshot'
import { useTraffic } from '@/features/traffic/store'

/** 仅实时快照可能携带完整路径，历史记录和排行使用采集时的应用身份。 */
interface Candidate {
  appId?: string
  product?: string
  process: string
  path?: string
}
interface Option {
  app: ReturnType<typeof appInfo>
  value: string
  file: string
}

const process = defineModel<string>({ required: true })
const traffic = useTraffic()
const live = ref<Candidate[]>([])
const saved = ref<Candidate[]>([])
const selected = ref<Option>()
const input = ref<HTMLInputElement>()
const expanded = ref(false)
const active = ref(-1)
const loading = ref(true)

/** 两个来源独立加载。内核关闭、无历史或查询失败都不影响手动输入。 */
onMounted(async () => {
  const instance = traffic.runtime?.instance
  const history = client<Candidate[]>({ action: 'simulationApps' }).then(rows => { saved.value = rows })
  const current = instance && coreApi<Snapshot>('connections', { instance }).then(snapshot => {
    live.value = (snapshot.connections ?? []).map(({ appId, product, metadata }) => ({
      appId, product, process: metadata.process || '', path: metadata.processPath,
    }))
  })
  await Promise.allSettled([history, current])
  loading.value = false
})

/** 优先保留实时路径。同一宿主下相同文件名的多条路径分别可选。 */
const groups = computed(() => {
  const apps = new Map<string, Map<string, Option>>()
  for (const row of [...live.value, ...saved.value]) {
    const value = (row.path || row.process).trim()
    const file = value.split(/[\\/]/).pop()
    if (!file) continue
    const app = appInfo(file, row.product, row.appId)
    const group = apps.get(app.id) ?? new Map<string, Option>()
    if (!group.has(value)) group.set(value, { app, value, file })
    apps.set(app.id, group)
  }
  return Array.from(apps.values(), group => {
    for (const item of group.values()) {
      if (item.value !== item.file) group.delete(item.file)
    }
    return Array.from(group.values())
  })
})

/** 按应用、文件名及路径查找，保留分组顺序和键盘位置。 */
const options = computed(() => {
  const term = selected.value ? '' : process.value.trim().toLowerCase()
  return groups.value.flatMap(group => group.filter(({ app, value }) =>
    [app.name, app.brand, value].some(s => s?.toLowerCase().includes(term)),
  ))
})

/** 清空选择后恢复普通输入，手输值不推断为列表中的第一个进程。 */
function type(value: string) {
  selected.value = undefined
  process.value = value
  active.value = -1
  expanded.value = true
}

/** 只把选中的真实文件名或路径传入模拟器，不使用应用展示名匹配。 */
function choose(item: Option) {
  process.value = item.value
  selected.value = item
  expanded.value = false
  active.value = -1
  input.value?.focus()
}

/** 支持方向键浏览、回车选中和单独收起列表。 */
async function navigate(event: KeyboardEvent) {
  if (event.isComposing) return
  if (event.key === 'Escape' && expanded.value) {
    event.preventDefault()
    expanded.value = false
  } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    expanded.value = true
    active.value = Math.max(0, Math.min(options.value.length - 1, active.value + (event.key === 'ArrowDown' ? 1 : -1)))
    await nextTick()
    document.getElementById('sim-option-' + active.value)?.scrollIntoView({ block: 'nearest' })
  } else if (event.key === 'Enter' && expanded.value) {
    const item = options.value[active.value]
    expanded.value = false
    if (item) {
      event.preventDefault()
      choose(item)
    }
  }
}
</script>

<template>
  <div class="picker" @focusout="expanded = false">
    <div class="field" @click="input?.focus(); expanded = true; active = -1">
      <template v-if="selected">
        <span class="avatar"><AppIcon :app-id="selected.app.id" :name="selected.app.name" /></span>
        <strong>{{ selected.app.name }}</strong>
      </template>
      <Search v-else :size="16" />
      <input id="sim-process" ref="input" autocomplete="off" spellcheck="false"
        role="combobox" aria-controls="sim-options" :aria-expanded="expanded"
        :aria-activedescendant="expanded && active >= 0 ? 'sim-option-' + active : undefined"
        :value="selected?.file ?? process" :title="process"
        :placeholder="t('搜索应用，或输入进程名 / 完整路径', 'Search apps or enter a process name or path')"
        @input="type(($event.target as HTMLInputElement).value)" @keydown="navigate"
        @focus="selected && input?.select()" @click="selected && input?.select()" />
      <button v-if="process" type="button" :aria-label="t('清空进程', 'Clear process')" @mousedown.prevent @click.stop="type(''); expanded = false; input?.focus()">
        <X :size="15" />
      </button>
      <button type="button" :aria-label="t('选择进程', 'Select a process')" @mousedown.prevent @click.stop="input?.focus(); expanded = !expanded; active = -1">
        <ChevronDown :size="16" />
      </button>
    </div>
    <div v-if="expanded" id="sim-options" class="menu" role="listbox" @mousedown.prevent>
      <template v-for="(item, i) in options" :key="JSON.stringify([item.app.id, item.value])">
        <div v-if="options[i - 1]?.app.id !== item.app.id" class="group" @click="input?.focus()">
          <span class="avatar"><AppIcon :app-id="item.app.id" :name="item.app.name" /></span>
          <strong>{{ item.app.name }}</strong>
        </div>
        <div role="option" :id="'sim-option-' + i" :class="{ active: i === active }"
          :aria-selected="selected?.app.id === item.app.id && selected.value === item.value"
          :aria-label="item.app.name + ' ' + item.value" @click="choose(item)">
          {{ item.file }}
          <small v-if="item.value !== item.file" :title="item.value">{{ item.value }}</small>
        </div>
      </template>
      <p v-if="!options.length">{{ loading ? t('正在读取应用…', 'Loading apps…')
        : t('没有匹配项，可直接输入进程名或路径测试', 'No results. You can enter a process or path directly.') }}</p>
    </div>
  </div>
</template>

<style scoped>
.picker { position: relative; }
.field, .group, [role=option] { display: flex; align-items: center; gap: 9px; }
.field {
  padding: 0 12px;
  height: 42px;
  background: var(--subtle);
  border: 1px solid var(--line);
  border-radius: 10px;
  color: var(--quiet);
  cursor: text;
}
.field:focus-within { border-color: var(--brand); }
.field input { flex: 1; min-width: 0; outline: none; color: var(--ink); }
.field strong + input { color: var(--quiet); font-size: 12px; }
strong, small { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
strong { max-width: 48%; color: var(--ink); }
button { display: grid; color: var(--quiet); }
button:hover { color: var(--brand); }
.avatar { display: grid; place-items: center; width: 22px; height: 22px; color: var(--brand); background: var(--tint); border-radius: 6px; }
.menu {
  position: absolute;
  inset: calc(100% + 5px) 0 auto;
  z-index: 1;
  background: var(--card);
  border-radius: 12px;
  border: 1px solid var(--line);
  padding: 5px;
  overflow-y: auto;
  max-height: min(144px, 36vh);
  box-shadow: 0 8px 26px #0f24451f;
}
.group, p { padding: 6px 9px; color: var(--quiet); }
[role=option] { padding: 6px 10px 6px 40px; border-radius: 7px; cursor: pointer; overflow-wrap: anywhere; }
[role=option]:hover, .active { background: var(--tint); color: var(--brand); }
small { color: var(--quiet); margin-left: auto; font-size: 11px; direction: rtl; text-align: left; }
</style>
