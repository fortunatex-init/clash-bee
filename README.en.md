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
  <strong>Download v0.0.2</strong> &nbsp;
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-windows-x64.exe">Windows x64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-windows-arm64.exe">Windows ARM64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-macos-arm64.dmg">macOS (Apple Silicon)</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-macos-x64.dmg">macOS (Intel)</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-linux-x64.AppImage">Linux x64</a> ·
  <a href="https://github.com/fortunatex-init/clash-bee/releases/download/v0.0.2/Clash-Bee-0.0.2-linux-arm64.AppImage">Linux ARM64</a>
</p>

![Live traffic by app, route and destination. Hovering over Steam reveals its processes before the view switches between download and upload.](docs/images/flow-en.gif)

**Connections** opens in Flow view. Hover over an app to see its processes. Click the app or the routing button in List view to choose a direct connection, a group or a proxy. Rules added from **History** match new connections by process name and leave past records intact. The **Source** column in Rules identifies local overrides and profile rules.

App routing applies to the current profile in Rule mode. It gives the process paths shown in the dialog priority and uses process names when paths are unavailable. Apps sharing an executable may match the same rule. Saving reloads the configuration and may briefly interrupt connections. Select **Follow rules** to remove the override for that app.

_All demos and screenshots use sample data._

## Quick start

Bring your own subscription or YAML configuration. Clash Bee does not provide a proxy service.

1. Open **Subscriptions** and import a link, QR code or local file.
2. In **Proxies**, expand a group, test latency and select a node.
3. Click the power button in **Overview**. Enable **System proxy** to route apps that follow your system proxy settings.

The macOS build is not notarized. On Linux, mark the AppImage as executable before opening it. See the [release page](https://github.com/fortunatex-init/clash-bee/releases/latest) for installation notes and SHA-256 checksums.

**Architecture** — Choose x64 for 64-bit Intel and AMD systems. Choose ARM64 for Windows on ARM, Apple silicon and 64-bit ARM Linux. Available packages vary by release.

**Portable Windows builds** — When a release includes a `portable.zip`, extract it to a writable folder, keep the `ClashBee.portable` marker and run `clash-bee.exe`. The adjacent `data` folder holds settings, profiles and history separately from the installed version. TUN still requires permission to install a system service. Windows-protected subscription URLs may need to be reimported after moving to another computer. The archive also includes `LICENSE`, `SOURCE.txt` and the `licenses` folder with the license texts and corresponding source notice.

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

- In **Settings → Preferences → Client updates**, choose stable or prerelease builds, check manually or turn off automatic checks. **Update now** downloads the update and verifies its signature. On installed Windows builds, Clash Bee exits and opens setup. Select **Replace** to update in the existing folder. To change folders, uninstall first. On macOS and Linux, the app installs the update and restarts automatically.
- For portable Windows builds, select **Download ZIP**. Once the file is verified and saved, quit Clash Bee from the tray and extract the archive over the existing program folder. Keep the `data` folder.
- Users on v0.0.1-rc.1 or v0.0.1-rc.2 need to install a newer build manually once.
- By default, Clash Bee tries to reconnect only if it was connected when you quit. In **Settings → Startup and tray**, you can turn off automatic reconnection, choose a fixed startup page or the last page you visited, and pick a built-in icon or local image for each core state.
- Closing the window keeps the app running in the tray by default. Left-click the tray icon to show the main window. Right-click to open the quick panel (on Linux, select **Quick panel** from the menu). Choose **Quit Clash Bee** at the bottom of the panel to exit the app.

## License

The original code for the Clash Bee client and the standalone Windows service is licensed under the [GNU GPL version 3](LICENSE). See [SOURCE.txt](SOURCE.txt) for corresponding source and the bundled core notice. Mihomo is also licensed under GPLv3. Other components keep their own licenses; see [Third-party notices](THIRD_PARTY_NOTICES.md).
