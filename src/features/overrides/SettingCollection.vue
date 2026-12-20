<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue'
import { ArrowDown, ArrowUp, Plus, Trash2, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import type { Setting } from './settingsSchema'
import { draftEntry, exportEntry, type DraftEntry } from './draftEntry'
import ObjectFields from './ObjectFields.vue'

const props = defineProps<{
  field: Setting
  routeProviders?: string[]
  value: unknown
  busy: boolean
  error: string
  save: (v: unknown) => Promise<boolean>
}>()
const emit = defineEmits<{ close: [] }>()
const modal = ref<HTMLDialogElement>()
const list = ref<HTMLFieldSetElement>()
const issue = ref('')
// 用户打开编辑器后同步更新的错误只显示在本次操作中，其他字段的旧错误不进入弹窗。
const submitted = ref(false)
const map = props.field.kind === 'map'
const complex = props.field.kind === 'listeners' || props.field.kind === 'tunnels'
const auth = props.field.path === 'authentication'
const ports = props.field.path.endsWith('.ports')
const rows = ref(draftEntry(props.value ?? (map ? {} : [])))
const hosts = props.field.path === 'hosts'
// 同一规则集只需引用一次，保留原来失效的选择，方便用户主动更换或移除。
const selectedSets = computed(() => new Set(rows.value.children.map((row) => row.value)))
const noMoreSets = computed(
  () =>
    props.routeProviders !== undefined &&
    (rows.value.children.some((row) => !row.value) ||
      props.routeProviders.every((name) => selectedSets.value.has(name))),
)
const singleLabel = computed(() => (map ? t('映射值', 'Mapping value') : t('列表项', 'List item')))

/** 新增条目仅写入局部草稿。紧凑隧道保持单行格式，已有对象的额外字段也可在下方逐项编辑。 */
async function add(compact = false) {
  if (map) {
    rows.value.children.push(draftEntry(''))
  } else if (props.field.kind === 'listeners') {
    rows.value.children.push(draftEntry({ name: '', type: 'mixed', listen: '127.0.0.1', port: 0 }))
  } else if (props.field.kind === 'tunnels' && !compact) {
    rows.value.children.push(draftEntry({ network: ['tcp'], address: '', target: '' }))
  } else {
    rows.value.children.push(draftEntry(''))
  }
  await nextTick()
  list.value?.querySelector<HTMLElement>('.draft-row:last-child :is(input, select)')?.focus()
}

/** 数字端口与端口范围采用同一输入框；只有主动编辑的项才重新判断类型。 */
function input(item: DraftEntry, event: Event) {
  const value = (event.target as HTMLInputElement).value
  item.value = value
  if (ports) item.kind = /^\d+$/.test(value) ? 'number' : 'text'
}

/** 单地址增加第二个值时转为数组。数组删除到一个元素时仍保留原始类型。 */
function addAddress(row: DraftEntry) {
  if (row.kind !== 'list') {
    row.children = [draftEntry(row.value)]
    row.kind = 'list'
  }
  row.children.push(draftEntry(''))
}

/** 调整顺序时复用原对象，避免重新编号导致字段类型丢失。 */
function move(index: number, offset: number) {
  const items = rows.value.children
  const [item] = items.splice(index, 1)
  items.splice(index + offset, 0, item)
}

/** 编辑中若订阅发生变化，原生版本校验失败时保留草稿和可见错误。 */
async function submit() {
  if (props.busy) return
  issue.value = ''
  submitted.value = true
  try {
    const value = exportEntry(rows.value, props.field.path)
    if (await props.save(value)) modal.value?.close()
  } catch (e) {
    issue.value = e instanceof Error ? e.message : t('无法保存本地选择')
  }
}
onMounted(() => modal.value?.showModal())
</script>

<template>
  <dialog
    ref="modal"
    class="structured"
    aria-labelledby="setting-dialog-title"
    @cancel="busy && $event.preventDefault()"
    @close="emit('close')"
  >
    <form @submit.prevent="submit" autocomplete="off">
      <header>
        <div>
          <h2 id="setting-dialog-title">{{ field.label }}</h2>
          <code>{{ field.path }}</code>
        </div>
        <button
          type="button"
          class="iconbtn"
          :disabled="busy"
          :aria-label="t('关闭', 'Close')"
          @click="modal?.close()"
        >
          <X :size="18" />
        </button>
      </header>
      <p v-if="routeProviders" class="hint">
        {{
          routeProviders.length
            ? t('选择当前订阅中的 IP 网段规则集合。', 'Choose IP CIDR rule providers from this profile.')
            : t(
                '暂无可用集合。请先在「分流规则 → 编辑 → 规则集合」中添加 ipcidr 集合。',
                'Add an ipcidr provider in Rules → Edit → Providers first.',
              )
        }}
      </p>
      <p class="hint" v-else-if="field.warning || field.hint">{{ field.warning || field.hint }}</p>
      <p class="hint" v-else-if="map">
        {{
          hosts
            ? t(
                '域名可以映射到另一个域名或一个以上的 IP 地址。',
                'Map a domain to another domain or one or more IP addresses.',
              )
            : t(
                '每条策略可以指定一个或多个 DNS 服务器。',
                'Each policy can specify one or more nameservers.',
              )
        }}
      </p>
      <fieldset ref="list" :disabled="busy">
        <p v-if="!rows.children.length" class="blank">{{ t('暂无条目', 'No entries') }}</p>
        <div
          v-for="(row, index) in rows.children"
          :key="row.id"
          :class="['draft-row', { expanded: complex || map }]"
        >
          <div class="draft-main">
            <span class="sequence">{{ index + 1 }}</span>
            <select
              v-if="routeProviders"
              v-model="row.value"
              class="grow"
              :aria-label="t('规则集合', 'Rule provider') + ' ' + (index + 1)"
              required
            >
              <option value="" disabled>{{ t('选择规则集合', 'Choose a rule provider') }}</option>
              <option
                v-if="row.value && !routeProviders.includes(row.value)"
                :value="row.value"
                disabled
              >
                {{ row.value }} · {{ t('不可用', 'Unavailable') }}
              </option>
              <option
                v-for="name in routeProviders"
                :key="name"
                :value="name"
                :disabled="name !== row.value && selectedSets.has(name)"
              >
                {{ name }}
              </option>
            </select>
            <input
              v-else-if="map"
              class="grow"
              v-model="row.key"
              :aria-label="t('域名或匹配规则', 'Domain or pattern')"
              :placeholder="hosts ? 'example.com' : '+.example.com'"
              required
            />
            <b v-else-if="row.kind === 'object'" class="grow">{{
              field.kind === 'listeners' ? t('入站监听器', 'Listener') : t('流量隧道', 'Tunnel')
            }}</b>
            <input
              v-else
              class="grow"
              :type="auth ? 'password' : 'text'"
              autocomplete="new-password"
              :value="row.value"
              :aria-label="singleLabel + ' ' + (index + 1)"
              :placeholder="
                field.kind === 'tunnels'
                  ? 'tcp,127.0.0.1:8080,example.com:80'
                  : field.example || singleLabel
              "
              @input="input(row, $event)"
            />
            <button
              type="button"
              class="iconbtn"
              v-if="!map && !complex"
              :disabled="index === 0"
              :aria-label="t('上移', 'Move up')"
              @click="move(index, -1)"
            >
              <ArrowUp :size="15" />
            </button>
            <button
              type="button"
              class="iconbtn"
              v-if="!map && !complex"
              :disabled="index === rows.children.length - 1"
              :aria-label="t('下移', 'Move down')"
              @click="move(index, 1)"
            >
              <ArrowDown :size="15" />
            </button>
            <button
              type="button"
              class="iconbtn remove-row"
              :aria-label="t('移除条目', 'Remove entry')"
              @click="rows.children.splice(index, 1)"
            >
              <Trash2 :size="15" />
            </button>
          </div>
          <div v-if="map" class="mapping">
            <div
              class="draft-main"
              v-for="(item, i) in row.kind === 'list' ? row.children : [row]"
              :key="item.id"
            >
              <input
                v-model="item.value"
                class="grow"
                :aria-label="singleLabel + ' ' + (i + 1)"
                :placeholder="
                  hosts ? t('IP 地址或域名', 'IP address or domain') : t('DNS 服务器', 'Nameserver')
                "
                required
              />
              <button
                v-if="row.kind === 'list' && row.children.length > 1"
                type="button"
                class="iconbtn remove-row"
                :aria-label="t('移除映射值', 'Remove value')"
                @click="row.children.splice(i, 1)"
              >
                <X :size="15" />
              </button>
            </div>
            <button type="button" class="minor" @click="addAddress(row)">
              <Plus :size="14" />{{ t('添加地址', 'Add address') }}
            </button>
          </div>
          <ObjectFields
            v-else-if="row.kind === 'object'"
            :node="row"
            :listener="field.kind === 'listeners'"
          />
        </div>
      </fieldset>
      <p v-if="issue || (submitted && error)" role="alert">{{ issue || error }}</p>
      <footer>
        <button type="button" class="minor" :disabled="busy || noMoreSets" @click="add()">
          <Plus :size="15" />{{ t('添加条目', 'Add entry') }}
        </button>
        <button
          v-if="field.kind === 'tunnels'"
          type="button"
          class="minor"
          :disabled="busy"
          @click="add(true)"
        >
          <Plus :size="15" />{{ t('添加单行隧道', 'Add compact tunnel') }}
        </button>
        <span class="grow" />
        <button type="button" class="cancel" :disabled="busy" @click="modal?.close()">
          {{ t('取消', 'Cancel') }}
        </button>
        <button type="submit" class="save" :disabled="busy">
          {{ busy ? t('保存中', 'Saving…') : t('保存', 'Save') }}
        </button>
      </footer>
    </form>
  </dialog>
</template>
<style scoped>
.structured {
  margin: auto;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: var(--r);
  width: min(720px, 92vw);
  max-height: 86vh;
  background: var(--card);
  color: var(--ink);
  box-shadow: 0 16px 70px #11204b32;
  font-size: 13px;
}
.structured::backdrop {
  background: #121a384d;
  backdrop-filter: blur(3px);
}
form {
  display: flex;
  flex-direction: column;
  max-height: 85vh;
}
header,
footer,
.draft-main,
.minor {
  display: flex;
  align-items: center;
  gap: 8px;
}
header,
footer {
  padding: 18px 22px;
  justify-content: space-between;
}
header {
  border-bottom: 1px solid var(--divider);
}
header h2 {
  font-size: 17px;
  font-weight: 650;
}
header code,
.hint,
.blank,
.sequence {
  color: var(--quiet);
  font-size: 12px;
}
.hint {
  padding: 14px 22px 0;
}
.blank {
  text-align: center;
  padding: 32px;
}
fieldset {
  overflow: auto;
  overscroll-behavior: contain;
  min-height: 0;
  padding: 16px 22px;
}
.grow {
  flex: 1;
  min-width: 0;
}
.draft-row + .draft-row {
  margin-top: 10px;
}
.draft-row.expanded {
  padding: 12px;
  border: 1px solid var(--line);
  border-radius: 12px;
}
.draft-row.expanded > .draft-main:has(b) {
  margin-bottom: 8px;
}
.sequence {
  width: 24px;
  text-align: center;
  flex: none;
  font-variant-numeric: tabular-nums;
}
.mapping {
  margin: 8px 0 0 32px;
  display: grid;
  gap: 8px;
}
.structured :deep(input),
.structured :deep(select) {
  background: var(--subtle);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 8px 10px;
  min-height: 35px;
  font-size: 13px;
}
.structured :deep(.iconbtn) {
  flex: none;
  width: 30px;
  height: 30px;
}
.structured :deep(button:disabled) {
  opacity: 0.42;
  cursor: not-allowed;
}
.structured :deep(.iconbtn:enabled:hover) {
  color: var(--brand);
  background: var(--tint);
}
.structured :deep(.remove-row:enabled:hover) {
  color: #e15161;
  background: #e1516114;
}
.minor {
  color: var(--brand);
  font-weight: 550;
  gap: 5px;
  width: max-content;
}
.minor:hover {
  text-decoration: underline;
}
[role='alert'] {
  padding: 4px 22px 14px;
  color: #e15161;
}
footer {
  border-top: 1px solid var(--divider);
  flex-wrap: wrap;
}
.save,
.cancel {
  padding: 8px 16px;
  border-radius: 9px;
  font-weight: 550;
}
.save {
  color: var(--card);
  background: var(--brand);
}
.cancel {
  border: 1px solid var(--line);
  color: var(--body);
}
</style>
