import { execFile, spawn } from 'node:child_process'
import { copyFile, mkdtemp, rmdir, unlink } from 'node:fs/promises'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import type { Plugin } from 'vite'

/** 同一 Vite 服务的页面共用一个 Rust 进程，保留代理连接和流量统计基线。 */
async function session(onClose: () => void) {
  const cwd = fileURLToPath(new URL('.', import.meta.url))
  await promisify(execFile)(
    'cargo',
    ['build', '--quiet', '--locked', '--manifest-path', 'src-tauri/Cargo.toml'],
    { cwd, windowsHide: true },
  )
  const debug = join(cwd, 'src-tauri/target/debug')
  const dir = await mkdtemp(join(debug, 'preview-'))
  const ext = process.platform === 'win32' ? '.exe' : ''
  const app = 'clash-bee' + ext,
    core = 'mihomo' + ext
  // 只清理此会话独占的副本，让 Windows 可以同时重新编译桌面版。
  async function cleanup() {
    for (const name of [app, core]) await unlink(join(dir, name)).catch(() => {})
    await rmdir(dir).catch(() => {})
  }
  try {
    for (const name of [app, core]) await copyFile(join(debug, name), join(dir, name))
  } catch (e) {
    await cleanup()
    throw e
  }
  const child = spawn(join(dir, app), ['--dev-session'], {
    cwd,
    windowsHide: true,
    stdio: ['pipe', 'pipe', 'ignore'],
  })
  const pending = new Map<number, { resolve: (line: string) => void; reject: () => void }>()
  let sequence = 0
  let closed = false
  // 下载与代理开关可乱序完成，制表符前的序号只用于本进程匹配回复。
  createInterface({ input: child.stdout }).on('line', (line) => {
    const split = line.indexOf('\t')
    if (split < 1) return
    const id = Number(line.slice(0, split))
    pending.get(id)?.resolve(line.slice(split + 1))
    pending.delete(id)
  })
  function fail() {
    if (closed) return
    closed = true
    onClose()
    for (const job of pending.values()) job.reject()
    pending.clear()
  }
  child.stdin.on('error', fail)
  child.on('error', fail)
  child.once('close', () => {
    fail()
    void cleanup()
  })
  return {
    close: () => child.stdin.end(),
    request: (body: string) =>
      new Promise<string>((resolve, reject) => {
        if (closed) return reject()
        const id = ++sequence
        pending.set(id, { resolve, reject })
        child.stdin.write(id + '\t' + body + '\n')
      }),
  }
}

/** 仅本机开发预览使用。命令和参数固定，业务数据仅通过子进程标准输入传递。 */
export function localClient(): Plugin {
  return {
    name: 'clash-bee-local-client',
    apply: 'serve',
    configureServer(server) {
      let active: ReturnType<typeof session> | undefined
      function reset() {
        active = undefined
      }
      server.httpServer?.once('close', () => {
        void active?.then((s) => s.close()).catch(() => {})
      })
      server.middlewares.use('/__clash_bee/client', async (req, res) => {
        res.setHeader('Cache-Control', 'no-store')
        const { origin, host } = req.headers
        if (
          req.method !== 'POST' ||
          host !== '127.0.0.1:1420' ||
          origin !== 'http://127.0.0.1:1420' ||
          req.headers['content-type'] !== 'application/json' ||
          !['127.0.0.1', '::ffff:127.0.0.1'].includes(req.socket.remoteAddress ?? '')
        ) {
          res.writeHead(403).end()
          return
        }
        try {
          const chunks: Buffer[] = []
          for await (const chunk of req) chunks.push(chunk)
          const body = JSON.stringify(JSON.parse(Buffer.concat(chunks).toString('utf8')))
          active ??= session(reset).catch((e) => {
            reset()
            throw e
          })
          const json = await (await active).request(body)
          res.writeHead(200, { 'Content-Type': 'application/json' }).end(json)
        } catch {
          if (!res.headersSent) res.writeHead(400).end()
        }
      })
    },
  }
}
