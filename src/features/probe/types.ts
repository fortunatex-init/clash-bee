/** 窗口和采样连接依照同一个归属标识匹配。 */
export interface Application {
  id: string
  name: string
  process: string
  count: number
}

/** 日志补采只确认连接和出口，字节数仅来自实际采样。 */
export interface FlowTotal {
  count: number
  bytes: number
  /** 其中未能采到字节数的连接数。 */
  logOnly: number
}

/** 相同目标的不同路由必须分别展示，链首是实际出口。 */
type Flow = [
  { host: string; chains: string[]; rule: string; payload: string },
  FlowTotal,
]

/** 只有选中应用才提交对应的流向明细，内核未运行时没有实例标识。 */
export interface Reading {
  picker: boolean
  english: boolean
  dark: boolean
  instance?: string
  /** 录制时按实例游标增量返回，与五分钟汇总互斥。 */
  capture?: {
    cursor: number
    sampled: number
    events: RecordedConnection[]
    /** 晚到的快照会取代先前仅从日志观察到的临时连接。 */
    removed: string[]
    interrupted: boolean
  } | null
  report?: { apps: Application[]; processes: string[]; flows: Flow[] } | null
}

/** 内核实际建立的新连接，时间为 Unix 毫秒，链首为出口。 */
export type RecordedConnection = Flow[0] & {
  key: string
  started: number
  network: string
  port?: number | null
}

/** 应用分流只允许主窗口在同一订阅和实例中确认。 */
export interface RoutingRequest {
  id: string
  name: string
  targets: string[]
  profile: string
  instance: string
  observed: { count: number; exits: string[] }
}
