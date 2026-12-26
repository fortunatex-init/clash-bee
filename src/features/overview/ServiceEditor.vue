<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { ArrowDown, ArrowUp, Info, Plus, RotateCcw, Trash2 } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { t } from '@/lib/i18n'
import { animateSwap } from '@/lib/rowMotion'
import type { ServiceSite } from '@/types/globalConfig'

const props = defineProps<{
  sites: readonly ServiceSite[]
  defaults: readonly ServiceSite[]
  saving: boolean
  error: string
}>()
const emit = defineEmits<{ save: [sites: ServiceSite[]]; cancel: [] }>()
// 编辑、排序和恢复默认都只改副本，取消时父组件仍保留原列表与检测结果。
const draft = ref(props.sites.map(site => ({ ...site })))
const list = ref<HTMLElement>()
const submitted = ref(false)

/** URL 构造器会自动修复缺斜线等错误，先排除含空白、反斜线、凭据或片段的输入。 */
function validUrl(text: string) {
  if (!/^https?:\/\/[^/?#]+/i.test(text) || /[\s\\#]/.test(text)) return false
  try {
    const url = new URL(text)
    return !!url.hostname && url.port !== '0' && !url.username && !url.password && !/^https?:\/\/[^/?]*@/i.test(text)
  } catch {
    return false
  }
}

/** 仅保存时阻止无效输入，随后在用户修改时实时更新定位。 */
const invalid = computed(() => {
  if (!submitted.value) return
  for (const [index, site] of draft.value.entries()) {
    if (!site.name.trim()) return { index, field: 'name', hint: t('请填写网站名称', 'Enter a site name') }
    if (!validUrl(site.url.trim())) return {
      index, field: 'url',
      hint: t('请填写完整的 HTTP 或 HTTPS 网址，不能包含账号、密码或片段。',
        'Use a full HTTP or HTTPS URL without credentials or a fragment.'),
    }
  }
})

/** 同名站点由不同 ID 区分，提示用户辨认，不阻止保存。 */
const duplicate = computed(() => {
  const seen = new Map<string, number>()
  for (const [index, site] of draft.value.entries()) {
    const key = site.name.trim().toLowerCase()
    if (!key) continue
    const first = seen.get(key)
    if (first !== undefined) return t(
      '第 ' + first + '、' + (index + 1) + ' 行同名，建议使用不同名称以便区分。',
      'Rows ' + first + ' and ' + (index + 1) + ' have the same name. Distinct names are easier to identify.',
    )
    seen.set(key, index + 1)
  }
})

/** 按渲染后的行序号定位，不依赖 Vue 对循环内模板引用的收集顺序。 */
async function focusField(index: number, field = 'name') {
  await nextTick()
  const input = list.value?.querySelectorAll('tbody tr')[index]?.querySelector<HTMLInputElement>('input[name="' + field + '"]')
  input?.scrollIntoView({ block: 'nearest' })
  input?.focus({ preventScroll: true })
}

/** 新站点独立分配标识，已有站点即使改名也保留原 ID。 */
function add() {
  draft.value.push({ id: crypto.randomUUID(), name: '', url: '' })
  void focusField(draft.value.length - 1)
}

/** 交换相邻行，先按最终位置滚动，再播放换位。Vue 移动行节点时可能丢失按钮焦点。 */
async function move(index: number, step: number) {
  const target = index + step
  if (target < 0 || target >= draft.value.length) return
  const focused = document.activeElement
  const [site] = draft.value.splice(index, 1)
  draft.value.splice(target, 0, site)
  await nextTick()
  const rows = list.value?.querySelectorAll<HTMLTableRowElement>('tbody tr')
  const moved = rows?.[target]
  if (!moved) return
  moved.scrollIntoView({ block: 'nearest' })
  if (focused instanceof HTMLElement && moved.contains(focused)) {
    const next = focused.matches(':disabled') ? moved.querySelector<HTMLButtonElement>('.buttons button:enabled') : focused
    next?.focus({ preventScroll: true })
  }
  animateSwap(moved, rows?.[index])
}

/** 默认列表同样是草稿，只有保存后才替换当前配置。 */
function restore() {
  draft.value = props.defaults.map(site => ({ ...site }))
  submitted.value = false
  list.value?.scrollTo({ top: 0 })
}

/** 提交整理后的有序快照，空列表表示用户移除了全部检测项。 */
function save() {
  if (props.saving) return
  submitted.value = true
  if (invalid.value) {
    void focusField(invalid.value.index, invalid.value.field)
    return
  }
  emit('save', draft.value.map(({ id, name, url }) => ({ id, name: name.trim(), url: url.trim() })))
}
</script>

<template>
  <form class="editor" novalidate autocomplete="off" @submit.prevent="save">
    <div class="toolbar">
      <h3>{{ t('编辑网站', 'Edit sites') }} <span>{{ draft.length }}</span></h3>
      <Button type="button" size="sm" variant="outline" :disabled="saving" @click="add">
        <Plus />{{ t('添加网站', 'Add site') }}
      </Button>
    </div>
    <div ref="list" class="list">
      <table :aria-label="t('检测网站', 'Sites to test')">
        <thead>
          <tr>
            <th class="index" scope="col">#</th>
            <th class="name" scope="col">{{ t('网站名称', 'Site name') }}</th>
            <th scope="col">{{ t('检测网址', 'Test URL') }}</th>
            <th class="site-actions" scope="col">{{ t('操作', 'Actions') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(site, i) in draft" :key="site.id">
            <td class="index">{{ i + 1 }}</td>
            <td>
              <input
                v-model="site.name" name="name" required :disabled="saving"
                :aria-label="t('网站名称', 'Site name') + ' ' + (i + 1)"
                :placeholder="t('网站名称', 'Site name')"
                :aria-invalid="invalid?.index === i && invalid.field === 'name'"
              />
            </td>
            <td>
              <input
                v-model="site.url" name="url" type="url" spellcheck="false" required :disabled="saving"
                :aria-label="t('检测网址', 'Test URL') + ' ' + (i + 1)"
                placeholder="https://example.com/"
                :aria-invalid="invalid?.index === i && invalid.field === 'url'"
              />
            </td>
            <td>
              <div class="buttons">
                <button type="button" :disabled="saving || !i" :title="t('上移', 'Move up')"
                  :aria-label="t('上移', 'Move up') + ' ' + (i + 1)" @click="move(i, -1)">
                  <ArrowUp :size="16" />
                </button>
                <button type="button" :disabled="saving || i === draft.length - 1" :title="t('下移', 'Move down')"
                  :aria-label="t('下移', 'Move down') + ' ' + (i + 1)" @click="move(i, 1)">
                  <ArrowDown :size="16" />
                </button>
                <button type="button" class="remove" :disabled="saving" :title="t('移除', 'Remove')"
                  :aria-label="t('移除', 'Remove') + ' ' + (i + 1)" @click="draft.splice(i, 1)">
                  <Trash2 :size="15" />
                </button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <p v-if="!draft.length" class="empty">{{ t('暂无网站，可添加网站或恢复默认。', 'No sites. Add a site or restore defaults.') }}</p>
    </div>
    <p class="note"><Info :size="15" />{{ t('请勿填写含令牌或其他敏感信息的网址。保存后更改才会生效。',
      'Avoid URLs with tokens or private data. Changes take effect when saved.') }}</p>
    <p v-if="invalid" class="warning" role="alert">
      {{ t('第 ' + (invalid.index + 1) + ' 行', 'Row ' + (invalid.index + 1)) }} · {{ invalid.hint }}
    </p>
    <p v-else-if="error" class="warning" role="alert">{{ error }}</p>
    <p v-else-if="duplicate" class="warning" role="status">{{ duplicate }}</p>
    <footer>
      <button type="button" class="restore" :disabled="saving" @click="restore">
        <RotateCcw :size="15" />{{ t('恢复默认', 'Restore defaults') }}
      </button>
      <Button type="button" variant="outline" :disabled="saving" @click="emit('cancel')">{{ t('取消', 'Cancel') }}</Button>
      <Button type="submit" class="save" :disabled="saving">{{ saving ? t('保存中…', 'Saving…') : t('保存', 'Save') }}</Button>
    </footer>
  </form>
</template>

<style scoped>
.toolbar, .buttons, .note, footer, .restore { display: flex; align-items: center; gap: 8px; }
.toolbar { justify-content: space-between; margin: 16px 0 10px; }
h3 { font-weight: 600; font-size: 15px; }
h3 span { color: var(--quiet); font-size: 12px; font-weight: 450; margin-left: 5px; }
.list {
  overflow: auto;
  max-height: clamp(135px, 92vh - 285px, 446px);
  scroll-padding: 40px 0 4px;
  border: 1px solid var(--line);
  border-radius: 12px;
}
table { width: 100%; table-layout: fixed; border-spacing: 0; border-collapse: separate; }
th {
  position: sticky;
  z-index: 1;
  top: 0;
  background: var(--subtle);
  color: var(--body);
  font-weight: 500;
  text-align: left;
  padding: 8px 10px;
}
.index { width: 40px; text-align: center; color: var(--quiet); font-variant-numeric: tabular-nums; }
.name { width: 26%; }
.site-actions { width: 104px; text-align: center; }
td { padding: 6px 5px; }
tbody tr + tr td { border-top: 1px solid var(--line); }
input {
  width: 100%;
  padding: 5px 8px;
  border: 1px solid var(--line);
  border-radius: 7px;
  color: var(--ink);
  background: var(--card);
}
input:focus { outline-offset: 0; }
input[aria-invalid=true] { border-color: var(--warning); outline-color: var(--warning); }
.buttons { gap: 2px; justify-content: center; }
.buttons button { display: grid; place-items: center; width: 29px; height: 30px; border-radius: 7px; color: var(--quiet); }
.buttons button:enabled:hover { background: var(--tint); color: var(--brand); }
button:disabled { opacity: .4; cursor: default; }
.empty { padding: 42px 12px; text-align: center; color: var(--quiet); }
.note, .warning { color: var(--quiet); font-size: 12px; margin-top: 10px; }
.warning, .buttons .remove:enabled:hover { color: var(--warning); }
footer { margin-top: 15px; }
.restore { margin-right: auto; color: var(--body); }
.restore:enabled:hover { color: var(--brand); }
.editor footer .save { background: var(--ocean-blue); color: white; }
.editor footer .save:enabled:hover { background: #184dd8; color: white; }
</style>
