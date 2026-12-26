import { onScopeDispose, ref, type Ref } from 'vue'
import type { CollectionRow } from './model'

/** 主规则分页表和子规则虚拟列表共用指针捕获、滚动与稳定锚点，行高由各自布局提供。 */
export function useRuleDrag(
  list: Ref<HTMLElement | undefined>,
  rows: Readonly<Ref<CollectionRow[]>>,
  sortable: Readonly<Ref<boolean>>,
  size: () => number,
  move: (id: string, before: string | null) => void,
  range = () => ({ start: 0, end: rows.value.length }),
  turn?: (direction: -1 | 1) => void,
) {
  const drag = ref<{ id: string; y: number; origin: number; pointer: number; slot: number }>()
  let frame = 0
  let since = 0

  /** 使用控件内部坐标换算插入点，不依赖可能被桌面文件拖放拦截的 HTML5 拖动。 */
  function locate() {
    const box = list.value
    const state = drag.value
    if (!box || !state) return
    if (state.slot === -1 && Math.abs(state.y - state.origin) < 4) {
      frame = requestAnimationFrame(locate)
      return
    }
    const y = state.y - box.getBoundingClientRect().top
    const step = y < 28 ? -8 : y > box.clientHeight - 28 ? 8 : 0
    if (step) box.scrollTop += step
    const { start, end } = range()
    state.slot = Math.min(end, Math.max(start, start + Math.round((box.scrollTop + y) / size())))
    // 到达当前页边缘后继续停留才翻页，避免一次普通拖动越过多页。
    const edge = step < 0 && !box.scrollTop && start > 0 ? -1
      : step > 0 && box.scrollTop + box.clientHeight >= box.scrollHeight - 1 && end < rows.value.length ? 1 : 0
    if (!edge) since = 0
    else if (!since) since = performance.now()
    else if (turn && performance.now() - since > 520) {
      since = 0
      turn(edge)
    }
    frame = requestAnimationFrame(locate)
  }

  /** 始终由滚动容器捕获指针，虚拟列表回收起始行后仍可继续跨屏拖动。 */
  function start(event: PointerEvent, id: string) {
    if (!sortable.value || !list.value || event.button || drag.value) return
    event.preventDefault()
    list.value.setPointerCapture(event.pointerId)
    drag.value = { id, y: event.clientY, origin: event.clientY, pointer: event.pointerId, slot: -1 }
    locate()
  }

  /** 按松开位置选择下一条未删除规则。移动到自身两侧都不写入增强。 */
  function drop(event: PointerEvent) {
    const state = drag.value
    if (!state || state.pointer !== event.pointerId) return
    state.y = event.clientY
    cancelAnimationFrame(frame)
    locate()
    cancel()
    if (!sortable.value || state.slot < 0) return
    const before = rows.value.slice(state.slot).find((row) => row.order)?.item.id ?? null
    const index = rows.value.findIndex((row) => row.item.id === state.id)
    const next = rows.value.slice(index + 1).find((row) => row.order)?.item.id ?? null
    if (before !== state.id && before !== next) move(state.id, before)
  }

  /** 取消、切换视图或卸载时结束边缘滚动。 */
  function cancel() {
    cancelAnimationFrame(frame)
    since = 0
    drag.value = undefined
  }
  onScopeDispose(cancel)
  return { drag, start, drop, cancel }
}
