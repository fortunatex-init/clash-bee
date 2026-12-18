<p align="center">
  <img src="public/bee.svg" width="72" alt="Clash Bee">
</p>

<h1 align="center">Clash Bee</h1>

<p align="center">基于 Mihomo 的桌面代理客户端 · Windows / macOS / Linux</p>

<p align="center">
  <a href="#快速开始">快速开始</a> ·
  <a href="CHANGELOG.md">更新日志</a> ·
  <a href="docs/desktop-acceptance.md#从源码运行">从源码运行</a>
</p>

用 Clash Bee 管理订阅、测试节点延迟，或在流向图中查看每个应用通过哪个出口访问了哪些目标。

![Clash Bee 运行概览，使用演示数据展示实时流量、代理设置和订阅用量](docs/images/overview.png)

## 快速开始

从 [GitHub Releases](https://github.com/fortunatex-init/clash-bee/releases) 下载适合你设备的安装包。当前为 **0.0.1-rc.3 测试版**，请自备订阅链接或 YAML 配置文件。

1. 在「订阅管理」中导入链接、二维码或本地配置文件。
2. 在「代理节点」中展开策略组，测速并选择节点。
3. 在「运行概览」中点击电源按钮。要让支持系统代理的应用使用所选节点，再打开「系统代理」。

客户端版本显示在左上角。在「应用设置 → 客户端更新」中可以关闭自动检查、手动检查更新或切换正式版与预发行版。发现新版本后，点击「立即更新」即可下载、验证签名并安装，完成后会自动重启。rc.1 和 rc.2 用户需先手动安装一次新版本。

关闭窗口后，Clash Bee 默认在托盘继续运行。要完全退出，请在托盘菜单中选择「退出 Clash Bee」。

在「运行概览」右上角点击「服务检测」，可按当前分流规则测试 13 个网站的连通性和响应时间。只有点击检测才会访问相应网站，结果不代表地区或播放权限。

## 查看流量

- **连接管理**　切换到「流向」，查看实时或历史连接。悬停在应用名称上可查看相关进程。
- **流量统计**　按日、周、月查看用量，找出流量最多的应用、域名和节点。

## 许可

客户端和 Windows 独立服务的自有代码采用 [MIT 许可证](LICENSE)。Mihomo 采用 GPLv3，详见[第三方许可说明](THIRD_PARTY_NOTICES.md)。
