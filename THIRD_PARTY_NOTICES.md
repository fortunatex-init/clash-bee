# 第三方许可说明

[Clash Bee](README.md) 的客户端及独立 Windows 服务自有代码采用 [GNU GPL 第 3 版](LICENSE)。对应源码说明见 [SOURCE.txt](SOURCE.txt)。以下组件与数据保留各自的版权和许可条款。本文列出随包资源和直接依赖，实际使用的传递依赖随目标平台与构建选项变化。

## Mihomo 内核

Clash Bee 将 Mihomo 作为独立进程运行。[构建脚本](src-tauri/build.rs) 按目标平台下载上游发布归档，核对 SHA-256 后提取可执行文件。当前版本使用上游预编译文件。

| 项目 | 对应材料 |
| --- | --- |
| 内核版本 | [MetaCubeX/mihomo v1.19.35 发布页](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35) |
| 对应版本源码 | [源码树和构建文件](https://github.com/MetaCubeX/mihomo/tree/v1.19.35) · [源码归档](https://github.com/MetaCubeX/mihomo/archive/refs/tags/v1.19.35.tar.gz) |
| 许可证 | [GNU GPL 第 3 版原文](https://github.com/MetaCubeX/mihomo/blob/v1.19.35/LICENSE) · [仓库内副本](public/licenses/mihomo.txt) |

分发含内核的安装包时，请保留内核的版权、许可及免责声明。通过网络提供二进制下载时，请按 [GPLv3 第 6 节](https://www.gnu.org/licenses/gpl-3.0.html#section6) 在下载处明确说明如何免费取得该二进制对应的完整源码，并核实链接、版本和构建材料。若自行修改或重新构建内核，需提供与实际分发文件对应的源码、修改及必要的构建脚本，不能只引用未修改的上游标签。

## 路由数据

| 文件 | 用途 | 本版本的数据来源 |
| --- | --- | --- |
| `country.mmdb` | 按 IP 匹配地理位置和规则类别 | [MetaCubeX/meta-rules-dat · country.mmdb](https://github.com/MetaCubeX/meta-rules-dat/blob/5a44a8bcba68372f696b0a933b928137620bec17/country.mmdb) |
| `geosite.dat` | 按域名类别匹配规则 | [MetaCubeX/meta-rules-dat · geosite.dat](https://github.com/MetaCubeX/meta-rules-dat/blob/5a44a8bcba68372f696b0a933b928137620bec17/geosite.dat) |

两个文件固定在同一提交，摘要见 [build.rs](src-tauri/build.rs) 的 `geodata()`。[MetaCubeX/meta-rules-dat](https://github.com/MetaCubeX/meta-rules-dat) 仓库采用 [GNU GPL 第 3 版](https://github.com/MetaCubeX/meta-rules-dat/blob/master/LICENSE)。[上游数据说明](https://github.com/MetaCubeX/meta-rules-dat#readme) 列出了所用规则集及增补来源，包括同样采用 [GNU GPL 第 3 版](https://github.com/Loyalsoldier/v2ray-rules-dat/blob/master/LICENSE) 的 [Loyalsoldier/v2ray-rules-dat](https://github.com/Loyalsoldier/v2ray-rules-dat)。这些数据还汇总其他规则源，各来源条款以原项目声明为准。

## 界面、字体和图标

前端版本由 [pnpm-lock.yaml](pnpm-lock.yaml) 锁定。原始许可证和附加声明放在 [public/licenses](public/licenses/)，前端构建时复制到 `dist/licenses/`。

| 组件 | 用途 | 许可与声明 |
| --- | --- | --- |
| Inter variable 5.3.2（Fontsource 包） | 拉丁字符可变字体 | [SIL OFL 1.1，The Inter Project Authors](public/licenses/frontend.txt) |
| @lucide/vue 1.92.0 | 界面图标 | [Lucide 的 ISC 许可及源自 Feather 的图标对应的 MIT 声明](public/licenses/frontend.txt) |
| flag-icons 7.8.0 | 国家和地区标识 | [MIT](public/licenses/flag-icons.txt) |
| jsQR 1.4.0 | 识别订阅二维码 | [Apache-2.0](public/licenses/jsQR.txt) |
| qrcode.vue 3.11.1 | 生成二维码 | [MIT](public/licenses/qrcode.vue.txt) |
| Vue、Vue Router、Pinia、@vueuse/core | 视图、路由、状态与组合式工具 | [MIT](public/licenses/frontend.txt) |
| reka-ui、clsx、tailwind-merge | 界面控件和样式组合 | [MIT，附 reka-ui 的 NOTICE](public/licenses/frontend.txt) |
| class-variance-authority | 组件样式变体 | [Apache-2.0](public/licenses/frontend.txt) |
| @tauri-apps/api | 与桌面后端通信 | [Apache-2.0 或 MIT](public/licenses/frontend.txt) |

连接管理和流量统计中显示的应用图标由客户端在用户设备上读取并缓存。相应应用名称、商标与图标归各自权利人所有。

## Rust 与平台组件

直接依赖见 [客户端清单](src-tauri/Cargo.toml) 和 [服务清单](src-tauri/service/Cargo.toml)，具体版本见 [Cargo.lock](src-tauri/Cargo.lock)。下表按这些版本的包元数据归类，包含构建阶段和特定平台使用的包。表中的“或”表示可选许可，“及”表示同时包含多种许可的材料。

| 许可 | 直接依赖 |
| --- | --- |
| MIT 或 Apache-2.0 | [tauri](https://crates.io/crates/tauri/2.13.1)、tauri-build、tauri-plugin-autostart、tauri-plugin-global-shortcut、tauri-plugin-single-instance、tauri-plugin-updater |
| MIT 或 Apache-2.0 | base64、chrono、core-foundation、dirs、flate2、libc、percent-encoding、png、regex、reqwest、semver、serde、serde_json、sha2、tempfile、toml、uuid、windows、windows-sys、zeroize |
| MIT 或 Apache-2.0 | [keyring 3.6.3](https://crates.io/crates/keyring/3.6.3)（macOS、Linux 系统密钥存储，含 Linux 的 dbus-secret-service [许可声明](public/licenses/keyring.txt)） |
| MIT | gtk、objc2、objc2-foundation、plist、rfd、[rusqlite](https://crates.io/crates/rusqlite/0.37.0)、serde_yaml_ng、tokio、zip |
| Zlib 或 Apache-2.0 或 MIT | objc2-app-kit |
| Apache-2.0 及 ISC | [ring 0.17.14](https://docs.rs/crate/ring/0.17.14/source/) 的许可文件包括 `LICENSE`、`LICENSE-BoringSSL`、`LICENSE-other-bits` |

`rusqlite` 启用了 `bundled`，一同编译的 SQLite 核心由作者置于[公有领域](https://sqlite.org/copyright.html)。Rust 绑定保留自己的许可证。

## 更新依赖或发布安装包时

- 核对构建脚本中的内核版本、数据提交及摘要，同步更新上方的源码链接、[SOURCE.txt](SOURCE.txt) 和随包声明。
- 确认安装包、便携包和发布页都带有 LICENSE、SOURCE.txt、THIRD_PARTY_NOTICES.md 与 licenses 目录。
- 对照最终目标平台的依赖树检查传递依赖、原生库及打包工具带入的资源。可用 `cargo tree --locked --manifest-path src-tauri/Cargo.toml --workspace` 查看当前目标的 Rust 依赖。
- 检查新增或变化的包所附的 LICENSE、COPYRIGHT 和 NOTICE，并在发布物中保留适用的声明。本文是来源索引，不能替代各组件的许可原文。
