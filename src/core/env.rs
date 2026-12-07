//! Writing the toolchain environment variables into the registry.
//!
//! Upstream's `env_set` writes eight plain strings and then appends `%BUILD_TOOLS_BIN%` to `Path` as
//! `REG_EXPAND_SZ`, but only when it is not already there. The same eight values, the same order and
//! the same `Path` rules are reproduced here (`Standards.md` §6 restricts the `unsafe` to this
//! module, `core/process.rs` and `core/paths.rs`).
//!
//! The `Path` handling is upstream's rule: read the value without expanding it, split on `;`, look
//! for a literal `%BUILD_TOOLS_BIN%` entry, append it when absent, then trim stray `;` from both
//! ends. Everything else is written with [`RegSetKeyValueW`](windows_sys::Win32::System::Registry::RegSetKeyValueW)
//! as `REG_SZ`.
//!
//! A multi-target install still describes one target here: the environment block names the primary
//! target (`targets[0]`), and the other targets are reached through `devcmd-<arch>.bat` /
//! `devcmd-<arch>.ps1` (`Standards.md` §13).
//!
//! Two upstream defects are deliberately **not** reproduced, both recorded in `Standards.md` §13:
//!
//! * `Path` is read as `REG_SZ` **or** `REG_EXPAND_SZ`. Upstream asks for `REG_SZ` only, so on the
//!   second `env=user` run — after it has itself written `Path` as `REG_EXPAND_SZ` — the read fails
//!   and the user's whole `PATH` is replaced by `%BUILD_TOOLS_BIN%`. Accepting both types keeps the
//!   existing entries.
//! * A failed registry write is an error here. Upstream ignores every return code, so an `env=global`
//!   run without elevation claims success while writing nothing.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};

use crate::error::{Error, Result};
use crate::options::EnvMode;

/// The per-user environment key.
pub const USER_KEY: &str = r"Environment";
/// The machine-wide environment key.
pub const MACHINE_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
/// The variable the `Path` entry points at.
pub const BUILD_TOOLS_BIN: &str = "%BUILD_TOOLS_BIN%";

/// The eight values (plus `Path`) that describe an installed toolchain to the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    /// `<install>\VC\Tools\MSVC\<version>`.
    pub vc_tools_install_dir: String,
    /// `<install>\Windows Kits\10`.
    pub windows_sdk_dir: String,
    /// The SDK version folder name (`10.0.26100.0`).
    pub windows_sdk_version: String,
    /// `x64`, `x86`, `arm64`.
    pub host_arch: String,
    /// `x64`, `x86`, `arm`, `arm64`.
    pub target_arch: String,
    /// The semicolon-joined include path.
    pub include: String,
    /// The semicolon-joined library path.
    pub lib: String,
    /// The semicolon-joined tool path, also the value `Path` points at.
    pub build_tools_bin: String,
}

impl Environment {
    /// Builds the environment block upstream writes, from the install folder and the two versions.
    pub fn new(
        install_path: &Path,
        msvc_version: &str,
        sdk_version: &str,
        host_arch: &str,
        target_arch: &str,
    ) -> Self {
        let root = install_path.display().to_string();
        let vc = format!(r"{root}\VC\Tools\MSVC\{msvc_version}");
        let sdk = format!(r"{root}\Windows Kits\10");
        let include = [
            format!(r"{vc}\include"),
            format!(r"{sdk}\Include\{sdk_version}\ucrt"),
            format!(r"{sdk}\Include\{sdk_version}\shared"),
            format!(r"{sdk}\Include\{sdk_version}\um"),
            format!(r"{sdk}\Include\{sdk_version}\winrt"),
            format!(r"{sdk}\Include\{sdk_version}\cppwinrt"),
        ]
        .join(";");
        let lib = [
            format!(r"{vc}\lib\{target_arch}"),
            format!(r"{sdk}\Lib\{sdk_version}\ucrt\{target_arch}"),
            format!(r"{sdk}\Lib\{sdk_version}\um\{target_arch}"),
        ]
        .join(";");
        let build_tools_bin = [
            format!(r"{vc}\bin\Host{host_arch}\{target_arch}"),
            format!(r"{sdk}\bin\{sdk_version}\{target_arch}"),
            format!(r"{sdk}\bin\{sdk_version}\{target_arch}\ucrt"),
        ]
        .join(";");
        Self {
            vc_tools_install_dir: vc,
            windows_sdk_dir: sdk,
            windows_sdk_version: sdk_version.to_string(),
            host_arch: host_arch.to_string(),
            target_arch: target_arch.to_string(),
            include,
            lib,
            build_tools_bin,
        }
    }

    /// The values in the order upstream writes them.
    pub fn entries(&self) -> [(&'static str, &str); 8] {
        [
            ("VCToolsInstallDir", &self.vc_tools_install_dir),
            ("WindowsSDKDir", &self.windows_sdk_dir),
            ("WindowsSDKVersion", &self.windows_sdk_version),
            ("VSCMD_ARG_HOST_ARCH", &self.host_arch),
            ("VSCMD_ARG_TGT_ARCH", &self.target_arch),
            ("INCLUDE", &self.include),
            ("LIB", &self.lib),
            ("BUILD_TOOLS_BIN", &self.build_tools_bin),
        ]
    }
}

/// Appends `%BUILD_TOOLS_BIN%` to `path` when it is absent and trims the stray separators.
///
/// Pure, so the upstream rule can be tested without a registry: the variable is compared against
/// whole `;`-separated entries, not as a substring, which is what the upstream split loop does.
pub fn append_build_tools_bin(path: &str) -> String {
    let present = path.split(';').any(|entry| entry == BUILD_TOOLS_BIN);
    let mut joined = String::with_capacity(path.len() + BUILD_TOOLS_BIN.len() + 1);
    joined.push_str(path);
    if !present {
        joined.push(';');
        joined.push_str(BUILD_TOOLS_BIN);
    }
    let trimmed = joined.trim_matches(';');
    trimmed.to_string()
}

/// Writes `environment` to `HKCU\Environment` or to the machine-wide key.
///
/// Returns the root key that was written, for the caller's log line.
pub fn write(mode: EnvMode, environment: &Environment) -> Result<EnvMode> {
    let (root, subkey) = match mode {
        EnvMode::User => (HKEY_CURRENT_USER, USER_KEY),
        EnvMode::Global => (HKEY_LOCAL_MACHINE, MACHINE_KEY),
        EnvMode::None => return Ok(EnvMode::None),
    };
    for (name, value) in environment.entries() {
        set_string(root, subkey, name, value)?;
    }
    let current = value_of(root, subkey, "Path").unwrap_or_default();
    let updated = append_build_tools_bin(&current);
    set_expand_string(root, subkey, "Path", &updated)?;
    Ok(mode)
}

/// Writes one `REG_SZ` value.
fn set_string(root: HKEY, subkey: &str, name: &str, value: &str) -> Result<()> {
    let subkey = wide(OsStr::new(subkey))?;
    let name = wide(OsStr::new(name))?;
    let data = wide(OsStr::new(value))?;
    let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;

    // SAFETY: `root` is one of the two predefined hive handles the API documents as always valid;
    // `subkey` and `name` are NUL-terminated buffers that outlive the call; `data` points at
    // `bytes` bytes of readable, NUL-terminated wide text, which is what `REG_SZ` means, and the
    // buffer is not modified by the API.
    let status = unsafe {
        RegSetKeyValueW(
            root,
            subkey.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(Error::Environment(format!(
            "cannot write {name:?} (registry code {status})"
        )));
    }
    Ok(())
}

/// Writes one `REG_EXPAND_SZ` value, which is how `Path` has to stay expandable.
fn set_expand_string(root: HKEY, subkey: &str, name: &str, value: &str) -> Result<()> {
    let subkey = wide(OsStr::new(subkey))?;
    let name = wide(OsStr::new(name))?;
    let data = wide(OsStr::new(value))?;
    let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;

    // SAFETY: as above; `REG_EXPAND_SZ` has the same representation as `REG_SZ`, only its meaning
    // differs, and the buffer is NUL-terminated wide text.
    let status = unsafe {
        RegSetKeyValueW(
            root,
            subkey.as_ptr(),
            name.as_ptr(),
            REG_EXPAND_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(Error::Environment(format!(
            "cannot write {name:?} (registry code {status})"
        )));
    }
    Ok(())
}

/// Reads a string value without expanding it; `None` when it does not exist.
fn value_of(root: HKEY, subkey: &str, name: &str) -> Option<String> {
    let subkey = wide(OsStr::new(subkey)).ok()?;
    let name = wide(OsStr::new(name)).ok()?;
    let mut size = 0_u32;
    // SAFETY: the first call asks for the size only: a null buffer with a zero size is the
    // documented way to do that, and the two wide buffers outlive the call.
    let status = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
        return None;
    }
    if size < 2 {
        return Some(String::new());
    }
    let mut buffer = vec![0_u16; (size as usize).div_ceil(2)];
    // SAFETY: `buffer` has room for `size` bytes as announced by the call above, and it is a
    // `u16` buffer, which is what `REG_SZ` data is. The API writes at most `size` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// NUL-terminates `value` for a registry call.
fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut buffer: Vec<u16> = value.encode_wide().collect();
    if buffer.contains(&0) {
        return Err(Error::Environment(format!(
            "cannot write {value:?}: embedded NUL"
        )));
    }
    buffer.push(0);
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment() -> Environment {
        Environment::new(
            Path::new(r"C:\BuildTools"),
            "14.44.35207",
            "10.0.26100.0",
            "x64",
            "arm64",
        )
    }

    #[test]
    fn the_paths_match_the_generated_devcmd_bat() {
        let environment = environment();
        assert_eq!(
            environment.vc_tools_install_dir,
            r"C:\BuildTools\VC\Tools\MSVC\14.44.35207"
        );
        assert_eq!(
            environment.windows_sdk_dir,
            r"C:\BuildTools\Windows Kits\10"
        );
        assert_eq!(
            environment.include,
            r"C:\BuildTools\VC\Tools\MSVC\14.44.35207\include;C:\BuildTools\Windows Kits\10\Include\10.0.26100.0\ucrt;C:\BuildTools\Windows Kits\10\Include\10.0.26100.0\shared;C:\BuildTools\Windows Kits\10\Include\10.0.26100.0\um;C:\BuildTools\Windows Kits\10\Include\10.0.26100.0\winrt;C:\BuildTools\Windows Kits\10\Include\10.0.26100.0\cppwinrt"
        );
        assert_eq!(
            environment.lib,
            r"C:\BuildTools\VC\Tools\MSVC\14.44.35207\lib\arm64;C:\BuildTools\Windows Kits\10\Lib\10.0.26100.0\ucrt\arm64;C:\BuildTools\Windows Kits\10\Lib\10.0.26100.0\um\arm64"
        );
        assert_eq!(
            environment.build_tools_bin,
            r"C:\BuildTools\VC\Tools\MSVC\14.44.35207\bin\Hostx64\arm64;C:\BuildTools\Windows Kits\10\bin\10.0.26100.0\arm64;C:\BuildTools\Windows Kits\10\bin\10.0.26100.0\arm64\ucrt"
        );
    }

    #[test]
    fn the_eight_values_are_the_ones_upstream_writes() {
        let environment = environment();
        let names: Vec<&str> = environment
            .entries()
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(
            names,
            [
                "VCToolsInstallDir",
                "WindowsSDKDir",
                "WindowsSDKVersion",
                "VSCMD_ARG_HOST_ARCH",
                "VSCMD_ARG_TGT_ARCH",
                "INCLUDE",
                "LIB",
                "BUILD_TOOLS_BIN",
            ]
        );
    }

    #[test]
    fn an_absent_build_tools_bin_is_appended_once() {
        assert_eq!(
            append_build_tools_bin(r"C:\Windows;C:\Tools"),
            r"C:\Windows;C:\Tools;%BUILD_TOOLS_BIN%"
        );
    }

    #[test]
    fn a_present_build_tools_bin_is_not_duplicated() {
        assert_eq!(
            append_build_tools_bin(r"C:\Windows;%BUILD_TOOLS_BIN%;C:\Tools"),
            r"C:\Windows;%BUILD_TOOLS_BIN%;C:\Tools"
        );
    }

    #[test]
    fn stray_separators_are_trimmed_at_both_ends() {
        assert_eq!(
            append_build_tools_bin(";C:\\Windows"),
            r"C:\Windows;%BUILD_TOOLS_BIN%"
        );
        assert_eq!(append_build_tools_bin(""), BUILD_TOOLS_BIN);
        assert_eq!(append_build_tools_bin(";;"), BUILD_TOOLS_BIN);
        // Upstream only trims the ends, so an inner empty entry stays: same behaviour here.
        assert_eq!(
            append_build_tools_bin(";C:\\Windows;"),
            r"C:\Windows;;%BUILD_TOOLS_BIN%"
        );
    }

    #[test]
    fn the_variable_is_matched_as_a_whole_entry() {
        // Upstream compares split entries, so a longer path that merely contains the variable is
        // not the variable.
        assert_eq!(
            append_build_tools_bin(r"C:\Windows;C:\%BUILD_TOOLS_BIN%\x"),
            r"C:\Windows;C:\%BUILD_TOOLS_BIN%\x;%BUILD_TOOLS_BIN%"
        );
    }

    #[test]
    fn nothing_is_written_for_env_none() {
        let mode = write(EnvMode::None, &environment()).unwrap();
        assert_eq!(mode, EnvMode::None);
    }

    #[test]
    fn an_expandable_path_is_read_back_rather_than_replaced() {
        // The second `env=user` run sees a `REG_EXPAND_SZ` `Path`; reading it back is what keeps the
        // entries that are already there.
        let name = "EZBUILDTOOLS_TEST_PATH";
        let subkey = wide(OsStr::new(USER_KEY)).unwrap();
        let key = wide(OsStr::new(name)).unwrap();
        let data = wide(OsStr::new(r"C:\Windows;%BUILD_TOOLS_BIN%")).unwrap();
        // SAFETY: a valid hive, NUL-terminated subkey and name, and `data` is `data.len()` wide
        // units of readable NUL-terminated text.
        let status = unsafe {
            windows_sys::Win32::System::Registry::RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                key.as_ptr(),
                REG_EXPAND_SZ,
                data.as_ptr().cast(),
                (data.len() * std::mem::size_of::<u16>()) as u32,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        assert_eq!(
            value_of(HKEY_CURRENT_USER, USER_KEY, name).as_deref(),
            Some(r"C:\Windows;%BUILD_TOOLS_BIN%")
        );
        // SAFETY: as above; deleting the value this test just created.
        unsafe {
            windows_sys::Win32::System::Registry::RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                key.as_ptr(),
            );
        }
    }

    #[test]
    fn a_value_with_an_embedded_nul_is_refused_before_the_registry() {
        let error = wide(OsStr::new("a\0b")).unwrap_err();
        assert!(error.to_string().contains("embedded NUL"), "{error}");
    }

    #[test]
    fn the_user_environment_round_trips() {
        // Writes under HKCU, which needs no elevation, then restores what was there.
        let name = "EZBUILDTOOLS_TEST_VALUE";
        let before = value_of(HKEY_CURRENT_USER, USER_KEY, name);
        set_string(HKEY_CURRENT_USER, USER_KEY, name, r"C:\BuildTools\VC").unwrap();
        assert_eq!(
            value_of(HKEY_CURRENT_USER, USER_KEY, name).as_deref(),
            Some(r"C:\BuildTools\VC")
        );
        match before {
            Some(previous) => set_string(HKEY_CURRENT_USER, USER_KEY, name, &previous).unwrap(),
            None => {
                let subkey = wide(OsStr::new(USER_KEY)).unwrap();
                let key = wide(OsStr::new(name)).unwrap();
                // SAFETY: a valid hive, NUL-terminated name and subkey, no data buffer.
                unsafe {
                    windows_sys::Win32::System::Registry::RegDeleteKeyValueW(
                        HKEY_CURRENT_USER,
                        subkey.as_ptr(),
                        key.as_ptr(),
                    );
                }
            }
        }
    }
}
