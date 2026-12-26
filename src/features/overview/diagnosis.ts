import { t } from '@/lib/i18n'

/** 五项检查各自独立，可单独重测。 */
export const checks = ['dns', 'ports', 'system', 'tun', 'service'] as const
export type Check = typeof checks[number]
export type Tone = 'ok' | 'issue' | 'skipped' | 'unknown' | 'pending' | 'idle'

/** 仅接收端口号、用途和检查结果，不展示系统代理地址、网卡名或 DNS 应答。 */
interface Port {
  kind: string
  port: number
  state: 'ready' | 'occupied' | 'missing' | 'unknown'
}
export interface Report {
  state: string
  running?: boolean
  port?: number
  ports?: Port[]
  ms?: number
  code?: number
  error?: string
}

/** 使用明确的设置目标，避免 HTTP 端口与旧字段 port（混合端口）混淆。 */
function result(tone: Tone, message: string, detail = '', field = '') {
  return { tone, message, detail, field }
}

/** 保留所有端口的检查明细，摘要和设置入口优先指向异常端口。 */
function portReport(rows: Port[], running: boolean, tun: boolean) {
  const kinds: Record<string, string> = {
    port: 'HTTP', 'mixed-port': t('混合', 'Mixed'), 'socks-port': 'SOCKS', dns: 'DNS',
    listeners: t('监听器', 'Listener'), tunnels: t('隧道', 'Tunnel'),
  }
  const states = {
    ready: running ? t('监听中', 'Listening') : t('可用', 'Available'),
    missing: t('未监听', 'Not listening'),
    occupied: t('已占用', 'In use'),
    unknown: t('无法确认', 'Unverified'),
  }
  const label = (p: Port) => [kinds[p.kind], p.port || '', states[p.state]].filter(Boolean).join(' ')
  const issue = rows.find(p => p.state === 'occupied' || p.state === 'missing')
  const primary = issue ?? rows.find(p => p.state === 'unknown') ?? rows[0]
  if (!primary) return tun
    ? result('skipped', t('仅使用 TUN，无需代理端口', 'TUN only. No proxy port required.'))
    : result('issue', t('没有启用代理端口', 'No proxy port enabled'),
        t('请配置混合端口或启用 TUN。', 'Configure a mixed port or enable TUN.'), 'mixed-port')
  const details = rows.map(label).join(' · ')
  const field = primary.kind === 'dns' ? 'dns.listen' : primary.kind
  if (issue) return result('issue', label(issue), details + '。' + (running
    ? t('请检查监听地址和内核日志。', 'Check the listen address and core logs.')
    : t('请更换冲突端口或关闭占用它的程序。', 'Change the port or close the program using it.')), field)
  if (primary.state === 'unknown') return result('unknown', label(primary), details, field)
  return result('ok', rows.length === 1 ? label(primary) : t(
    rows.length + (running ? ' 个端口正在监听' : ' 个端口可用'),
    rows.length + (running ? ' ports listening' : ' ports available'),
  ), details, field)
}

/** 未启用、无需使用或缺少权限分别呈现。只有能确认的故障才计入异常。 */
export function describe(item: Check, data: Report, system: boolean, tun: boolean) {
  const { state, running, port } = data
  if (data.error) return result('unknown', data.error, t('请检查内核和系统状态后重试。', 'Check the core and system status, then retry.'))
  if (state === 'offline') return result('skipped', t('内核未运行，启动内核后可检查', 'Start the core to run this check.'))
  if (state === 'noProfile') return result('skipped', t('请先选择订阅', 'Select a profile first.'))
  if (state === 'invalid') return result('issue', t('无法读取有效的监听配置', 'Invalid listener configuration'),
    t('请检查订阅与本地增强中的端口及监听地址。', 'Review the profile and local listener overrides.'))
  switch (item) {
    case 'dns':
      if (state === 'disabled') return result('skipped', t('未启用内置 DNS', 'Built-in DNS is off'))
      if (state === 'resolved') return result('ok', t('解析正常', 'Resolved') + ' · ' + (data.ms || '<1') + ' ms',
        t('当前内核返回了 example.com 的 A 记录，Fake-IP 应答也视为有效。', 'The core returned an A record for example.com. Fake-IP answers are valid.'))
      if (state === 'noAnswer') return result('issue', t('未获得有效 A 记录', 'No valid A record'),
        'example.com · RCODE ' + (data.code ?? '—') + ' · ' + t('请检查 DNS 上游及解析规则。', 'Check DNS upstreams and policies.'))
      break
    case 'ports':
      return portReport(data.ports ?? [], !!running, tun)
    case 'system':
      // 自动选路也可能回退到手动代理。停机时只要一个协议仍指向本机端口，就提示核查。
      if (!running && (state === 'automaticWithLocal' || state === 'partial')) {
        return result('issue', t('内核已停止，手动代理仍指向端口 ', 'Core stopped but a manual proxy still points to port ') + port,
          t('请核对 Windows 的 HTTP 和 HTTPS 手动代理设置，确认该端口是否仍由其他程序使用。', 'Check the manual HTTP and HTTPS proxy settings in Windows and whether another app uses this port.'))
      }
      // dconf 只能核对桌面配置，无法证明各应用会采用它。停机后仍应提示残留端口。
      if (state === 'dconfMatched' && running) return result('unknown',
        t('dconf 已指向本机端口 ', 'dconf points to local port ') + port,
        t('部分应用不读取 dconf，仍可能直连。请在连接管理中核对实际流量。', 'Apps that ignore dconf may still connect directly. Check actual traffic in Connections.'))
      if (state === 'matched' || state === 'dconfMatched') return running
        ? result('ok', t('已指向本机端口 ', 'Points to local port ') + port, t('系统 HTTP 和 HTTPS 代理均指向本机代理入口。', 'HTTP and HTTPS point to the local proxy.'))
        : result('issue', t('内核已停止，系统代理仍指向端口 ', 'Core stopped but proxy still points to port ') + port,
            t('请在系统设置中核对该端口是否由其他程序使用。', 'Check whether another app is using this port.'))
      if (running && system && !port) return result('issue', t('没有可用的 HTTP 入口', 'No HTTP endpoint'),
        t('请启用监听本机回环地址的混合或 HTTP 端口。', 'Enable a loopback mixed or HTTP port.'), 'mixed-port')
      // Windows 的自动设置可按目标选路。只有运行中要求接管时才将偏差计为异常。
      if (state === 'autoDetect' || state === 'pac' || state === 'automaticWithManual' || state === 'automaticWithLocal') {
        const label = state === 'autoDetect' ? t('手动代理已关闭，自动检测已开启', 'Manual proxy is off, automatic detection is on')
          : state === 'pac' ? t('手动代理已关闭，已启用 PAC 脚本', 'Manual proxy is off, a PAC script is enabled')
          : t('自动配置和手动代理均已开启', 'Automatic and manual proxy settings are both enabled')
        return system && running
          ? result('issue', label, t('系统代理设置与 Bee 的接管配置不一致，请检查 Windows 代理设置。', 'The proxy settings differ from Bee’s configuration. Check Windows proxy settings.'))
          : result('skipped', label, t('Windows 可能根据访问地址选择代理。可在连接管理中核对实际流量。', 'Windows may choose a proxy per destination. Check traffic in Connections.'))
      }
      if (state === 'partial') return result(system && running ? 'issue' : 'skipped',
        t('仅部分协议指向本机端口 ', 'Only some protocols point to local port ') + port,
        t('请核对 Windows 的 HTTP 和 HTTPS 手动代理设置。', 'Check the manual HTTP and HTTPS proxy settings in Windows.'))
      if (state === 'other') return result(system && running ? 'issue' : 'skipped',
        t('系统代理指向其他地址', 'System proxy points elsewhere'),
        t('请检查系统代理设置及其他代理程序。诊断不会接管代理。', 'Review proxy settings and other proxy apps. This check never takes over.'))
      if (state === 'off') return running && system
        ? result('issue', t('已要求接管，系统代理仍关闭', 'System proxy did not turn on'), t('核对系统代理开关和桌面权限。', 'Check the proxy switch and desktop permissions.'))
        : result('skipped', system ? t('系统代理将在内核启动后生效', 'System proxy takes effect when the core starts') : t('系统代理已关闭', 'System proxy is off'))
      return result('unknown', t('无法核对系统代理', 'Cannot verify system proxy'),
        t('自动代理或桌面权限可能影响读取。Linux 通过 gsettings 或 dconf 检查桌面代理。', 'Automatic proxy settings or permissions may prevent verification. Linux checks the desktop proxy via gsettings or dconf.'))
    case 'tun':
      if (state === 'off') return result('skipped', t('未启用 TUN 模式', 'TUN is off'))
      if (state === 'up') return result('ok', t('内核已启用 TUN，虚拟网卡已开启', 'TUN and its interface are up'))
      if (state === 'unverified') return result('unknown', t('内核已启用 TUN，无法核对网卡', 'TUN is on. Interface unverified.'),
        t('请检查接口名称与系统权限。', 'Check the interface name and permissions.'))
      if (state === 'down' || state === 'mismatch') return result('issue',
        state === 'down' ? t('虚拟网卡未开启', 'Interface is down') : t('内核状态与 TUN 配置不一致', 'TUN state differs from configuration'),
        t('请核对 TUN 设置、系统权限和内核日志。', 'Review TUN settings, system permissions and core logs.'))
      break
    case 'service':
      if (state === 'idleCore') return result('skipped', t('内核未运行', 'Core is stopped'))
      if (state === 'responsive') return result('ok', t('内核控制器响应正常', 'Core controller is responding'))
      if (state === 'running') return result('ok', t('TUN 系统服务运行中', 'TUN service is running'))
      if (['absent', 'stopped', 'update'].includes(state)) {
        const status = state === 'absent' ? t('未安装', 'Not installed') : state === 'stopped' ? t('已停止', 'Stopped') : t('待更新', 'Update required')
        return result(tun ? 'issue' : 'skipped', status + (tun ? '' : t(' · 当前无需 TUN 服务', ' · TUN service not required')),
          tun ? t('请在高级设置中检查 TUN 系统服务。', 'Check the TUN service in Advanced settings.') : '')
      }
  }
  return result('unknown', t('无法确认当前状态', 'Status unavailable'))
}
