<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { ArrowDown, ArrowUp, Plus, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { animateSwap } from '@/lib/rowMotion'

const props = defineProps<{
  members: string[]
  policies: string[]
  excluded: string[]
  provider?: boolean
}>()
const emit = defineEmits<{ update: [names: string[]] }>()
const prompt = computed(() =>
  props.provider
    ? t('选择或输入代理集合', 'Select or enter a provider')
    : t('选择或输入成员名称', 'Select or enter a member'),
)
const listId = props.provider ? 'ce-provider-options' : 'ce-member-options'
const query = ref('')
const selected = ref('')
const picked = ref<HTMLElement>()
const matches = computed(() => {
  const keyword = selected.value.trim().toLowerCase()
  return props.members
    .map((name, index) => ({ name, index }))
    .filter(({ name }) => name.toLowerCase().includes(keyword))
})
const suggestions = computed(() => {
  const hidden = new Set([...props.members, ...props.excluded])
  return props.policies.filter((name) => !hidden.has(name))
})

/** 优先使用完整名称，保留订阅中原本存在的空格。 */
function add() {
  const name = suggestions.value.includes(query.value) ? query.value : query.value.trim()
  if (!name || props.members.includes(name) || props.excluded.includes(name)) return
  emit('update', [...props.members, name])
  query.value = ''
  selected.value = ''
}

/** 使用完整成员表中的位置，避免筛选后移除同名的另一个成员。 */
async function change(index: number, direction: -1 | 0 | 1) {
  const next = [...props.members]
  const [name] = next.splice(index, 1)
  if (direction) next.splice(index + direction, 0, name)
  emit('update', next)
  if (!direction) return
  await nextTick()
  // 按完整列表的序号关联筛选后的行，同名成员也能定位到正确的落点。
  const rows = picked.value?.querySelectorAll<HTMLElement>('.ce-row')
  const at = (position: number) => rows?.[matches.value.findIndex(item => item.index === position)]
  const moved = at(index + direction)
  if (moved) animateSwap(moved, at(index), '.ce-cut')
}
</script>

<template>
  <div class="ce-members ce-wide">
    <div v-if="!provider || members.length > 5 || selected" class="ce-row">
      <strong v-if="!provider">{{ t('策略组成员', 'Group members') }} · {{ members.length }}</strong>
      <input
        v-if="members.length > 5 || selected"
        type="search"
        v-model="selected"
        :aria-label="t('查找已选成员', 'Find selected members')"
        :placeholder="t('查找已选成员', 'Find selected members')"
      />
    </div>
    <div v-if="members.length" ref="picked" class="ce-picked">
      <div v-for="{ name, index } in matches" :key="index" class="ce-row">
        <small>{{ index + 1 }}</small>
        <span class="ce-grow ce-cut" :title="name">{{ name }}</span>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('上移', 'Move up') + ' ' + name"
          :disabled="!index"
          @click="change(index, -1)"
        >
          <ArrowUp :size="14" />
        </button>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('下移', 'Move down') + ' ' + name"
          :disabled="index === members.length - 1"
          @click="change(index, 1)"
        >
          <ArrowDown :size="14" />
        </button>
        <button
          type="button"
          class="ce-icon"
          :aria-label="t('移除', 'Remove') + ' ' + name"
          @click="change(index, 0)"
        >
          <X :size="14" />
        </button>
      </div>
      <p v-if="!matches.length" class="ce-muted">{{ t('没有匹配项', 'No results') }}</p>
    </div>
    <div class="ce-row">
      <input
        :id="provider ? 'ce-use' : undefined"
        v-model="query"
        :list="listId"
        class="ce-grow"
        :placeholder="prompt"
        :aria-label="prompt"
        @keydown.enter.prevent="add"
      />
      <datalist :id="listId">
        <option v-for="name in suggestions" :key="name" :value="name" />
      </datalist>
      <button
        type="button"
        class="ce-btn"
        :disabled="!query.trim() || members.includes(query) || excluded.includes(query)"
        @click="add"
      >
        <Plus :size="15" />{{ t('添加', 'Add') }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.ce-members {
  display: grid;
  gap: 8px;
}
.ce-members input[type='search'] {
  width: 43%;
  margin-left: auto;
  min-height: 28px;
}
.ce-picked {
  overflow-y: auto;
  max-height: 170px;
  border: 1px solid var(--line);
  border-radius: 10px;
  scrollbar-width: thin;
}
.ce-picked > * {
  padding: 3px 8px;
  gap: 4px;
}
.ce-picked > * + * {
  border-top: 1px solid var(--divider);
}
.ce-picked small {
  width: 27px;
  color: var(--quiet);
  font-variant-numeric: tabular-nums;
}
</style>
