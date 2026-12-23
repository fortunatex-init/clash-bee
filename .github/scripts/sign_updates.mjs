// 仅在发布任务运行。私钥由签名程序从环境读取，清单只包含签名和本次发布的固定地址。
import { execFileSync } from 'node:child_process'
import { createHash, createPublicKey, verify } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { strict as assert } from 'node:assert'

const { TAG, GH_REPO, TAURI_SIGNING_PRIVATE_KEY } = process.env
const version = JSON.parse(readFileSync('package.json', 'utf8')).version
assert.equal(TAG, 'v' + version)
assert.equal(GH_REPO, 'fortunatex-init/clash-bee')
assert.ok(TAURI_SIGNING_PRIVATE_KEY, 'Missing updater signing key')
const config = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8')).plugins.updater
const decode = (s) => Buffer.from(s, 'base64')
const pub = decode(decode(config.pubkey).toString().split(/\r?\n/)[1])
assert.equal(pub.length, 42)
// Minisign 的公钥带有算法和密钥 ID。为 Node 原生 Ed25519 校验构造标准 SPKI。
const key = createPublicKey({
  key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), pub.subarray(10)]),
  format: 'der',
  type: 'spki',
})

/** 同时验证文件签名和受签名保护的版本号，阻止误用其他密钥或旧版本的产物。 */
function sign(suffix) {
  const name = 'Clash-Bee-' + version + '-' + suffix
  const path = 'out/' + name
  execFileSync(process.execPath, [
    'node_modules/@tauri-apps/cli/tauri.js', 'signer', 'sign', '--app-version', version, path,
  ], { stdio: 'ignore' })
  const signature = readFileSync(path + '.sig', 'utf8').trim()
  const [, encoded, trusted, global] = decode(signature).toString().split(/\r?\n/)
  const raw = decode(encoded)
  assert.ok(raw.subarray(2, 10).equals(pub.subarray(2, 10)))
  const algorithm = raw.subarray(0, 2).toString()
  assert.ok(['ED', 'Ed'].includes(algorithm))
  const bytes = readFileSync(path)
  const data = algorithm === 'ED' ? createHash('blake2b512').update(bytes).digest() : bytes
  assert.ok(verify(null, data, key, raw.subarray(10)))
  const comment = trusted.replace(/^trusted comment: /, '')
  assert.ok(comment.split('\t').includes('version:' + version))
  assert.ok(verify(null, Buffer.concat([raw.subarray(10), Buffer.from(comment)]), key, decode(global)))
  return { signature, url: 'https://github.com/' + GH_REPO + '/releases/download/' + TAG + '/' + name }
}

// 部分发布时只签名已经就绪的平台。缺文件的一端等补发后再写入清单。
const entries = [
  ['windows-x86_64', 'windows-x64.exe'],
  ['windows-aarch64', 'windows-arm64.exe'],
  ['windows-x86_64-portable', 'windows-x64-portable.zip'],
  ['windows-aarch64-portable', 'windows-arm64-portable.zip'],
  ['darwin-aarch64', 'macos-arm64.app.tar.gz'],
  ['darwin-x86_64', 'macos-x64.app.tar.gz'],
  ['linux-x86_64', 'linux-x64.AppImage'],
  ['linux-aarch64', 'linux-arm64.AppImage'],
]
const present = (suffix) => existsSync('out/Clash-Bee-' + version + '-' + suffix)
const platforms = {}
for (const [target, suffix] of entries) {
  // Windows 安装包和便携包必须成对出现，避免更新清单只带上一半。
  if (suffix.startsWith('windows-')) {
    const pair = suffix.includes('portable')
      ? suffix.replace('-portable.zip', '.exe')
      : suffix.replace('.exe', '-portable.zip')
    if (!present(suffix) || !present(pair)) continue
  } else if (!present(suffix)) {
    continue
  }
  platforms[target] = sign(suffix)
}
assert.ok(Object.keys(platforms).length > 0, 'No update packages to sign')
writeFileSync('out/latest.json', JSON.stringify({ version, platforms }, null, 2) + '\n')
