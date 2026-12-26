/** Compatible 是内核按策略组生成的镜像。只按来源过滤，保留名称相同的真实集合。 */
export function proxyProviderEntries<T extends { vehicleType?: string }>(providers: Record<string, T>) {
  return Object.entries(providers)
    .filter(([, info]) => info.vehicleType?.toLowerCase() !== 'compatible')
    .map(([name, info]) => ({ ...info, name }))
}

/** HTTP 和文件集合可以重新读取来源。内联内容随配置加载，单独更新不会改变成员。 */
export function canUpdateProvider(vehicleType?: string) {
  const source = vehicleType?.toLowerCase()
  return source === 'http' || source === 'file'
}
