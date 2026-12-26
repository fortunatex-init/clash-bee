import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import test from 'node:test'

// 让 Node 直接加载诊断界面使用的翻译和偏好模块，不启动桌面进程或读取系统代理。
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('@/')) return next(new URL('../src/' + specifier.slice(2) + '.ts', import.meta.url).href, context)
    if (specifier === './messages' && context.parentURL?.endsWith('/lib/i18n.ts')) return next('./messages.ts', context)
    return next(specifier, context)
  },
})
const { describe } = await import('../src/features/overview/diagnosis.ts')
hooks.deregister()

/** 对照沙盒的混合端口，分别模拟内核状态和用户的接管偏好。 */
function diagnose(state, running, enabled) {
  return describe('system', { state, running, port: 18971 }, enabled, false)
}

test('内核停机时自动配置不能掩盖手动代理残留，单协议残留也提示端口', () => {
  for (const state of ['matched', 'partial', 'automaticWithLocal']) {
    for (const enabled of [false, true]) {
      const report = diagnose(state, false, enabled)
      assert.equal(report.tone, 'issue')
      assert.match(report.message, /18971/)
    }
  }
})

test('仅自动配置、其他地址或关闭的代理不误报残留', () => {
  for (const state of ['off', 'autoDetect', 'pac', 'automaticWithManual', 'other']) {
    assert.equal(diagnose(state, false, true).tone, 'skipped')
  }
})

test('在线时仅完整匹配才确认接管，自动选路和部分匹配仍需核查', () => {
  assert.equal(diagnose('matched', true, true).tone, 'ok')
  for (const state of ['partial', 'automaticWithLocal']) {
    assert.equal(diagnose(state, true, true).tone, 'issue')
    assert.equal(diagnose(state, true, false).tone, 'skipped')
  }
})
