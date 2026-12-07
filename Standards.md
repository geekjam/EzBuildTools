# Standards

Coding standards for `ezbuildtools`. They exist for two reasons: the crate must stay reviewable against
the upstream C implementation, and CPUI's immediate-mode model has rules that are easy to break
silently.

## 1. Toolchain and formatting

- Edition 2024, `rust-version = "1.99"` in `Cargo.toml` (the toolchain the project is built and tested
  with; CPUI itself only needs 1.89). No `rust-toolchain.toml`: the crate must build with any newer
  toolchain. Do not use newer language features without raising the field and this document.
- `cargo fmt` (default rustfmt settings, `max_width = 100`) is mandatory; formatting is never
  discussed in review.
- `cargo clippy --all-targets -- -D warnings` must pass. `#[allow(...)]` needs a comment saying why.
- Lints enabled crate-wide in `lib.rs` / `main.rs`:
  `#![deny(unsafe_op_in_unsafe_fn, unused_must_use, rust_2018_idioms)]`.
- Windows only. `main.rs` and `lib.rs` start with
  `#[cfg(not(windows))] compile_error!("ezbuildtools only supports Windows");` so a wrong target fails
  loudly instead of half-compiling. The executable keeps the console subsystem, as upstream does;
  the GUI detaches the console with `FreeConsole` instead of using `windows_subsystem = "windows"`,
  because the command-line mode needs stdout.

## 2. Naming

| Item | Rule | Example |
| --- | --- | --- |
| Modules | `snake_case`, singular, named after the domain concept | `manifest`, `package_set`, `cleanup` |
| Types / traits | `UpperCamelCase` | `Catalog`, `Channel`, `Session` |
| Functions | `snake_case`, verb phrase | `parse_channel`, `select_packages`, `write_environment` |
| Constants | `SCREAMING_SNAKE_CASE` | `CHANNEL_URL_RELEASE`, `DEFAULT_INSTALL_PATH` |
| Domain terms | Keep the upstream spelling, including inside identifiers | `msvc`, `sdk`, `dia`, `msdia140`, `devcmd`, `VCToolsInstallDir` |
| Arch values | `&'static str` from a closed set, never `String` | `"x64"`, `"x86"`, `"arm"`, `"arm64"` |
| Windows API names | Kept verbatim when wrapping a call | `RegSetKeyValueW`, `ShellExecuteExW` |

Do not invent friendlier names for things the Microsoft manifests name. `microsoft.visualcpp.dia.sdk`
stays that string; a wrapper constant is the only indirection allowed.

## 3. Module boundaries

```
main.rs ──► cli.rs ──────────┐
   │                         ├──► core/*
   └────► gui/*  ────────────┘
                 └──► event.rs, error.rs
```

- `core/*` is UI-agnostic and must not depend on `cpui`. It reports progress through the `Event`
  channel and takes a `&dyn Fn(Event)` callback (or an `mpsc::Sender<Event>`) — never a `Waker`.
- `gui/*` may read `core` types but must not perform I/O, network access, registry writes or process
  launches inside `App::ui`. All of that happens on the worker thread.
- `cli.rs` collects options, runs the same `core` pipeline synchronously, and prints `Event`s as
  plain text. No duplicated install logic in either front end.
- `error.rs` and `event.rs` are the only modules every layer may import.

## 4. CPUI rules

CPUI re-runs `App::ui` when a frame handles input, so `ui()` must be idempotent:

1. **No side effects beyond widget state.** No file writes, no network, no `spawn`, no logging that
   must happen exactly once. Interaction results (`clicked()`, `changed()`) are reported only on the
   first run and are the correct place to trigger work.
2. **All state lives in the app struct.** Text buffers, selections, stage, log lines, whether a
   download is running — fields of `GuiApp`, passed to widgets as `&mut`.
3. **One widget per statement.** A widget borrows `ui` until placed; store `.response()` when several
   results (`hovered()`, `rect()`) are needed.
4. **Event draining happens at the top of `ui()`** and only moves values out of the channel into app
   fields; it never blocks (`try_recv`, never `recv`).
5. **Redraw only when needed.** Call `ui.request_repaint_after(...)` only for genuine time-based UI
   (e.g. an elapsed-time label); the worker calls `Waker::wake` once per batch of events, not per
   event, and never more than ~30 times per second.
6. **Accessibility.** Every control gets a visible label; use `ui.heading`, `.label(...)` and
   `ui.rich_text` links rather than hand-drawn text, so the accessibility tree stays meaningful and
   `ctx.accessibility()` tests can find widgets by role and name.

## 5. Error handling

- Each module owns a `thiserror` enum describing its failure family. `error::Error` is the top-level
  union; modules return their own error type and convert with `#[from]`.
- `anyhow::Result` appears only in `main.rs` and in the worker thread's entry point.
- `unwrap` / `expect` / `panic!` are forbidden outside tests. Use `?` plus contextual variants.
  Where an invariant is genuinely structural (e.g. `Mutex` poisoning), `expect` with a message is
  allowed and must state the invariant.
- Every error that reaches the user keeps the upstream wording, because the CLI strings are part of
  the compatibility surface:

  | Situation | Message |
  | --- | --- |
  | Unknown flag | the usage block, exit code 1 |
  | Bad target | `Invalid target architecture: <value>` |
  | Bad host | `Invalid host architecture: <value>` |
  | Bad MSVC version | `Invalid MSVC version: <value>` |
  | Bad SDK version | `Invalid SDK version: <value>` |
  | Destination not empty | `Destination folder is not empty.` |
  | No permission | `No access to the destination folder, try running this program as administrator.` |
  | Cannot create | `Destination folder cannot be made.` |
  | License declined | `License was not accepted, cannot proceed further.` |

- The GUI shows the same text as its primary line, with the technical detail (HTTP status, path,
  manifest key) on a second, selectable line. Never show a raw `Debug` dump.
- Exit codes: `0` success, `1` any failure, `2` reserved for argument-parse failures if the CLI is
  extended. Cancellation counts as failure only when the user explicitly cancelled.

## 6. `unsafe` policy

- `unsafe` is confined to three modules: `core/process.rs` (elevation, `ShellExecuteExW`, waits,
  the fixed-window styles), `core/env.rs` (registry), `core/paths.rs` (filesystem probes that need
  Win32).
- Every `unsafe` block carries a `// SAFETY:` comment naming the invariant being upheld and who
  guarantees it (typically: "the pointer points at a NUL-terminated buffer of `len` `u16` that lives
  until the call returns").
- Prefer safe wrappers: `std::fs`, `std::process::Command`, `std::os::windows::fs`. Reach for
  `windows-sys` only for what the standard library does not expose.
- `windows-sys` features are enabled per module family (`Win32_System_Registry`,
  `Win32_UI_Shell`, `Win32_System_Threading`, …), never `Win32` wholesale.
- No FFI of our own, no `transmute`, no raw pointer arithmetic beyond the above.

## 7. Threading and cancellation

- One worker thread per install run. It owns the `Session`, performs network and filesystem work, and
  sends `Event`s over a bounded `mpsc::channel`.
- The GUI thread holds the `Receiver` and a `cpui::Waker`; the worker clones the `Waker` and calls
  `wake()` after pushing a batch of events.
- Cancellation is an `Arc<AtomicBool>`, checked between files and between stages. A cancelled run
  still removes its temp folder and reports `Error::Cancelled`; it never leaves a half-written
  destination that looks complete. `devcmd.bat` is generated last, so its presence implies a
  complete install.
- No `tokio`, no `async fn` in this crate. If concurrent downloads are ever needed, use
  `std::thread::scope` with a bounded pool and keep the `mpsc` contract.

## 8. Strings and paths

- `PathBuf` / `Path` at every API boundary; convert to `String` only for display or for command lines
  handed to `msiexec`.
- Never build a command line by string concatenation into a fixed buffer. Use `Command::arg`, which
  quotes correctly. Where `ShellExecuteExW` is required, build the wide string explicitly and reject
  embedded NULs.
- Long-path support: pass `\\?\`-prefixed paths where the Win32 API needs them, but keep the
  user-facing path unprefixed. Do not assume `MAX_PATH`.
- Manifest strings (`fileName`, URLs) come from a JSON document; treat them as untrusted. Reject
  absolute paths, `..` components and NUL bytes before touching the filesystem, and join with the
  destination root only (`dest.join(relative)`).
- Encoding: the CLI reads and writes UTF-8; console fallback must not panic on non-UTF-8 output.

## 9. Logging and progress

- `Stage` variants mirror the upstream sequence and wording, so logs are comparable:
  `DownloadingManifests`, `ParsingManifests`, `DownloadingPackages`, `InstallingMsvc`, `InstallingSdk`,
  `InstallingDebugInfo`, `InstallingDia`, `WritingScripts`, `Cleanup`, `SettingEnvironment`, `Done`.
- Every long stage emits at least one `Event` so the GUI can never look frozen.
- Per-file progress is emitted at a bounded rate (size delta or 100 ms), not per read call. That
  throttle lives in `download_to_file`, so no stage has to reimplement it.
- `Event::File { total: 0 }` means "the batch size is not known yet" — the extraction and installer
  stages discover it as they go. Downloads always report a real total.
- CLI output goes to stdout; errors and warnings to stderr. The GUI log list keeps the last 500 lines
  (ring buffer) and is selectable.

## 10. Tests

- Unit tests live next to the code (`#[cfg(test)] mod tests`) when they test private helpers;
  integration tests live in `tests/` when they test a module's public surface.
- Fixtures under `tests/fixtures/` are trimmed real manifests. No test performs network access or
  touches a real `C:\BuildTools`.
- Golden files for `devcmd.bat` / `devcmd.ps1` are stored inline as raw strings in
  `tests/scripts_golden.rs`; a diff shows the exact variable that changed.
- GUI tests use `cpui::Offscreen` + `cpui::Context`: drive `input.pointer`, `input.pressed`,
  `input.released`, call `ctx.frame(&mut target, &mut app)`, then assert on app state and
  `ctx.accessibility()`. No window is opened and the tests run headless in CI.
- Every bug fix adds or updates a test that would have failed before. This is the review gate.
- `.github/workflows/ci.yml` runs exactly the local gate on `windows-latest`, with
  `CARGO_NET_OFFLINE: "true"` so an accidental network access fails instead of silently passing:
  `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D warnings`,
  `cargo test --all-targets --locked`, then `cargo build --release --locked`. No secrets, no matrix,
  no platform other than Windows.
- Manual verification checklist (kept in the task file, not in CI): fresh install to an empty folder,
  install over a non-empty folder (must refuse), `list` output, `env=user` then a new shell sees `cl`,
  `env=global` requires elevation, preview channel install, ARM64 cross-target install,
  `target=x64+x86` then compiling both, and adding `x86` to an existing `x64` install.

## 11. Dependencies

- Adding a crate requires: a sentence in the PR description, an entry in `README.md`'s tech-stack
  table, and confirmation that it builds on `rust-version = "1.99"`.
- Prefer `default-features = false` plus the smallest feature set that works. `ureq` uses native TLS
  (SChannel) rather than vendoring a second TLS stack.
- No crate that starts a runtime, opens a GPU device, embeds a browser, or ships its own installer:
  that defeats the purpose of the project.

## 12. Files, comments and commits

- Modules stay under roughly 400 lines; split by responsibility, not by line count tricks.
- Every file starts with a `//!` header stating its purpose and the upstream function(s) it mirrors.
- Public items get `///` documentation with one short example where the contract is non-obvious.
  Comments explain *why*, in English; they do not restate the code.
- Commit messages: `area: imperative summary` (`manifest: reject payloads with absolute paths`), one
  concern per commit, and the task file's step marked `[x]` in the same commit.
- `Cargo.lock` and the three documentation pairs are updated in the same commit as the change they
  describe.

## 13. Compatibility contract

- The CLI flags, their defaults, and the user-facing strings in section 5 are **frozen**. Changing
  them is a breaking change and requires a note in `README.md` plus a task entry.
- A bare `ezbuildtools.exe` opens the GUI; **any** argument selects the command line. The upstream
  `gui` flag is gone because the window became the default, and upstream's bare-invocation console
  install has no direct equivalent — a script must name at least one flag. This is the only
  difference in the flag surface, and it is deliberate (task 006).
- The installed folder layout (`VC\Tools\MSVC\<ver>`, `Windows Kits\10\Include\<sdk>`,
  `devcmd.bat` / `devcmd.ps1`, `VC\Auxiliary\Build\vcvars*.bat`) is also frozen: it is what existing
  build scripts and the `nvcc` workaround depend on.
- The `Installers` prefix on an SDK payload is accepted with either separator (`Installers\`
  and `Installers/`). Upstream only trims the backslash, which skips every SDK MSI in the current
  manifest (Microsoft spells them with a forward slash); matching only the backslash would break the
  SDK half of the install.
- `Path` is read back as `REG_SZ` **or** `REG_EXPAND_SZ`. Upstream asks for `REG_SZ` alone, so its
  second `env=user` run reads nothing and replaces the user's `PATH` with `%BUILD_TOOLS_BIN%`.
  Accepting both types is the only difference, and it preserves what is already there.
- A failed registry write is a hard error (`Error::Environment`). Upstream ignores every return code,
  so an unelevated `env=global` run reports success after writing nothing.

## 14. Deliberate deviations

Six upstream behaviours are *not* reproduced, each because the upstream form is a defect or a
limitation rather than a contract. Every one of them is additive: nothing that works upstream stops
working here.

| Upstream | Here | Why |
| --- | --- | --- |
| `Installers\` prefix only | `Installers\` and `Installers/` | Upstream's own manifests spell SDK payloads with a forward slash, so its check skips them all. |
| `Path` read as `REG_SZ` only | `REG_SZ` and `REG_EXPAND_SZ` | The second `env=user` run would otherwise overwrite the user's `PATH`. |
| Registry write failures ignored | `Error::Environment` | Silent success on an unelevated `env=global` run hides a broken install. |
| `GetLastError() == ERROR_ACCESS_DENIED` after a folder probe | `TokenElevation` on the process token | The error code also fires for a merely unwritable folder; the token answers the actual question. |
| A hidden message window named after `appid` | A named mutex with a timeout | Same single-instance guarantee without a window; the second instance waits instead of exiting. |
| One target per install | The union of the requested targets, extendable later (`target=x64+x86`) | Same folder serves several targets; adding one downloads only what is missing. The primary target keeps the upstream scripts byte for byte. |
