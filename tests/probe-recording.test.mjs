// 只使用合成连接，验证探针的分组与草稿范围，不访问本机应用和网络。
import assert from 'node:assert/strict'
import test from 'node:test'
import { elapsedText, recordingRows, ruleDomain } from '../src/features/probe/recording.ts'

test('同一域名的时间明细逐条保留，域名视图展示全部出口与命中规则', () => {
  const events = [
    { key: 'a', host: 'GitHub.com.', chains: ['A', 'G'], rule: 'Domain' },
    { key: 'b', host: 'github.com', chains: ['DIRECT'], rule: 'Match' },
    { key: 'c', host: '192.0.2.1', chains: ['A'], rule: 'IPCIDR' },
  ]
  const timed = recordingRows(events, false)
  assert.deepEqual(timed.map(row => row.domain), ['github.com', 'github.com', ''])
  const grouped = recordingRows(events, true)
  assert.equal(grouped.length, 2)
  assert.deepEqual([...grouped[0].exits], ['A', 'DIRECT'])
  assert.deepEqual(grouped[0].events, events.slice(0, 2))
  assert.equal(grouped[1].host, '192.0.2.1')
  assert.equal(grouped[1].domain, '')
})

test('草稿只接收精确域名，拒绝 IP、端口、通配符、换行和额外规则字段', () => {
  for (const host of ['', '::1', '[::1]', '127.1', '1.2.3.4', 'a:80', 'a/b', '*.example', 'host,REJECT', 'bad\nname', 'a..b']) {
    assert.equal(ruleDomain(host), '', host)
  }
  assert.equal(ruleDomain('例子.测试'), 'xn--fsqu00a.xn--0zwm56d')
})

test('录制计时支持跨分钟与超过一小时的会话', () => {
  assert.equal(elapsedText(0), '00:00.00')
  assert.equal(elapsedText(59999), '00:59.99')
  assert.equal(elapsedText(60000), '01:00.00')
  assert.equal(elapsedText(3600320), '60:00.32')
})
