<p align="center">
  <img src="public/bee.svg" width="64" alt="">
</p>

<h1 align="center">Clash Bee</h1>

<p align="center">
  A desktop proxy client powered by Mihomo. See which apps connect to which sites and how their traffic gets there.
</p>

<p align="center">
  <a href="https://github.com/fortunatex-init/clash-bee/releases/latest"><img src="https://img.shields.io/github/v/release/fortunatex-init/clash-bee?color=245BFF" alt="Latest release"></a>
  <a href="https://github.com/fortunatex-init/clash-bee/releases"><img src="https://img.shields.io/github/downloads/fortunatex-init/clash-bee/total?color=008875" alt="Release asset downloads"></a>
  <a href="https://github.com/fortunatex-init/clash-bee/actions/workflows/desktop-checks.yml"><img src="https://github.com/fortunatex-init/clash-bee/actions/workflows/desktop-checks.yml/badge.svg?branch=master" alt="Desktop checks"></a>
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="docs/desktop-acceptance.md#从源码运行">Build from source</a>
</p>

<p align="center">
  <strong>Download v0.0.1</strong> &nbsp;
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.1/Clash-Bee-0.0.1-windows-x64.exe">Windows x64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.1/Clash-Bee-0.0.1-macos-arm64.dmg">macOS (Apple Silicon)</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.1/Clash-Bee-0.0.1-linux-x64.AppImage">Linux x64</a>
</p>

![Live traffic by app, route and destination. Hovering over Steam reveals its processes before the view switches between download and upload.](docs/images/flow-en.gif)

Open **Connections → Flow**. Hover over an app to see its processes, or click it to keep its connections highlighted. Switch to **History** to revisit past connections.

_All demos and screenshots use sample data._

## Quick start

Bring your own subscription or YAML configuration. Clash Bee does not provide a proxy service.

1. Open **Subscriptions** and import a link, QR code or local file.
2. In **Proxies**, expand a group, test latency and select a node.
3. Click the power button in **Overview**. Enable **System proxy** to route apps that follow your system proxy settings.

The macOS build is not notarized. On Linux, mark the AppImage as executable before opening it. See the [release page](https://github.com/fortunatex-init/clash-bee/releases/latest) for installation notes and SHA-256 checksums.

![Testing 16 nodes in one group and switching from Tokyo 01 to Hong Kong 01.](docs/images/nodes-en.gif)

## Monitor your connection

Overview shows live speeds, daily usage and your subscription quota. Use the theme button in the upper right to switch modes.

| Light mode | Dark mode |
| :---: | :---: |
| ![Overview in light mode](docs/images/overview-en.png) | ![Overview in dark mode](docs/images/overview-dark-en.png) |

In **Traffic**, compare direct and proxied traffic by day, week or month. The rankings show which apps, domains and nodes used the most data.

![Hourly traffic and rankings by app, domain and node.](docs/images/traffic-en.png)

## Check service connectivity

Once connected, open **Overview → Service checks**. Test one service or all 18. Checks run only on request and follow your routing rules. They measure time to the first response and do not test regional, account or playback access.

![Connectivity and response times appear as each of the 18 checks finishes.](docs/images/services-en.gif)

## Updates and tray behavior

- In **Settings → Client updates**, choose stable or prerelease builds, check manually or turn off automatic checks. **Update now** downloads the update, verifies its signature, installs it and restarts the app. Users on rc.1 or rc.2 need to install a newer build manually once.
- Closing the window keeps the app running in the tray by default. Choose **Quit Clash Bee** from the tray menu to exit.

## License

The original code for the client and the standalone Windows service is licensed under the [MIT License](LICENSE). Mihomo is licensed under GPLv3. See [Third-party notices](THIRD_PARTY_NOTICES.md).
