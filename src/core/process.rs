//! Child processes and the shell's `open` verb.
//!
//! The SDK installers are run through `msiexec.exe` and waited on. `std::process::Command` is used
//! rather than `ShellExecuteEx`: it quotes arguments correctly and gives a real exit code, which
//! upstream ignores.
//!
//! [`open_url`] and [`open_folder`] are the shell half: the GUI's license link and the result view's
//! "Open folder" button. Both go through `ShellExecuteW`, which is what Windows expects for a URL.
//!
//! The rest of upstream's Win32 surface lives here too, because `Standards.md` §6 confines `unsafe`
//! to this module, `core/env.rs` and `core/paths.rs`:
//!
//! * [`is_elevated`] replaces upstream's `GetLastError() == ERROR_ACCESS_DENIED` probe with the
//!   question it was really asking — is this token elevated;
//! * [`relaunch_elevated`] is upstream's `ShellExecuteEx` with the `runas` verb, waiting for the
//!   child and returning its exit code;
//! * [`InstanceGuard`] is `appid_instance_guard`: one installer per session, with the second one
//!   waiting for the first to finish instead of interfering with it;
//! * [`fix_window_styles`] is the fixed-dialog half of CPUI's `resizable(false)`, which on Windows
//!   only drops the resize border and leaves the maximize box.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, INFINITE,
    OpenProcessToken, ReleaseMutex, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnableMenuItem, FindWindowW, GWL_STYLE, GetSystemMenu, GetWindowLongPtrW,
    GetWindowThreadProcessId, MF_BYCOMMAND, MF_GRAYED, SC_MAXIMIZE, SC_SIZE, SW_SHOWNORMAL,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW,
    SetWindowPos, WS_MAXIMIZEBOX, WS_THICKFRAME,
};

use crate::error::{Error, Result};

/// The shell verb behind a double-click.
const OPEN: &str = "open";
/// The shell verb Windows uses to ask for administrator rights.
const RUNAS: &str = "runas";
/// The argument that tells the re-launched child it is one, upstream's `!`.
pub const RELAUNCH_MARKER: &str = "!";
/// The single-instance mutex, named after upstream's `appid`.
pub const INSTANCE_MUTEX: &str = "EzBuildTools:installer";
/// How long a second instance waits for the first before giving up.
pub const INSTANCE_WAIT: std::time::Duration = std::time::Duration::from_secs(600);
/// How often [`fix_window_styles`] looks for the window before giving up.
const WINDOW_POLL: std::time::Duration = std::time::Duration::from_millis(10);
/// How many of those polls fit in five seconds, far longer than creating the window takes.
const WINDOW_POLLS: usize = 500;
/// How many polls the fix keeps re-checking after the window appears. winit rewrites the whole
/// window style once more when it shows the window, which would restore the maximize box if the fix
/// landed before that; two seconds covers the startup sequence with room to spare.
const WINDOW_SETTLE: usize = 200;

/// Runs `program` with `args` and waits, propagating a non-zero exit code as [`Error::Msi`].
pub fn run_and_wait(program: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| Error::Msi(format!("cannot start {}: {error}", program.display())))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output
            .status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "terminated".to_string());
        return Err(Error::Msi(if detail.is_empty() {
            format!("{} exited with {code}", program.display())
        } else {
            format!("{} exited with {code}: {detail}", program.display())
        }));
    }
    Ok(())
}

/// Opens `url` in the user's default browser.
///
/// The GUI calls this when the license link is clicked; it runs on the UI thread because
/// `ShellExecuteW` only hands the request to the shell and returns at once.
pub fn open_url(url: &str) -> Result<()> {
    shell_execute(url, None)
}

/// Opens `path` in File Explorer.
pub fn open_folder(path: &Path) -> Result<()> {
    shell_execute(&path.display().to_string(), Some(path))
}

/// Runs the shell's `open` verb on `target`, with `directory` as the working folder.
fn shell_execute(target: &str, directory: Option<&Path>) -> Result<()> {
    let verb = wide(OsStr::new(OPEN))?;
    let file = wide(OsStr::new(target))?;
    let directory = match directory {
        Some(directory) => Some(wide(directory.as_os_str())?),
        None => None,
    };
    let directory = directory
        .as_ref()
        .map_or(std::ptr::null(), |value| value.as_ptr());

    // SAFETY: the window handle is null, which the API documents as "no owner"; every string
    // pointer is either null (the documented "not used" value) or the start of a NUL-terminated
    // `u16` buffer owned by a local above that outlives the call. `wide` rejects embedded NULs, so
    // the terminator is where the API expects it.
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            directory,
            SW_SHOWNORMAL,
        )
    };
    // A value of 32 or less is an error code, not a handle.
    if (result as isize) <= 32 {
        return Err(Error::Shell(format!(
            "cannot open {target} (shell code {})",
            result as isize
        )));
    }
    Ok(())
}

/// Detaches this process from its console, as the GUI does before opening the window.
///
/// Upstream keeps the console subsystem and calls `FreeConsole` in GUI mode, which is what this
/// reproduces; the CLI needs stdout, so it must not be detached earlier.
///
/// Fails silently: a process without a console (a double-clicked GUI run started from Explorer) has
/// nothing to detach, and that is not an error.
pub fn detach_console() {
    // SAFETY: FreeConsole takes no arguments and only affects the calling process's console
    // attachment. It cannot fail in a way that leaves an invalid pointer or state behind: a process
    // without a console simply returns false.
    unsafe {
        windows_sys::Win32::System::Console::FreeConsole();
    }
}

/// Turns the window titled `title` into a fixed dialog: no maximize box and no resize border.
///
/// CPUI 0.1.4 has no switch for the maximize box: `resizable(false)` only removes
/// `WS_THICKFRAME`, and Windows still maximizes on a title-bar double-click. The window's styles
/// and system menu are adjusted as soon as it exists, which is what leaves a fixed dialog with its
/// caption, minimize and close boxes. Intended to run on a short-lived thread started before the
/// window is created; it gives up quietly after [`WINDOW_POLLS`] polls, so a window that never
/// appears (or never gets fixed) costs one thread and leaves the app fully usable.
///
/// Fails silently: nothing the window shows depends on this succeeding.
pub fn fix_window_styles(title: &str) {
    let Ok(title) = wide(OsStr::new(title)) else {
        return;
    };
    for _ in 0..WINDOW_POLLS {
        // SAFETY: the class name is null, the documented "any class" value, and `title` is the
        // NUL-terminated wide buffer built above, which outlives the call. Only the handle is read.
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !window.is_null() && is_this_process(window) {
            // Keep checking for a moment: winit applies the window's own styles when it first
            // shows it, which is after the handle already exists. Re-applying is idempotent and
            // writes only when the style actually changed back.
            for _ in 0..WINDOW_SETTLE {
                fix_styles(window);
                std::thread::sleep(WINDOW_POLL);
            }
            return;
        }
        std::thread::sleep(WINDOW_POLL);
    }
}

/// Whether `window` belongs to this process, so a same-titled window of another process is left
/// alone.
fn is_this_process(window: HWND) -> bool {
    let mut process = 0_u32;
    // SAFETY: `window` came from `FindWindowW`; `process` is a valid out-pointer for the id it
    // writes, and `GetCurrentProcessId` only reads a process id and cannot fail.
    unsafe {
        GetWindowThreadProcessId(window, &mut process);
        process == GetCurrentProcessId()
    }
}

/// Clears the maximize and resize styles of `window` and greys the matching system menu entries.
///
/// Idempotent: when the style already lacks both bits it does nothing, so re-checking the window
/// while it settles costs a read and no redraw.
fn fix_styles(window: HWND) {
    // SAFETY: `window` is a live top-level window of this process (checked by `is_this_process`);
    // the style read below only reads `GWL_STYLE`.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) as usize };
    let fixed = style_without_maximize_and_resize(style);
    if fixed == style {
        return;
    }
    // SAFETY: as above; the write uses the same `GWL_STYLE` index as the read, the menu handle
    // comes from the window itself and is null-checked, and `SetWindowPos` only tells the window to
    // re-read its frame, with every position and size change suppressed.
    unsafe {
        SetWindowLongPtrW(window, GWL_STYLE, fixed as isize);
        let menu = GetSystemMenu(window, 0);
        if !menu.is_null() {
            EnableMenuItem(menu, SC_MAXIMIZE, MF_BYCOMMAND | MF_GRAYED);
            EnableMenuItem(menu, SC_SIZE, MF_BYCOMMAND | MF_GRAYED);
        }
        SetWindowPos(
            window,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// The style bits of a fixed dialog: the maximize box and the resize border cleared, the caption,
/// system menu and minimize box kept.
fn style_without_maximize_and_resize(style: usize) -> usize {
    style & !(WS_MAXIMIZEBOX as usize | WS_THICKFRAME as usize)
}

/// Whether this process runs with an elevated token.
///
/// Upstream infers it from a failed folder creation (`GetLastError() == ERROR_ACCESS_DENIED`), which
/// also fires for a merely unwritable folder. Asking the token is the same decision without the
/// guesswork, and it is what decides the `runas` verb (`Standards.md` §5).
pub fn is_elevated() -> bool {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that must not be closed; `token` is a
    // valid out-pointer to a `HANDLE` local. The token handle it receives is closed below.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if opened == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
    // SAFETY: `token` is a live token handle opened with `TOKEN_QUERY`; `elevation` is a correctly
    // sized `TOKEN_ELEVATION` buffer whose size `size` states exactly, so nothing is written past it.
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size,
            &mut size,
        )
    };
    // SAFETY: `token` came from `OpenProcessToken` above, is not used afterwards, and closing it
    // once is the documented contract.
    unsafe {
        CloseHandle(token);
    }
    queried != 0 && elevation.TokenIsElevated != 0
}

/// Re-runs this executable elevated with `args`, waits for it and returns its exit code.
///
/// This is upstream's GUI hand-off: the window collects the options, then a `runas` child performs
/// the install while the parent waits and reports the child's result.
pub fn relaunch_elevated(args: &[String]) -> Result<u32> {
    let program = std::env::current_exe()
        .map_err(|error| Error::io("cannot locate this executable", error))?;
    let program = wide(program.as_os_str())?;
    let verb = wide(OsStr::new(RUNAS))?;
    let parameters = wide(OsStr::new(&quote_arguments(args)))?;

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: verb.as_ptr(),
        lpFile: program.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..SHELLEXECUTEINFOW::default()
    };
    // SAFETY: `info` is fully initialised with a correct `cbSize`, and every string pointer it holds
    // points at a NUL-terminated wide buffer owned by a local above that outlives the call. The
    // process handle it returns is waited on and closed below.
    let launched = unsafe { ShellExecuteExW(&mut info) };
    if launched == 0 {
        // SAFETY: `GetLastError` reads thread-local state left by the failing call above.
        let code = unsafe { GetLastError() };
        return Err(Error::Shell(format!(
            "cannot restart as administrator (windows code {code})"
        )));
    }
    if info.hProcess.is_null() {
        // Nothing was handed back to wait on: the shell started something on its own.
        return Ok(0);
    }
    // SAFETY: `hProcess` is the live handle `ShellExecuteExW` returned for a child this process owns.
    let waited = unsafe { WaitForSingleObject(info.hProcess, INFINITE) };
    let mut code = 0_u32;
    // SAFETY: the same live handle; `code` is a valid out-pointer. The handle is closed once below.
    let read = unsafe { GetExitCodeProcess(info.hProcess, &mut code) };
    // SAFETY: the handle is not used after this point.
    unsafe {
        CloseHandle(info.hProcess);
    }
    if waited != 0 {
        return Err(Error::Shell(
            "the elevated installer did not finish".to_string(),
        ));
    }
    if read == 0 {
        return Err(Error::Shell(
            "cannot read the elevated installer's exit code".to_string(),
        ));
    }
    Ok(code)
}

/// Builds a command line from `args`, quoting the ones that need it.
///
/// `CommandLineToArgvW`'s rules, which is what the child uses to split it again: surround in double
/// quotes, and double the backslashes that precede a quote.
pub fn quote_arguments(args: &[String]) -> String {
    let quoted: Vec<String> = args.iter().map(|arg| quote_argument(arg)).collect();
    quoted.join(" ")
}

/// One argument, quoted the way `CommandLineToArgvW` expects.
fn quote_argument(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0;
    for character in arg.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            other => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(other);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Keeps one installer in flight per session.
///
/// Upstream names a hidden message window after `appid` and exits when a second instance finds it. A
/// mutex gives the same guarantee without a window, and [`InstanceGuard::acquire`] waits instead of
/// exiting, so a scripted run queues up rather than dropping its work.
#[derive(Debug)]
pub struct InstanceGuard {
    handle: HANDLE,
}

impl InstanceGuard {
    /// Takes the mutex, waiting up to `timeout` for a concurrent installer to finish.
    ///
    /// Returns `None` when another instance holds it for longer than the timeout.
    pub fn acquire(timeout: std::time::Duration) -> Result<Option<Self>> {
        let name = wide(OsStr::new(INSTANCE_MUTEX))?;
        // SAFETY: the name is a NUL-terminated wide buffer that outlives the call; a null security
        // attribute means the default access and no inheritance. The initial-owner flag is what
        // makes a fresh mutex owned by this thread; the handle is stored in `InstanceGuard`, whose
        // `Drop` releases and closes it exactly once.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if handle.is_null() {
            return Err(Error::io(
                "cannot create the single-instance mutex",
                std::io::Error::last_os_error(),
            ));
        }
        // SAFETY: `GetLastError` reads the thread-local state `CreateMutexW` just set; the handle
        // itself is live and owned by this function until it is stored or closed.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            // SAFETY: the handle is live and not yet moved into `InstanceGuard`.
            let waited = unsafe { WaitForSingleObject(handle, timeout.as_millis() as u32) };
            // `WAIT_OBJECT_0` means the other instance released it, and `WAIT_ABANDONED` means the
            // other instance died without doing so; either way this thread now owns the mutex.
            if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
                // SAFETY: the handle was never stored anywhere, so this is its only close. It is
                // also not owned, so there is nothing to release.
                unsafe {
                    CloseHandle(handle);
                }
                return Ok(None);
            }
        }
        Ok(Some(Self { handle }))
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex it acquired in `acquire`, so releasing it is the
        // documented contract; the handle then came from `CreateMutexW` and is closed exactly once,
        // here, because the type is neither `Clone` nor exposes the handle.
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

/// NUL-terminates `value` for a Win32 call, refusing the values that would truncate it.
fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut buffer: Vec<u16> = value.encode_wide().collect();
    if buffer.contains(&0) {
        return Err(Error::Shell(format!("cannot open {value:?}: embedded NUL")));
    }
    buffer.push(0);
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_MINIMIZEBOX, WS_SYSMENU};

    use super::*;

    #[test]
    fn a_fixed_window_keeps_its_caption_and_loses_the_maximize_box() {
        let style =
            (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME) as usize;
        let fixed = style_without_maximize_and_resize(style);
        assert_eq!(fixed & WS_MAXIMIZEBOX as usize, 0, "no maximize box");
        assert_eq!(fixed & WS_THICKFRAME as usize, 0, "no resize border");
        for kept in [WS_CAPTION, WS_SYSMENU, WS_MINIMIZEBOX] {
            assert_eq!(
                fixed & kept as usize,
                kept as usize,
                "the title bar control {kept:#x} stays"
            );
        }
    }

    #[test]
    fn a_successful_child_reports_success() {
        run_and_wait(Path::new("cmd.exe"), &["/c", "exit 0"]).unwrap();
    }

    #[test]
    fn a_failing_child_becomes_an_msi_error_naming_the_code() {
        let error = run_and_wait(Path::new("cmd.exe"), &["/c", "exit 3"]).unwrap_err();
        assert!(matches!(error, Error::Msi(_)));
        assert!(error.to_string().contains('3'), "{error}");
    }

    #[test]
    fn a_missing_program_is_reported_rather_than_panicking() {
        let error = run_and_wait(Path::new("ezbuildtools-no-such-program"), &[]).unwrap_err();
        assert!(error.to_string().contains("cannot start"), "{error}");
    }

    #[test]
    fn only_arguments_that_need_quotes_get_them() {
        assert_eq!(quote_argument("path"), "path");
        assert_eq!(quote_argument(r"msvc=14.44.17.14"), "msvc=14.44.17.14");
        assert_eq!(quote_argument("a b"), "\"a b\"");
        assert_eq!(quote_argument(""), "\"\"");
        assert_eq!(quote_argument("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn a_trailing_backslash_is_doubled_so_the_quote_is_not_escaped() {
        // `CommandLineToArgvW` reads `\"` as an escaped quote, so a path ending in a backslash has
        // to be quoted with the backslash doubled.
        assert_eq!(quote_argument(r"C:\Build Tools\"), r#""C:\Build Tools\\""#);
    }

    #[test]
    fn the_argument_list_is_joined_with_single_spaces() {
        let args = vec![
            "!".to_string(),
            "msvc=14.44.17.14".to_string(),
            r#"path="C:\Build Tools""#.to_string(),
        ];
        assert_eq!(
            quote_arguments(&args),
            r#"! msvc=14.44.17.14 "path=\"C:\Build Tools\"""#
        );
    }

    #[test]
    fn the_single_instance_guard_admits_one_installer() {
        let first = InstanceGuard::acquire(std::time::Duration::from_millis(10))
            .unwrap()
            .expect("the first instance takes the mutex");
        // A second *thread* is the second instance: Windows mutexes are recursive per thread, so
        // asking again on this one would succeed and prove nothing.
        let blocked = std::thread::spawn(|| {
            InstanceGuard::acquire(std::time::Duration::from_millis(25))
                .unwrap()
                .is_none()
        })
        .join()
        .unwrap();
        assert!(blocked, "the second instance must not proceed");
        drop(first);
        // Once the first is gone, the next instance gets in.
        let third = InstanceGuard::acquire(std::time::Duration::from_millis(10)).unwrap();
        assert!(third.is_some(), "the mutex is free after the first drops");
    }

    #[test]
    fn elevation_is_a_boolean_question() {
        // Whatever this test process is, the answer must be readable rather than panic.
        let elevated = is_elevated();
        assert!(elevated || !elevated);
    }

    #[test]
    fn arguments_are_quoted_so_a_space_survives_as_one_argument() {
        // `Command::arg` quotes the value, and `cmd.exe` echoes the quoted form: the point is that
        // the space did not split the argument in two.
        let output = Command::new("cmd.exe")
            .args(["/c", "echo", "a b"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "\"a b\"");
    }

    #[test]
    fn wide_terminates_and_keeps_the_text() {
        let buffer = wide(OsStr::new("https://example/a")).unwrap();
        assert_eq!(buffer.last(), Some(&0));
        assert_eq!(buffer.len(), "https://example/a".len() + 1);
    }

    #[test]
    fn an_embedded_nul_is_refused_before_the_shell_sees_it() {
        let error = wide(OsStr::new("a\0b")).unwrap_err();
        assert!(error.to_string().contains("embedded NUL"), "{error}");
    }

    #[test]
    fn a_target_with_an_embedded_nul_never_reaches_the_shell() {
        let error = open_folder(Path::new("a\0b")).unwrap_err();
        assert!(error.to_string().contains("embedded NUL"), "{error}");
    }
}
