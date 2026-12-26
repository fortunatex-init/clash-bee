import assert from 'node:assert/strict'
import test from 'node:test'
import { podium, rank, score, summarize } from '../src/features/nodes/arena.ts'

const ok = ms => ({ status: 204, ms })
const timeout = { error: 'timeout' }
const denied = { status: 403, ms: 1 }
const offline = { error: 'unreachable' }
const sample = ms => [ok(ms + 3), ok(ms), ok(ms - 1)]

test('三轮取中位数并保留原始轮次顺序，零毫秒也有效', () => {
  const values = sample(33)
  const cell = summarize(values)
  assert.equal(cell.ms, 33)
  assert.equal(cell.spread, 4)
  assert.deepEqual(cell.rounds, sample(33))
  assert.equal(summarize([ok(0), ok(0), timeout]).ms, 0)
})

test('失败轮次排在最后，HTTP 拒绝不作为快速响应', () => {
  const mixed = summarize([denied, ok(18), ok(9)])
  assert.equal(mixed.ms, 18)
  assert.equal(mixed.spread, undefined)
  const failed = score('failed', [[ok(1), timeout, denied], [offline, timeout, timeout]])
  assert.equal(failed.average, undefined)
  assert.equal(failed.reached, 0)
  assert.deepEqual(failed.cells.map(c => c.failure), ['HTTP 403', 'unreachable'])
})

test('综合排名可达服务优先，单项按耗时，缺测排后，同分保留选择顺序', () => {
  const partial = score('partial', [sample(5), [timeout, timeout, timeout]])
  const slower = score('slower', [sample(35), sample(32)])
  const best = score('best', [sample(20), sample(41)])
  const tied = score('tied', [sample(20), sample(41)])
  const error = score('error', [], 'unavailable')
  const rows = [error, partial, slower, best, tied]
  assert.equal(partial.average, 5)
  assert.equal(best.average, 31)
  assert.equal(best.spread, 4)
  assert.deepEqual(rank(rows, -1), [best, tied, slower, partial, error])
  assert.deepEqual(rank(rows, 0), [partial, best, tied, slower, error])
  assert.deepEqual(rank(rows, 1), [slower, best, tied, partial, error])
  assert.deepEqual(rows, [error, partial, slower, best, tied])
})

test('金银铜卡片与当前排序一致，缺测或未达不占名次', () => {
  const rows = [
    score('A', [sample(5), [timeout, denied, offline]]),
    score('B', [sample(20), sample(32)]),
    score('C', [sample(20), sample(32)]),
    score('D', [[ok(0), ok(0), ok(1)], [denied, denied, denied]]),
    score('E', [], 'unavailable'),
  ]
  const places = column => podium(rank(rows, column), column).map(({ name, ms }) => [name, ms])
  assert.deepEqual(places(-1), [['B', 26], ['C', 26], ['D', 0]])
  assert.deepEqual(places(0), [['D', 0], ['A', 5], ['B', 20]])
  assert.deepEqual(places(1), [['B', 32], ['C', 32]])
  assert.deepEqual(podium([rows[0]], 0).map(row => row.name), ['A'])
  assert.deepEqual(podium([rows[4]], -1), [])
})
