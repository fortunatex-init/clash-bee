<p align="center">
  <img src="public/bee.svg" width="64" alt="">
</p>

<h1 align="center">Clash Bee</h1>

<p align="center">
  基于 Mihomo 的桌面代理客户端，实时查看每个应用通过哪个节点访问了哪些网站。
</p>

<p align="center">
  <a href="https://github.com/fortunatex-init/clash-bee/releases/latest"><img src="https://img.shields.io/github/v/release/fortunatex-init/clash-bee?color=245BFF" alt="最新正式版"></a>
  <a href="https://github.com/fortunatex-init/clash-bee/releases"><img src="https://img.shields.io/github/downloads/fortunatex-init/clash-bee/total?color=008875" alt="发布附件下载量"></a>
  <a href="https://github.com/fortunatex-init/clash-bee/actions/workflows/desktop-checks.yml"><img src="https://github.com/fortunatex-init/clash-bee/actions/workflows/desktop-checks.yml/badge.svg?branch=master" alt="三端构建与测试"></a>
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="CHANGELOG.md">更新日志</a> ·
  <a href="docs/desktop-acceptance.md#从源码运行">从源码运行</a>
</p>

<p align="center">
  <strong>下载 v0.0.2</strong> &nbsp;
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-windows-x64.exe">Windows x64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-windows-arm64.exe">Windows ARM64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-macos-arm64.dmg">macOS (Apple Silicon)</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-macos-x64.dmg">macOS (Intel)</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-linux-x64.AppImage">Linux x64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-linux-arm64.AppImage">Linux ARM64</a>
</p>

![实时流向图展示应用、路由出口和目标域名。悬停查看 Steam 进程，再切换下载和上传视图。](docs/images/flow.gif)

**连接管理** 默认显示流向图。悬停查看进程，点击应用或列表中的分流按钮，选择直连、策略组或节点。在「历史」中也能设置分流，新增规则按进程名匹配新连接，不改变历史记录。「分流规则」的来源列可区分配置文件和本地增强。

应用分流只增强当前订阅，在规则模式下优先匹配弹窗列出的进程路径，缺少路径时按进程名匹配。多个应用共用同一个可执行文件时，这条规则也可能匹配其他应用。保存会重载配置，活动连接可能短暂中断。选择「跟随规则」可移除该应用的分流设置。

_动图和截图均使用演示数据。_

## 快速开始

请自备订阅链接或 YAML 配置文件。Clash Bee 不提供代理服务。

1. 打开 **订阅管理**，通过链接、二维码或本地文件导入配置。
2. 在 **代理节点** 中展开策略组，点击测速按钮，对比延迟后选择节点。
3. 在 **运行概览** 点击电源按钮。要让遵循系统代理设置的应用使用当前配置，再打开 **系统代理**。

macOS 安装包未经公证。Linux 用户需先为 AppImage 添加执行权限。可在[发布页](https://github.com/fortunatex-init/clash-bee/releases/latest)查看安装说明和 SHA-256 校验值。

**选择架构**　Intel 和 AMD 的 64 位电脑选 x64，Windows on ARM、Apple 芯片 Mac 和 64 位 ARM Linux 选 ARM64。各版本提供的文件以发布页为准。

**Windows 便携版**　如果发布页提供 `portable.zip`，请完整解压到可写目录，保留 `ClashBee.portable` 标记，运行 `clash-bee.exe`。设置、订阅和历史记录保存在旁边的 `data` 文件夹，与安装版分开。使用 TUN 仍需授权安装系统服务。跨电脑复制时，受 Windows 保护的订阅链接可能需要重新导入。压缩包内的 `LICENSE`、`SOURCE.txt` 和 `licenses` 目录提供许可文本与对应源码说明。

![在一个策略组中批量测试 16 个节点，再从东京 01 切换到香港 01。](docs/images/nodes.gif)

## 查看连接状态和用量

首页显示实时速率、今日用量和订阅配额。点击右上角的主题按钮即可切换外观。

| 浅色模式 | 深色模式 |
| :---: | :---: |
| ![浅色运行概览](docs/images/overview.png) | ![深色运行概览](docs/images/overview-dark.png) |

在 **流量统计** 中按日、周、月查看用量，区分代理和直连流量，找出用量最多的应用、域名和节点。

![按小时查看用量和应用、域名、节点排行。](docs/images/traffic.png)

## 检测常用服务

连接后打开 **运行概览 → 服务检测**，可单独检测或一次检查 18 项服务。只有点击检测才会按当前分流规则发送请求。结果显示收到首次响应的耗时，无法判断地区、账号或播放权限。

![18 项服务的连通性和响应时间逐项显示。](docs/images/services.gif)

## 更新与退出

- **应用设置 → 应用偏好 → 客户端更新** 可切换正式版和预发行版、手动检查更新或关闭自动检查。点击「立即更新」后，客户端会下载更新并校验签名。Windows 安装版会退出客户端并打开安装向导，点击「覆盖安装」后才会在原目录更新。更换目录需先卸载。macOS 和 Linux 会自动安装并重启。
- Windows 便携版请选择「下载 ZIP」。验证并保存后，从托盘退出客户端，将 ZIP 完整解压覆盖到原程序目录，保留 `data` 文件夹。
- 使用 v0.0.1-rc.1 或 v0.0.1-rc.2 的用户需先手动安装一次新版本。
- 如果上次退出时仍在连接，Clash Bee 默认会在启动时尝试重连。在 **应用设置 → 启动与托盘** 中可以关闭自动恢复，选择固定启动页或上次浏览的页面，还可以为内核已启动和未启动两种状态分别选择内置图标或本地图片。
- 关闭窗口后，Clash Bee 默认在托盘继续运行。左键点击托盘图标恢复主窗口，右键打开快捷面板（Linux 在右键菜单中选择 **快捷面板**）。点击面板底部的 **退出 Clash Bee** 可完全退出应用。

## 许可

Clash Bee 客户端和 Windows 独立服务的自有代码采用 [GNU GPL 第 3 版](LICENSE)。对应源码与随包内核说明见 [SOURCE.txt](SOURCE.txt)。Mihomo 同样采用 GPLv3，其他组件保留各自许可，详见[第三方许可说明](THIRD_PARTY_NOTICES.md)。
