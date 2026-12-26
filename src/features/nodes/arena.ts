/** 单轮结果与首页相同，收到 HTTP 拒绝时保留状态码，不能当作可用服务。 */
export type Attempt = { status: number; ms: number } | { error: 'timeout' | 'unreachable' }

/** 一个节点对一个服务的三轮样本。只有可达的中位数能参与排名。 */
export interface Cell {
  rounds: Attempt[]
  ms?: number
  spread?: number
  failure?: string
}

/** 节点级错误独立保留，无法启动隔离内核不能冒充网络超时。 */
export interface Score {
  name: string
  cells: Cell[]
  reached: number
  average?: number
  spread?: number
  error?: string
}

/** 将失败轮次排在有效耗时之后，避免只成功一次的节点凭一次快响应胜出。 */
export function summarize(rounds: Attempt[]): Cell {
  const values = rounds.flatMap(v => 'status' in v && v.status < 400 ? [v.ms] : []).sort((a, b) => a - b)
  const ms = values[1]
  const spread = values.length === 3 ? values[2] - values[0] : undefined
  const refused = rounds.find(v => 'status' in v && v.status >= 400)
  const failure = refused && 'status' in refused ? 'HTTP ' + refused.status
    : rounds.some(v => 'error' in v && v.error === 'unreachable') ? 'unreachable' : 'timeout'
  return { rounds, ms, spread, failure: ms == null ? failure : undefined }
}

/** 平均值只使用有对应测量值的服务，不把缺测当作零毫秒。 */
function mean(values: (number | undefined)[]) {
  const valid = values.filter(v => v != null)
  return valid.length ? Math.round(valid.reduce((a, b) => a + b, 0) / valid.length) : undefined
}

/** 平均波动是三轮都可达的各服务极差的均值。 */
export function score(name: string, rounds: Attempt[][] = [], error?: string): Score {
  const cells = rounds.map(summarize)
  return {
    name, cells, error,
    reached: cells.filter(c => c.ms != null).length,
    average: mean(cells.map(c => c.ms)),
    spread: mean(cells.map(c => c.spread)),
  }
}

/** 先按选中服务排序，同值或都不可达时按综合表现排序，完全相同保留用户顺序。 */
export function rank(rows: Score[], column: number) {
  return [...rows].sort((a, b) =>
    (a.cells[column]?.ms ?? Infinity) - (b.cells[column]?.ms ?? Infinity) ||
    b.reached - a.reached || (a.average ?? Infinity) - (b.average ?? Infinity),
  )
}

/** 沿用表格的排序和并列顺序。单项未达的节点不颁奖，零毫秒仍是有效成绩。 */
export function podium(rows: readonly Score[], column: number) {
  return rows.slice(0, 3).flatMap(row => {
    const ms = column < 0 ? row.average : row.cells[column]?.ms
    return ms == null ? [] : [{ ...row, ms }]
  })
}
