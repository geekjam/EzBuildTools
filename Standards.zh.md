# Standards

`ezbuildtools` 的编码规范。存在两个动机：代码要能持续对照上游 C 实现审查；CPUI 的即时模式模型有一些很容易被悄悄打破的规则。

## 1. 工具链与格式

- Edition 2024，`Cargo.toml` 中 `rust-version = "1.99"`（项目构建与测试所用工具链；CPUI 本身只要求 1.89）。不使用 `rust-toolchain.toml`：crate 必须能在任何更新的工具链上构建。要使用更新的语言特性，必须同时提升字段与本文件。
- 必须执行 `cargo fmt`（rustfmt 默认设置，`max_width = 100`）；审查中不讨论格式。
- `cargo clippy --all-targets -- -D warnings` 必须通过。`#[allow(...)]` 需要注释说明原因。
- 在 `lib.rs` / `main.rs` 中全 crate 启用：
  `#![deny(unsafe_op_in_unsafe_fn, unused_must_use, rust_2018_idioms)]`。
- 仅支持 Windows。`main.rs` 与 `lib.rs` 开头写
  `#[cfg(not(windows))] compile_error!("ezbuildtools only supports Windows");`，让错误目标在编译期明确失败，而不是半编译通过。可执行文件与上游一样保留控制台子系统；GUI 用 `FreeConsole` 摘掉控制台，而不是用 `windows_subsystem = "windows"`，因为命令行模式需要 stdout。

## 2. 命名

| 项目 | 规则 | 示例 |
| --- | --- | --- |
| 模块 | `snake_case`、单数、以领域概念命名 | `manifest`、`package_set`、`cleanup` |
| 类型 / trait | `UpperCamelCase` | `Catalog`、`Channel`、`Session` |
| 函数 | `snake_case`、动词短语 | `parse_channel`、`select_packages`、`write_environment` |
| 常量 | `SCREAMING_SNAKE_CASE` | `CHANNEL_URL_RELEASE`、`DEFAULT_INSTALL_PATH` |
| 领域术语 | 保持上游拼写，包括标识符内部 | `msvc`、`sdk`、`dia`、`msdia140`、`devcmd`、`VCToolsInstallDir` |
| 架构值 | 封闭集合的 `&'static str`，不用 `String` | `"x64"`、`"x86"`、`"arm"`、`"arm64"` |
| Windows API 名 | 包装调用时逐字保留 | `RegSetKeyValueW`、`ShellExecuteExW` |

不要给微软 manifest 里的名称另起"友好"名字。`microsoft.visualcpp.dia.sdk` 就保持这个字符串；唯一允许的间接层是一个包装常量。

## 3. 模块边界

```
main.rs ──► cli.rs ──────────┐
   │                         ├──► core/*
   └────► gui/*  ────────────┘
                 └──► event.rs, error.rs
```

- `core/*` 与 UI 无关，不得依赖 `cpui`。它通过 `Event` 通道汇报进度，接收 `&dyn Fn(Event)` 回调（或 `mpsc::Sender<Event>`）—— 绝不允许 `Waker`。
- `gui/*` 可以读取 `core` 类型，但 `App::ui` 内不得做 I/O、网络、注册表写入或进程启动。这些都发生在工作线程。
- `cli.rs` 收集参数、以同步方式运行同一套 `core` 流水线，并把 `Event` 打印为纯文本。两个前端都不复制安装逻辑。
- `error.rs` 与 `event.rs` 是唯一允许被所有层引用的模块。

## 4. CPUI 规则

CPUI 在帧处理输入时会重新运行 `App::ui`，因此 `ui()` 必须幂等：

1. **除控件状态外无副作用。** 不写文件、不联网、不 `spawn`、不做"只能发生一次"的日志。交互结果（`clicked()`、`changed()`）只在第一次运行报告，是触发工作的正确位置。
2. **状态全部放在 app 结构体里。** 文本缓冲、选择项、阶段、日志行、是否正在下载 —— 都是 `GuiApp` 的字段，以 `&mut` 传给控件。
3. **一条语句一个控件。** 控件在放置前借用 `ui`；需要读取多个结果（`hovered()`、`rect()`）时保存 `.response()`。
4. **事件排空放在 `ui()` 开头**，且只把值从通道搬进 app 字段，绝不阻塞（用 `try_recv`，不用 `recv`）。
5. **按需重绘。** 只有真正基于时间的 UI（例如已用时长标签）才调用 `ui.request_repaint_after(...)`；工作线程每批事件调用一次 `Waker::wake`，而不是每个事件一次，且频率不超过约 30 次/秒。
6. **无障碍。** 每个控件都有可见标签；优先使用 `ui.heading`、`.label(...)` 与 `ui.rich_text` 链接，而不是手绘文本，保证无障碍树有意义、`ctx.accessibility()` 测试能按角色与名称找到控件。

## 5. 错误处理

- 每个模块拥有自己的 `thiserror` 枚举描述其失败族。`error::Error` 是顶层并集；模块返回自己的错误类型，并用 `#[from]` 转换。
- `anyhow::Result` 只出现在 `main.rs` 与工作线程入口。
- 测试之外禁止 `unwrap` / `expect` / `panic!`。使用 `?` 加上带上下文的变体。对于真正结构性的不变量（例如 `Mutex` 中毒），允许带信息的 `expect`，且必须写明不变量是什么。
- 到达用户的错误保持上游文案，因为 CLI 字符串是兼容性表面的一部分：

  | 情形 | 文案 |
  | --- | --- |
  | 未知参数 | 整个用法块，退出码 1 |
  | 目标架构错误 | `Invalid target architecture: <value>` |
  | 宿主架构错误 | `Invalid host architecture: <value>` |
  | MSVC 版本错误 | `Invalid MSVC version: <value>` |
  | SDK 版本错误 | `Invalid SDK version: <value>` |
  | 目标目录非空 | `Destination folder is not empty.` |
  | 无权限 | `No access to the destination folder, try running this program as administrator.` |
  | 无法创建 | `Destination folder cannot be made.` |
  | 拒绝许可 | `License was not accepted, cannot proceed further.` |

- GUI 把同样的文案作为首行，技术细节（HTTP 状态、路径、manifest 键名）放在第二行并允许选中复制。绝不展示原始 `Debug` 输出。
- 退出码：`0` 成功，`1` 任意失败，`2` 在 CLI 扩展时保留给参数解析失败。用户主动取消仅在显式取消的情况下才算失败。

## 6. `unsafe` 策略

- `unsafe` 只允许出现在三个模块：`core/process.rs`（提权、`ShellExecuteExW`、等待、固定窗口样式）、`core/env.rs`（注册表）、`core/paths.rs`（需要 Win32 的文件系统探测）。
- 每个 `unsafe` 块都带 `// SAFETY:` 注释，写明所维护的不变量以及由谁保证（通常是："指针指向长度为 `len` 的 `u16` 缓冲，末尾为 NUL，且在调用返回前一直存活"）。
- 优先使用安全封装：`std::fs`、`std::process::Command`、`std::os::windows::fs`。只有标准库未暴露的能力才使用 `windows-sys`。
- `windows-sys` 功能按模块族开启（`Win32_System_Registry`、`Win32_UI_Shell`、`Win32_System_Threading` …），绝不开整个 `Win32`。
- 不自己写 FFI，不使用 `transmute`，除上述之外不做裸指针算术。

## 7. 线程与取消

- 每次安装运行一个工作线程。它拥有 `Session`，执行网络与文件系统操作，并通过有界 `mpsc::channel` 发送 `Event`。
- GUI 线程持有 `Receiver` 与 `cpui::Waker`；工作线程克隆 `Waker`，在一批事件入队后调用 `wake()`。
- 取消标志是 `Arc<AtomicBool>`，在文件之间与阶段之间检查。被取消的运行仍会删除自己的临时目录并上报 `Error::Cancelled`；绝不留下看似完整却是半成品的安装目录。`devcmd.bat` 最后生成，因此它的存在即代表安装完整。
- 本 crate 不使用 `tokio`，不写 `async fn`。若将来确实需要并发下载，用 `std::thread::scope` 加有界线程池，并保持 `mpsc` 契约。

## 8. 字符串与路径

- 所有 API 边界使用 `PathBuf` / `Path`；只有在展示或构造交给 `msiexec` 的命令行时才转成 `String`。
- 绝不用字符串拼接写入定长缓冲来构造命令行。使用 `Command::arg`，它自带正确引号。必须用 `ShellExecuteExW` 时，显式构造宽字符串并拒绝内嵌 NUL。
- 长路径支持：需要 Win32 API 时传 `\\?\` 前缀路径，但面向用户的路径保持无前缀。不要假设 `MAX_PATH`。
- manifest 字符串（`fileName`、URL）来自 JSON 文档，视为不可信输入。在触碰文件系统前拒绝绝对路径、`..` 组件与 NUL 字节，并且只用 `dest.join(relative)` 拼接。
- 编码：CLI 读写 UTF-8；控制台输出遇到非 UTF-8 时不得 panic。

## 9. 日志与进度

- `Stage` 变体与上游顺序和文案一致，便于对比日志：
  `DownloadingManifests`、`ParsingManifests`、`DownloadingPackages`、`InstallingMsvc`、`InstallingSdk`、`InstallingDebugInfo`、`InstallingDia`、`WritingScripts`、`Cleanup`、`SettingEnvironment`、`Done`。
- 每个长阶段至少发出一个 `Event`，避免 GUI 看起来卡死。
- 逐文件进度以受限频率发出（按大小增量或每 100 ms 一次），而不是每次读取都发。
- 这一节流由 `download_to_file` 统一实现，任何阶段都不必重复实现。
- `Event::File { total: 0 }` 表示“本批总数尚未确定”——解压与安装阶段只能边做边统计；下载阶段始终上报真实总数。
- CLI 输出到 stdout；错误与警告到 stderr。GUI 日志列表保留最后 500 行（环形缓冲）并支持选中。

## 10. 测试

- 单元测试在代码旁边（`#[cfg(test)] mod tests`），用于测试私有辅助函数；集成测试在 `tests/`，用于测试模块的公开表面。
- `tests/fixtures/` 下是裁剪过的真实 manifest。任何测试都不得联网，也不得触碰真实的 `C:\BuildTools`。
- `devcmd.bat` / `devcmd.ps1` 的黄金文件以原始字符串内联在 `tests/scripts_golden.rs`；diff 能直接看出变化的变量。
- GUI 测试使用 `cpui::Offscreen` + `cpui::Context`：驱动 `input.pointer`、`input.pressed`、`input.released`，调用 `ctx.frame(&mut target, &mut app)`，然后断言 app 状态与 `ctx.accessibility()`。不打开窗口，可在 CI 中无头运行。
- 每个缺陷修复都要新增或更新一个"修复前会失败"的测试。这是审查的门槛。
- `.github/workflows/ci.yml` 在 `windows-latest` 上执行与本地完全相同的门槛，并设置 `CARGO_NET_OFFLINE: "true"`，让意外的网络访问直接失败而不是悄悄通过：`cargo fmt --all --check`、`cargo clippy --all-targets --locked -- -D warnings`、`cargo test --all-targets --locked`，最后 `cargo build --release --locked`。无 secrets、无矩阵、无 Windows 之外的平台。
- 手动验证清单（保存在任务文件中，不进 CI）：空目录全新安装；非空目录安装（必须拒绝）；`list` 输出；`env=user` 后新开 shell 能看到 `cl`；`env=global` 需要提权；Preview 渠道安装；ARM64 交叉目标安装；`target=x64+x86` 后分别编译两种目标；在既有 `x64` 安装上追加 `x86`。

## 11. 依赖

- 新增 crate 需要：PR 描述里的一句话说明、`README.md` 技术栈表格中的一行，并确认在 `rust-version = "1.99"` 下可构建。
- 优先 `default-features = false` 加最小可用特性集。`ureq` 使用系统 TLS（SChannel），不再捆绑第二套 TLS 栈。
- 不允许引入会启动运行时、打开 GPU 设备、内嵌浏览器或自带安装器的 crate：那与本项目的初衷相悖。

## 12. 文件、注释与提交

- 模块保持在约 400 行以内；按职责拆分，不玩行数把戏。
- 每个文件以 `//!` 头开始，说明用途与所镜像的上游函数。
- 公开项写 `///` 文档；契约不明显处给一个简短示例。注释用英文解释*为什么*，不复述代码。
- 提交信息：`area: 祈使句摘要`（`manifest: reject payloads with absolute paths`），一次提交只做一件事，并在同一次提交里把任务文件中对应步骤标为 `[x]`。
- `Cargo.lock` 与三对文档要在所描述变更的同一次提交中更新。

## 13. 兼容性契约

- CLI 参数、默认值，以及第 5 节的用户可见文案是**冻结**的。修改它们属于破坏性变更，需要在 `README.md` 中说明并新增任务条目。
- 裸调用 `ezbuildtools.exe` 打开 GUI；**只要**带参数就走命令行。上游的 `gui` 参数已移除，因为窗口成了默认；上游「裸调用 = 控制台安装」也不再直接对应 —— 脚本至少要带一个参数。这是参数面上唯一的差异，且是有意为之（任务 006）。
- 安装后的目录结构（`VC\Tools\MSVC\<ver>`、`Windows Kits\10\Include\<sdk>`、`devcmd.bat` / `devcmd.ps1`、`VC\Auxiliary\Build\vcvars*.bat`）同样冻结：现有构建脚本与 `nvcc` 兼容方案依赖它。
- `target=` 接受 `+` 连接的列表（`target=x64+x86`）。第一个目标是**主目标**：它占用 `devcmd.bat` / `devcmd.ps1` 与环境变量，语义与单目标安装完全一致；每个额外目标追加 `devcmd-<arch>.bat` / `devcmd-<arch>.ps1`，主目标那一对保持上游逐字节不变（任务 008）。
- 非空目录仍以冻结文案拒绝，**除非**它是本工具、同一工具集发布版本、同一宿主的既有安装，此时改为增量扩展（任务 007）。判定只读目录结构，从不使用状态文件：某个目标只有在其 `VC\Tools\MSVC\<ver>\bin\Host<host>\<target>` 与 `Windows Kits\10\Lib\<sdk>\{ucrt,um}\<target>` 都存在时才算已安装。比对刻意停在「发布」级 —— 目录里是显示版本（`14.44.35207`、`10.0.26100.0`），请求里是 manifest 版本（`14.44.17.14`、`26100`），且没有载荷记录二者映射 —— 因此工具集比 `major.minor`、SDK 比 build 段；不匹配即按「非空」拒绝。
- SDK 载荷的 `Installers` 前缀同时接受两种分隔符（`Installers\` 与 `Installers/`）。上游只裁掉反斜杠，而当前 manifest 的 SDK MSI 全部使用正斜杠，严格照搬会一个 SDK 安装器都不下载，从而破坏安装的 SDK 部分。
- `Path` 以 `REG_SZ` **或** `REG_EXPAND_SZ` 读回。上游只请求 `REG_SZ`，因此它自己第二次 `env=user` 运行时会读不到任何内容，把用户的 `PATH` 覆盖成 `%BUILD_TOOLS_BIN%`。接受两种类型是唯一差异，且保留已有条目。
- 注册表写入失败是硬错误（`Error::Environment`）。上游忽略所有返回码，未提权的 `env=global` 会"成功"却什么都没写。

## 14. 有意偏离上游之处

有六处上游行为**不**照搬，因为上游的写法是缺陷或限制而非契约。每一条都是增量式的：上游能用的场景在这里同样能用。

| 上游 | 本项目 | 原因 |
| --- | --- | --- |
| 只认 `Installers\` 前缀 | `Installers\` 与 `Installers/` 都认 | 上游自己的 manifest 用正斜杠写 SDK 载荷，它的判断会把它们全部跳过。 |
| `Path` 只按 `REG_SZ` 读取 | `REG_SZ` 与 `REG_EXPAND_SZ` 都读 | 否则第二次 `env=user` 会覆盖用户的 `PATH`。 |
| 忽略注册表写入失败 | 返回 `Error::Environment` | 未提权的 `env=global` 静默"成功"会掩盖一个坏掉的安装。 |
| 探测文件夹后看 `GetLastError() == ERROR_ACCESS_DENIED` | 读取进程令牌的 `TokenElevation` | 该错误码对"只是不可写"的文件夹同样成立；令牌回答的才是真问题。 |
| 以 `appid` 命名的隐藏消息窗口 | 带超时的命名互斥量 | 同样的单实例保证，无需窗口；第二个实例等待而不是退出。 |
| 一次安装只服务一个目标架构 | 请求目标的并集，且可后续追加（`target=x64+x86`） | 同一目录服务多个目标；追加时只下载缺失部分。主目标保持上游脚本逐字节不变。 |
