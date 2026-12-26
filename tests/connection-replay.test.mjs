// 只用合成区间核对回放边界和流向权重，不访问本机连接历史。
import assert from 'node:assert/strict'
import test from 'node:test'
import { connectionsAt, recentRange, segmentAt, timeline } from '../src/features/connections/replay.ts'
import { buildFlow, visibleFlow } from '../src/features/connections/flow.ts'

test('快捷范围精确到秒，今天从本地午夜开始且不超出保留期', () => {
  const now = new Date(2026, 11, 26, 13, 35, 18, 123).getTime()
  for (const minutes of [10, 30, 60, 360]) {
    const { start, end } = recentRange(now, 30, minutes)
    assert.equal(end - start, minutes * 60_000)
    assert.equal(end, now - 123 + 1000)
  }
  assert.equal(recentRange(now, 30, 0).start, new Date(now).setHours(0, 0, 0, 0))
  const late = new Date(2026, 11, 26, 23, 58).getTime()
  const today = recentRange(late, 1, 0)
  assert.ok(today.start >= today.earliest)
})

test('自选跨日范围从指定秒分片，边界只属于后一段，末尾一秒也能回放', () => {
  const start = new Date(2026, 11, 25, 23, 50, 0).getTime()
  const end = start + 1201_000
  const range = { start, end }
  assert.deepEqual(segmentAt(range, 599), { start, end: start + 600_000 })
  assert.deepEqual(segmentAt(range, 600), { start: start + 600_000, end: start + 1200_000 })
  assert.deepEqual(segmentAt(range, 1200), { start: start + 1200_000, end })
})

test('单次采样、跨窗口和同秒结束的连接都与时间轴逐秒一致', () => {
  const rows = [
    { started: 1, seen: 9999 },
    { started: 1001, seen: 1001 },
    { started: 1999, seen: 2000 },
    { started: 3999, seen: 3999 },
    { started: 4000, seen: 4010 },
  ]
  const { first, counts } = timeline({ start: 1000, end: 4000, rows })
  assert.deepEqual(counts, [3, 2, 2])
  counts.forEach((n, i) => assert.equal(connectionsAt(rows, first + i * 1000).length, n))
  assert.equal(timeline({ rows: [] }), undefined)
  assert.deepEqual(timeline({ start: 0, end: 1, rows: [] }).counts, [0])
})

test('连接数决定回放线宽，折叠出口不丢连接，普通历史仍按字节绘制', () => {
  const rows = Array.from({ length: 14 }, (_, i) => ({
    app: { id: 'a', name: 'A', process: 'a' },
    item: { metadata: { host: 'example.com' }, chains: ['n' + i % 4], download: 30, upload: 1 },
    down: 30, up: 1,
  }))
  const graph = buildFlow(rows, 'connections', 820, 180)
  assert.equal(graph.columns.exit.length, 3)
  assert.equal(graph.columns.app[0].rate, 14)
  assert.equal(graph.columns.exit.reduce((n, node) => n + node.rate, 0), 14)
  assert.equal(visibleFlow(graph, 0, 0).links.reduce((n, link) => n + link.rate, 0), 28)
  assert.equal(buildFlow(rows, 'both', 820, 180).columns.app[0].rate, 434)
})
