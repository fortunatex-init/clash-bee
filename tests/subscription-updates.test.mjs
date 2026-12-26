// 用 Vue 的真实响应式依赖和可控定时器验证调度，不启动浏览器或访问订阅服务器。
import assert from 'node:assert/strict'
import test from 'node:test'
import { effectScope, nextTick, reactive } from 'vue'
import { useAutoUpdate } from '../src/features/subscriptions/useAutoUpdate.ts'

/** 构造已经错过多个更新周期的测试订阅。 */
function profile(id, route, customMinutes = null) {
  return { id, route, customMinutes, source: 'url', updatedAt: 1, serverMinutes: 360 }
}

/** 每轮只保留真实调度器最后注册的定时器，主动推进到期任务。 */
function fixture(t, profiles) {
  const timers = new Map()
  const calls = []
  const scope = effectScope()
  const traffic = reactive({ pending: false, failure: '', live: { subscriptionProxyReady: false } })
  const store = reactive({
    profiles, busy: false, ready: true,
    async refresh(id) {
      calls.push(id)
      store.busy = true
      await nextTick()
      store.busy = false
    },
  })
  globalThis.window = Object.assign(new EventTarget(), {
    setTimeout(callback, delay) {
      timers.set(callback, delay)
      return callback
    },
    clearTimeout(callback) { timers.delete(callback) },
  })
  t.after(() => {
    scope.stop()
    delete globalThis.window
    assert.equal(timers.size, 0)
  })
  scope.run(() => useAutoUpdate(store, traffic))
  async function fire() {
    await nextTick()
    assert.equal(timers.size, 1)
    const [[callback, delay]] = timers
    assert.equal(delay, 0)
    timers.delete(callback)
    callback()
    await nextTick()
    await nextTick()
  }
  return { calls, timers, store, traffic, fire }
}

test('断开时其他订阅正常更新，连接后每个过期 Bee 订阅只补一次', async (t) => {
  const { calls, timers, traffic, fire } = fixture(t, [
    profile('bee-a', 'bee', 15), profile('bee-b', 'bee', 30), profile('system', 'system'),
    profile('direct', 'direct', 10), profile('off', 'system', 0),
    { ...profile('unspecified', 'direct'), serverMinutes: null },
    { ...profile('file', 'system'), source: 'file' },
  ])
  await fire()
  await fire()
  assert.deepEqual(calls, ['direct', 'system'])
  traffic.pending = true
  traffic.live.subscriptionProxyReady = true
  await nextTick()
  assert.ok([...timers.values()][0] > 0)
  traffic.pending = false
  await fire()
  await fire()
  assert.deepEqual(calls, ['direct', 'system', 'bee-a', 'bee-b'])
  traffic.live.subscriptionProxyReady = false
  await nextTick()
  traffic.live.subscriptionProxyReady = true
  window.dispatchEvent(new Event('focus'))
  await nextTick()
  assert.ok([...timers.values()][0] > 0)
  assert.equal(calls.length, 4)
})

test('修改网络和周期后重新排程，断开与关闭均取消到期任务', async (t) => {
  const { calls, timers, store, traffic, fire } = fixture(t, [profile('one', 'bee')])
  assert.equal(timers.size, 0)
  traffic.live.subscriptionProxyReady = true
  await nextTick()
  assert.equal(timers.size, 1)
  traffic.live.subscriptionProxyReady = false
  await nextTick()
  assert.equal(timers.size, 0)
  store.profiles[0].route = 'direct'
  await nextTick()
  assert.equal(timers.size, 1)
  store.profiles[0].customMinutes = 0
  await nextTick()
  assert.equal(timers.size, 0)
  store.profiles[0].customMinutes = null
  await fire()
  assert.deepEqual(calls, ['one'])
})
