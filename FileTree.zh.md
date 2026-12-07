# FileTree

单 crate 项目 `ezbuildtools` 的目录结构。标注 `(planned)` 的文件尚未创建，其余文件均已实现并有测试覆盖。最右列把每个 Rust 模块对应到它复现的上游 PortableBuildTools 代码，便于逐段核对 1:1 行为一致性。

```
EzBuildTools/
├─ Cargo.toml
├─ Cargo.lock
├─ .gitignore
├─ .github/
│  └─ workflows/
│     └─ ci.yml
├─ README.md / README.zh.md
├─ FileTree.md / FileTree.zh.md
├─ Standards.md / Standards.zh.md
├─ assets/
│  ├─ ezbuildtools.ico
│  ├─ ScreenShot.jpg
│  └─ window.png
├─ src/
│  ├─ main.rs
│  ├─ lib.rs
│  ├─ options.rs
│  ├─ cli.rs
│  ├─ gui/
│  │  ├─ mod.rs
│  │  ├─ app.rs
│  │  ├─ form.rs
│  │  ├─ progress.rs
│  │  └─ result.rs
│  ├─ core/
│  │  ├─ mod.rs
│  │  ├─ manifest/
│  │  │  ├─ mod.rs
│  │  │  ├─ channel.rs
│  │  │  ├─ buildtools.rs
│  │  │  └─ payload.rs
│  │  ├─ catalog.rs
│  │  ├─ package_set.rs
│  │  ├─ download.rs
│  │  ├─ install/
│  │  │  ├─ mod.rs
│  │  │  ├─ msvc.rs
│  │  │  ├─ msi.rs
│  │  │  ├─ sdk.rs
│  │  │  ├─ postprocess.rs
│  │  │  ├─ scripts.rs
│  │  │  ├─ installed.rs
│  │  │  └─ cleanup.rs
│  │  ├─ env.rs
│  │  ├─ process.rs
│  │  ├─ paths.rs
│  │  └─ temp.rs
│  ├─ event.rs
│  └─ error.rs
├─ tests/
│  ├─ fixtures/
│  │  ├─ channel.release.json
│  │  ├─ channel.preview.json
│  │  ├─ buildtools.release.json
│  │  ├─ buildtools.preview.json
│  │  └─ msi_with_cabs.bin
│  ├─ manifest_parse.rs
│  ├─ package_selection.rs
│  ├─ scripts_golden.rs
│  ├─ msi_cab_scan.rs
│  └─ gui_offscreen.rs
└─ .task/
   ├─ NNN.<task>.md
   └─ archive/
```

## 根目录文件

| 路径 | 作用 |
| --- | --- |
| `Cargo.toml` | 包元数据（`name = "ezbuildtools"`、edition 2024、`rust-version = "1.99"`）、依赖（`cpui`、`ureq`、`serde`、`serde_json`、`zip`、`windows-sys`、`thiserror`、`anyhow`）、release profile（`lto = "fat"`、`codegen-units = 1`、`strip = true`、`panic = "abort"`）以及 `[[bin]]` 目标。 |
| `.gitignore` | `/target` 与 `/bin`。 |
| `rust-toolchain.toml` | 不使用：crate 声明 `rust-version = "1.99"`，任何更新工具链都能构建，钉死工具链文件只会增加阻力。 |
| `Cargo.lock` | 需要提交：本工具是二进制程序，可复现构建优先。 |
| `.gitignore` | `/target`；`.task/archive` 需要保留；忽略编辑器与系统噪声。 |
| `README.md` / `README.zh.md` | 项目概览、功能列表、CLI 参考、构建与运行说明。 |
| `FileTree.md` / `FileTree.zh.md` | 本文件：目录结构与各文件职责。 |
| `Standards.md` / `Standards.zh.md` | 代码风格、命名、错误处理、线程与测试规范。 |
| `assets/ezbuildtools.ico` | 安装器图标，逐字节取自上游 `source/pbt.ico`（16–256 px）。随可执行文件分发；本项目没有可嵌入图标的安装器。 |
| `assets/ScreenShot.jpg` | `README.md` / `README.zh.md` 顶部展示的窗口截图。 |
| `assets/window.png` | `ezbuildtools.ico` 的 256 × 256 图层，经 `include_bytes!` 编入，用 `Bitmap::from_png` 解码后交给 `Options::icon`。 |

## 入口

| 路径 | 作用 | 上游对应 |
| --- | --- | --- |
| `src/main.rs` | 薄二进制层：仅 Windows 编译，委派给 `lib.rs::run`，把 [`Error`] 映射为退出码（`Usage` 打印到 stdout，其余到 stderr）。保留控制台子系统；GUI 自行摘掉控制台。 | `main()` / `start()` 的分派 |
| `src/lib.rs` | 库根：crate lint、非 Windows 的 `compile_error!`、模块声明、`Command` 枚举，以及负责解析参数并分派的 `run()`（无参数时分派到 GUI）。 | — |

## 命令行与设置

| 路径 | 作用 | 上游对应 |
| --- | --- | --- |
| `src/options.rs` | `Options` 结构体：渠道、msvc/sdk 版本、宿主架构、目标列表（`targets`，第一个是主目标）、安装路径、env 模式、`accept_license`、`subprocess`（上游内部 `!`）。`Arch::parse_targets` 解析 `x64+x86`，`primary_target()` / `targets_display()` 给出主目标与请求写法。`EnvMode::relogin` 给出注销 / 重启建议。默认值（`x64`、`x64`、`C:\BuildTools`、`env=none`）。`validate()` 保留与上游一致的错误文案。 | `pbt.c` 顶部全局变量、`start()` 中的校验 |
| `src/cli.rs` | 参数扫描（`key=value`、裸 flag 与内部 `!`；完全无参数则打开 GUI）、`target=x64+x86`、用法文本、`list` 模式输出、许可协议交互提示、控制台日志输出、单实例保护，以及跳过 manifest 下载、目标校验与许可询问的子进程路径。 | 参数循环、`list_versions` 分支、`console_read`、`subprocess_mode` 分支 |

## GUI（CPUI）

| 路径 | 作用 | 上游对应 |
| --- | --- | --- |
| `src/gui/mod.rs` | `window_options()`（760×640、`min_size(600, 420)`、`resizable(false)`、`assets/window.png` 图标）与 `cpui::run(…, GuiApp::new(options))`；CPUI 入口、`App` trait 装配、控制台摘除，以及启动后调用 `core::process::fix_window_styles` 的短命线程（固定窗口无最大化按钮）。 | `DialogBox` + `dialog_proc` |
| `src/gui/app.rs` | `GuiApp` 状态机：`Loading` → `Form` → `Running` → `Done` / `Failed`。持有工作线程 `JoinHandle`、事件 `Receiver`、`Waker`、日志缓冲与取消标志；在 `ui()` 开头排空事件。目标保存为 `TARGET_CHOICES` 里的请求写法（`x64` … `x64+x86`）；`incremental_hint` 标记将被增量扩展的目录。 | `download_service_*`、以子进程重启自身的握手流程 |
| `src/gui/form.rs` | 表单视图：渠道开关、MSVC/SDK 下拉框、host 下拉框、target 下拉框（含 `x64 + x86`）、目标路径输入、`FileDialog::open_folder()` 浏览按钮、带可点击链接的许可勾选框、受勾选控制的安装按钮、提权提示、增量安装提示。`probe()` 在可写性探测之前先问 `installed::mode`，因此可扩展目录返回 `Incremental` 而不是 `NotEmpty`。 | `dialog_refill`、`dialog_path_update`、`dialog_proc` 控件处理 |
| `src/gui/progress.rs` | 进度视图：阶段标签、当前文件标签、确定/不确定进度条、可滚动日志列表、取消按钮。 | `download_service` 状态图标与控制台输出 |
| `src/gui/result.rs` | 成功/失败视图：提示信息、`env=user` / `env=global` 时的注销或重启建议、"打开文件夹"、"关闭"。 | `start()` 中的 MessageBox |

## 引擎

| 路径 | 作用 | 上游对应 |
| --- | --- | --- |
| `src/core/mod.rs` | re-export 引擎并定义 `Session`（选项 + 临时工作目录 + 已解析 catalog），即贯穿各阶段的唯一可变上下文。`load_catalog` 填充它，`list_versions` 输出两个渠道，`run_pipeline` 编排安装。 | — |
| `src/core/manifest/mod.rs` | 所有解析器共用的 `serde_json::Value` 遍历辅助函数（`parse_json`、`string_field`、`array_field`、`missing`）：微软文档没有可用 schema，键序也不保证。 | — |
| `src/core/manifest/channel.rs` | 读取 `channelItems`，找到 manifest 地址与 `en-us` 许可协议地址，并可列出许可语言。 | `parse_vsmanifest` |
| `src/core/manifest/buildtools.rs` | 读取 `packages`，以 id 前缀/后缀加"仅数字与点"测试识别 MSVC 与 SDK 包，保留语言与依赖，并按数值排序版本列表。 | `parse_manifest` |
| `src/core/manifest/payload.rs` | `Payload { file_name, url }`、`Installers\` 前缀规则，以及"刻意不校验 `sha256`"的说明。 | `extract_payload_info` |
| `src/core/catalog.rs` | 四个上游文件名常量、`Catalog` / `ChannelEntry`、`download_manifests`（抓取并写出四份文档）、`parse_catalog`（读回）与 `catalog_from_documents`（直接从文本，供测试用）。 | `start()` 中的 manifest 下载块 |
| `src/core/package_set.rs` | 按目标集合构造 MSVC 包 ID 列表（共享 id 只出现一次，按目标 id 追加）、SDK MSI 白名单（每个目标一份 desktop libs，headers 只一份）以及带旧版回退的 redist ID；`select` / `select_for` 返回 `Selection`，携带 `targets`、`missing` 子集，并按 ID、`language in {en-US, ""}` 与 `Installers` 前缀（两种分隔符）筛选负载。纯函数，无 I/O。 | `msvc_packages`、`sdk_packages`、`redist_name` 相关块 |
| `src/core/download.rs` | `Fetcher` trait（`fetch` 取文档、`open` 取流）、`HttpFetcher`（native TLS / SChannel、gzip、600 秒超时、256 MB 文档上限）与用于固定文档的 `StaticFetcher`。`download_to_file` 流式落盘，限速上报进度，三次重试带退避，并用 `Content-Length` 检测截断。 | `download_file`、`download_service_thread` |
| `src/core/install/mod.rs` | 流水线：探测目标目录已装内容 → 只下载缺失目标的载荷 → MSVC 解包 → SDK MSI → 增量 pass 的 `verify_targets` → 解析 `VCToolsVersion`/`WindowsSDKVersion` → 调试信息 / DIA → 脚本 → 清理 → 环境变量。发出阶段/文件/字节事件，并在文件之间响应取消。 | `start()` |
| `src/core/install/msvc.rs` | 解包每个 MSVC zip，只保留 `Contents/` 下条目，`/` 转 `\`，按需创建父目录，必要时保留空目录。 | `start()` 中的解包块 |
| `src/core/install/msi.rs` | 读取 MSI，从每个 `.cab` 标记前 32 字节处恢复 36 字节的 `.cab` 文件名；返回给负载筛选使用。 | `.cab` 扫描循环 |
| `src/core/install/sdk.rs` | 对每个 MSI 执行 `msiexec /a "<msi>" /quiet TARGETDIR="<path>"` 并等待退出。 | SDK 的 `ShellExecuteEx` 块 |
| `src/core/install/postprocess.rs` | 把 `debug_nonredist\<container>\<group>\*` 复制到 `VC\Tools\MSVC\<ver>\bin\Host<host>\<container>\*`（group 层被压平），把 `DIA%20SDK\bin\{amd64,arm,arm64}` 下的 `msdia140.dll` 复制到每个 `bin\Host<host>\*` 目录；暂存目录缺失不算错误。 | "Installing debug info…" 与 "Installing DIA…" |
| `src/core/install/scripts.rs` | 从已安装目录解析 `VCToolsVersion`/`WindowsSDKVersion`，为每个非主目标写 `devcmd-<arch>.ps1` / `.bat`，然后写 `devcmd.ps1`、空的 `VC\Auxiliary\Build\vcvarsall.bat` / `vcvars64.bat` 占位文件，最后写 `devcmd.bat`。主目标的脚本内容与上游逐字节一致。 | batch / PowerShell 块与 `nvcc bodge` |
| `src/core/install/cleanup.rs` | 按上游顺序删除文档列表：`VC\Redist`、顶层 `.msi` / `DIA%20SDK` / `Common7`、`Auxiliary`、每个目标的 onecore/store/uwp/enclave、`Catalogs`、`DesignTime`、`chpe`、`ucrt_enclave`、目标并集之外的 `Lib\{ucrt,um}` 子目录、结尾不是宿主架构的 `Host*` 目录、非宿主 `bin` 目录、每个目标的 `vctip.exe` 与工作区。`ArchMatch::{Equals,EndsWith}` 与 `prune_arch_folders_keep` 把上游过滤规则变得可测；所有删除都容忍缺失。 | "Cleanup…" 块 |
| `src/core/install/installed.rs` | 从目录结构读出现有安装：`detect` 找出工具集与 SDK 的显示版本、宿主与各目标目录，`mode` 把它变成 `InstallMode::{Fresh, Add { complete, missing }, Conflict}` —— 工具集发布级（`major.minor`）与 SDK build 段相同、宿主相同才放行。`verify_targets` 校验增量 pass 把新目标留在了 `devcmd` 指向的版本目录里。没有状态文件：目录本身就是状态。 | `is_folder_empty` 加 `start()` 的目标分支（扩展） |
| `src/core/env.rs` | `Environment::new` 由安装目录与两个版本构造八个值；`write` 写入 `HKCU\Environment` 或 `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`，然后仅当没有条目等于 `%BUILD_TOOLS_BIN%` 时以 `REG_EXPAND_SZ` 向 `Path` 追加，并修剪两端多余的 `;`。`append_build_tools_bin` 是纯函数规则。 | `env_set` 与 `Path` 处理块 |
| `src/core/process.rs` | 子进程 `run_and_wait`（用于 `msiexec.exe`）、shell `open` 动词（`open_url`、`open_folder`）、GUI 模式的 `detach_console`（`FreeConsole`）、`fix_window_styles`（清掉 `WS_MAXIMIZEBOX`/`WS_THICKFRAME` 并把 `SC_MAXIMIZE`/`SC_SIZE` 置灰，即 `resizable(false)` 的固定对话框补全）、提权检测 `is_elevated`（`OpenProcessToken` + `TokenElevation`）、`relaunch_elevated`（`ShellExecuteExW` + `runas`，等待并返回子进程退出码）、`quote_arguments`（`CommandLineToArgvW` 规则）与 `InstanceGuard`（带超时的命名互斥量）。每个 `unsafe` 块都带 `// SAFETY:` 说明。 | `SHELLEXECUTEINFO` 块、`appid_instance_guard`、`is_admin` 探测 |
| `src/core/paths.rs` | 按上游顺序校验目标目录（`is_folder_empty`、`ensure_destination`）、GUI 提权提示背后的 `can_write` 探测，以及针对不可信 manifest 文件名的 `reject_unsafe_relative`。 | `is_folder_empty`、`dialog_path_update` |
| `src/core/temp.rs` | `default_workspace()`（`%TEMP%\BuildTools`）、容忍已存在的 `create`，以及绝不使运行失败的 `remove` —— 被扫描器或残留 `msiexec` 占用的目录会被改名挪走。 | `GetTempPath` 块、`folder_delete(temp_path)` |

## 跨切面类型

| 路径 | 作用 |
| --- | --- |
| `src/event.rs` | 工作线程发往 GUI/CLI 的 `Event` 枚举：`Stage(Stage)`、`File { name, index, total }`、`Bytes { done, total }`、`Log(String)`、`Finished(Outcome)`、`Failed(ErrorReport)`。 |
| `src/error.rs` | `Error`（`thiserror`），按失败族划分变体 —— `Network`、`Manifest`、`Selection`、`Layout`、`Extract`、`Msi`、`Environment`、`Install`、`Shell`、`Gui`、`Cancelled` —— 以及供 UI 展示的 `ErrorReport { stage, message, detail, hint }`。 |

## 测试

| 路径 | 作用 |
| --- | --- |
| `tests/fixtures/channel.release.json` | 裁剪过的真实 channel manifest：解析器需要的两个 ID、用于验证跳过逻辑的无关产品，以及 `en-us` 与 `zh-cn` 许可条目。 |
| `tests/fixtures/channel.preview.json` | 同样结构，带 `...Manifests.VisualStudioPreview` ID。 |
| `tests/fixtures/buildtools.release.json` | 裁剪过的真实 Build Tools manifest：4 个 MSVC 工具集版本、premium 与 `de-DE` 干扰项、3 个 SDK 版本加 `IpOverUsb` 干扰项、DIA SDK、redist 组合、带依赖的 SDK 组件，以及含真实安装包名的 `Win11SDK` 包。 |
| `tests/fixtures/buildtools.preview.json` | 同样结构但版本更新（`14.50.0.0`、`27000`），用于验证渠道隔离。 |
| `tests/fixtures/msi_with_cabs.bin` | 小体积合成文件，在贴近真实的偏移处放置合法 `.cab` 记录，并混入干扰记录与重复记录，便于在各种 chunk 边界下测试分块扫描。 |
| `tests/manifest_parse.rs` | 基于 fixture 的 channel 与 Build Tools 解析：两个渠道的地址提取、版本排序、干扰包、渠道隔离、畸形输入，以及经 `parse_catalog` 的工作目录往返。 |
| `tests/package_selection.rs` | 所有 host/target 组合的包 ID 集合、目标并集（`x64+x86` 且共享 id 只出现一次）、已装目标下的减包选择、redist 回退、语言过滤、按目标架构的 SDK MSI 白名单。 |
| `tests/scripts_golden.rs` | 对代表性版本/架构组合的 `devcmd.bat` 与 `devcmd.ps1` 做黄金对比，外加多目标用例：主目标那一对不变，`devcmd-x86.*` 只在架构变量上不同。 |
| `tests/msi_cab_scan.rs` | 从合成 MSI 恢复 `.cab`，含边界与干扰用例。 |
| `tests/gui_offscreen.rs` | 用 `Offscreen` + `Context` 的无窗口 UI 测试：下拉框填充、未勾选许可或目标不可用时安装按钮禁用、阶段切换、成功/失败渲染、提权提示、环境变量选择器、无障碍树断言。 |

## 任务跟踪

| 路径 | 作用 |
| --- | --- |
| `.task/NNN.<name>.md` | 由 `/ezplan` 产出的有序、带复选框的任务文件。 |
| `.task/archive/` | 已完成任务文件（只读历史）。 |
| `.github/workflows/ci.yml` | `windows-latest`、全离线：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets --locked`，随后 release 构建。无 secrets，启用 cargo 缓存。 |
