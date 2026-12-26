import {
  Activity,
  Database,
  Globe2,
  Network,
  Router,
  ScanSearch,
  Settings2,
  Waypoints,
} from '@lucide/vue'
import { t } from '@/lib/i18n'
import type { FieldId } from '@/types/subscription'

/** 展示条件只读取当前有效选择，不改变隐藏字段的值或跟随状态。 */
export interface SettingModes {
  fakeIp: boolean
  mips: boolean
}

/** 真实 YAML 路径和历史字段分别保存。port 是 HTTP 端口，历史字段 port 表示 mixed-port。 */
export interface Setting {
  path: string
  label: string
  kind: 'flag' | 'number' | 'text' | 'choice' | 'mode' | 'list' | 'map' | 'listeners' | 'tunnels'
  legacy?: FieldId
  choices?: string[]
  visible?: (modes: SettingModes) => boolean
  unit?: string
  example?: string
  warning?: string
  /** 仅说明生效条件或单位，不提供默认覆盖值。 */
  hint?: string
  /** 动态来源字段仅给出跟随说明，不能把某一组的值视为整份订阅的配置。 */
  inherit?: string
  /** 敏感文本按需查看，数字边界与原生端一致。 */
  mask?: boolean
  min?: number
  max?: number
}
/** 同一标题下按显示顺序排列的设置项。 */
interface SettingSection {
  title: string
  fields: Setting[]
}
/** 高级设置导航分组及对应的内容分区。 */
interface SettingGroup {
  key: string
  label: string
  icon: typeof Network
  sections: SettingSection[]
}

/** 字段描述只用于显示和选择编辑器，不提供任何用于覆盖订阅的默认值。 */
function setting(
  path: string,
  label: string,
  kind: Setting['kind'],
  data: Partial<Setting> = {},
): Setting {
  return { path, label, kind, ...data }
}

/** 普通设置保持原有字段名和设置仓库，未提供的代理模式不能隐式改成规则模式。 */
export function ordinarySettings() {
  return [
    setting('mode', t('代理模式', 'Mode'), 'mode', { legacy: 'mode' }),
    setting('mixed-port', t('混合端口', 'Mixed port'), 'number', { legacy: 'port' }),
    setting('tun.enable', t('TUN 模式', 'TUN mode'), 'flag', { legacy: 'tun' }),
  ]
}

/** 分类只影响表单布局。每次保存都仅提交被修改项的路径，保持 DNS、TUN 等各自子项独立。 */
export function advancedSettings(): SettingGroup[] {
  const seconds = t('秒', 's')
  const exposed = t(
    '对外监听时，其他设备可能访问本机服务。请确认监听地址与访问范围。',
    'Other devices may access this service. Check the listen address and allowed networks.',
  )
  const protocols = ['HTTP', 'TLS', 'QUIC'].flatMap((protocol) => [
    setting('sniffer.sniff.' + protocol + '.ports', protocol + t(' 端口', ' ports'), 'list', {
      example: '8080-8880',
    }),
    setting(
      'sniffer.sniff.' + protocol + '.override-destination',
      protocol + t(' 覆盖目的地址', ' override destination'),
      'flag',
    ),
  ])
  return [
    {
      key: 'network',
      label: t('网络', 'Network'),
      icon: Globe2,
      sections: [
        {
          title: t('端口与接口', 'Ports and interfaces'),
          fields: [
            setting('port', t('HTTP 端口', 'HTTP port'), 'number'),
            setting('socks-port', t('SOCKS 端口', 'SOCKS port'), 'number'),
            setting('ipv6', 'IPv6', 'flag', { legacy: 'ipv6' }),
            setting('interface-name', t('出站接口', 'Outbound interface'), 'text'),
          ],
        },
        {
          title: t('局域网访问', 'LAN access'),
          fields: [
            setting('allow-lan', t('允许局域网连接', 'Allow LAN access'), 'flag', { warning: exposed }),
            setting('bind-address', t('绑定地址', 'Bind address'), 'text', {
              example: '127.0.0.1',
              warning: t('仅在允许局域网连接时生效。', 'Only used when LAN access is enabled.'),
            }),
            setting('lan-allowed-ips', t('允许的网段', 'Allowed networks'), 'list', {
              example: '192.168.0.0/16',
            }),
            setting('lan-disallowed-ips', t('拒绝的网段', 'Blocked networks'), 'list', {
              example: '192.168.0.0/16',
            }),
            setting('authentication', t('代理认证', 'Proxy credentials'), 'list', {
              example: t('用户名:密码', 'username:password'),
            }),
            setting('skip-auth-prefixes', t('免认证网段', 'Authentication bypass'), 'list', {
              example: '127.0.0.1/32',
            }),
          ],
        },
      ],
    },
    {
      key: 'dns',
      label: 'DNS',
      icon: Waypoints,
      sections: [
        {
          title: t('解析与缓存', 'Resolver and cache'),
          fields: [
            setting('dns.enable', t('内置 DNS', 'Built-in DNS'), 'flag'),
            setting('dns.listen', t('监听地址', 'Listen address'), 'text', {
              example: '127.0.0.1:1053',
              warning: exposed,
            }),
            setting('dns.ipv6', t('解析 IPv6 地址', 'Resolve IPv6'), 'flag'),
            setting('dns.ipv6-timeout', t('IPv6 等待时间', 'IPv6 wait time'), 'number', {
              unit: t('毫秒', 'ms'),
              hint: t(
                'IPv4 查询结束后等待 IPv6 结果的时间。填 0 时等待 100 毫秒。',
                'Time to wait for IPv6 after the IPv4 lookup. Use 0 for 100 ms.',
              ),
            }),
            setting('dns.cache-algorithm', t('缓存算法', 'Cache algorithm'), 'choice', {
              choices: ['lru', 'arc'],
            }),
            setting('dns.cache-max-size', t('缓存上限', 'Cache capacity'), 'number', {
              unit: t('条', 'entries'),
              hint: t('设为 0 时，每个解析器缓存 4096 条。', 'Use 0 for 4,096 entries per resolver.'),
            }),
          ],
        },
        {
          title: t('解析模式', 'Resolution mode'),
          fields: [
            setting('dns.enhanced-mode', t('增强模式', 'Enhanced mode'), 'choice', {
              choices: ['fake-ip', 'redir-host', 'normal'],
            }),
            // v1.19.35 的 TUN IPv4 地址由此字段派生，没有可独立写入的 tun.inet4-address。
            setting('dns.fake-ip-range', t('Fake-IP IPv4 地址池', 'Fake-IP IPv4 range'), 'text', {
              visible: ({ fakeIp }) => fakeIp,
              example: '198.18.0.1/16',
              hint: t(
                'TUN 网卡沿用这里的 IPv4 地址，网卡前缀固定为 /30。',
                'TUN uses this IPv4 address with a fixed /30 prefix.',
              ),
            }),
            setting('dns.fake-ip-range6', t('Fake-IP IPv6 地址池', 'Fake-IP IPv6 range'), 'text', {
              visible: ({ fakeIp }) => fakeIp,
              example: 'fc00::1/18',
              hint: t(
                '需启用全局 IPv6 和 DNS 的 IPv6 解析。',
                'Requires IPv6 in both Network and DNS settings.',
              ),
            }),
            setting('dns.fake-ip-ttl', t('Fake-IP 应答 TTL', 'Fake-IP response TTL'), 'number', {
              visible: ({ fakeIp }) => fakeIp,
              unit: seconds,
              hint: t('设为 0 时，内核按 1 秒处理。', 'The core treats 0 as 1 second.'),
            }),
            setting(
              'dns.fake-ip-disable-mapping',
              t('禁用真实 IP 映射', 'Disable real IP mapping'),
              'flag',
              {
                visible: ({ fakeIp }) => fakeIp,
                hint: t(
                  '在 Fake-IP 模式下，跳过真实解析结果的 IP 与域名映射。',
                  'In Fake-IP mode, skip IP-to-domain mappings for real DNS answers.',
                ),
              },
            ),
            setting('dns.fake-ip-filter-mode', t('Fake-IP 过滤模式', 'Fake-IP filter mode'), 'choice', {
              visible: ({ fakeIp }) => fakeIp,
              choices: ['blacklist', 'whitelist', 'rule'],
            }),
            setting('dns.fake-ip-filter', t('Fake-IP 过滤规则', 'Fake-IP rules'), 'list', {
              visible: ({ fakeIp }) => fakeIp,
            }),
          ],
        },
        {
          title: t('上游服务器', 'Upstream servers'),
          fields: [
            setting('dns.default-nameserver', t('引导解析服务器', 'Bootstrap servers'), 'list'),
            setting('dns.nameserver', t('主 DNS 服务器', 'Nameservers'), 'list'),
            setting('dns.proxy-server-nameserver', t('代理节点解析', 'Proxy nameservers'), 'list'),
            setting('dns.direct-nameserver', t('直连解析', 'Direct nameservers'), 'list'),
            setting('dns.prefer-h3', t('优先使用 HTTP/3', 'Prefer HTTP/3'), 'flag'),
            setting(
              'dns.respect-rules',
              t('DNS 请求遵循分流规则', 'Route DNS queries by rules'),
              'flag',
            ),
          ],
        },
        {
          title: t('域名解析策略', 'Resolution policies'),
          fields: [
            setting('dns.use-hosts', t('使用订阅 Hosts', 'Use profile hosts'), 'flag'),
            setting('dns.use-system-hosts', t('使用系统 Hosts', 'Use system hosts'), 'flag'),
            setting('dns.nameserver-policy', t('域名解析策略', 'Domain policies'), 'map'),
            setting(
              'dns.proxy-server-nameserver-policy',
              t('代理节点解析策略', 'Proxy policies'),
              'map',
              {
                hint: t('配置代理节点解析服务器后生效。', 'Requires proxy nameservers.'),
              },
            ),
            setting(
              'dns.direct-nameserver-follow-policy',
              t('直连解析遵循域名策略', 'Apply domain policies to direct lookups'),
              'flag',
              {
                hint: t('配置直连解析服务器后生效。', 'Requires direct nameservers.'),
              },
            ),
          ],
        },
        {
          title: t('备用解析与筛选', 'Fallback and filters'),
          fields: [
            setting('dns.fallback', t('备用服务器', 'Fallback servers'), 'list'),
            setting(
              'dns.fallback-lazy-query',
              t('按需查询备用服务器', 'Query fallback servers on demand'),
              'flag',
              {
                hint: t(
                  '仅在需要备用结果时发起查询。',
                  'Wait until a fallback result is needed before querying.',
                ),
              },
            ),
            setting('dns.fallback-filter.geoip', t('使用 GeoIP 判断', 'Filter by GeoIP'), 'flag'),
            setting('dns.fallback-filter.geoip-code', t('国家或地区代码', 'Country code'), 'text', {
              example: 'CN',
            }),
            setting('dns.fallback-filter.geosite', t('域名集合', 'Geosite lists'), 'list'),
            setting('dns.fallback-filter.ipcidr', t('IP 网段', 'IP ranges'), 'list'),
            setting('dns.fallback-filter.domain', t('域名', 'Domains'), 'list'),
          ],
        },
      ],
    },
    {
      key: 'tun',
      label: 'TUN',
      icon: Network,
      sections: [
        {
          title: t('虚拟网卡', 'Virtual interface'),
          fields: [
            setting('tun.device', t('网卡名称', 'Device name'), 'text'),
            setting('tun.stack', t('协议栈', 'Stack'), 'choice', {
              legacy: 'stack',
              choices: ['Mixed', 'System', 'gVisor', 'Mips'],
            }),
            setting('tun.mtu', 'MTU', 'number', { legacy: 'mtu' }),
            setting('tun.inet6-address', t('IPv6 网卡地址', 'Interface IPv6 addresses'), 'list', {
              example: 'fdfe:dcba:9876::1/126',
              hint: t(
                '填写 IPv6 地址和前缀长度。需开启全局 IPv6，且系统支持 IPv6。',
                'Enter IPv6 addresses with prefix lengths. Requires IPv6 in Network settings and on the system.',
              ),
            }),
            setting('tun.loopback-address', t('回环地址', 'Loopback addresses'), 'list', {
              example: '10.0.0.1',
              hint: t(
                '填写单个 IPv4 或 IPv6 地址，不带前缀长度。',
                'Enter individual IPv4 or IPv6 addresses without prefix lengths.',
              ),
            }),
          ],
        },
        {
          title: t('系统 DNS', 'System DNS'),
          fields: [
            setting('tun.dns-mode', t('系统 DNS 模式', 'System DNS mode'), 'choice', {
              choices: ['disabled', 'native', 'hijack'],
              hint: t(
                'disabled 不设置系统 DNS，仍保留下方的劫持规则。native 使用 TUN 解析，hijack 还会按平台处理其他接口的 DNS。',
                'Disabled leaves system DNS unchanged. DNS hijack rules still apply. Native uses TUN for DNS. Hijack also handles other interfaces where supported.',
              ),
            }),
            setting('tun.dns-hijack', t('DNS 劫持', 'DNS hijacking'), 'list', {
              example: 'any:53',
              hint: t(
                '被劫持的 DNS 查询需要开启内置 DNS。',
                'The built-in DNS resolver must be enabled to answer intercepted queries.',
              ),
            }),
          ],
        },
        {
          title: t('传输与转发', 'Transport and forwarding'),
          fields: [
            setting('tun.congestion-controller', t('TCP 拥塞控制', 'TCP congestion control'), 'choice', {
              visible: ({ mips }) => mips,
              choices: ['cubic', 'reno', 'bbr', 'bbr3'],
              hint: t('仅 Mips 协议栈生效。', 'Applies only to the Mips stack.'),
            }),
            setting('tun.udp-timeout', t('UDP 超时', 'UDP timeout'), 'number', {
              visible: ({ mips }) => !mips,
              unit: seconds,
              hint: t('Mips 协议栈不使用此超时值。', 'The Mips stack does not use this timeout.'),
            }),
            setting(
              'tun.endpoint-independent-nat',
              t('端点独立 NAT', 'Endpoint-independent NAT'),
              'flag',
              { visible: ({ mips }) => !mips },
            ),
            setting(
              'tun.disable-icmp-forwarding',
              t('禁用 ICMP 转发', 'Disable ICMP forwarding'),
              'flag',
              {
                hint: t(
                  '关闭转发后，内核仍可能模拟 ping 应答。',
                  'The core can still simulate ping replies when forwarding is disabled.',
                ),
              },
            ),
            setting('tun.icmp-timeout', t('ICMP 超时', 'ICMP timeout'), 'number', {
              unit: seconds,
              hint: t('设为 0 时使用内核默认的 10 秒。', 'Use 0 for the 10-second default.'),
            }),
          ],
        },
        {
          title: t('系统路由', 'Routing'),
          fields: [
            setting('tun.auto-route', t('自动路由', 'Automatic routes'), 'flag'),
            setting(
              'tun.auto-detect-interface',
              t('自动检测出口网卡', 'Detect outbound interface'),
              'flag',
            ),
            setting('tun.strict-route', t('严格路由', 'Strict routing'), 'flag', {
              hint: t('启用自动路由后生效。', 'Requires automatic routes.'),
            }),
            setting('tun.route-address', t('包含网段', 'Included routes'), 'list'),
            setting('tun.route-exclude-address', t('排除网段', 'Excluded routes'), 'list'),
            setting('tun.include-interface', t('包含接口', 'Included interfaces'), 'list'),
            setting('tun.exclude-interface', t('排除接口', 'Excluded interfaces'), 'list'),
          ],
        },
        {
          title: t('规则集合路由 · Linux', 'Rule set routing · Linux'),
          fields: [
            setting('tun.auto-redirect', t('自动重定向', 'Auto-redirect'), 'flag', {
              hint: t(
                '仅 Linux。需先启用自动路由，按规则集合路由还需 nftables。',
                'Linux only. Requires automatic routes. Routing by rule sets also requires nftables.',
              ),
            }),
            setting('tun.route-address-set', t('包含地址集合', 'Included address sets'), 'list', {
              hint: t(
                '自动重定向时，仅接管所选 ipcidr 规则集合内的地址。',
                'With auto-redirect, route only addresses in the selected ipcidr rule sets.',
              ),
            }),
            setting(
              'tun.route-exclude-address-set',
              t('排除地址集合', 'Excluded address sets'),
              'list',
              {
                hint: t(
                  '自动重定向时，绕过所选 ipcidr 规则集合内的地址。',
                  'With auto-redirect, bypass addresses in the selected ipcidr rule sets.',
                ),
              },
            ),
          ],
        },
      ],
    },
    {
      key: 'sniffer',
      label: t('域名嗅探', 'Sniffing'),
      icon: ScanSearch,
      sections: [
        {
          title: t('嗅探行为', 'Sniffing options'),
          fields: [
            setting('sniffer.enable', t('启用嗅探', 'Enable sniffing'), 'flag'),
            setting('sniffer.force-dns-mapping', t('强制嗅探 DNS 映射', 'Force DNS mapping'), 'flag'),
            setting('sniffer.parse-pure-ip', t('嗅探纯 IP 连接', 'Sniff IP-only connections'), 'flag'),
            setting('sniffer.override-destination', t('覆盖目的地址', 'Override destination'), 'flag'),
          ],
        },
        { title: t('按协议嗅探', 'By protocol'), fields: protocols },
        {
          title: t('匹配与排除', 'Matching and exclusions'),
          fields: [
            setting('sniffer.force-domain', t('强制嗅探域名', 'Force domains'), 'list'),
            setting('sniffer.skip-domain', t('跳过的域名', 'Skip domains'), 'list'),
            setting('sniffer.skip-src-address', t('跳过的源网段', 'Skip source networks'), 'list'),
            setting(
              'sniffer.skip-dst-address',
              t('跳过的目标网段', 'Skip destination networks'),
              'list',
            ),
          ],
        },
      ],
    },
    {
      key: 'hosts',
      label: 'Hosts',
      icon: Router,
      sections: [
        {
          title: t('静态解析', 'Static resolution'),
          fields: [setting('hosts', t('域名映射', 'Host mappings'), 'map')],
        },
      ],
    },
    {
      key: 'performance',
      label: t('性能', 'Performance'),
      icon: Activity,
      sections: [
        {
          title: t('连接与进程', 'Connections and processes'),
          fields: [
            setting('tcp-concurrent', t('TCP 并发连接', 'Concurrent TCP'), 'flag'),
            setting('unified-delay', t('统一延迟', 'Unified delay'), 'flag'),
            setting('find-process-mode', t('进程识别模式', 'Process matching'), 'choice', {
              choices: ['off', 'strict', 'always'],
            }),
            setting('log-level', t('日志级别', 'Log level'), 'choice', {
              choices: ['silent', 'error', 'warning', 'info', 'debug'],
            }),
          ],
        },
        {
          title: t('入站连接', 'Inbound connections'),
          fields: [
            setting('inbound-tfo', t('入站 TCP 快速打开', 'Inbound TCP Fast Open'), 'flag', {
              hint: t('需操作系统支持 TCP Fast Open。', 'Requires OS support for TCP Fast Open.'),
            }),
            setting('inbound-mptcp', t('入站多路径 TCP', 'Inbound Multipath TCP'), 'flag', {
              hint: t('需操作系统支持 MPTCP。', 'Requires OS support for MPTCP.'),
            }),
          ],
        },
        {
          title: t('连接保活', 'Keep-alive'),
          fields: [
            setting('disable-keep-alive', t('禁用连接保活', 'Disable keep-alive'), 'flag'),
            setting('keep-alive-idle', t('空闲等待', 'Idle timeout'), 'number', { unit: seconds }),
            setting('keep-alive-interval', t('探测间隔', 'Probe interval'), 'number', { unit: seconds }),
          ],
        },
        {
          title: t('外部资源请求', 'Resource requests'),
          fields: [
            setting('global-ua', t('全局 User-Agent', 'Global User-Agent'), 'text', {
              hint: t(
                '内核发起的 HTTP 请求未单独设置 User-Agent 时使用。',
                'Used for core HTTP requests without a custom User-Agent.',
              ),
            }),
            setting('etag-support', t('启用 ETag 校验', 'Use ETag validation'), 'flag', {
              hint: t(
                '服务器支持时，跳过未变化的文件。',
                'Skip unchanged files when the server supports ETags.',
              ),
            }),
          ],
        },
      ],
    },
    {
      key: 'geo',
      label: 'GEO',
      icon: Database,
      sections: [
        {
          title: t('地理数据', 'Geographic data'),
          fields: [
            setting('geodata-mode', t('使用 GeoIP DAT 格式', 'Use GeoIP DAT format'), 'flag'),
            setting('geodata-loader', t('数据加载器', 'Data loader'), 'choice', {
              choices: ['standard', 'memconservative'],
            }),
            setting('geosite-matcher', t('域名匹配器', 'Geosite matcher'), 'choice', {
              choices: ['succinct', 'mph'],
            }),
            setting('geo-auto-update', t('自动更新 GEO', 'Auto-update GEO'), 'flag'),
            setting('geo-update-interval', t('自动更新间隔', 'Update interval'), 'number', {
              unit: t('小时', 'h'),
            }),
          ],
        },
        {
          title: t('下载地址', 'Download URLs'),
          fields: ['geoip', 'geosite', 'mmdb', 'asn'].map((name) =>
            setting('geox-url.' + name, name.toUpperCase(), 'text', { example: 'https://' }),
          ),
        },
      ],
    },
    {
      key: 'other',
      label: t('其他', 'Other'),
      icon: Settings2,
      sections: [
        {
          title: t('内核数据持久化', 'Core data persistence'),
          fields: [
            setting(
              'profile.store-selected',
              t('内核记忆策略组选择', 'Remember group selections in Mihomo'),
              'flag',
            ),
            setting(
              'profile.store-fake-ip',
              t('保留 Fake-IP 映射', 'Persist Fake-IP mappings'),
              'flag',
              {
                visible: ({ fakeIp }) => fakeIp,
              },
            ),
          ],
        },
        {
          title: t('网络时间 · NTP', 'Network time · NTP'),
          fields: [
            setting('ntp.enable', t('启用 NTP', 'Enable NTP'), 'flag'),
            setting('ntp.server', t('时间服务器', 'Time server'), 'text'),
            setting('ntp.port', t('服务器端口', 'Server port'), 'number'),
            setting('ntp.interval', t('同步间隔', 'Sync interval'), 'number', {
              unit: t('分钟', 'min'),
            }),
            setting('ntp.dialer-proxy', t('出站代理', 'Outbound proxy'), 'text'),
          ],
        },
        {
          title: t('入站与转发', 'Inbound and forwarding'),
          fields: [
            setting('listeners', t('入站监听器', 'Inbound listeners'), 'listeners', {
              warning: exposed,
            }),
            setting('tunnels', t('流量隧道', 'Traffic tunnels'), 'tunnels', { warning: exposed }),
          ],
        },
      ],
    },
  ]
}
