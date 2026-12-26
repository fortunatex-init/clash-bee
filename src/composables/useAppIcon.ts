import { computed, shallowReactive, watch } from 'vue'
import { client } from '@/services/client'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { probeAction } from '@/services/probe'

/** 探针复用同一批量缓存协议，不给辅助窗口授予通用客户端权限。 */
type IconBatch = { revision: number; icons?: Record<string, string> }
const probe = isTauri() && getCurrentWindow().label === 'probe'

/** 同一个应用在列表、流向和排行共用一张 PNG，只订阅已挂载元素涉及的应用。 */
const images = shallowReactive(new Map<string, string>())
const active = new Map<string, number>()
let timer: number | undefined
let loading = false
let previous = ''
let delay = 1500
let revision: number | undefined

/** 合并同一帧内的新增、卸载与换页。没有显示应用时不轮询。 */
function schedule(delay = 0) {
  window.clearTimeout(timer)
  if (active.size) timer = window.setTimeout(sync, delay)
  else {
    previous = ''
    revision = undefined
  }
}

/** 图标独立于每秒的流量数据。集合未变化时只检查缓存版本，后台提取完毕后再刷新图片。 */
async function sync() {
  if (loading || !active.size) return
  if (document.hidden) return schedule(3000)
  loading = true
  const ids = [...active.keys()].sort()
  const key = JSON.stringify(ids)
  try {
    const known = previous === key ? revision : undefined
    const data = await (probe
      ? probeAction<IconBatch>({ kind: 'icons', ids, known })
      : client<IconBatch>({ action: 'appIcons', ids, known }))
    // 初次提取时及时显示。没有可用本机图标的应用不需要持续高频轮询。
    delay = data.icons ? 1500 : Math.min(delay * 2, 10000)
    if (data.icons) {
      for (const id of ids) {
        const image = data.icons[id]
        if (active.has(id) && image?.startsWith('data:image/png;base64,')) images.set(id, image)
      }
    }
    previous = key
    revision = data.revision
  } catch {
    // 缓存失败不打断连接、统计和搜索，保持首字并在下一轮重试。
    revision = undefined
    delay = 10000
  } finally {
    loading = false
    for (const id of images.keys()) if (!active.has(id)) images.delete(id)
    const changed = key !== JSON.stringify([...active.keys()].sort())
    schedule(changed ? 0 : ids.some((id) => !images.has(id)) ? delay : 10000)
  }
}

/** 引用计数让同一应用的多条连接只触发一次查询。 */
export function useAppIcon(key: () => string | undefined) {
  watch(key, (id, _, cleanup) => {
    if (!id) return
    const count = active.get(id) ?? 0
    active.set(id, count + 1)
    if (!count) schedule()
    cleanup(() => {
      const remaining = (active.get(id) ?? 1) - 1
      if (remaining > 0) active.set(id, remaining)
      else {
        active.delete(id)
        if (!active.size) {
          schedule()
          images.clear()
        }
      }
    })
  }, { immediate: true })
  return computed(() => images.get(key() ?? ''))
}
