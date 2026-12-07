# EzBuildTools

![The EzBuildTools graphical installer](assets/ScreenShot.jpg)

A portable installer for the **MSVC compiler toolchain and the Windows SDK**, rebuilt in Rust with the
[CPUI](https://cpui.io/) immediate-mode GUI framework. It downloads the standalone MSVC compiler,
linker and related tools, plus the headers and libraries of the Windows SDK, into a single portable
folder — **without installing Visual Studio** — and trims the result down to what a native desktop
application needs: Store / UWP / onecore / enclave content is removed after installation.

EzBuildTools is a Rust reimplementation of
[Data-Oriented-House/PortableBuildTools](https://github.com/Data-Oriented-House/PortableBuildTools)
(a ~10k-line single-file C11 program with a Win32 dialog GUI). The goal is **1:1 behavioral parity**:
the same download source, package selection, installation layout, generated `devcmd.bat` /
`devcmd.ps1`, cleanup pass and command-line flags — in a testable Rust codebase whose GUI renders
on the CPU and needs no GPU or runtime dependencies.

> Documentation index: [FileTree.md](FileTree.md) · [Standards.md](Standards.md)
> 中文文档：[README.zh.md](README.zh.md) · [FileTree.zh.md](FileTree.zh.md) · [Standards.zh.md](Standards.zh.md)

## How to run

Prerequisites: Windows 10/11 and Rust 1.99 or newer (`rustup default stable`). Linking needs the MSVC
build tools and a Windows SDK — exactly what this program installs — so a bare machine has to
bootstrap with an existing Visual Studio, Build Tools or portable MSVC install.

```powershell
# GUI: a bare invocation opens the graphical installer
cargo run --release

# List every available MSVC and SDK version of both channels
cargo run --release -- list

# Unattended install into a portable folder, registering the environment for the current user
cargo run --release -- accept_license env=user path="D:\BuildTools"

# Pinned versions (the values `list` prints), ARM64 target
cargo run --release -- accept_license msvc=14.44.17.14 sdk=26100 target=arm64

# Preview channel instead of Release
cargo run --release -- accept_license preview_mode

# One folder for x64 and x86; run again later to add a missing target
cargo run --release -- accept_license target=x64+x86 path="D:\BuildTools"
```

Build the distributable single executable:

```powershell
cargo build --release
# target\release\ezbuildtools.exe
```

The release profile (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`) keeps the
binary small. The executable keeps the Windows console subsystem, as upstream does: the command-line
mode needs stdout, while the graphical mode detaches the console itself with `FreeConsole` and shows
no console window.

After installation, activate the toolchain from the target folder with `devcmd.bat` or `devcmd.ps1`:

```bat
C:\BuildTools\devcmd.bat
cl /?
```

A multi-target install keeps those two files for its primary (first-named) target and adds one
`devcmd-<arch>.bat` / `devcmd-<arch>.ps1` pair per extra target, for example `devcmd-x86.bat`.

## Features

### Installation engine

- Fetches the official Visual Studio channel manifests
  (`https://aka.ms/vs/17/release/channel` and `.../pre/channel`) and resolves the Build Tools
  manifest and the English license URL.
- Enumerates the available **MSVC** versions (`microsoft.vc.<ver>.tools.host*.target*.base`) and
  **SDK** versions (`microsoft.visualstudio.component.windows10sdk.*` / `...windows11sdk.*`) for both
  channels.
- Resolves and downloads the payload set: the MSVC packages (DIA SDK, CRT headers and source, ASAN
  and PGO headers, host/target tools, premium tools, CRT desktop/store, PGO/ASAN libraries, and the
  redistributable with the legacy `microsoft.visualcpp.crt.redist.*` fallback), plus the SDK
  component's dependency, its MSI installers and the `.cab` payloads those MSIs reference.
- Extracts the MSVC `.zip` payloads (files under `Contents/`), runs the SDK `.msi` payloads
  administratively (`msiexec /a … /quiet TARGETDIR=…`) and waits for each, then copies debug
  non-redist binaries and `msdia140.dll` into the matching `bin\Host<host>\…` folders.
- Generates `devcmd.bat` / `devcmd.ps1` with `INCLUDE`, `LIB`, `PATH`, `VCToolsInstallDir`,
  `WindowsSDKDir`, `WindowsSDKVersion`, `VSCMD_ARG_{HOST,TGT}_ARCH` and `BUILD_TOOLS_BIN`.
- Trims the result: Store/UWP/onecore/enclave/Auxiliary content, foreign architectures, `Catalogs`,
  `DesignTime`, `chpe`, `ucrt_enclave`, `Common7`, `DIA%20SDK`, `VC\Redist`, leftover `.msi` files,
  `vctip.exe` telemetry and the staging folder — every removal tolerant of a path the manifest did
  not produce.
- Optionally writes the environment variables to `HKCU\Environment` or the machine key
  (`env=user` / `env=global`), appending `%BUILD_TOOLS_BIN%` to `Path` as `REG_EXPAND_SZ` only when it
  is not already an entry.
- Supports `x64` / `x86` / `arm` / `arm64` targets and `x64` / `x86` / `arm64` hosts, several targets
  per install (`target=x64+x86`), and adding a target to an existing install without reinstalling the
  others.
- Runs one installer at a time per session (a named mutex instead of upstream's hidden message
  window); a second instance waits for the first rather than corrupting its workspace.

### Graphical installer

- A single fixed-size window (760 × 640, not resizable): channel toggle (Release / Preview), MSVC and
  SDK version dropdowns, host and target architecture, destination folder with a native folder
  picker, environment mode, license checkbox with a clickable link, and Install / Quit. The form body
  scrolls while the actions stay pinned to the bottom.
- Live manifest loading with a busy state; destination validation with a writability probe, refusal
  of a non-empty folder, an elevation hint, and an "existing installation found" hint when the run
  will extend an install instead.
- Download and install progress driven from a background worker thread through `Waker`, with
  per-file and per-stage status, a log tail and a Cancel button.
- Result view with the success message, log-out / reboot advice when environment variables were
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

**No arguments opens the graphical installer; any argument selects the command line**, so a scripted
run always names at least one flag. Upstream runs its console installer for a bare invocation; with
the removed `gui` flag, that is the only difference in the flag surface.

| Flag | Meaning |
| --- | --- |
| `list` | Print all available MSVC and SDK versions for both channels and exit. |
| `accept_license` | Accept the license non-interactively (default: ask on the console). |
| `preview_mode` | Use the Preview channel instead of the Release channel. |
| `msvc=<ver>` | MSVC version to install, as listed by `list` (default: newest). |
| `sdk=<ver>` | Windows SDK version to install, as listed by `list` (default: newest). |
| `target=<arch>` | Target architecture, or several joined with `+` such as `x64+x86` (default: `x64`). |
| `host=<arch>` | Host architecture (default: `x64`). |
| `env=<mode>` | Also write environment variables: `none` (default), `user`, `global`. |
| `path=<dir>` | Installation folder (default: `C:\BuildTools`). |
| `?` / unknown flag | Print usage and exit with code 1. |

## Installing into a non-empty folder

Refused, as upstream — with one exception: a folder that is an existing install of this tool with the
same toolset release and host is extended, and only the missing targets are downloaded and installed.
That is what makes `target=x64+x86` on an existing `x64` install cheap. Anything else in the folder
still means "not empty" and is refused, which keeps the portable toolchain folder unambiguous and
prevents the cleanup pass from touching unrelated files.

The check reads the folder layout rather than a state file: a target counts as installed only when
its `bin\Host<host>\<target>` tools **and** both its `Lib\<sdk>\{ucrt,um}\<target>` library folders
are present. The version comparison is coarse on purpose — the folder names are display versions
(`14.44.35207`, `10.0.26100.0`) while requests carry manifest versions (`14.44.17.14`, `26100`), so
toolsets match on `major.minor` and SDKs on their build component.

## Relationship to upstream

- Upstream installs one target per folder; this project installs the union of the requested targets
  and can add one later. The primary target keeps the upstream `devcmd.bat` / `devcmd.ps1` byte for
  byte, and the environment variables still describe only that primary target.
- Upstream only recognises `Installers\` (backslash) as the SDK payload prefix; the current Microsoft
  manifest writes the SDK MSIs with a forward slash and only the `.cab` payloads with a backslash.
  Both separators are accepted here, because the backslash-only test would download no SDK installer
  at all.
- Upstream has no license file. This project ships the Rust sources only; the downloaded Microsoft
  packages remain governed by the license shown in the installer, whose URL is read from the official
  channel manifest.

## Tech stack

| Area | Choice |
| --- | --- |
| Language | Rust 2024 edition, MSRV 1.99 (`rust-version` in `Cargo.toml`; CPUI itself needs 1.89) |
| GUI | [`cpui`](https://crates.io/crates/cpui) 0.1.4 — immediate mode, CPU-rendered, no GPU |
| HTTP | [`ureq`](https://crates.io/crates/ureq) 3.6 — blocking, `native-tls` (SChannel on Windows), `gzip` |
| JSON | [`serde`](https://crates.io/crates/serde) + [`serde_json`](https://crates.io/crates/serde_json), borrowing `&str` where possible |
| Zip | [`zip`](https://crates.io/crates/zip) 9.9 — `default-features = false, features = ["deflate"]` |
| Win32 | [`windows-sys`](https://crates.io/crates/windows-sys) 0.101 — registry, elevation, `ShellExecuteExW`, temp paths |
| Errors | [`thiserror`](https://crates.io/crates/thiserror) in modules, [`anyhow`](https://crates.io/crates/anyhow) at the binary boundary |
| Tests | `cargo test` plus CPUI `Offscreen` headless UI tests; JSON fixtures in `tests/fixtures/` |
| CI | GitHub Actions on `windows-latest`: `cargo fmt --check`, `clippy -D warnings`, `cargo test --locked`, a release build, offline and without secrets |

Deliberately **not** used: `tokio` (one worker thread plus `mpsc` matches CPUI's `Waker` model), any
GPU/graphics stack, any webview, and any installer framework. The tool is Windows-only by nature
(MSVC, MSI, registry), which is enforced at compile time.

## Status

Tracked in `.task/`; tasks 001–009 are complete and archived. The crate skeleton, manifest layer,
command-line install pipeline, CPUI window, debug-info / DIA post-processing, cleanup pass,
environment-variable writing, elevated re-launch and offline CI are all in place — feature-complete
against upstream. 
