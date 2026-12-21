/** 可编辑文本控件的 input 类型，右键时保留系统剪切、复制、粘贴。 */
const EDITABLE_INPUT_TYPES = new Set(['text', 'search', 'url', 'tel', 'email', 'password', 'number'])

/** 判断右键目标是否为可编辑文本，以便保留系统编辑菜单。 */
export function allowsNativeEditMenu(target: EventTarget | null): boolean {
  const node = target instanceof Element ? target : target instanceof Node ? target.parentElement : null
  if (!node) return false

  const field = node.closest('textarea, input')
  if (field instanceof HTMLTextAreaElement) return !field.disabled
  if (field instanceof HTMLInputElement) return !field.disabled && EDITABLE_INPUT_TYPES.has(field.type)

  const editable = node instanceof HTMLElement ? node : node.parentElement
  return !!editable?.isContentEditable
}

/** 关闭页面默认右键菜单；自定义菜单先 preventDefault，输入框保留系统编辑菜单。 */
export function installContextMenuGuard() {
  document.addEventListener('contextmenu', (event) => {
    if (event.defaultPrevented || allowsNativeEditMenu(event.target)) return
    event.preventDefault()
  })
}
