import type { ProxyGroup, ProxyNode } from '@/types/subscription'

/** 内置操作和组名不能被计入节点或发送给延迟测试。判断看原名，不排除用户自定义的 direct 类型节点。 */
export const builtins: Record<string, string> = {
  DIRECT: '直连',
  REJECT: '拒绝',
  PASS: '跳过',
  'PASS-RULE': '跳过',
  'REJECT-DROP': '丢弃',
  COMPATIBLE: '兼容',
}

/** 静态配置顺序不变。追加同一订阅的动态节点时按完整名称去重，重名项优先保留订阅中声明的节点。 */
export function mergeNodes(
  nodes: readonly ProxyNode[],
  runtime: readonly ProxyNode[],
  groups: readonly ProxyGroup[],
) {
  const groupNames = new Set(groups.map((g) => g.name))
  const indexed = new Map<string, ProxyNode>()
  for (const list of [nodes, runtime]) {
    for (const node of list) {
      if (
        !node.name ||
        indexed.has(node.name) ||
        groupNames.has(node.name) ||
        node.name === 'GLOBAL' ||
        Object.hasOwn(builtins, node.name)
      )
        continue
      indexed.set(node.name, node)
    }
  }
  // 运行内核对静态节点也会提供探测记录。只合并相同来源的状态，不能使用同名集合的结果。
  for (const live of runtime) {
    const node = indexed.get(live.name)
    if (
      node &&
      node !== live &&
      !live.provider &&
      !node.provider &&
      (live.delay != null || live.alive != null)
    ) {
      indexed.set(live.name, { ...node, alive: live.alive, delay: live.delay })
    }
  }
  return indexed
}

/** 递归收集本组和被引用组的实际节点，跳过内置动作、未加载成员、重复引用和循环。 */
export function testTargets(groups: readonly ProxyGroup[], nodes: ReadonlyMap<string, ProxyNode>) {
  const indexed = new Map(groups.map((g) => [g.name, g]))
  const targets = new Map<string, string[]>()
  for (const group of groups) {
    const result = new Set<string>()
    const visited = new Set<string>()
    const stack = [group]
    while (stack.length) {
      const next = stack.pop()!
      if (visited.has(next.name)) continue
      visited.add(next.name)
      for (const name of next.proxies) {
        if (nodes.has(name)) result.add(name)
        else if (indexed.has(name)) stack.push(indexed.get(name)!)
      }
    }
    targets.set(group.name, [...result])
  }
  return targets
}
