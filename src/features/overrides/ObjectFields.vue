<script setup lang="ts">
import { Plus, X } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { changeType, confidential, draftEntry, type DraftEntry } from './draftEntry'

const props = defineProps<{ node: DraftEntry; listener?: boolean; privateField?: boolean }>()
/** 仅提供常见监听器类型的输入提示，已有订阅的其余类型与扩展参数保持不变。 */
const protocols = [
  'http',
  'socks',
  'mixed',
  'shadowsocks',
  'vmess',
  'vless',
  'trojan',
  'anytls',
  'tuic',
  'hysteria2',
  'tunnel',
]
/** 允许对扩展项显式选取数据类型，避免字符串 0、数值 0 和 false 互相转换。 */
function setKind(item: DraftEntry, event: Event) {
  const next = (event.target as HTMLSelectElement).value as DraftEntry['kind']
  changeType(item, next)
}
</script>
<template>
  <div class="tree">
    <datalist v-if="listener" :id="'protocols-' + node.id">
      <option v-for="name in protocols" :key="name" :value="name" />
    </datalist>
    <div v-for="(item, index) in node.children" :key="item.id">
      <div class="entry-line">
        <input
          v-if="node.kind === 'object'"
          v-model="item.key"
          class="entry-key"
          :aria-label="t('字段名', 'Field name')"
          :placeholder="t('字段名', 'Field name')"
          required
        />
        <select :value="item.kind" :aria-label="t('数据类型', 'Type')" @change="setKind(item, $event)">
          <option value="text">{{ t('文本', 'Text') }}</option>
          <option value="number">{{ t('数字', 'Number') }}</option>
          <option value="boolean">{{ t('开关', 'Switch') }}</option>
          <option value="list">{{ t('列表', 'List') }}</option>
          <option value="object">{{ t('对象', 'Object') }}</option>
          <option value="null">null</option>
        </select>
        <select
          v-if="item.kind === 'boolean'"
          class="entry-value"
          v-model="item.value"
          :aria-label="item.key || t('值', 'Value')"
        >
          <option value="true">{{ t('开启', 'On') }}</option>
          <option value="false">{{ t('关闭', 'Off') }}</option>
        </select>
        <input
          v-else-if="item.kind === 'text' || item.kind === 'number'"
          v-model="item.value"
          class="entry-value"
          :type="
            privateField || confidential(item.key)
              ? 'password'
              : item.kind === 'number'
                ? 'number'
                : 'text'
          "
          :list="listener && item.key === 'type' ? 'protocols-' + node.id : undefined"
          :aria-label="item.key || t('值', 'Value')"
          :placeholder="item.key || t('值', 'Value')"
          autocomplete="new-password"
          step="any"
        />
        <div v-else class="entry-value" />
        <button
          type="button"
          class="iconbtn remove-row"
          :aria-label="t('移除字段', 'Remove field')"
          @click="node.children.splice(index, 1)"
        >
          <X :size="16" />
        </button>
      </div>
      <ObjectFields
        v-if="item.kind === 'object' || item.kind === 'list'"
        :node="item"
        :private-field="privateField || confidential(item.key)"
      />
    </div>
    <button class="add-field" type="button" @click="props.node.children.push(draftEntry(''))">
      <Plus :size="14" />{{
        node.kind === 'list' ? t('添加一项', 'Add item') : t('添加字段', 'Add field')
      }}
    </button>
  </div>
</template>
<style scoped>
.tree {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 8px;
}
.tree .tree {
  margin: 8px 0 0 10px;
  padding-left: 14px;
  border-left: 2px solid var(--line);
}
.entry-line {
  display: flex;
  align-items: center;
  gap: 8px;
}
.entry-key {
  width: 27%;
  min-width: 0;
}
.entry-value {
  flex: 1;
  min-width: 0;
}
.add-field {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  width: max-content;
  color: var(--brand);
  font-weight: 550;
  padding: 4px 0;
}
</style>
