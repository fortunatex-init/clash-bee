import { nextTick } from 'vue'

/** 只保留滚动区域内的卡片位置，避免给长订阅中不可见的节点创建动画。 */
function positions(grid: HTMLElement) {
  const bounds = grid.getBoundingClientRect()
  const visible = new Map<HTMLElement, DOMRect>()
  for (const card of grid.querySelectorAll<HTMLElement>('.node-card:not([inert])')) {
    const rect = card.getBoundingClientRect()
    if (rect.top >= bounds.bottom) break
    if (rect.bottom > bounds.top) visible.set(card, rect)
  }
  return visible
}

/** 筛选即时生效，退场仅使用 Vue 已移除的可见卡片，不能再次聚焦或触发操作。 */
export async function animateFilter(grid: HTMLElement | null | undefined, change: () => void) {
  if (!grid || matchMedia('(prefers-reduced-motion: reduce)').matches) return change()
  const before = positions(grid)
  change()
  await nextTick()
  if (!grid.isConnected) return
  const after = positions(grid)
  const bounds = grid.getBoundingClientRect()
  const top = grid.scrollTop - bounds.top - grid.clientTop
  for (const [card, rect] of before) {
    if (card.isConnected) continue
    card.inert = true
    Object.assign(card.style, {
      position: 'absolute', top: rect.top + top + 'px', left: rect.left - bounds.left + 'px',
      width: rect.width + 'px', height: rect.height + 'px', overflow: 'hidden',
    })
    grid.append(card)
    const fade = card.animate([{ opacity: 1, scale: 1 }, { opacity: 0, scale: .86 }], 145)
    fade.onfinish = fade.oncancel = () => card.remove()
  }
  for (const [card, rect] of after) {
    const from = before.get(card)
    if (!from) {
      card.animate([{ opacity: 0, scale: .92 }, { opacity: 1, scale: 1 }],
        { duration: 210, delay: 95, fill: 'backwards' })
    } else if (from.left !== rect.left || from.top !== rect.top) {
      card.animate([{ transform: 'translate(' + (from.left - rect.left) + 'px,' + (from.top - rect.top) + 'px)' },
        { transform: 'none' }], { duration: 280, delay: 75, fill: 'backwards', easing: 'cubic-bezier(.2,.8,.25,1)' })
    }
  }
}
