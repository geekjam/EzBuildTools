# FileTree

The layout of the single-crate `ezbuildtools` project. Files marked `(planned)` do not exist yet; the
remaining ones are created and tested. The right-most column maps each Rust module to
the upstream PortableBuildTools code it reproduces, which keeps the 1:1 parity reviewable.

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

## Root files

| Path | Purpose |
| --- | --- |
| `Cargo.toml` | Package metadata (`name = "ezbuildtools"`, edition 2024, rust-version 1.99), dependencies (`cpui`, `ureq`, `serde`, `serde_json`, `zip`, `windows-sys`, `thiserror`, `anyhow`), release profile (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`), and the `[[bin]]` target. |
| `.gitignore` | `/target` and `/bin`. |
| `rust-toolchain.toml` | Not used: the crate declares `rust-version = "1.99"` and builds with any newer toolchain, so a pinned toolchain file would only add friction. |
| `Cargo.lock` | Committed: the tool is a binary, so reproducible builds win. |
| `.gitignore` | `/target`, `/.task/archive` kept, editor and OS noise. |
| `README.md` / `README.zh.md` | Project overview, feature list, CLI reference, build and run instructions. |
| `FileTree.md` / `FileTree.zh.md` | This file: layout and per-file responsibility. |
| `Standards.md` / `Standards.zh.md` | Coding style, naming, error handling, threading and testing rules. |
| `assets/ezbuildtools.ico` | The installer icon, taken verbatim from upstream `source/pbt.ico` (16–256 px). Shipped next to the executable; the project has no installer to embed it into. |
| `assets/ScreenShot.jpg` | The window screenshot shown at the top of `README.md` / `README.zh.md`. |
| `assets/window.png` | The 256 × 256 layer of `ezbuildtools.ico`, compiled in with `include_bytes!`, decoded with `Bitmap::from_png` and passed to `Options::icon`. |

## Entry points

| Path | Purpose | Upstream counterpart |
| --- | --- | --- |
| `src/main.rs` | Thin binary: compiles only on Windows, delegates to `lib.rs::run`, and maps [`Error`] to exit codes (`Usage` prints the block to stdout, everything else goes to stderr). Keeps the console subsystem; the GUI detaches the console. | `main()` / `start()` dispatch |
| `src/lib.rs` | Library root: crate lints, the non-Windows `compile_error!`, module declarations, the `Command` enum, and `run()` which parses arguments and dispatches (the GUI when there are no arguments). | — |

## Command line and settings

| Path | Purpose | Upstream counterpart |
| --- | --- | --- |
| `src/options.rs` | `Options` struct: channel, msvc/sdk versions, host arch, target list (`targets`, the first one is the primary target), install path, env mode, `accept_license`, `subprocess` (upstream's internal `!`). `Arch::parse_targets` reads `x64+x86`, `primary_target()` / `targets_display()` name the first target and the request spelling. `EnvMode::relogin` names the log-out / reboot advice. Defaults (`x64`, `x64`, `C:\BuildTools`, `env=none`). `validate()` with the same error strings as upstream. | globals at the top of `pbt.c`, validation in `start()` |
| `src/cli.rs` | Argument scanner (`key=value`, bare flags and the internal `!`; no argument at all opens the GUI), `target=x64+x86`, usage text, `list` mode output, license prompt, console log output, the single-instance guard, and the subprocess path that skips the manifest download, destination check and license prompt. | argument loop, `list_versions` branch, `console_read`, the `subprocess_mode` branches |

## GUI (CPUI)

| Path | Purpose | Upstream counterpart |
| --- | --- | --- |
| `src/gui/mod.rs` | `window_options()` (760×640, `min_size(600, 420)`, `resizable(false)`, the `assets/window.png` icon) and `cpui::run(…, GuiApp::new(options))`; the CPUI entry point, the `App` trait wiring, the console detach, and the short-lived thread that calls `core::process::fix_window_styles` so the fixed window has no maximize box. | `DialogBox` + `dialog_proc` |
| `src/gui/app.rs` | `GuiApp` state machine: `Loading` → `Form` → `Running` → `Done` / `Failed`. Owns the worker `JoinHandle`, the event `Receiver`, the `Waker`, the log buffer and the cancel flag; drains events at the top of `ui()`. The target is the request spelling from `TARGET_CHOICES` (`x64` … `x64+x86`); `incremental_hint` marks a destination the run will extend. | `download_service_*`, the re-launch-as-subprocess handshake |
| `src/gui/form.rs` | The form view: channel toggle, MSVC/SDK dropdowns, host dropdown, target dropdown (including `x64 + x86`), destination text input, `FileDialog::open_folder()` browse button, license checkbox with a link that opens the URL, Install button gated on the checkbox, elevation hint, incremental-install hint. `probe()` asks `installed::mode` before the writability probe, so an extendable destination is `Incremental` rather than `NotEmpty`. | `dialog_refill`, `dialog_path_update`, `dialog_proc` control handling |
| `src/gui/progress.rs` | Progress view: stage label, per-file label, determinate/indeterminate progress bar, a scrollable log list, Cancel button. | `download_service` status icon + console output |
| `src/gui/result.rs` | Success/failure view: message, log-out or reboot advice for `env=user` / `env=global`, "Open folder", "Close". | message box in `start()` |

## Engine

| Path | Purpose | Upstream counterpart |
| --- | --- | --- |
| `src/core/mod.rs` | Re-exports the engine and defines `Session` (options + temp workspace + parsed catalog), the single mutable context passed to each stage. `load_catalog` fills it, `list_versions` renders both channels, `run_pipeline` orchestrates the install. | — |
| `src/core/manifest/mod.rs` | The `serde_json::Value` walk helpers (`parse_json`, `string_field`, `array_field`, `missing`) shared by every parser: the Microsoft documents have no usable schema and no guaranteed key order. | — |
| `src/core/manifest/channel.rs` | Reads `channelItems`, finds the manifest URL and the `en-us` license URL, and lists the license languages. | `parse_vsmanifest` |
| `src/core/manifest/buildtools.rs` | Reads `packages`, recognises MSVC and SDK packages by id prefix/suffix plus a digit-and-dot test, keeps languages and dependencies, and sorts version lists numerically. | `parse_manifest` |
| `src/core/manifest/payload.rs` | `Payload { file_name, url }`, the `Installers\` prefix rules, and the documented note that `sha256` is deliberately not enforced. | `extract_payload_info` |
| `src/core/catalog.rs` | The four upstream file-name constants, `Catalog` / `ChannelEntry`, `download_manifests` (fetch and write all four documents), `parse_catalog` (read them back) and `catalog_from_documents` (from text, for tests). | manifest download block in `start()` |
| `src/core/package_set.rs` | Builds the MSVC package ID list for a target set (shared ids once, per-target ids appended), the SDK MSI whitelist (one desktop-libs MSI per target, headers once) and the redist ID with its legacy fallback; `select` / `select_for` return a `Selection` carrying `targets`, the `missing` subset and the payload filters by ID, `language in {en-US, ""}` and the `Installers` prefix (either separator). Pure functions, no I/O. | `msvc_packages`, `sdk_packages`, `redist_name` blocks |
| `src/core/download.rs` | The `Fetcher` trait (`fetch` for documents, `open` for streams), `HttpFetcher` (native TLS / SChannel, gzip, 600 s timeout, 256 MB document limit) and `StaticFetcher` for canned documents. `download_to_file` streams into the workspace with a bounded progress rate, three retries with backoff and a `Content-Length` truncation check. | `download_file`, `download_service_thread` |
| `src/core/install/mod.rs` | The pipeline: detect what the destination already installs → download only the missing targets' payloads → MSVC unzip → SDK MSI → `verify_targets` on an add pass → resolve `VCToolsVersion`/`WindowsSDKVersion` → debug info / DIA → scripts → cleanup → env. Emits stage/file/byte events and honours cancellation between files. | `start()` |
| `src/core/install/msvc.rs` | Extracts each MSVC zip, keeping only entries under `Contents/`, mapping `/` to `\`, creating parent folders, preserving empty directories where required. | unzip block in `start()` |
| `src/core/install/msi.rs` | Reads an MSI and recovers the 36-byte `.cab` names that sit 32 bytes before each `.cab` marker; returns them for payload selection. | `.cab` scan loop |
| `src/core/install/sdk.rs` | Runs `msiexec /a "<msi>" /quiet TARGETDIR="<path>"` per MSI and waits for exit. | `ShellExecuteEx` block for the SDK |
| `src/core/install/postprocess.rs` | Copies `debug_nonredist` binaries into `VC\Tools\MSVC\<ver>\bin\Host<host>\<target>` and `msdia140.dll` from `DIA%20SDK\bin\<arch>` into every `bin\Host<host>\<target>` folder. | "Installing debug info…" and "Installing DIA…" |
| `src/core/install/scripts.rs` | Resolves `VCToolsVersion`/`WindowsSDKVersion` from the installed tree, writes `devcmd-<arch>.ps1` / `.bat` for every non-primary target, then `devcmd.ps1`, the empty `VC\Auxiliary\Build\vcvarsall.bat` / `vcvars64.bat` stubs and `devcmd.bat` last. The primary target's bodies are byte-identical to upstream. | batch and PowerShell blocks, `nvcc bodge` |
| `src/core/install/cleanup.rs` | Removes the documented list in upstream order: `VC\Redist`, top-level `.msi` / `DIA%20SDK` / `Common7`, `Auxiliary`, onecore/store/uwp/enclave for every target, `Catalogs`, `DesignTime`, `chpe`, `ucrt_enclave`, `Lib\{ucrt,um}` folders outside the target union, `Host*` folders not ending in the host arch, non-host `bin` folders, every target's `vctip.exe`, and the workspace. `ArchMatch::{Equals,EndsWith}` plus `prune_arch_folders_keep` keep the upstream filters testable; every removal is tolerant. | "Cleanup…" block |
| `src/core/install/installed.rs` | Reads an existing install out of its layout: `detect` finds the toolset and SDK display versions, the host and each target folder, and `mode` turns that into `InstallMode::{Fresh, Add { complete, missing }, Conflict}` — same toolset release (`major.minor`) and SDK build, same host, otherwise a conflict. `verify_targets` checks the add pass left the new targets under the version folder `devcmd` points at. No state file: the folders are the state. | `is_folder_empty` + `start()`'s destination branch, extended |
| `src/core/env.rs` | `Environment::new` builds the eight values from the install folder and the two versions; `write` puts them in `HKCU\Environment` or `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`, then appends `%BUILD_TOOLS_BIN%` to `Path` as `REG_EXPAND_SZ` only when no entry equals it, trimming stray `;`. `append_build_tools_bin` is the pure rule. | `env_set` and the `Path` handling block |
| `src/core/process.rs` | `run_and_wait` for child processes (`msiexec.exe`), the shell's `open` verb (`open_url`, `open_folder`), `detach_console` (`FreeConsole`) for GUI mode, `fix_window_styles` (clears `WS_MAXIMIZEBOX`/`WS_THICKFRAME` and greys `SC_MAXIMIZE`/`SC_SIZE`, the fixed-dialog half of `resizable(false)`), `is_elevated` (`OpenProcessToken` + `TokenElevation`), `relaunch_elevated` (`ShellExecuteExW` with `runas`, waits and returns the child's exit code), `quote_arguments` (`CommandLineToArgvW` rules), and `InstanceGuard` (a named mutex with a timeout). Every `unsafe` block carries a `// SAFETY:` note. | `SHELLEXECUTEINFO` blocks, `appid_instance_guard`, the `is_admin` probe |
| `src/core/paths.rs` | Destination validation in upstream order (`is_folder_empty`, `ensure_destination`), the `can_write` probe behind the GUI's elevation hint, and `reject_unsafe_relative` for the untrusted manifest file names. | `is_folder_empty`, `dialog_path_update` |
| `src/core/temp.rs` | `default_workspace()` (`%TEMP%\BuildTools`), tolerant `create`, and a `remove` that never fails the run — a folder held open by a scanner or a straggling `msiexec` is renamed out of the way instead. | `GetTempPath` block, `folder_delete(temp_path)` |

## Cross-cutting types

| Path | Purpose |
| --- | --- |
| `src/event.rs` | `Event` enum sent from the worker to the GUI/CLI: `Stage(Stage)`, `File { name, index, total }`, `Bytes { done, total }`, `Log(String)`, `Finished(Outcome)`, `Failed(ErrorReport)`. |
| `src/error.rs` | `Error` (`thiserror`) with variants per failure family — `Network`, `Manifest`, `Selection`, `Layout`, `Extract`, `Msi`, `Environment`, `Install`, `Shell`, `Gui`, `Cancelled` — plus `ErrorReport { stage, message, detail, hint }` for display. |

## Tests

| Path | Purpose |
| --- | --- |
| `tests/fixtures/channel.release.json` | Trimmed real channel manifest: the two ids the parser needs, unrelated products to prove skipping, and `en-us` plus `zh-cn` license entries. |
| `tests/fixtures/channel.preview.json` | The same shape for the preview channel, with the `...Manifests.VisualStudioPreview` id. |
| `tests/fixtures/buildtools.release.json` | Trimmed real Build Tools manifest: four MSVC toolset versions, premium and `de-DE` decoys, three SDK versions plus the `IpOverUsb` decoy, the DIA SDK, the redist pair, one SDK component with a dependency, and a `Win11SDK` package with real installer payload names. |
| `tests/fixtures/buildtools.preview.json` | The same shape with newer versions (`14.50.0.0`, `27000`) to prove channel isolation. |
| `tests/fixtures/msi_with_cabs.bin` | Small synthetic file with valid `.cab` records at realistic offsets, a decoy and a duplicate, so the chunked scan can be tested at every boundary. |
| `tests/manifest_parse.rs` | Channel and Build Tools parsing against the fixtures: URL extraction for both channels, version ordering, decoy packages, channel isolation, malformed input, and a workspace round-trip through `parse_catalog`. |
| `tests/package_selection.rs` | Package ID sets for every host/target combination, target unions (`x64+x86` with the shared ids only once), the selection for already-installed targets, redist fallback, language filtering, SDK MSI whitelist per target. |
| `tests/scripts_golden.rs` | Golden comparison of `devcmd.bat` and `devcmd.ps1` for representative version/arch combos, plus a multi-target case proving the primary pair is unchanged and `devcmd-x86.*` differs only in the arch variable. |
| `tests/msi_cab_scan.rs` | `.cab` recovery from the synthetic MSI, including boundary and decoy cases. |
| `tests/gui_offscreen.rs` | Headless UI tests with `Offscreen` + `Context`: dropdown population, Install disabled until the license is checked (and while the destination is unusable), stage transitions, success/failure rendering, the elevation hint, the environment selector, accessibility-tree assertions. |

## Task tracking

| Path | Purpose |
| --- | --- |
| `.task/NNN.<name>.md` | Ordered, checkbox-tracked task files produced by `/ezplan`. |
| `.task/archive/` | Completed task files (read-only history). |
| `.github/workflows/ci.yml` | `windows-latest`, offline: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets --locked`, then a release build. No secrets, cargo cache enabled. |
