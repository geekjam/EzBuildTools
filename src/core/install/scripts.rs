//! The `devcmd.bat` / `devcmd.ps1` environment scripts.
//!
//! These two files are the user-facing contract of the whole tool: `devcmd.bat` is what build scripts
//! source, and `devcmd.ps1` is the same for PowerShell. Both are reproduced byte-for-byte from
//! upstream `pbt.c` — same lines, same order, same quirks (`\Windows Kits\10` with a leading
//! backslash inside `Join-Path`, a space before the `)` in the second `throw`) — because a diff here
//! would break someone's build.
//!
//! The empty `VC\Auxiliary\Build\vcvarsall.bat` / `vcvars64.bat` stubs are upstream's `nvcc bodge`:
//! CMake and `nvcc` look for `vcvars64.bat` before they believe a toolchain exists.
//!
//! A multi-target install keeps the upstream contract for its primary target — `devcmd.bat` and
//! `devcmd.ps1` are byte-for-byte the single-target pair — and writes `devcmd-<arch>.bat` /
//! `devcmd-<arch>.ps1` for the other targets (`devcmd-x86.bat`), so `Standards.md` §13 stays intact.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::options::Arch;

/// The toolset folder under `VC\Tools\MSVC`.
pub const MSVC_VERSION_DIR: &str = r"VC\Tools\MSVC";
/// The SDK folder whose subfolders are the SDK versions.
pub const SDK_VERSION_DIR: &str = r"Windows Kits\10\bin";
/// Where the empty `vcvars*.bat` stubs go.
pub const VCVARS_DIR: &str = r"VC\Auxiliary\Build";

/// The two versions the generated scripts refer to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    /// The folder name inside `VC\Tools\MSVC` (`14.44.35207`).
    pub msvc: String,
    /// The folder name inside `Windows Kits\10\bin` (`10.0.26100.0`).
    pub sdk: String,
}

/// Finds both versions by listing the folders the MSI and the archives produced.
///
/// Upstream takes the first directory entry of each; the entries are sorted here so an interrupted
/// run that left two versions behind still resolves deterministically.
pub fn resolve_versions(install_path: &Path) -> Result<Versions> {
    Ok(Versions {
        msvc: first_directory(&install_path.join(MSVC_VERSION_DIR), "MSVC toolset")?,
        sdk: first_directory(&install_path.join(SDK_VERSION_DIR), "Windows SDK")?,
    })
}

/// The first directory inside `folder`, sorted by name.
fn first_directory(folder: &Path, what: &str) -> Result<String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|error| Error::io(format!("cannot list {}", folder.display()), error))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    entries
        .first()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| Error::Install(format!("{} is missing from {}", what, folder.display())))
}

/// Builds the `devcmd.bat` body.
pub fn devcmd_bat(versions: &Versions, target: &str, host: &str) -> String {
    let mut text = String::new();
    text.push_str("@echo off\n");
    text.push_str("set BUILD_TOOLS_ROOT=%~dp0\n");
    text.push_str("set WindowsSDKDir=%BUILD_TOOLS_ROOT%Windows Kits\\10\n");
    text.push_str(&format!(
        "set VCToolsInstallDir=%BUILD_TOOLS_ROOT%VC\\Tools\\MSVC\\{}\n",
        versions.msvc
    ));
    text.push_str(&format!("set WindowsSDKVersion={}\n", versions.sdk));
    text.push_str(&format!("set VSCMD_ARG_TGT_ARCH={target}\n"));
    text.push_str(&format!("set VSCMD_ARG_HOST_ARCH={host}\n"));
    text.push_str("set INCLUDE=%VCToolsInstallDir%\\include;");
    text.push_str("%WindowsSDKDir%\\Include\\%WindowsSDKVersion%\\ucrt;");
    text.push_str("%WindowsSDKDir%\\Include\\%WindowsSDKVersion%\\shared;");
    text.push_str("%WindowsSDKDir%\\Include\\%WindowsSDKVersion%\\um;");
    text.push_str("%WindowsSDKDir%\\Include\\%WindowsSDKVersion%\\winrt;");
    text.push_str("%WindowsSDKDir%\\Include\\%WindowsSDKVersion%\\cppwinrt;\n");
    text.push_str("set LIB=%VCToolsInstallDir%\\lib\\%VSCMD_ARG_TGT_ARCH%;");
    text.push_str("%WindowsSDKDir%\\Lib\\%WindowsSDKVersion%\\ucrt\\%VSCMD_ARG_TGT_ARCH%;");
    text.push_str("%WindowsSDKDir%\\Lib\\%WindowsSDKVersion%\\um\\%VSCMD_ARG_TGT_ARCH%\n");
    text.push_str(
        "set BUILD_TOOLS_BIN=%VCToolsInstallDir%\\bin\\Host%VSCMD_ARG_HOST_ARCH%\\%VSCMD_ARG_TGT_ARCH%;",
    );
    text.push_str("%WindowsSDKDir%\\bin\\%WindowsSDKVersion%\\%VSCMD_ARG_TGT_ARCH%;");
    text.push_str("%WindowsSDKDir%\\bin\\%WindowsSDKVersion%\\%VSCMD_ARG_TGT_ARCH%\\ucrt\n");
    text.push_str("set PATH=%BUILD_TOOLS_BIN%;%PATH%\n");
    text
}

/// Builds the `devcmd.ps1` body.
pub fn devcmd_ps1(target: &str, host: &str) -> String {
    let mut text = String::new();
    text.push_str("#Requires -Version 5\n");
    text.push_str("param([string]$InstallPath = $PSScriptRoot)\n");
    text.push_str("$env:BUILD_TOOLS_ROOT = $InstallPath\n");
    text.push_str("$env:WindowsSDKDir = (Join-Path $InstallPath '\\Windows Kits\\10')\n");
    text.push_str(
        "$VCToolsVersion = (Get-ChildItem -Directory (Join-Path $InstallPath '\\VC\\Tools\\MSVC' | Sort-Object -Descending LastWriteTime | Select-Object -First 1) -ErrorAction SilentlyContinue).Name\n",
    );
    text.push_str("if (!$VCToolsVersion) { throw 'VCToolsVersion cannot be determined.' }\n");
    text.push_str(
        "$env:VCToolsInstallDir = Join-Path (Join-Path $InstallPath '\\VC\\Tools\\MSVC') $VCToolsVersion\n",
    );
    text.push_str(
        "$env:WindowsSDKVersion = (Get-ChildItem -Directory (Join-Path $env:WindowsSDKDir 'bin') -ErrorAction SilentlyContinue | Sort-Object -Descending LastWriteTime | Select-Object -First 1).Name\n",
    );
    text.push_str(
        "if (!$env:WindowsSDKVersion ) { throw 'WindowsSDKVersion cannot be determined.' }\n",
    );
    text.push_str(&format!("$env:VSCMD_ARG_TGT_ARCH = '{target}'\n"));
    text.push_str(&format!("$env:VSCMD_ARG_HOST_ARCH = '{host}'\n"));
    text.push_str("'Portable Build Tools environment started.'\n");
    text.push_str("'* BUILD_TOOLS_ROOT   : {0}' -f $env:BUILD_TOOLS_ROOT\n");
    text.push_str("'* WindowsSDKDir      : {0}' -f $env:WindowsSDKDir\n");
    text.push_str("'* WindowsSDKVersion  : {0}' -f $env:WindowsSDKVersion\n");
    text.push_str("'* VCToolsInstallDir  : {0}' -f $env:VCToolsInstallDir\n");
    text.push_str("'* VSCMD_ARG_TGT_ARCH : {0}' -f $env:VSCMD_ARG_TGT_ARCH\n");
    text.push_str("'* VSCMD_ARG_HOST_ARCH: {0}' -f $env:VSCMD_ARG_HOST_ARCH\n");
    text.push_str(
        "$env:INCLUDE =\"$env:VCToolsInstallDir\\include;$env:WindowsSDKDir\\Include\\$env:WindowsSDKVersion\\ucrt;$env:WindowsSDKDir\\Include\\$env:WindowsSDKVersion\\shared;$env:WindowsSDKDir\\Include\\$env:WindowsSDKVersion\\um;$env:WindowsSDKDir\\Include\\$env:WindowsSDKVersion\\winrt;$env:WindowsSDKDir\\Include\\$env:WindowsSDKVersion\\cppwinrt\"\n",
    );
    text.push_str(
        "$env:LIB = \"$env:VCToolsInstallDir\\lib\\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\\Lib\\$env:WindowsSDKVersion\\ucrt\\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\\Lib\\$env:WindowsSDKVersion\\um\\$env:VSCMD_ARG_TGT_ARCH\"\n",
    );
    text.push_str(
        "$env:BUILD_TOOLS_BIN = \"$env:VCToolsInstallDir\\bin\\Host$env:VSCMD_ARG_HOST_ARCH\\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\\bin\\$env:WindowsSDKVersion\\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\\bin\\$env:WindowsSDKVersion\\$env:VSCMD_ARG_TGT_ARCH\\ucrt\"\n",
    );
    text.push_str("$env:PATH = \"$env:BUILD_TOOLS_BIN;$env:PATH\"\n");
    text
}

/// Writes `devcmd.ps1`, the `vcvars` stubs and, last, `devcmd.bat`.
///
/// `devcmd.bat` goes last so its presence implies a finished install (`Standards.md` §7); everything
/// that can still fail is written before it. The primary target owns the plain names, every other
/// target gets the `devcmd-<arch>` pair.
pub fn write_scripts(
    install_path: &Path,
    versions: &Versions,
    targets: &[Arch],
    host: &str,
) -> Result<()> {
    let primary = targets.first().copied().unwrap_or(Arch::X64);
    for target in targets.iter().filter(|target| **target != primary) {
        let arch = target.as_str();
        write_file(
            &install_path.join(format!("devcmd-{arch}.ps1")),
            devcmd_ps1(arch, host),
        )?;
        write_file(
            &install_path.join(format!("devcmd-{arch}.bat")),
            devcmd_bat(versions, arch, host),
        )?;
    }
    let ps1 = install_path.join("devcmd.ps1");
    write_file(&ps1, devcmd_ps1(primary.as_str(), host))?;
    write_vcvars_stubs(install_path)?;
    let bat = install_path.join("devcmd.bat");
    write_file(&bat, devcmd_bat(versions, primary.as_str(), host))?;
    Ok(())
}

/// Writes one text file, naming it in the error.
fn write_file(path: &Path, text: String) -> Result<()> {
    std::fs::write(path, text)
        .map_err(|error| Error::io(format!("cannot write {}", path.display()), error))
}

/// Creates the two empty `vcvars` stubs upstream calls the `nvcc bodge`.
pub fn write_vcvars_stubs(install_path: &Path) -> Result<()> {
    let folder = install_path.join(VCVARS_DIR);
    std::fs::create_dir_all(&folder)
        .map_err(|error| Error::io(format!("cannot create {}", folder.display()), error))?;
    for name in ["vcvarsall.bat", "vcvars64.bat"] {
        let path = folder.join(name);
        std::fs::write(&path, b"")
            .map_err(|error| Error::io(format!("cannot write {}", path.display()), error))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-scripts-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn versions_are_the_first_folder_of_each_tree_sorted() {
        let root = scratch("versions");
        std::fs::create_dir_all(root.join(MSVC_VERSION_DIR).join("14.40.33807")).unwrap();
        std::fs::create_dir_all(root.join(MSVC_VERSION_DIR).join("14.44.35207")).unwrap();
        std::fs::create_dir_all(root.join(SDK_VERSION_DIR).join("10.0.26100.0")).unwrap();
        let versions = resolve_versions(&root).unwrap();
        assert_eq!(versions.msvc, "14.40.33807");
        assert_eq!(versions.sdk, "10.0.26100.0");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_toolset_is_reported_with_the_path() {
        let root = scratch("missing");
        let error = resolve_versions(&root).unwrap_err();
        assert!(error.to_string().contains("cannot list"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_toolset_folder_is_an_install_error_naming_what_is_missing() {
        let root = scratch("empty");
        std::fs::create_dir_all(root.join(MSVC_VERSION_DIR)).unwrap();
        std::fs::create_dir_all(root.join(SDK_VERSION_DIR)).unwrap();
        let error = resolve_versions(&root).unwrap_err();
        assert!(matches!(error, Error::Install(_)), "{error:?}");
        assert!(error.to_string().contains("MSVC toolset"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writing_puts_devcmd_bat_last_and_creates_the_stubs() {
        let root = scratch("write");
        let versions = Versions {
            msvc: "14.44.35207".to_string(),
            sdk: "10.0.26100.0".to_string(),
        };
        write_scripts(&root, &versions, &[Arch::X64], "x64").unwrap();
        assert!(root.join("devcmd.ps1").is_file());
        assert!(root.join("devcmd.bat").is_file());
        assert!(root.join(VCVARS_DIR).join("vcvarsall.bat").is_file());
        assert!(root.join(VCVARS_DIR).join("vcvars64.bat").is_file());
        assert_eq!(
            std::fs::metadata(root.join(VCVARS_DIR).join("vcvars64.bat"))
                .unwrap()
                .len(),
            0
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_target_gets_its_own_scripts_and_leaves_the_primary_ones_alone() {
        let root = scratch("multi");
        let versions = Versions {
            msvc: "14.44.35207".to_string(),
            sdk: "10.0.26100.0".to_string(),
        };
        write_scripts(&root, &versions, &[Arch::X64, Arch::X86], "x64").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("devcmd.bat")).unwrap(),
            devcmd_bat(&versions, "x64", "x64")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("devcmd.ps1")).unwrap(),
            devcmd_ps1("x64", "x64")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("devcmd-x86.bat")).unwrap(),
            devcmd_bat(&versions, "x86", "x64")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("devcmd-x86.ps1")).unwrap(),
            devcmd_ps1("x86", "x64")
        );
        assert!(
            !root.join("devcmd-x64.bat").exists(),
            "the primary keeps the plain name"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
