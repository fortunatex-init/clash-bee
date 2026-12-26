# Clash Bee 开发与桌面验收

## 从源码运行

项目使用 Vue 3、TypeScript、Tauri 2 和 Rust。建议使用与[桌面检查工作流](../.github/workflows/desktop-checks.yml)一致的 Node.js 24、Rust stable 和 [package.json](../package.json) 指定的 pnpm 12.16.1。

先按 [Tauri 2 环境准备指南](https://v2.tauri.app/start/prerequisites/) 安装对应平台的工具。Windows 需要 Microsoft C++ 构建工具和 WebView2，macOS 需要 Xcode 命令行工具。Linux 的 WebKitGTK、托盘和快捷键相关依赖可参考工作流中的 Ubuntu 安装步骤。

在仓库根目录执行以下命令。

```sh
pnpm install --frozen-lockfile
cargo fetch --locked --manifest-path src-tauri/Cargo.toml
pnpm run tauri dev
```

首次构建会从 GitHub 下载 [build.rs](../src-tauri/build.rs) 指定的 Mihomo 和 GEO 数据，校验 SHA-256 后缓存在 `src-tauri/target/`。浏览器调试可运行 `pnpm run dev`，开发桥会启动 Rust 后端，默认与桌面版共用本机数据。需要隔离时请参考[隔离启动](#隔离启动)。

### 检查与打包

```sh
pnpm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm run tauri build -- --locked
```

第一条命令检查类型并构建前端，最后一条在当前平台构建桌面安装包，默认输出到 `src-tauri/target/release/bundle/`。Windows 如只需 NSIS 安装包，可运行 `pnpm run tauri build --bundles nsis -- --locked`。

Windows 首次启用 TUN 时，应用可能请求安装独立服务。打包流程会构建并签名该服务。首次 Windows 构建生成的 `src-tauri/service/release.key` 用于保持发布身份，请单独备份，切勿提交到仓库或放入安装包。详细的服务兼容条件见 [Windows 独立服务与发布](#windows-独立服务与发布)。

## GitHub 预发行版与正式版

标签发布时，macOS ARM64 只申请一台机器。在「Desktop release」的「Package · macos-arm64」中先运行隔离测试，再构建并检查 DMG。测试未通过或被跳过时，该任务不会提供新的发布包。其余五个平台仍通过「Desktop checks」并行检查。单独手动运行「Desktop checks」时仍覆盖六个平台。

推送与当前版本匹配的 `vX.Y.Z` / `vX.Y.Z-rc.N` 标签后，[Desktop checks](../.github/workflows/desktop-checks.yml) 和 [Desktop release](../.github/workflows/release.yml) 会一起启动。也可在 Actions 中手动运行这两项。手动发布会在发布时为仍处于 `master` 顶端的提交创建标签。发布只收录同一提交已经通过检查的平台。某一端检查或打包失败时，其余已就绪平台仍会先发布；已上传的安装包不会被替换。缺失平台会在后续重试成功后自动补进同一发布页。完整版本不会被覆盖。平时推送到 `master` 不会启动六端检查。

发布任务生成 Windows、macOS 和 Linux 的 x64 与 ARM64 安装包，Windows 另提供便携 ZIP，并写入 `latest.json` 和 SHA-256 校验文件。部分发布时，下载表和更新清单只包含已经上传的平台。正式版在附件齐全前不会标为 Latest。Windows 服务使用仓库 Secret `CLASH_BEE_SERVICE_KEY` 中独立生成的 32 字节签名种子（Base64），与本地调试身份分离。切勿将本机密钥上传到仓库。该签名只校验服务与客户端的配对关系，不替代操作系统代码签名。

## 自动检查范围

[Desktop checks](../.github/workflows/desktop-checks.yml) 在推送版本标签或手动触发时运行，触发方式与 Desktop release 相同。六台 GitHub 托管机分别使用 Windows、macOS 和 Ubuntu 24.04 的 x64 与 ARM64 原生工具链，任一平台失败时其余平台继续检查。检查或发布失败后，[Desktop retry](../.github/workflows/desktop-retry.yml) 会自动重跑未完成任务，同一提交最多再试数次。

工作流按锁文件安装依赖，执行 Tauri 调试构建、检查客户端与 Mihomo 文件和 Unix 执行权限，并在测试目录运行 Rust 测试。前端类型检查和 Vite 构建由 Tauri 的 `beforeBuildCommand` 触发。首次构建需要下载 `build.rs` 锁定的内核和 GEO 文件。若下载或摘要校验失败，先查网络与发布资产，保留校验。

Desktop checks 不启动桌面窗口，不生成安装包。以下均为待执行的人工验收，按平台记录提交、系统版本、架构、桌面环境、结果和脱敏错误。未执行的项目标为“未测”。

## Windows 独立服务与发布

Windows 安装包通过 `beforeBundleCommand` 构建 `src-tauri/service`，随客户端分发 `ClashBeeService.exe`、`ClashBeeService.sig` 和 `mihomo.exe`。安装包和便携包同时带上 `LICENSE`、`SOURCE.txt`、`THIRD_PARTY_NOTICES.md` 和 `licenses` 目录。使用 `--no-bundle` 的调试构建若要检查这组文件，构建后在仓库根目录执行 `node src-tauri/service/bundle.mjs --debug`。只运行客户端、浏览器预览或 Rust 测试无需安装服务。

首次构建会创建本地发布密钥 `src-tauri/service/release.key`。它由 Git 忽略，不能提交、打包或交给普通客户端。保管好密钥并单独备份，换发布机器时在构建前恢复同一密钥。CI 使用临时密钥。签名用于应用与服务之间的身份校验，与 Windows 安装包的代码签名分开。

仅修改界面和普通客户端逻辑时，保持服务版本和管道协议不变。发布需要替换已安装服务的修复时，提升 `service/Cargo.toml` 中的 `package.version`，不兼容的管道改动同时提升 `package.metadata.tun.protocol`。内核摘要和发布公钥也参与验证。更新服务版本时一并更新工作区锁文件。

## 隔离启动

先按 [Tauri 环境要求](https://v2.tauri.app/start/prerequisites/) 准备工具链。在仓库根目录依次运行 `pnpm install --frozen-lockfile` 和 `pnpm run tauri build --debug --no-bundle -- --locked`。构建失败时停止，不启动旧文件。使用新终端，每轮创建新的临时目录。以下命令只用于本次构建的调试程序，发行版会忽略隔离变量。

Windows PowerShell

```powershell
$root = Join-Path ([System.IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$env:CLASH_BEE_TEST_DIR = (New-Item -ItemType Directory -Path $root -ErrorAction Stop).FullName
if ($env:CLASH_BEE_TEST_DIR -eq $root) { & .\src-tauri\target\debug\clash-bee.exe }
```

macOS 和 Linux

```sh
root=$(mktemp -d) && test -d "$root" &&
  CLASH_BEE_TEST_DIR="$root" ./src-tauri/target/debug/clash-bee
```

- [ ] 首次启动应为空。切换语言或主题，确认只在临时根目录出现 `settings.yml` 和 `data/`。若出现原有订阅，立即退出。不要导入真实订阅、恢复个人备份、启动系统代理或 TUN、安装服务或批准提权。
- [ ] 只用本地测试 YAML，关闭局域网访问和 TUN，选未占用的混合端口。用一个 `type: direct` 的测试节点和 `MATCH,DIRECT` 规则，不引用远程集合。检查导入、单项覆盖、配置预览与恢复跟随。端口冲突时更换测试端口，保留现有代理进程。
- [ ] 仅在需要验证转发时开启应用电源。通过单次请求显式指定测试回环代理，目标仅限自建的 `127.0.0.1` 测试服务。核对连接、流量和日志，停止后确认测试端口释放，既有代理保持原状。
- [ ] 验证中英文、深浅主题、窗口缩放、键盘焦点和弹窗取消。退出后只清理本轮临时目录，关闭测试终端。

### Windows 托盘面板隔离测试

在项目根目录运行 `pnpm run dev`。另开 PowerShell，使用新的空目录运行以下测试。测试直接调用面板窗口入口，验证离线选点、模式切换、失焦、Esc、重新打开和设置跳转，不注册系统托盘。

```powershell
$env:CLASH_BEE_TEST_DIR = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))).FullName
cargo test --locked --manifest-path src-tauri/Cargo.toml native_quick_panel -- --ignored
```

## 桌面集成另测

隔离模式会跳过托盘、全局快捷键和登录自启动注册。以下项目仅在可还原快照的独立测试虚拟机中执行，使用全新账户且不设置 `CLASH_BEE_TEST_DIR`，保持系统代理、TUN 和应用电源关闭。结束后恢复虚拟机快照。

- [ ] 三端验证关闭到托盘、恢复窗口、显式退出、窗口快捷键冲突与解除、登录自启动开关和重新登录。托盘不可用时确认不会把窗口隐藏到无法恢复。
- [ ] 左键恢复主窗口，右键打开快捷面板。Linux 的 KSNI 托盘通过右键菜单中的「快捷面板」进入。核对不同缩放和副屏定位、失焦收起、Esc 返回和主题语言同步。点击面板底部「退出 Clash Bee」应退出整个应用，不受关闭到托盘设置影响。
- [ ] 新配置默认开启关闭到托盘，旧版已保存的关闭选择保持不变。开机自启动和静默启动默认关闭。
- [ ] 用隔离的本地订阅验证手动启动与登录启动都恢复退出前的电源状态。关闭到托盘时连接保持不变，显式断开后退出不再重连。旧配置只有 `connectionEnabled` 时保持断开。
- [ ] 开启自启动后可设置静默启动。覆盖旧版已开启自启动的场景，重新登录时确认主窗口无闪现、托盘可恢复，手动启动仍显示主窗口。
- [ ] Windows 检查 WebView2、通知区域菜单和普通用户启动。macOS 检查菜单栏图标、Dock 再次打开窗口和登录项。
- [ ] Windows 从原版服务迁移时只需一次授权。依次安装两个同一密钥、服务版本、协议和内核的不同客户端，检查原服务进程保持运行、服务状态无待更新提示。核对旧账户绑定、取消授权、升级失败回滚以及卸载清理。
- [ ] Linux 分别记录 X11 和 Wayland 会话。检查 AppIndicator 托盘可用性，纯 Wayland 缺少全局快捷键时应有明确提示，XWayland 不保证对所有窗口生效。
