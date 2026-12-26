import assert from 'node:assert/strict'
import test from 'node:test'
import { bindRunningRules } from '../src/features/rules/runtime.ts'

// 相同匹配条件可以出现多次，已删除行仍在编辑器中但不占用运行位置。
const rows = [
  { item: { id: 'a' }, order: 1 },
  { item: { id: 'deleted' }, order: 0 },
  { item: { id: 'b' }, order: 2 },
]
const first = { index: 0, type: 'Domain', payload: 'example.test', proxy: 'DIRECT', extra: { disabled: false, hitCount: 0 } }
const second = { ...first, index: 1, extra: { disabled: true, hitCount: 7 } }

test('按内核索引和稳定 ID 区分重复规则，不使用返回数组的顺序或已删除行', () => {
  const mapped = bindRunningRules(rows, 'current', { ruleOrder: 'current', rules: [second, first] })
  assert.equal(mapped.get('a'), first)
  assert.equal(mapped.get('b'), second)
  assert.equal(mapped.has('deleted'), false)
  assert.equal(mapped.get('a').extra.hitCount, 0)
})

test('配置与内核不同步、条目缺失或内核索引异常时不猜测操作目标', () => {
  for (const ruleOrder of [undefined, '', 'old']) {
    assert.equal(bindRunningRules(rows, 'current', { ruleOrder, rules: [first, second] }), undefined)
  }
  for (const rules of [[first], [first, first], ...[undefined, -1, 0.5, 2, '1'].map(index => [first, { ...second, index }])]) {
    assert.equal(bindRunningRules(rows, 'current', { ruleOrder: 'current', rules }), undefined)
  }
})
