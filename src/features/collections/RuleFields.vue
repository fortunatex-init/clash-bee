<script setup lang="ts">
import { computed, ref, useId } from 'vue'
import { t } from '@/lib/i18n'
import { parseRule } from './model'

const props = withDefaults(
  defineProps<{
    value: string
    policies: string[]
    subRules?: string[]
    ruleProviders?: string[]
  }>(),
  { subRules: () => [], ruleProviders: () => [] },
)
const emit = defineEmits<{ change: []; 'update:value': [raw: string] }>()
const policyList = useId()
const ruleHint = useId()
const choosingPolicy = ref(false)
const raw = ref(props.value)
const fields = ref(parseRule(raw.value))
const types = [
  'DOMAIN',
  'DOMAIN-SUFFIX',
  'DOMAIN-KEYWORD',
  'DOMAIN-WILDCARD',
  'DOMAIN-REGEX',
  'GEOSITE',
  'IP-CIDR',
  'IP-CIDR6',
  'IP-SUFFIX',
  'IP-ASN',
  'GEOIP',
  'SRC-GEOIP',
  'SRC-IP-ASN',
  'SRC-IP-CIDR',
  'SRC-IP-SUFFIX',
  'DST-PORT',
  'SRC-PORT',
  'IN-PORT',
  'IN-TYPE',
  'IN-USER',
  'IN-NAME',
  'REMATCH-NAME',
  'PROCESS-PATH',
  'PROCESS-PATH-WILDCARD',
  'PROCESS-PATH-REGEX',
  'PROCESS-NAME',
  'PROCESS-NAME-WILDCARD',
  'PROCESS-NAME-REGEX',
  'UID',
  'NETWORK',
  'DSCP',
  'RULE-SET',
  'AND',
  'OR',
  'NOT',
  'SUB-RULE',
  'MATCH',
]
const kind = computed(() => fields.value.type.trim().toUpperCase())
const subRule = computed(() => kind.value === 'SUB-RULE')
const ruleSet = computed(() => kind.value === 'RULE-SET')
/** 仅目标 IP 类规则提供这两个快捷参数，规则集合也可能匹配目标 IP。 */
const ipOptions = computed(() =>
  ['IP-CIDR', 'IP-CIDR6', 'IP-SUFFIX', 'IP-ASN', 'GEOIP', 'RULE-SET'].includes(kind.value),
)
const logical = computed(() => ['AND', 'OR', 'NOT', 'SUB-RULE'].includes(kind.value))

/** 保留完整的手输策略名，大型订阅仅在输入时生成匹配建议。 */
const suggestions = computed(() => {
  if (!choosingPolicy.value) return []
  const keyword = fields.value.policy.trim().toLowerCase()
  const names: string[] = []
  for (const name of props.policies) {
    if (!keyword || name.toLowerCase().includes(keyword)) names.push(name)
    if (names.length === 100) break
  }
  return names
})
const options = computed(() =>
  fields.value.options
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean),
)

/** 保留未触及的原始片段。MATCH 没有匹配内容，策略直接跟在类型后。 */
function update(key: 'type' | 'pattern' | 'policy' | 'options', value: string) {
  const next = { ...fields.value, [key]: value }
  // 输入未闭合的括号期间保留其他字段，不把策略误并入匹配内容。
  next.match = next.type.trim().toUpperCase() === 'MATCH'
  fields.value = next
  const parts = [next.type]
  if (!next.match) parts.push(next.pattern)
  parts.push(next.policy)
  if (next.options) parts.push(next.options)
  raw.value = parts.join(',')
  emit('update:value', raw.value)
  emit('change')
}

/** 仅直接修改完整表达式时才重新解析可视化字段。 */
function setRaw(text: string) {
  raw.value = text
  fields.value = parseRule(text)
  emit('update:value', raw.value)
  emit('change')
}

/** 只操作指定的附加参数，保留其他参数及顺序。 */
function toggle(option: string) {
  const list = fields.value.options ? fields.value.options.split(',') : []
  update(
    'options',
    (options.value.includes(option)
      ? list.filter((value) => value.trim() !== option)
      : [...list, option]
    ).join(','),
  )
}

/** 原始表达式直接交给原生校验，避免重新拼接高级规则。 */
function value() {
  if (!raw.value.trim()) throw new Error(t('请输入规则', 'Enter a rule.'))
  return raw.value
}
defineExpose({ value })
</script>

<template>
  <div class="ce-grid">
    <label
      >{{ t('规则类型', 'Rule type') }}
      <select :value="fields.type" @change="update('type', ($event.target as HTMLSelectElement).value)">
        <option v-if="!types.includes(fields.type)" :value="fields.type">{{ fields.type }}</option>
        <option v-for="type in types" :key="type">{{ type }}</option>
      </select>
    </label>
    <label
      >{{ subRule ? t('目标子规则', 'Target sub-rule') : t('目标策略', 'Policy') }}
      <select
        v-if="subRule && subRules.length"
        :value="fields.policy"
        @change="update('policy', ($event.target as HTMLSelectElement).value)"
      >
        <option v-if="!subRules.includes(fields.policy)" :value="fields.policy" disabled>
          {{ fields.policy || t('选择子规则', 'Choose a sub-rule') }}
        </option>
        <option v-for="name in subRules" :key="name" :value="name">{{ name }}</option>
      </select>
      <input
        v-else
        :value="fields.policy"
        :list="subRule ? undefined : policyList"
        :placeholder="subRule ? t('子规则名称', 'Sub-rule name') : undefined"
        @focus="choosingPolicy = true"
        @blur="choosingPolicy = false"
        @input="update('policy', ($event.target as HTMLInputElement).value)"
      />
      <datalist v-if="!subRule" :id="policyList">
        <option v-for="name in suggestions" :key="name" :value="name" />
      </datalist>
    </label>
    <label v-if="ruleSet" class="ce-wide">
      {{ t('规则集合', 'Rule provider') }}
      <select
        v-if="ruleProviders.length"
        :aria-label="t('规则集合', 'Rule provider')"
        :aria-describedby="ruleHint"
        :value="fields.pattern"
        @change="update('pattern', ($event.target as HTMLSelectElement).value)"
      >
        <option v-if="!ruleProviders.includes(fields.pattern)" :value="fields.pattern" disabled>
          {{ fields.pattern || t('选择规则集合', 'Choose a rule provider') }}
        </option>
        <option v-for="provider in ruleProviders" :key="provider" :value="provider">
          {{ provider }}
        </option>
      </select>
      <input
        v-else
        :aria-label="t('规则集合', 'Rule provider')"
        :aria-describedby="ruleHint"
        :value="fields.pattern"
        :placeholder="t('规则集合名称', 'Rule provider name')"
        @input="update('pattern', ($event.target as HTMLInputElement).value)"
      />
      <span :id="ruleHint" class="ce-muted">{{
        t(
          '匹配该集合中的任一规则时，使用目标策略。',
          'The selected policy applies when a rule in this provider matches.',
        )
      }}</span>
    </label>
    <label v-else-if="!fields.match" class="ce-wide"
      >{{ logical ? t('匹配表达式', 'Condition') : t('匹配内容', 'Match') }}
      <textarea
        :value="fields.pattern"
        :rows="logical ? 3 : 2"
        :aria-label="logical ? t('匹配表达式', 'Condition') : t('匹配内容', 'Match')"
        :aria-describedby="subRule ? ruleHint : undefined"
        spellcheck="false"
        :placeholder="subRule ? '(NETWORK,tcp)' : logical ? '((NETWORK,UDP),(DST-PORT,443))' : ''"
        @input="update('pattern', ($event.target as HTMLTextAreaElement).value)"
      />
      <span v-if="subRule" :id="ruleHint" class="ce-muted">{{
        t(
          '用括号包住条件，例如 (NETWORK,tcp)。匹配后进入目标子规则。',
          'Wrap the condition in parentheses, e.g. (NETWORK,tcp). Matches go to the target sub-rule.',
        )
      }}</span>
    </label>
    <label v-if="ipOptions || fields.options || !types.includes(kind)" class="ce-wide"
      >{{ t('附加参数', 'Options') }}
      <input
        :value="fields.options"
        :placeholder="t('可选，多个参数以逗号分隔', 'Optional, comma-separated')"
        @input="update('options', ($event.target as HTMLInputElement).value)"
      />
    </label>
    <div v-if="ipOptions" class="ce-row ce-wide">
      <label class="ce-check" v-for="option in ['no-resolve', 'src']" :key="option">
        <input type="checkbox" :checked="options.includes(option)" @change="toggle(option)" />{{
          option
        }}
      </label>
    </div>
    <label class="ce-wide"
      >{{ t('完整规则', 'Full rule') }}
      <textarea
        class="ce-code"
        rows="4"
        spellcheck="false"
        :value="raw"
        @input="setRaw(($event.target as HTMLTextAreaElement).value)"
      />
    </label>
    <p class="ce-muted ce-wide">
      {{
        t(
          '可直接编辑完整表达式。规则按顺序匹配，首条命中后生效。',
          'Edit the expression directly. The first matching rule wins.',
        )
      }}
    </p>
  </div>
</template>
