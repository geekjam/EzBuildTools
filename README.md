# EzBuildTools

<!-- CI badge: uncomment once the repository has a remote (replace OWNER/REPO).
[![CI](https://github.com/OWNER/REPO/actions/workflows/ci.yml/badge.svg)](https://github.com/OWNER/REPO/actions/workflows/ci.yml)
-->

A portable installer for the **MSVC compiler toolchain and the Windows SDK**, rebuilt in Rust with the
[CPUI](https://cpui.io/) immediate-mode GUI framework.

It downloads the standalone MSVC compiler, linker and related tools, plus the headers and libraries of
the Windows SDK, into a single portable folder — **without installing Visual Studio**. Only the bare
minimum components are fetched: no UWP / Store / WindowsRT payloads, just what a native desktop
application needs.

EzBuildTools is a Rust reimplementation of
[Data-Oriented-House/PortableBuildTools](https://github.com/Data-Oriented-House/PortableBuildTools)
(a ~10k-line single-file C11 program with a Win32 dialog GUI). The goal is **1:1 behavioral parity**:
the same download source, the same package selection rules, the same installation layout, the same
generated `devcmd.bat` / `devcmd.ps1`, the same cleanup pass, and the same command-line interface —
with a modern, fully Rust codebase and a CPU-rendered GUI that has no GPU or runtime dependencies.

> Documentation index: [FileTree.md](FileTree.md) · [Standards.md](Standards.md)
> 中文文档：[README.zh.md](README.zh.md) · [FileTree.zh.md](FileTree.zh.md) · [Standards.zh.md](Standards.zh.md)

## Goals

1. **Portable** — everything lands in one folder (default `C:\BuildTools`); nothing is written to the
   registry except when the user explicitly opts into environment-variable setup.
2. **Faithful** — same manifests, same version lists, same package IDs, same install steps as the
   upstream tool, so an EzBuildTools install is interchangeable with a PortableBuildTools install.
3. **Small and dependency-free at runtime** — a single `.exe`, no GPU, no webview, no .NET, no CRT
   redistributable to deploy. CPUI renders on the CPU and takes its fonts from the system.
4. **Two front ends, one engine** — a graphical installer for interactive use and a scriptable CLI for
   CI, both driving the same `core` modules.

## Features

### Installation engine

- Fetches the official Visual Studio channel manifests
  (`https://aka.ms/vs/17/release/channel` and `https://aka.ms/vs/17/pre/channel`) and resolves the
  Build Tools manifest and the English license URL.
- Parses the Build Tools manifest to enumerate available **MSVC** versions
  (`microsoft.vc.<ver>.tools.host*.target*.base`) and **SDK** versions
  (`microsoft.visualstudio.component.windows1{0,1}sdk.*`), for both the Release and Preview channels.
- Resolves and downloads the payload set:
  - MSVC: DIA SDK, CRT headers/source, ASAN and PGO headers, host/target tools, premium tools,
    CRT desktop/store, PGO/ASAN libs, and the redistributable package (with the legacy
    `microsoft.visualcpp.crt.redist.*` fallback).
  - SDK: the umbrella component's dependency, then the selected MSI installers and the `.cab` payloads
    referenced by those MSIs (discovered by scanning each MSI for `.cab` records).
- Extracts MSVC `.zip` payloads (files under `Contents/`) into the destination folder.
- Runs the SDK `.msi` payloads administratively (`msiexec /a … /quiet TARGETDIR=…`) and waits for each.
- Copies debug non-redist binaries and `msdia140.dll` into the matching `Host<arch>` tool folder
  (`VC\Redist\MSVC\<ver>\debug_nonredist\<container>\*` into `bin\Host<host>\<container>\*`,
  `DIA%20SDKin\{amd64,arm,arm64}\msdia140.dll` into every `bin\Host<host>\*` folder).
- Generates `devcmd.bat` and `devcmd.ps1` with `INCLUDE`, `LIB`, `PATH`, `VCToolsInstallDir`,
  `WindowsSDKDir`, `WindowsSDKVersion`, `VSCMD_ARG_{HOST,TGT}_ARCH`, plus `BUILD_TOOLS_BIN`.
- Trims the result: removes Store/UWP/onecore/enclave/Auxiliary content, foreign architectures,
  `Catalogs`, `DesignTime`, `chpe`, `ucrt_enclave`, `Common7`, `DIA%20SDK`, `VC\Redist`, leftover
  `.msi` files, `vctip.exe` telemetry and the staging folder — every removal tolerant of a path the
  manifest did not produce.
- Optionally writes `INCLUDE`, `LIB`, `PATH`, `BUILD_TOOLS_BIN`, `VCToolsInstallDir`, `WindowsSDKDir`,
  `WindowsSDKVersion`, `VSCMD_ARG_*_ARCH` to `HKCU\Environment` or to the machine key, appending
  `%BUILD_TOOLS_BIN%` to `Path` as `REG_EXPAND_SZ` only when it is not already an entry.
- Supports both `x64` / `x86` / `arm` / `arm64` targets and `x64` / `x86` / `arm64` hosts, and several
  targets in one install (`target=x64+x86`).
- Adds a target to an existing install instead of starting over: the missing targets' payloads are
  downloaded, the installed ones are left untouched. The primary target keeps `devcmd.bat` /
  `devcmd.ps1`; every extra target gets `devcmd-<arch>.bat` / `devcmd-<arch>.ps1`.
- One installer at a time per session (a named mutex instead of upstream's hidden message window); a
  second instance waits for the first rather than corrupting its workspace.

### Graphical installer (CPUI)

- Single window: channel toggle (Release / Preview), MSVC version, SDK version, host arch, target
  (including `x64 + x86`), destination folder with a native folder picker, license checkbox with a
  clickable license link, and Install / Cancel.
- Fixed-size window (760 × 640): no maximize box and no drag-resize, so the layout never reflows; the
  form body scrolls while Install / Quit stay pinned to the bottom.
- Live manifest loading with a busy state; version dropdowns are populated from the parsed manifests.
- Destination validation: writability probe, non-empty-folder refusal, an elevation hint when the
  target needs administrator rights, and an "existing installation found" hint when the run will
  extend an install instead.
- Download and install progress driven from a background worker thread through `Waker`, with per-file
  and per-stage status text.
- Post-install result view: success message, log-out / reboot advice when environment variables were
  written, and an "Open folder" action.
- Elevation: when the destination needs administrator rights, or `env=global` is chosen, the run is
  handed to a `runas` child that this process waits on, as upstream's dialog does.

### Command-line interface

Same flags as upstream, except `gui` — the GUI is now what a bare invocation gets:

```
ezbuildtools.exe [list] [accept_license] [preview_mode]
                 [msvc=<version>] [sdk=<version>]
                 [target=x64|x86|arm|arm64[+...]] [host=x64|x86|arm64]
                 [env=none|user|global] [path="C:\BuildTools"]
```

**No arguments opens the graphical installer; any argument selects the command line**, so a
scripted run always names at least one flag. Upstream runs its console installer for a bare
invocation; together with the removed `gui` flag, that is the only difference in the flag surface.

| Flag | Meaning |
| --- | --- |
| `list` | Print all available MSVC and SDK versions for both channels and exit. |
| `accept_license` | Accept the license non-interactively (default: ask on the console). |
| `preview_mode` | Use the Preview channel instead of the Release channel. |
| `msvc=<ver>` | MSVC toolchain version to install (default: latest available). |
| `sdk=<ver>` | Windows SDK version to install (default: latest available). |
| `target=<arch>` | Target architecture, or several joined with `+` such as `x64+x86` (default: `x64`). |
| `host=<arch>` | Host architecture (default: `x64`). |
| `env=<mode>` | Also write environment variables: `none` (default), `user`, `global`. |
| `path=<dir>` | Installation folder (default: `C:\BuildTools`). |
| `?` / unknown flag | Print usage and exit with code 1. |

## Tech stack

| Area | Choice |
| --- | --- |
| Language | Rust 2024 edition, MSRV 1.99 (`rust-version` in `Cargo.toml`; CPUI itself needs 1.89) |
| GUI | [`cpui`](https://crates.io/crates/cpui) 0.1.4 — immediate mode, CPU-rendered, no GPU |
| HTTP | [`ureq`](https://crates.io/crates/ureq) 3.6 — blocking, `native-tls` so Windows uses SChannel, `gzip` on |
| JSON | [`serde`](https://crates.io/crates/serde) + [`serde_json`](https://crates.io/crates/serde_json) (borrowed `&str` where possible) |
| Zip | [`zip`](https://crates.io/crates/zip) 9.9 — `default-features = false, features = ["deflate"]` |
| Win32 | [`windows-sys`](https://crates.io/crates/windows-sys) 0.101 — registry, `ShellExecuteExW`, elevation, `MessageBoxW`, temp paths |
| Errors | [`thiserror`](https://crates.io/crates/thiserror) in modules, [`anyhow`](https://crates.io/crates/anyhow) at the binary boundary |
| Tests | `cargo test` + CPUI `Offscreen` / `Context` headless UI tests, JSON fixtures under `tests/fixtures/` |
| CI | GitHub Actions on `windows-latest`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets --locked`, offline, no secrets |
| Icons | `assets/ezbuildtools.ico` is upstream `source/pbt.ico` verbatim (16–256 px); its 256 px layer is `assets/window.png`, compiled in with `include_bytes!` and decoded with `Bitmap::from_png` (PNG support is always compiled into CPUI 0.1.4; the `png` feature is a no-op kept for compatibility). The icon pipeline is `ico → 256 px PNG → include_bytes! → Bitmap::from_png → Options::icon`. |

Deliberately **not** used: `tokio` (a single worker thread plus `mpsc` matches CPUI's `Waker` model),
any GPU/graphics stack, any webview, and any installer framework. The tool is Windows-only by nature
(MSVC, MSI, registry), which is enforced at compile time.

## How to run

Prerequisites: Windows 10/11, Rust 1.99 or newer (`rustup default stable`). Linking needs the MSVC
build tools and a Windows SDK, which is exactly what this program installs — a bare machine has to
bootstrap with an existing Visual Studio, Build Tools or portable MSVC install.

```powershell
# GUI: no arguments opens the graphical installer
cargo run --release

# List available versions
cargo run --release -- list

# Unattended install, latest MSVC + SDK, x64 host and target
cargo run --release -- accept_license path="C:\BuildTools"

# Install into a portable folder and register the environment for the current user
cargo run --release -- accept_license env=user path="D:\BuildTools"

# Preview channel, specific versions, cross-compile for ARM64
cargo run --release -- accept_license preview_mode msvc=14.44.35207 sdk=10.0.26100.0 target=arm64

# One install that builds both x64 and x86
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"

# Later: add x86 to an install that only had x64
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"
```

Build a distributable single executable:

```powershell
cargo build --release
# target\release\ezbuildtools.exe
```

The release profile in `Cargo.toml` uses `lto = "fat"`, `codegen-units = 1`, `strip = true` and
`panic = "abort"` to keep the binary small. The executable keeps the Windows console subsystem, as
upstream does: the command-line mode needs stdout, and the graphical mode detaches the console itself
with `FreeConsole`, so a GUI run shows no console window.

After installation, activate the toolchain from the target folder:

```bat
C:\BuildTools\devcmd.bat
cl /?
```

or with PowerShell:

```powershell
. C:\BuildTools\devcmd.ps1
cl /?
```

A multi-target install keeps those two files for its primary target (the first one named) and adds one
pair per extra target:

```bat
C:\BuildTools\devcmd.bat
C:\BuildTools\devcmd-x86.bat
```

## Installing into a non-empty folder

Refused, exactly like upstream — with one exception. The installer validates that the destination is
either absent (and creatable), present and empty, or an **install of this tool with the same toolset
release and host**, which it then extends: only the targets that are missing are downloaded and
installed, the others are left alone. The exception is what makes `target=x64+x86` on an existing
`x64` install cheap. Anything else in the folder still means "not empty" and is refused, which keeps a
portable toolchain folder unambiguous and prevents the cleanup pass from deleting unrelated files.

The check reads the folder layout rather than a state file, so the answer is always the truth on disk:
a target counts as installed only when its `bin\Host<host>\<target>` tools **and** both of its
`Lib\<sdk>\{ucrt,um}\<target>` library folders are present. The version comparison is coarse on
purpose — the folder names are display versions (`14.44.35207`, `10.0.26100.0`) and the request carries
manifest versions (`14.44.17.14`, `26100`), so toolsets match on `major.minor` and SDKs on their build
component.

## Relationship to upstream

- Upstream: C11, single translation unit (`pbt.c` + `base.h`), Win32 `DialogBox` UI, miniz, hand-written
  JSON scanner, `WinHTTP`/`WinINet` downloads.
- This project: same behavior, split into testable Rust modules; `serde_json` instead of a hand-written
  scanner; `zip` instead of miniz; CPUI instead of a Win32 dialog.
- Upstream has no license file. This project ships the Rust sources only; the downloaded Microsoft
  packages remain governed by the license shown in the installer, whose URL is read from the official
  channel manifest.
- Upstream installs one target per folder. This project installs the union of the requested targets in
  one folder, and can add a target later without reinstalling the others; the primary target keeps the
  upstream `devcmd.bat` / `devcmd.ps1` byte for byte, and the environment variables still describe only
  that primary target.
- Upstream only recognises `Installers\` (backslash) as the SDK payload prefix; the current Microsoft
  manifest writes the SDK MSIs with a forward slash (`Installers/Windows SDK Desktop Libs …`) and only
  the `.cab` payloads with a backslash. Both separators are accepted here, because taken literally the
  backslash-only test would download no SDK installer at all.

## Roadmap

Tracked in `.task/` (see `/ezplan`); tasks 001–006 are complete and archived.

Status: feature-complete against upstream. The crate skeleton, the manifest layer, the command-line
install pipeline, the CPUI window, the debug-info / DIA post-processing, the cleanup pass,
environment-variable writing, the elevated re-launch and the offline CI workflow are all in place.
The manual checklist in `.task/archive/005.environment-cleanup-elevation-and-ci.md` lists the checks
that need a real machine with network access; the automated suite runs offline.
