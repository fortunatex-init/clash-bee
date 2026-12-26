import { shallowRef, watch } from 'vue'
import { client } from '@/services/client'
import type { ServiceSite } from '@/types/globalConfig'

/** 同一来源在选择框和表头可能同时出现，所有可见位置共享一次加载。 */
interface IconJob {
  /** 只传已保存的站点和当前实例标识，不把检测地址拼进请求。 */
  site: string
  instance: string
  /** 由协议、域名和端口构成，不包含路径或查询参数。 */
  origin: string
  /** 取消订阅的组件不再接收迟到的结果。 */
  listeners: Set<(src: string) => void>
  /** 已派发的请求可以由随后挂载的同源组件继续复用。 */
  started: boolean
}

const pending = new Map<string, IconJob>()
let running = 0

/** 兼容未提供 URL.parse 的旧 WebView，异常配置只影响当前图标。 */
function siteOrigin(url?: string) {
  if (!url) return
  try {
    return new URL(url).origin
  } catch {
    return undefined
  }
}

/** 仅按站点来源复用图标。编辑路径、改名或调整排序不会重复下载。 */
function cacheKey(origin: string) {
  return 'service-icon:' + origin
}

/** 本地只读取已转成 PNG 的缩略图，存储不可用时仍可直接展示下载结果。 */
function cached(origin: string) {
  try {
    const src = localStorage.getItem(cacheKey(origin))
    if (src?.startsWith('data:image/png;base64,')) return src
  } catch {
    // 部分 WebView 环境不允许持久化。
  }
}

/** WebView 解码成功后统一缩为透明 PNG，原始图片和网站标记均不进入持久缓存。 */
async function thumbnail(src: string) {
  const image = new Image()
  image.src = src
  await image.decode()
  const size = 48
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const context = canvas.getContext('2d')
  if (!context || !image.naturalWidth || !image.naturalHeight) return
  const scale = size / Math.max(image.naturalWidth, image.naturalHeight)
  const width = image.naturalWidth * scale
  const height = image.naturalHeight * scale
  context.imageSmoothingQuality = 'high'
  context.drawImage(image, (size - width) / 2, (size - height) / 2, width, height)
  return canvas.toDataURL('image/png')
}

/** 原生端只接收服务 ID，回读来源后再缓存，避免编辑网址期间把新图标存到旧域名。 */
async function load(job: IconJob) {
  const { site, instance, origin } = job
  const data = await client<{ origin: string; image: string | null }>({ action: 'serviceIcon', site, instance })
  if (data.origin !== origin || !data.image?.startsWith('data:image/')) return
  const src = await thumbnail(data.image)
  if (!src) return
  for (const show of job.listeners) show(src)
  try {
    localStorage.setItem(cacheKey(origin), src)
  } catch {
    // 缓存空间不足不影响已显示的图标。
  }
}

/** 限制同时下载的站点数量，关闭弹窗时还未开始的请求直接移出队列。 */
function dispatch() {
  for (const [key, job] of pending) {
    if (running >= 3) break
    if (job.started) continue
    job.started = true
    running++
    void load(job).catch(() => {
      // 请求或解码失败时保留地球图标，后续打开时可重试。
    }).finally(() => {
      pending.delete(key)
      running--
      dispatch()
    })
  }
}

/** 未连接时也能读取本机图标，连接恢复后自动补取当前可见的缺失项。 */
export function useServiceIcon(props: { site?: ServiceSite; instance?: string }) {
  const src = shallowRef<string>()
  watch([() => props.site?.id, () => siteOrigin(props.site?.url), () => props.instance], ([site, origin, instance], _, cleanup) => {
    src.value = undefined
    if (!site || !origin) return
    src.value = cached(origin)
    if (src.value || !instance) return
    const key = instance + ' ' + origin
    const job: IconJob = pending.get(key) ?? { site, instance, origin, listeners: new Set(), started: false }
    const show = (image: string) => { src.value = image }
    job.listeners.add(show)
    pending.set(key, job)
    dispatch()
    cleanup(() => {
      job.listeners.delete(show)
      if (!job.started && !job.listeners.size) pending.delete(key)
    })
  }, { immediate: true })
  return src
}
