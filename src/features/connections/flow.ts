import type { Row } from './snapshot'

/** 按应用、实际出口和目标聚合，不将策略组当成额外的物理跳点。 */
export type Column = 'app' | 'exit' | 'host'
export type Direction = 'both' | 'down' | 'up'
/** 时光机只按连接数分配流带，独立于实时和历史的方向选择。 */
type Weight = Direction | 'connections'

/** 仅合计已有采样基线的方向，零速率与暂时未知分开显示。 */
interface Rates {
  down?: number
  up?: number
  /** 当前视图下的绘图权重，分别表示速率、累计字节或连接数。 */
  rate?: number
}

/** 空名称表示内核未提供，折叠项另用 null，避免和真实的同名节点合并。 */
export interface FlowNode extends Rates {
  /** 始终使用应用归属标识查询图标，独立于节点的布局标识。 */
  appId?: string
  /** 内核没有提供 PID，只统计去重后的进程文件名及各自的连接数。 */
  processes?: Map<string, number>
  id: string
  column: Column
  name: string | null
  count: number
  bytes: number
  /** 合并到此项的不同名称数。 */
  folded: number
  /** 画布内的中心点和标签宽度，单位为像素。 */
  x: number
  y: number
  width: number
  color: string
}

/** 只画相邻列之间的汇总带，同一出口的两侧可有不同数量的分支。 */
interface Link extends Rates {
  id: string
  from: FlowNode
  to: FlowNode
  path: string
  thickness: number
}

const columns = ['app', 'exit', 'host'] as const
const palette = ['var(--flow-blue)', 'var(--flow-violet)', 'var(--flow-gold)', 'var(--flow-cyan)']

/** 应用身份与显示名称分离。同名的不同宿主分别计数，进程文件名留给悬浮明细。 */
function endpoints(row: Row) {
  const m = row.item.metadata
  return {
    app: row.app.id,
    exit: row.item.chains?.[0] || '',
    host: m.host || m.sniffHost || m.destinationIP || '',
  }
}

/** 回放没有方向与速率，合并长尾时沿用原节点已汇总的权重。 */
function accumulate(target: Rates, value: Rates & { connections?: number }, direction: Weight) {
  if (direction === 'connections') {
    target.rate = (target.rate ?? 0) + (value.connections ?? value.rate ?? 1)
    return
  }
  for (const key of ['down', 'up'] as const) {
    const rate = value[key]
    if (rate == null || !Number.isFinite(rate) || rate < 0) continue
    target[key] = (target[key] ?? 0) + rate
    if (direction === 'both' || key === direction) target.rate = (target.rate ?? 0) + rate
  }
}

/** 用各列独立的映射保留被合并的原始名称，后续两段流带仍按同一条连接关联。 */
function group(
  column: Column,
  samples: ReturnType<typeof endpoints>[],
  rows: Row[],
  direction: Weight,
  capacity: number,
) {
  const lookup = new Map<string, FlowNode>()
  const representatives = new Map<FlowNode, Row['app']>()
  /** 节点标识包含列名，防止同名应用、出口或目标串联。 */
  function create(name: string | null): FlowNode {
    return {
      id: JSON.stringify([column, name]),
      column,
      name,
      count: 0,
      bytes: 0,
      folded: 0,
      x: 0,
      y: 0,
      width: 0,
      color: 'var(--flow-blue)',
    }
  }
  rows.forEach((row, i) => {
    const name = samples[i][column]
    let node = lookup.get(name)
    if (!node) {
      node = create(name)
      lookup.set(name, node)
    }
    node.count += row.connections ?? 1
    if (column === 'app') {
      const { app } = row
      const best = representatives.get(node)
      // 顺序不依赖列表的排序和轮询时序，防止同一行的图标随刷新来回变化。
      if (!best || app.process < best.process) {
        representatives.set(node, app)
        node.name = app.name
        node.appId = app.id
      }
      if (app.process) {
        const processes = (node.processes ??= new Map<string, number>())
        processes.set(app.process, (processes.get(app.process) ?? 0) + (row.connections ?? 1))
      }
    }
    if (direction !== 'up') node.bytes += row.item.download
    if (direction !== 'down') node.bytes += row.item.upload
    accumulate(node, row, direction)
  })
  // 活跃项优先进入可见集合，空闲时按累计值挑选，避免随列表排序或分页变化。
  const nodes = [...lookup.values()].sort(
    (a, b) => (b.rate ?? 0) - (a.rate ?? 0) || b.bytes - a.bytes || a.id.localeCompare(b.id),
  )
  if (nodes.length > capacity) {
    const rest = create(null)
    for (const node of nodes.splice(capacity - 1)) {
      rest.folded++
      rest.count += node.count
      rest.bytes += node.bytes
      accumulate(rest, node, direction)
      lookup.set(node.name!, rest)
    }
    nodes.push(rest)
  }
  return { nodes, lookup }
}

/** 流带按另一端的纵向顺序堆叠，避免同一节点的分支在端口处交叉。 */
function layoutLinks(links: Link[], peak: number, maxWidth: number, startOffset = 0, endOffset = 0) {
  const heights = new Map<FlowNode, number>()
  for (const link of links) {
    link.thickness = link.rate ? Math.max(1.6, (maxWidth * link.rate) / peak) : 1
    for (const node of [link.from, link.to]) {
      heights.set(node, (heights.get(node) ?? 0) + link.thickness)
    }
  }
  const offsets = new Map<FlowNode, number>()
  /** 沿纵轴依次分配每个分支，所有分支共同围绕节点中心对齐。 */
  function center(node: FlowNode, thickness: number) {
    const top = offsets.get(node) ?? node.y - heights.get(node)! / 2
    offsets.set(node, top + thickness)
    return top + thickness / 2
  }
  links.sort((a, b) => a.from.y - b.from.y || a.to.y - b.to.y)
  for (const link of links) {
    const x = link.from.x + link.from.width / 2
    const end = link.to.x - link.to.width / 2
    const mid = (x + end) / 2
    const y = center(link.from, link.thickness) - startOffset
    const v = center(link.to, link.thickness) - endOffset
    link.path = `M${x} ${y} C${mid} ${y} ${mid} ${v} ${end} ${v}`
  }
}

/** 布局覆盖整个筛选结果。仅折叠长尾的标签，流量与连接数全部保留。 */
export function buildFlow(rows: Row[], direction: Weight, width: number, height: number) {
  const samples = rows.map(endpoints)
  const app = group('app', samples, rows, direction, Infinity)
  const exit = group('exit', samples, rows, direction, Math.min(5, Math.max(3, Math.floor(height / 66))))
  const host = group('host', samples, rows, direction, Infinity)
  const left = new Map<string, Link>()
  const right = new Map<string, Link>()
  /** 用两端的完整标识作键，域名和节点名即使包含分隔符也不会混淆。 */
  function join(map: Map<string, Link>, from: FlowNode, to: FlowNode, row: Row) {
    const id = JSON.stringify([from.id, to.id])
    let link = map.get(id)
    if (!link) {
      link = { id, from, to, path: '', thickness: 0 }
      map.set(id, link)
    }
    accumulate(link, row, direction)
    return link
  }
  const paths = samples.map((s, i) => {
    const a = app.lookup.get(s.app)!
    const e = exit.lookup.get(s.exit)!
    const h = host.lookup.get(s.host)!
    return { a, e, h, left: join(left, a, e, rows[i]), right: join(right, e, h, rows[i]) }
  })

  // 出口顺序由名称决定，直连固定为青绿色。两侧按主要出口排序以减少交叉。
  const tail = (n: FlowNode) => (n.folded ? 2 : n.column === 'exit' && n.name === 'DIRECT' ? 1 : 0)
  exit.nodes.sort((a, b) => tail(a) - tail(b) || a.id.localeCompare(b.id))
  exit.nodes.forEach((n, i) => {
    n.color =
      n.folded || !n.name
        ? 'var(--weak)'
        : n.name === 'DIRECT'
          ? 'var(--mint)'
          : palette[i % palette.length]
  })
  const primary = new Map<FlowNode, Link>()
  for (const link of [...left.values(), ...right.values()]) {
    const node = link.from.column === 'app' ? link.from : link.to
    const old = primary.get(node)
    if (!old || (link.rate ?? 0) > (old.rate ?? 0)) primary.set(node, link)
  }
  const exitFor = (n: FlowNode) => (n.column === 'app' ? primary.get(n)!.to : primary.get(n)!.from)
  for (const side of [app, host]) {
    side.nodes.sort(
      (a, b) =>
        tail(a) - tail(b) ||
        exit.nodes.indexOf(exitFor(a)) - exit.nodes.indexOf(exitFor(b)) ||
        b.bytes - a.bytes ||
        a.id.localeCompare(b.id),
    )
    for (const n of side.nodes) n.color = exitFor(n).color
  }
  // 为名称和上下行速率各留一行，按完整行分配视口，避免列表末尾只露出半行。
  const dense = Math.max(app.nodes.length, host.nodes.length) * 46 > height
  const rowHeight = height / Math.max(1, Math.floor(height / 40))
  const heights = {
    app: Math.max(height, app.nodes.length * rowHeight),
    host: Math.max(height, host.nodes.length * rowHeight),
    exit: height,
  }
  const sizes = {
    app: Math.min(width * 0.278, 250),
    exit: Math.min(width * 0.21, 182),
    host: Math.min(width * 0.29, 282),
  }
  const groups = { app, exit, host }
  for (const column of columns) {
    const list = groups[column].nodes
    list.forEach((node, i) => {
      node.width = sizes[column]
      node.x =
        column === 'app'
          ? sizes.app / 2
          : column === 'host'
            ? width - sizes.host / 2
            : (width + sizes.app - sizes.host) / 2
      node.y = (heights[column] * (i + 0.5)) / list.length
    })
  }
  const nodes = [...app.nodes, ...exit.nodes, ...host.nodes]
  const peak = exit.nodes.reduce((v, n) => Math.max(v, n.rate ?? 0), 1)
  const branches = new Map<FlowNode, Link[]>()
  for (const link of [...left.values(), ...right.values()]) {
    const node = link.from.column === 'app' ? link.from : link.to
    const links = branches.get(node) ?? []
    links.push(link)
    branches.set(node, links)
  }
  return {
    nodes,
    sizes,
    dense,
    heights,
    branches,
    paths,
    peak,
    columns: { app: app.nodes, exit: exit.nodes, host: host.nodes },
    apps: app.lookup.size,
    exits: exit.lookup.size,
    hosts: host.lookup.size,
  }
}

/** 仅生成可见流带，滚动不重复聚合全部连接。两侧各自的坐标相对于同一出口列。 */
export function visibleFlow(graph: ReturnType<typeof buildFlow>, left: number, right: number) {
  const { columns, heights, branches, dense, peak } = graph
  /** 按实际行高计算可见区，包括两端部分可见的行。 */
  function windowFor(column: 'app' | 'host', scrollTop: number) {
    const list = columns[column]
    const height = heights[column]
    const top = Math.max(0, Math.min(scrollTop, height - heights.exit))
    const step = height / (list.length || 1) || 1
    const start = Math.floor((top + 0.5) / step)
    const end = Math.min(list.length, Math.ceil((top + heights.exit - 0.5) / step))
    const nodes = list.slice(start, end)
    const links = nodes.flatMap((node) => (branches.get(node) ?? []).map((link) => ({ ...link })))
    layoutLinks(links, peak, dense ? 20 : 36, column === 'app' ? top : 0, column === 'host' ? top : 0)
    return { start, end, nodes, links }
  }
  const app = windowFor('app', left)
  const host = windowFor('host', right)
  return {
    app,
    host,
    columns: { app: app.nodes, exit: columns.exit, host: host.nodes },
    links: [...app.links, ...host.links],
  }
}

/** 按完整路径高亮，避免把同一出口上不相关的进程和域名也点亮。 */
export function traceFlow(graph: ReturnType<typeof buildFlow>, id: string) {
  const ids = new Set<string>()
  for (const p of graph.paths) {
    if (p.a.id !== id && p.e.id !== id && p.h.id !== id) continue
    for (const item of [p.a, p.e, p.h, p.left, p.right]) ids.add(item.id)
  }
  return ids
}
