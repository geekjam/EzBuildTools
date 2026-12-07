# EzBuildTools

![EzBuildTools 图形安装器](assets/ScreenShot.jpg)

使用 Rust 重写、基于 [CPUI](https://cpui.io/) 即时模式 GUI 框架的 **MSVC 编译器工具链 + Windows SDK
便携式安装器**。它把独立的 MSVC 编译器、链接器及相关工具，以及 Windows SDK 的头文件与库下载到一个
便携文件夹中 —— **无需安装 Visual Studio** —— 并在安装后裁剪为原生桌面应用所需的部分：Store / UWP /
onecore / enclave 内容会被移除。

EzBuildTools 是对 [Data-Oriented-House/PortableBuildTools](https://github.com/Data-Oriented-House/PortableBuildTools)
（约 1 万行单文件 C11 程序 + Win32 对话框 GUI）的 Rust 重实现。目标是与上游**行为 1:1 对齐**：相同的
下载源、包选择规则、安装目录结构、生成的 `devcmd.bat` / `devcmd.ps1`、清理流程与命令行接口；代码则
拆分为可测试的 Rust 模块，GUI 在 CPU 上渲染，不需要 GPU 或任何运行时依赖。

> 文档索引：[FileTree.zh.md](FileTree.zh.md) · [Standards.zh.md](Standards.zh.md)
> English：[README.md](README.md) · [FileTree.md](FileTree.md) · [Standards.md](Standards.md)

## 如何运行

前置条件：Windows 10/11，Rust 1.99 或更新（`rustup default stable`）。链接需要 MSVC 工具与 Windows
SDK —— 而这正是本程序要安装的东西，所以裸机首次构建得先借助已有的 Visual Studio、Build Tools 或
便携 MSVC 环境。

```powershell
# 图形界面：无参数即打开图形安装器
cargo run --release

# 列出两个渠道全部可用的 MSVC 与 SDK 版本
cargo run --release -- list

# 无人值守安装到便携目录，并为当前用户注册环境变量
cargo run --release -- accept_license env=user path="D:\BuildTools"

# 指定版本（取 `list` 打印的值）+ ARM64 目标
cargo run --release -- accept_license msvc=14.44.17.14 sdk=26100 target=arm64

# 改用 Preview 渠道
cargo run --release -- accept_license preview_mode

# 一个目录同时服务 x64 与 x86；之后可再运行以补装缺失目标
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"
```

构建可分发的单文件可执行程序：

```powershell
cargo build --release
# target\release\ezbuildtools.exe
```

release profile（`lto = "fat"`、`codegen-units = 1`、`strip = true`、`panic = "abort"`）用于压缩体积。
可执行文件与上游一样保留 Windows 控制台子系统：命令行模式需要 stdout，而图形模式会自己用
`FreeConsole` 摘掉控制台，所以 GUI 运行不会出现控制台窗口。

安装完成后，在目标目录用 `devcmd.bat` 或 `devcmd.ps1` 激活工具链：

```bat
C:\BuildTools\devcmd.bat
cl /?
```

多目标安装中这两个文件属于主目标（命令里排在最前的那个），每个额外目标另有一对
`devcmd-<arch>.bat` / `devcmd-<arch>.ps1`，例如 `devcmd-x86.bat`。

## 功能

### 安装引擎

- 拉取 Visual Studio 官方渠道 manifest（`https://aka.ms/vs/17/release/channel` 与 `.../pre/channel`），
  解析出 Build Tools manifest 地址和英文许可协议地址。
- 枚举两个渠道可用的 **MSVC** 版本（`microsoft.vc.<ver>.tools.host*.target*.base`）与 **SDK** 版本
  （`microsoft.visualstudio.component.windows10sdk.*` / `...windows11sdk.*`）。
- 解析并下载包集合：MSVC 包（DIA SDK、CRT 头文件与源码、ASAN 与 PGO 头文件、host/target 工具、
  premium 工具、CRT desktop/store、PGO/ASAN 库，以及带 `microsoft.visualcpp.crt.redist.*` 旧版回退的
  redist 包），再加上 SDK 组件的 dependency、其 MSI 安装包以及这些 MSI 引用的 `.cab` 负载。
- 解包 MSVC `.zip` 负载（`Contents/` 下的文件），以管理模式运行 SDK `.msi`
  （`msiexec /a … /quiet TARGETDIR=…`）并等待完成，然后把 debug 非重分发二进制与 `msdia140.dll`
  复制到对应的 `bin\Host<host>\…` 目录。
- 生成 `devcmd.bat` / `devcmd.ps1`，包含 `INCLUDE`、`LIB`、`PATH`、`VCToolsInstallDir`、
  `WindowsSDKDir`、`WindowsSDKVersion`、`VSCMD_ARG_{HOST,TGT}_ARCH`、`BUILD_TOOLS_BIN`。
- 裁剪产物：删除 Store/UWP/onecore/enclave/Auxiliary 内容、非本机架构目录、`Catalogs`、`DesignTime`、
  `chpe`、`ucrt_enclave`、`Common7`、`DIA%20SDK`、`VC\Redist`、残留 `.msi`、`vctip.exe` 遥测程序以及
  暂存目录 —— 每项删除都容忍 manifest 未提供该路径。
- 可选地把这些环境变量写入 `HKCU\Environment` 或机器级键（`env=user` / `env=global`）；仅当 `Path`
  中没有该条目时，以 `REG_EXPAND_SZ` 追加 `%BUILD_TOOLS_BIN%`。
- 支持 `x64` / `x86` / `arm` / `arm64` 目标架构与 `x64` / `x86` / `arm64` 宿主架构，支持一次安装多个
  目标（`target=x64+x86`），也支持在已有安装上追加目标而不重装其余目标。
- 同一会话内只允许一个安装器实例（用命名互斥量替代上游的隐藏消息窗口）；第二个实例等待第一个完成，
  而不是破坏其工作区。

### 图形安装器

- 单窗口、固定尺寸（760 × 640，不可缩放）：渠道开关（Release / Preview）、MSVC 与 SDK 版本下拉框、
  宿主与目标架构、带系统原生文件夹选择器的安装目录、环境变量模式、许可协议勾选与可点击链接，以及
  Install / Quit。表单主体可滚动，操作按钮始终固定在底部。
- manifest 加载期间显示忙状态；安装目录校验包含可写性探测、拒绝非空目录、需要管理员权限时的提权提示，
  以及目标目录是本工具既有安装时的「将补装缺失目标」提示。
- 下载与安装进度由后台工作线程通过 `Waker` 推送到 UI，显示逐文件、逐阶段状态、日志尾部与 Cancel 按钮。
- 结果页显示成功信息；写入环境变量后提示注销/重启；提供「打开文件夹」操作。
- 提权：目标目录需要管理员权限或选择 `env=global` 时，安装交给 `runas` 子进程执行并由本进程等待，
  与上游对话框一致。

### 命令行接口

参数与上游一致，只是去掉了 `gui` —— 现在无参数启动的就是图形安装器：

```
ezbuildtools.exe [list] [accept_license] [preview_mode]
                 [msvc=<version>] [sdk=<version>]
                 [target=x64|x86|arm|arm64[+...]] [host=x64|x86|arm64]
                 [env=none|user|global] [path="C:\BuildTools"]
```

**无参数打开图形安装器；只要带任意参数就走命令行**，所以脚本化运行至少要带一个参数。上游的裸调用
执行的是控制台安装；这一点连同移除的 `gui` 参数，是参数面上仅有的差异。

| 参数 | 含义 |
| --- | --- |
| `list` | 打印两个渠道全部可用的 MSVC 与 SDK 版本后退出。 |
| `accept_license` | 非交互接受许可协议（默认在控制台询问）。 |
| `preview_mode` | 使用 Preview 渠道而非 Release 渠道。 |
| `msvc=<ver>` | 要安装的 MSVC 版本，取值同 `list`（默认：最新）。 |
| `sdk=<ver>` | 要安装的 Windows SDK 版本，取值同 `list`（默认：最新）。 |
| `target=<arch>` | 目标架构，可用 `+` 组合多个，如 `x64+x86`（默认 `x64`）。 |
| `host=<arch>` | 宿主架构（默认 `x64`）。 |
| `env=<mode>` | 额外写入环境变量：`none`（默认）/ `user` / `global`。 |
| `path=<dir>` | 安装目录（默认 `C:\BuildTools`）。 |
| `?` / 未知参数 | 打印用法并以退出码 1 结束。 |

## 安装到非空目录

与上游一致：直接拒绝 —— 只有一个例外：若目标目录是本工具、同一工具集发布版本、同一宿主的既有安装，
则增量扩展，只下载并安装缺失的目标。这个例外正是让已有的 `x64` 安装执行 `target=x64+x86` 变得廉价的
原因。其他任何非空目录仍按「非空」拒绝，这保证便携工具链目录语义明确，也避免清理阶段误删无关文件。

判定完全依据磁盘上的目录结构，不引入状态文件：某个目标只有在其 `bin\Host<host>\<target>` 工具**以及**
`Lib\<sdk>\{ucrt,um}\<target>` 两个库目录都存在时才算已安装。版本比对刻意做得粗 —— 目录里是显示版本
（`14.44.35207`、`10.0.26100.0`），请求里是 manifest 版本（`14.44.17.14`、`26100`），因此工具集按
`major.minor`、SDK 按 build 段匹配。

## 与上游的关系

- 上游一次安装只服务一个目标架构。本项目把请求的目标架构做并集装进同一个目录，并且可以在之后追加目标；
  主目标保持上游的 `devcmd.bat` / `devcmd.ps1` 逐字节不变，环境变量也只描述主目标。
- 上游只识别 `Installers\`（反斜杠）作为 SDK 载荷前缀；而当前微软 manifest 的 SDK MSI 使用正斜杠，
  只有 `.cab` 载荷使用反斜杠。本项目两种分隔符都接受，因为严格照搬只认反斜杠的写法会导致一个 SDK
  安装器都不下载。
- 上游仓库没有 license 文件。本项目仅发布 Rust 源码；下载得到的微软包仍受安装器展示的许可协议约束，
  协议地址来自官方 channel manifest。

## 技术栈

| 领域 | 选型 |
| --- | --- |
| 语言 | Rust 2024 edition，MSRV 1.99（`Cargo.toml` 的 `rust-version`；CPUI 本身要求 1.89） |
| GUI | [`cpui`](https://crates.io/crates/cpui) 0.1.4 —— 即时模式、CPU 渲染、无需 GPU |
| HTTP | [`ureq`](https://crates.io/crates/ureq) 3.6 —— 阻塞式，`native-tls`（Windows 上走 SChannel），开启 `gzip` |
| JSON | [`serde`](https://crates.io/crates/serde) + [`serde_json`](https://crates.io/crates/serde_json)，尽量借用 `&str` |
| Zip | [`zip`](https://crates.io/crates/zip) 9.9 —— `default-features = false, features = ["deflate"]` |
| Win32 | [`windows-sys`](https://crates.io/crates/windows-sys) 0.101 —— 注册表、提权、`ShellExecuteExW`、临时目录 |
| 错误 | 模块内 [`thiserror`](https://crates.io/crates/thiserror)，二进制边界 [`anyhow`](https://crates.io/crates/anyhow) |
| 测试 | `cargo test` + CPUI `Offscreen` 无窗口 UI 测试；JSON fixture 放在 `tests/fixtures/` |
| CI | GitHub Actions `windows-latest`：`cargo fmt --check`、`clippy -D warnings`、`cargo test --locked`、release 构建，全离线、无 secrets |

刻意**不使用**：`tokio`（单工作线程 + `mpsc` 与 CPUI 的 `Waker` 模型天然契合）、任何 GPU/图形栈、
任何 WebView、任何安装器框架。本工具天然仅支持 Windows（MSVC、MSI、注册表），在编译期强制约束。

## 状态

由 `.task/` 跟踪；任务 001–009 已全部完成并归档。骨架、manifest 层、命令行安装流水线、CPUI 窗口、
调试信息 / DIA 后处理、清理流程、环境变量写入、提权重启自身以及离线 CI 工作流均已就绪，功能已与上游
对齐。
