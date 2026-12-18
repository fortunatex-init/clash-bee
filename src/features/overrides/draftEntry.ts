import { t } from '@/lib/i18n'

/** 唯一编号只用来保持编辑焦点。字段顺序、原值类型和额外字段由草稿树保存。 */
export interface DraftEntry {
  id: number
  key: string
  kind: 'text' | 'number' | 'boolean' | 'object' | 'list' | 'null'
  value: string
  children: DraftEntry[]
}
let sequence = 0

/** 列表项可以是紧凑字符串、数值或带扩展字段的对象，编辑期间不修改响应快照。 */
export function draftEntry(value: unknown, key = ''): DraftEntry {
  const base = { id: ++sequence, key, value: '', children: [] }
  if (Array.isArray(value)) return { ...base, kind: 'list', children: value.map((v) => draftEntry(v)) }
  if (value !== null && typeof value === 'object')
    return { ...base, kind: 'object', children: Object.entries(value).map(([k, v]) => draftEntry(v, k)) }
  if (value === null) return { ...base, kind: 'null' }
  return {
    ...base,
    kind: typeof value === 'number' ? 'number' : typeof value === 'boolean' ? 'boolean' : 'text',
    value: String(value ?? ''),
  }
}

/** 只处理被选中项，强制嗅探的数字端口和范围保留各自的类型，映射不会合并同名键。 */
export function exportEntry(row: DraftEntry, path: string): unknown {
  if (row.kind === 'object') {
    const keys = new Set<string>()
    return Object.fromEntries(
      row.children.map((child) => {
        if (!child.key.trim()) throw new Error(t('请填写键名。', 'Enter a key.'))
        if (keys.has(child.key))
          throw new Error(
            t('存在重复键名，请检查后再保存。', 'Duplicate key. Review entries before saving.'),
          )
        keys.add(child.key)
        const value = exportEntry(child, path)
        if (
          path === 'listeners' &&
          child.key === 'type' &&
          String(value).trim().toLowerCase() === 'tun'
        ) {
          throw new Error(
            t('请通过 TUN 设置管理虚拟网卡。', 'Manage the virtual interface in TUN settings.'),
          )
        }
        return [child.key, value]
      }),
    )
  }
  if (row.kind === 'list') return row.children.map((child) => exportEntry(child, path))
  if (row.kind === 'null') return null
  if (row.kind === 'boolean') return row.value === 'true'
  if (row.kind === 'number') {
    if (!String(row.value).trim() || !Number.isFinite(Number(row.value)))
      throw new Error(t('请输入有效的数字。', 'Enter a valid number.'))
    return Number(row.value)
  }
  if (!['listeners', 'tunnels'].includes(path) && !String(row.value).trim())
    throw new Error(t('请填写空白项或移除该项。', 'Fill in or remove empty entries.'))
  return String(row.value)
}

/** 更改数据类型只重建当前节点，不丢弃同一级其他配置项。 */
export function changeType(row: DraftEntry, type: DraftEntry['kind']) {
  const data = {
    text: row.value,
    number: row.value,
    boolean: row.value === 'true' ? 'true' : 'false',
    object: '',
    list: '',
    null: '',
  }
  row.kind = type
  row.value = data[type]
  row.children = []
}

/** 对监听器中的密码和令牌等字段使用密文输入，避免明文出现在列表里。 */
export function confidential(key: string) {
  return /pass|secret|token|key|auth|uuid|credential|cert|user/i.test(key)
}
