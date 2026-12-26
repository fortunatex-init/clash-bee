// 用真实 Vue 作用域和可控时钟核对跨组共享，不启动内核或访问网络。
import assert from 'node:assert/strict'
import test from 'node:test'
import { effectScope } from 'vue'
import { useDelayCache } from '../src/features/nodes/useDelayCache.ts'
import { exitLatency, mergeNodes, resolveGroupExit } from '../src/features/nodes/catalog.ts'

const groups = { A: ['node'], B: ['node'], C: ['node'] }
const scopes = { A: { node: 'shared' }, B: { node: 'shared' }, C: { node: 'other' } }
const minute = 60_000
const start = 1_800_000_000_000

test('策略组沿实际选择找到叶子及其直属组，切换、内置出口和循环不会误用旧节点', () => {
  const index = new Map(['root', 'auto', 'backup'].map((name, i) =>
    [name, { name, type: ['select', 'url-test', 'fallback'][i] }]))
  const now = { root: 'auto', auto: 'backup', backup: '日本 01' }
  const resolve = () => resolveGroupExit('root', index, group => now[group.name])
  assert.deepEqual(resolve(), { owner: index.get('backup'), name: '日本 01' })
  now.auto = '德国 02'
  assert.deepEqual(resolve(), { owner: index.get('auto'), name: '德国 02' })
  now.auto = 'DIRECT'
  assert.equal(resolve().name, 'DIRECT')
  now.auto = 'root'
  assert.equal(resolve(), undefined)
  now.auto = null
  assert.equal(resolve(), undefined)
  for (const type of ['load-balance', 'relay']) {
    index.set('root', { name: 'root', type })
    now.root = '德国 02'
    assert.equal(resolve(), undefined)
  }
})

test('出口按完成时间选取手测或内核探测，区分失败、未测和更新后的恢复', () => {
  const node = { name: 'N', protocol: 'http' }
  const [probe] = mergeNodes([node], [{ ...node, tested: start, delay: 48 }], []).values()
  assert.deepEqual(exitLatency(probe, 20, start - 1), { value: 48, manual: false })
  assert.deepEqual(exitLatency(probe, null, start + 1), { value: null, manual: true })
  assert.equal(exitLatency({ tested: start, alive: false }, 39, start - 1).value, null)
  assert.equal(exitLatency({ tested: start }, 39, start - 1).value, null)
  assert.equal(exitLatency(probe, null, start - 1).value, 48)
  assert.equal(exitLatency(undefined, 60, start).value, 60)
  assert.equal(exitLatency(node).value, undefined)
  assert.equal(exitLatency(undefined).value, undefined)
})

/** 只运行最近一次预约的定时器，模拟休眠后一次跨过多个刷新周期。 */
function fixture(t, read) {
  const scope = effectScope()
  let now = start
  let timer
  t.mock.method(Date, 'now', () => now)
  globalThis.document = new EventTarget()
  globalThis.window = {
    setTimeout(callback, delay) {
      timer = { callback, delay }
      return 1
    },
    clearTimeout() { timer = undefined },
  }
  t.after(() => {
    scope.stop()
    assert.equal(timer, undefined)
    delete globalThis.window
    delete globalThis.document
  })
  const cache = scope.run(() => useDelayCache(read, zh => zh))
  return { cache, tick(elapsed) {
    now = start + elapsed
    timer.callback()
    return timer?.delay
  } }
}

test('同目标跨组共享，30 分钟淡化，2 小时过期，重测失败覆盖旧值', async t => {
  const { cache, tick } = fixture(t, async () => ({ scopes, samples: {} }))
  cache.load('profile', groups)
  await cache.ready()
  cache.save('A', ['node'], start, [46])
  assert.equal(cache.delay('B', 'node'), 46)
  assert.equal(cache.delay('C', 'node'), undefined)
  assert.equal(tick(30 * minute - 1), 1)
  assert.equal(cache.details('B', 'node').stale, false)
  assert.equal(cache.details('B', 'node').tested, start)
  tick(30 * minute)
  assert.equal(cache.details('B', 'node').stale, true)
  assert.match(cache.details('B', 'node').title, /46 ms\n测速时间：.+\n距上次测速：30 分钟前/)
  cache.save('B', ['node'], Date.now(), [null])
  assert.equal(cache.delay('A', 'node'), null)
  assert.equal(cache.details('A', 'node').stale, false)
  assert.equal(tick(150 * minute - 1), 1)
  assert.equal(cache.delay('A', 'node'), null)
  assert.equal(tick(150 * minute), undefined)
  assert.equal(cache.delay('A', 'node'), undefined)
})

test('恢复按原时间计算，迟到的旧订阅响应不能覆盖新订阅', async t => {
  let finish
  const older = new Promise(resolve => { finish = resolve })
  const { cache, tick } = fixture(t, async ({ id }) => id === 'old' ? older : {
    scopes, samples: { shared: [start - 119 * minute, 51], other: [start - 120 * minute, 78] },
  })
  cache.load('old', groups)
  const pending = cache.ready()
  await Promise.resolve()
  cache.load('new', groups)
  await cache.ready()
  finish({ scopes, samples: { shared: [start, 89] } })
  await pending
  assert.equal(cache.delay('A', 'node'), 51)
  assert.equal(cache.details('B', 'node').stale, true)
  assert.equal(cache.delay('C', 'node'), undefined)
  tick(minute)
  assert.equal(cache.delay('B', 'node'), undefined)
})
