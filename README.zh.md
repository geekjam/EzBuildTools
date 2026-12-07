# EzBuildTools

<!-- CI 徽章：仓库配置好远端后取消注释并替换 OWNER/REPO。
[![CI](https://github.com/OWNER/REPO/actions/workflows/ci.yml/badge.svg)](https://github.com/OWNER/REPO/actions/workflows/ci.yml)
-->

使用 Rust 重写、基于 [CPUI](https://cpui.io/) 即时模式 GUI 框架的 **MSVC 编译器工具链 + Windows SDK 便携式安装器**。

它会把独立的 MSVC 编译器、链接器及相关工具，以及 Windows SDK 的头文件与库，下载到一个便携文件夹中 —— **无需安装 Visual Studio**。只抓取最小必要组件：不带 UWP / Store / WindowsRT 内容，仅保留原生桌面应用开发所需的部分。

EzBuildTools 是对 [Data-Oriented-House/PortableBuildTools](https://github.com/Data-Oriented-House/PortableBuildTools)（约 1 万行单文件 C11 程序 + Win32 对话框 GUI）的 Rust 重实现。目标是与上游**行为 1:1 对齐**：相同的下载源、相同的包选择规则、相同的安装目录结构、相同的 `devcmd.bat` / `devcmd.ps1` 生成逻辑、相同的清理流程、相同的命令行接口；同时用现代 Rust 代码组织和无需 GPU 的 CPU 渲染 GUI 重新实现。

> 文档索引：[FileTree.zh.md](FileTree.zh.md) · [Standards.zh.md](Standards.zh.md)
> English：[README.md](README.md) · [FileTree.md](FileTree.md) · [Standards.md](Standards.md)

## 目标

1. **便携** —— 全部内容落在同一个文件夹（默认 `C:\BuildTools`）；除非用户显式选择写入环境变量，否则不碰注册表。
2. **忠实** —— 与上游使用相同的 manifest、版本列表、包 ID 和安装步骤，产物目录与 PortableBuildTools 可互换。
3. **体积小、运行时零依赖** —— 单个 `.exe`，不需要 GPU、WebView、.NET，也不必附带 CRT 运行库。CPUI 在 CPU 上渲染，字体取自系统。
4. **双前端、单引擎** —— 交互场景用图形安装器，CI 场景用可脚本化的 CLI，两者驱动同一套 `core` 模块。

## 功能

### 安装引擎

- 拉取 Visual Studio 官方渠道 manifest（`https://aka.ms/vs/17/release/channel` 与 `.../pre/channel`），解析出 Build Tools manifest 地址和英文许可协议地址。
- 解析 Build Tools manifest，枚举 Release / Preview 渠道可用的 **MSVC** 版本（`microsoft.vc.<ver>.tools.host*.target*.base`）与 **SDK** 版本（`microsoft.visualstudio.component.windows1{0,1}sdk.*`）。
- 解析并下载包集合：
  - MSVC：DIA SDK、CRT 头文件/源码、ASAN 与 PGO 头文件、host/target 工具、premium 工具、CRT desktop/store、PGO/ASAN 库，以及 redist 包（含 `microsoft.visualcpp.crt.redist.*` 旧版回退逻辑）。
  - SDK：先取 umbrella 组件的 dependency，再下载选定的 MSI 安装包，以及这些 MSI 引用的 `.cab` 负载（通过扫描 MSI 中的 `.cab` 记录得到）。
- 解包 MSVC `.zip` 负载（`Contents/` 下的文件）到目标目录。
- 以管理模式运行 SDK `.msi`（`msiexec /a … /quiet TARGETDIR=…`）并等待完成。
- 把 debug 非重分发二进制与 `msdia140.dll` 复制到对应的 `Host<arch>` 工具目录（`VC\Redist\MSVC\<ver>\debug_nonredist\<container>\*` → `bin\Host<host>\<container>\*`；`DIA%20SDKin\{amd64,arm,arm64}\msdia140.dll` → 每个 `bin\Host<host>\*` 目录）。
- 生成 `devcmd.bat` 与 `devcmd.ps1`，包含 `INCLUDE`、`LIB`、`PATH`、`VCToolsInstallDir`、`WindowsSDKDir`、`WindowsSDKVersion`、`VSCMD_ARG_{HOST,TGT}_ARCH`、`BUILD_TOOLS_BIN`。
- 裁剪产物：删除 Store/UWP/onecore/enclave/Auxiliary 内容、非本机架构目录、`Catalogs`、`DesignTime`、`chpe`、`ucrt_enclave`、`Common7`、`DIA%20SDK`、`VC\Redist`、残留 `.msi`、`vctip.exe` 遥测程序以及暂存目录 —— 每项删除都容忍 manifest 未提供该路径。
- 可选地把 `INCLUDE`、`LIB`、`PATH`、`BUILD_TOOLS_BIN`、`VCToolsInstallDir`、`WindowsSDKDir`、`WindowsSDKVersion`、`VSCMD_ARG_*_ARCH` 写入 `HKCU\Environment` 或机器级键（全局需要提权）；仅当 `Path` 中没有该条目时，以 `REG_EXPAND_SZ` 追加 `%BUILD_TOOLS_BIN%`。
- 支持 `x64` / `x86` / `arm` / `arm64` 目标架构与 `x64` / `x86` / `arm64` 宿主架构，并支持一次安装多个目标（`target=x64+x86`）。
- 可以在已有安装上追加目标而不是重装：只下载缺失目标的载荷，已装目标原样保留。主目标继续占用 `devcmd.bat` / `devcmd.ps1`，每个额外目标各有一份 `devcmd-<arch>.bat` / `devcmd-<arch>.ps1`。
- 同一会话内只允许一个安装器实例（用命名互斥量替代上游的隐藏消息窗口）；第二个实例等待第一个完成，而不是破坏其工作区。

### 图形安装器（CPUI）

- 单窗口：渠道开关（Release / Preview）、MSVC 版本、SDK 版本、宿主架构、目标架构（含 `x64 + x86`）、安装目录（含系统原生文件夹选择器）、许可协议勾选与可点击链接、安装 / 取消按钮。固定尺寸窗口（760 × 640）：无最大化按钮、不可拖拽缩放，布局不会随窗口重排；表单主体可滚动，Install / Quit 始终固定在底部。
- manifest 加载期间显示忙状态；版本下拉框在解析完成后填充。
- 安装目录校验：可写性探测、拒绝非空目录、需要管理员权限时给出提权提示；若目标目录是本工具的既有安装，则提示「将补装缺失目标」。
- 下载与安装进度由后台工作线程通过 `Waker` 推送到 UI，显示逐文件、逐阶段状态。
- 安装完成后的结果页：成功提示；写入环境变量后提示注销/重启；提供"打开文件夹"操作。
- 提权：目标目录需要管理员权限或选择 `env=global` 时，安装交给 `runas` 子进程执行并由本进程等待，与上游对话框一致。

### 命令行接口

参数与上游一致，只是去掉了 `gui` —— 现在无参数启动的就是图形安装器：

```
ezbuildtools.exe [list] [accept_license] [preview_mode]
                 [msvc=<version>] [sdk=<version>]
                 [target=x64|x86|arm|arm64[+...]] [host=x64|x86|arm64]
                 [env=none|user|global] [path="C:\BuildTools"]
```

**无参数打开图形安装器；只要带任意参数就走命令行**，所以脚本化运行至少要带一个参数。上游的
裸调用执行的是控制台安装；这一点连同移除的 `gui` 参数，是参数面上仅有的差异。

| 参数 | 含义 |
| --- | --- |
| `list` | 打印两个渠道全部可用的 MSVC 与 SDK 版本后退出。 |
| `accept_license` | 非交互接受许可协议（默认在控制台询问）。 |
| `preview_mode` | 使用 Preview 渠道而非 Release 渠道。 |
| `msvc=<ver>` | 要安装的 MSVC 工具链版本（默认：最新）。 |
| `sdk=<ver>` | 要安装的 Windows SDK 版本（默认：最新）。 |
| `target=<arch>` | 目标架构，可用 `+` 组合多个，如 `x64+x86`（默认 `x64`）。 |
| `host=<arch>` | 宿主架构（默认 `x64`）。 |
| `env=<mode>` | 额外写入环境变量：`none`（默认）/ `user` / `global`。 |
| `path=<dir>` | 安装目录（默认 `C:\BuildTools`）。 |
| `?` / 未知参数 | 打印用法并以退出码 1 结束。 |

## 技术栈

| 领域 | 选型 |
| --- | --- |
| 语言 | Rust 2024 edition，MSRV 1.99（`Cargo.toml` 的 `rust-version`；CPUI 本身要求 1.89） |
| GUI | [`cpui`](https://crates.io/crates/cpui) 0.1.4 —— 即时模式、CPU 渲染、无需 GPU |
| HTTP | [`ureq`](https://crates.io/crates/ureq) 3.6 —— 阻塞式，`native-tls` 让 Windows 走 SChannel，开启 `gzip` |
| JSON | [`serde`](https://crates.io/crates/serde) + [`serde_json`](https://crates.io/crates/serde_json)（尽量借用 `&str`） |
| Zip | [`zip`](https://crates.io/crates/zip) 9.9 —— `default-features = false, features = ["deflate"]` |
| Win32 | [`windows-sys`](https://crates.io/crates/windows-sys) 0.101 —— 注册表、`ShellExecuteExW`、提权、`MessageBoxW`、临时目录 |
| 错误 | 模块内 [`thiserror`](https://crates.io/crates/thiserror)，二进制边界 [`anyhow`](https://crates.io/crates/anyhow) |
| 测试 | `cargo test` + CPUI `Offscreen` / `Context` 无窗口 UI 测试，JSON fixture 放在 `tests/fixtures/` |
| CI | GitHub Actions `windows-latest`：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets --locked`，全离线、无 secrets |
| 图标 | `assets/ezbuildtools.ico` 逐字节取自上游 `source/pbt.ico`（16–256 px），其 256 px 图层即 `assets/window.png`，经 `include_bytes!` 编入、用 `Bitmap::from_png` 解码（CPUI 0.1.4 已内置 PNG 解码，`png` 特性是为兼容保留的空特性）。图标管线：`ico → 256 px PNG → include_bytes! → Bitmap::from_png → Options::icon` |

刻意**不使用**：`tokio`（单工作线程 + `mpsc` 与 CPUI 的 `Waker` 模型天然契合）、任何 GPU/图形栈、任何 WebView、任何安装器框架。本工具天然仅支持 Windows（MSVC、MSI、注册表），在编译期强制约束。

## 如何运行

前置条件：Windows 10/11，Rust 1.99 或更新（`rustup default stable`）。链接需要 MSVC 工具与 Windows SDK —— 而这正是本程序要安装的东西，所以裸机首次构建得先借助已有的 Visual Studio、Build Tools 或便携 MSVC 环境。

```powershell
# 图形界面：无参数即打开图形安装器
cargo run --release

# 列出可用版本
cargo run --release -- list

# 无人值守安装：最新 MSVC + SDK，x64 宿主与目标
cargo run --release -- accept_license path="C:\BuildTools"

# 安装到便携目录，并为当前用户注册环境变量
cargo run --release -- accept_license env=user path="D:\BuildTools"

# Preview 渠道 + 指定版本 + 交叉编译到 ARM64
cargo run --release -- accept_license preview_mode msvc=14.44.35207 sdk=10.0.26100.0 target=arm64

# 一次安装同时支持 x64 与 x86
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"

# 之后往只有 x64 的安装里补装 x86
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"
```

构建可分发的单文件可执行程序：

```powershell
cargo build --release
# target\release\ezbuildtools.exe
```

`Cargo.toml` 的 release profile 使用 `lto = "fat"`、`codegen-units = 1`、`strip = true`、`panic = "abort"` 来压缩体积。可执行文件与上游一样保留 Windows 控制台子系统：命令行模式需要 stdout，而图形模式会自己用 `FreeConsole` 摘掉控制台，所以 GUI 运行不会出现控制台窗口。

安装完成后，在目标目录激活工具链：

```bat
C:\BuildTools\devcmd.bat
cl /?
```

或使用 PowerShell：

```powershell
. C:\BuildTools\devcmd.ps1
cl /?
```

多目标安装中这两个文件属于主目标（命令里排在最前的那个），每个额外目标另有一对：

```bat
C:\BuildTools\devcmd.bat
C:\BuildTools\devcmd-x86.bat
```

## 安装到非空目录

与上游一致：直接拒绝 —— 只有一个例外。安装器要求目标目录不存在（且可创建）、存在但为空，或者是**本工具、同一工具集发布版本、同一宿主的既有安装**；后者会被增量扩展：只下载并安装缺失的目标，已装目标原样保留。这个例外正是让已有的 `x64` 安装执行 `target=x64+x86` 变得廉价的原因。其他任何非空目录仍按「非空」拒绝，这保证便携工具链目录语义明确，也避免清理阶段误删无关文件。

判定完全依据磁盘上的目录结构，不引入状态文件：某个目标只有在其 `bin\Host<host>\<target>` 工具**以及** `Lib\<sdk>\{ucrt,um}\<target>` 两个库目录都存在时才算已安装。版本比对刻意做得粗：目录里是显示版本（`14.44.35207`、`10.0.26100.0`），请求里是 manifest 版本（`14.44.17.14`、`26100`），因此工具集按 `major.minor`、SDK 按 build 段匹配。

## 与上游的关系

- 上游：C11，单编译单元（`pbt.c` + `base.h`），Win32 `DialogBox` 界面，miniz，手写 JSON 扫描器，WinHTTP/WinINet 下载。
- 本项目：行为一致，但拆分为可测试的 Rust 模块；用 `serde_json` 替代手写扫描器；用 `zip` 替代 miniz；用 CPUI 替代 Win32 对话框。
- 上游一次安装只服务一个目标架构。本项目把请求的目标架构做并集装进同一个目录，并且可以在之后追加目标而无需重装其他目标；主目标保持上游的 `devcmd.bat` / `devcmd.ps1` 逐字节不变，环境变量也只描述主目标。
- 上游仓库没有 license 文件。本项目仅发布 Rust 源码；下载得到的微软包仍受安装器展示的许可协议约束，协议地址来自官方 channel manifest。
- 上游只识别 `Installers\`（反斜杠）作为 SDK 载荷前缀；而当前微软 manifest 的 SDK MSI 使用正斜杠（`Installers/Windows SDK Desktop Libs …`），只有 `.cab` 载荷使用反斜杠。本项目两种分隔符都接受，因为严格照搬只认反斜杠的写法会导致一个 SDK 安装器都不下载。

## 路线图

由 `.task/` 跟踪（见 `/ezplan`）；任务 001–006 已全部完成并归档。

当前状态：已与上游功能对齐。骨架、manifest 层、命令行安装流水线、CPUI 窗口、调试信息 / DIA 后处理、清理流程、环境变量写入、提权重启自身以及离线 CI 工作流均已就绪。需要真实联网机器的手工核对项记录在 `.task/archive/005.environment-cleanup-elevation-and-ci.md`；自动化测试套件全程离线运行。
