// 在 Windows 打包前构建独立服务。打包目录只有服务副本和公开签名，私钥不会进入资源。
import { execFileSync } from 'node:child_process'
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const debug = process.env.TAURI_ENV_DEBUG === 'true' || process.argv.includes('--debug')
const profile = debug ? 'debug' : 'release'
const target = process.env.TAURI_ENV_TARGET_TRIPLE

/** 使用同一份锁文件和本机工具链，避免把不同体系结构的服务混装。 */
function cargo(args) {
  return execFileSync('cargo', args, {
    cwd: root,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    windowsHide: true,
  })
}

const metadata = JSON.parse(cargo(['metadata', '--locked', '--format-version', '1', '--no-deps']))
const service = metadata.packages.find((pkg) => pkg.name === 'clash-bee-service')
const native = join(metadata.target_directory, profile)
// Tauri 显式指定 --target 时才会多一层目标三元组目录。
const targeted = target && join(metadata.target_directory, target, profile)
const cross =
  targeted &&
  existsSync(join(targeted, 'clash-bee.exe')) &&
  (!existsSync(join(native, 'clash-bee.exe')) ||
    statSync(join(targeted, 'clash-bee.exe')).mtimeMs > statSync(join(native, 'clash-bee.exe')).mtimeMs)
const output = cross ? targeted : native
cargo([
  'build', '--locked', '-p', service.name,
  ...(debug ? [] : ['--release']),
  ...(cross ? ['--target', target] : []),
])

/** 所有签名覆盖最终文件的 SHA-256，角色和协议字段与 Rust 的 identity 模块一致。 */
function digest(data) {
  return createHash('sha256').update(data).digest('hex')
}

const seed = readFileSync(join(root, 'service/release.key'))
if (seed.length !== 32) throw new Error('服务签名密钥长度错误')
// RFC 8410 的 PKCS#8 Ed25519 私钥头，种子与构建脚本生成的公钥配对。
const key = createPrivateKey({
  key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), seed]),
  format: 'der',
  type: 'pkcs8',
})
const core = digest(readFileSync(join(output, 'mihomo.exe')))

/** 仅兼容相同服务版本、协议和内核的客户端可共用已经授权的服务。 */
function signature(role, hash) {
  const data = ['ClashBee', role, service.version, service.metadata.tun.protocol, core, hash].join('|')
  return sign(null, Buffer.from(data), key).toString('base64')
}

const client = readFileSync(join(output, 'clash-bee.exe'))
const host = readFileSync(join(output, 'clash-bee-service.exe'))
// 密钥轮换或使用其他目标的旧产物时中止，避免发布客户端与服务无法互认的安装包。
const publicKey = Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url')
if (!client.includes(publicKey) || !host.includes(publicKey)) {
  throw new Error('客户端与服务的发布公钥不一致，请使用同一密钥重新构建')
}
const signatures = { service: signature('service', digest(host)), clients: {} }
// Tauri 在打包阶段替换固定的安装格式标记。每种格式单独签名，运行时不忽略任何字节。
const marker = '__TAURI_BUNDLE_TYPE_VAR_UNK'
const offset = client.indexOf(marker)
for (const kind of ['UNK', 'NSS', 'MSI']) {
  if (offset >= 0) client.write(kind, offset + marker.length - 3, 'ascii')
  const hash = digest(client)
  signatures.clients[hash] = signature('client', hash)
}
const resources = join(root, 'binaries/windows')
mkdirSync(resources, { recursive: true })
if (readdirSync(resources).some((name) => !['ClashBeeService.exe', 'ClashBeeService.sig'].includes(name))) {
  throw new Error('Windows 服务打包目录含有未识别文件')
}
for (const dir of [resources, output]) {
  writeFileSync(join(dir, 'ClashBeeService.exe'), host)
  writeFileSync(join(dir, 'ClashBeeService.sig'), JSON.stringify(signatures))
}
console.log('Clash Bee TUN', service.version, 'IPC', service.metadata.tun.protocol, output)
