import assert from 'node:assert/strict'
import test from 'node:test'
import { canUpdateProvider, proxyProviderEntries } from '../src/features/core/tools/providers.ts'

test('运行详情按来源排除策略组镜像，保留真实集合的内核键和同名成员', () => {
  const proxies = [{ name: '共享节点' }]
  const providers = {
    GroupA: { vehicleType: 'Compatible', proxies },
    default: { vehicleType: 'compatible', proxies },
    Cloud: { vehicleType: 'HTTP', name: '展示名', proxies },
    Local: { vehicleType: 'File', proxies },
    Static: { vehicleType: 'Inline', proxies },
  }
  const entries = proxyProviderEntries(providers)
  assert.deepEqual(entries.map(item => item.name), ['Cloud', 'Local', 'Static'])
  assert.ok(entries.every(item => item.proxies === proxies))
  assert.equal(providers.Cloud.name, '展示名')
  assert.deepEqual(proxyProviderEntries({ GroupA: providers.GroupA, default: providers.default }), [])
})

test('代理集合和规则集合仅对可重新读取的来源提供手动更新', () => {
  for (const type of ['HTTP', 'http', 'File', 'file']) assert.equal(canUpdateProvider(type), true)
  for (const type of ['Compatible', 'Inline', 'inline', undefined]) assert.equal(canUpdateProvider(type), false)
})
