/** 相邻行已完成换位后，从原位置滑到新位置。可仅移动行内文字，让序号和按钮留在原处。 */
export function animateSwap(moved: HTMLElement, other?: HTMLElement, selector?: string) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const distance = other ? other.offsetTop - moved.offsetTop : 0
  // 筛选可能隐藏相邻行，此时只标出落点，不模拟与其它可见行交换。
  if (other && distance) {
    const slide = (row: HTMLElement, delta: number) => {
      const el = selector ? row.querySelector(selector) : row
      el?.animate([{ transform: 'translateY(' + delta + 'px)' }, { transform: 'none' }],
        { duration: 240, easing: 'cubic-bezier(.2,.8,.25,1)' })
    }
    slide(moved, distance)
    slide(other, -distance)
  }
  moved.animate([{ backgroundColor: 'var(--tint)' }, { backgroundColor: 'transparent' }], 520)
}
