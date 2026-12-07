//! Golden comparison of the two generated environment scripts.
//!
//! The expected bodies are inline, byte for byte what upstream `pbt.c` writes: same lines, same
//! order, same quirks. When one of these tests fails, the diff names the exact variable that
//! changed — that is the point of keeping the whole file here instead of asserting line by line.
//!
//! Two cases are covered: the default x64/x64 install and an ARM64 cross build from an x64 host.

use std::io::Write;

use ezbuildtools::core::install::msvc::extract_archive;
use ezbuildtools::core::install::scripts::{
    Versions, devcmd_bat, devcmd_ps1, resolve_versions, write_scripts,
};
use ezbuildtools::options::Arch;

/// `msvc=14.44.35207 sdk=10.0.26100.0 host=x64 target=arm64`.
const ARM64_BAT: &str = r#"@echo off
set BUILD_TOOLS_ROOT=%~dp0
set WindowsSDKDir=%BUILD_TOOLS_ROOT%Windows Kits\10
set VCToolsInstallDir=%BUILD_TOOLS_ROOT%VC\Tools\MSVC\14.44.35207
set WindowsSDKVersion=10.0.26100.0
set VSCMD_ARG_TGT_ARCH=arm64
set VSCMD_ARG_HOST_ARCH=x64
set INCLUDE=%VCToolsInstallDir%\include;%WindowsSDKDir%\Include\%WindowsSDKVersion%\ucrt;%WindowsSDKDir%\Include\%WindowsSDKVersion%\shared;%WindowsSDKDir%\Include\%WindowsSDKVersion%\um;%WindowsSDKDir%\Include\%WindowsSDKVersion%\winrt;%WindowsSDKDir%\Include\%WindowsSDKVersion%\cppwinrt;
set LIB=%VCToolsInstallDir%\lib\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\Lib\%WindowsSDKVersion%\ucrt\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\Lib\%WindowsSDKVersion%\um\%VSCMD_ARG_TGT_ARCH%
set BUILD_TOOLS_BIN=%VCToolsInstallDir%\bin\Host%VSCMD_ARG_HOST_ARCH%\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\bin\%WindowsSDKVersion%\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\bin\%WindowsSDKVersion%\%VSCMD_ARG_TGT_ARCH%\ucrt
set PATH=%BUILD_TOOLS_BIN%;%PATH%
"#;

/// The PowerShell counterpart of [`ARM64_BAT`]; the versions are resolved when the script runs.
const ARM64_PS1: &str = r##"#Requires -Version 5
param([string]$InstallPath = $PSScriptRoot)
$env:BUILD_TOOLS_ROOT = $InstallPath
$env:WindowsSDKDir = (Join-Path $InstallPath '\Windows Kits\10')
$VCToolsVersion = (Get-ChildItem -Directory (Join-Path $InstallPath '\VC\Tools\MSVC' | Sort-Object -Descending LastWriteTime | Select-Object -First 1) -ErrorAction SilentlyContinue).Name
if (!$VCToolsVersion) { throw 'VCToolsVersion cannot be determined.' }
$env:VCToolsInstallDir = Join-Path (Join-Path $InstallPath '\VC\Tools\MSVC') $VCToolsVersion
$env:WindowsSDKVersion = (Get-ChildItem -Directory (Join-Path $env:WindowsSDKDir 'bin') -ErrorAction SilentlyContinue | Sort-Object -Descending LastWriteTime | Select-Object -First 1).Name
if (!$env:WindowsSDKVersion ) { throw 'WindowsSDKVersion cannot be determined.' }
$env:VSCMD_ARG_TGT_ARCH = 'arm64'
$env:VSCMD_ARG_HOST_ARCH = 'x64'
'Portable Build Tools environment started.'
'* BUILD_TOOLS_ROOT   : {0}' -f $env:BUILD_TOOLS_ROOT
'* WindowsSDKDir      : {0}' -f $env:WindowsSDKDir
'* WindowsSDKVersion  : {0}' -f $env:WindowsSDKVersion
'* VCToolsInstallDir  : {0}' -f $env:VCToolsInstallDir
'* VSCMD_ARG_TGT_ARCH : {0}' -f $env:VSCMD_ARG_TGT_ARCH
'* VSCMD_ARG_HOST_ARCH: {0}' -f $env:VSCMD_ARG_HOST_ARCH
$env:INCLUDE ="$env:VCToolsInstallDir\include;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\ucrt;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\shared;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\um;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\winrt;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\cppwinrt"
$env:LIB = "$env:VCToolsInstallDir\lib\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\Lib\$env:WindowsSDKVersion\ucrt\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\Lib\$env:WindowsSDKVersion\um\$env:VSCMD_ARG_TGT_ARCH"
$env:BUILD_TOOLS_BIN = "$env:VCToolsInstallDir\bin\Host$env:VSCMD_ARG_HOST_ARCH\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\bin\$env:WindowsSDKVersion\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\bin\$env:WindowsSDKVersion\$env:VSCMD_ARG_TGT_ARCH\ucrt"
$env:PATH = "$env:BUILD_TOOLS_BIN;$env:PATH"
"##;

/// The default `host=x64 target=x64` case.
const X64_BAT: &str = r#"@echo off
set BUILD_TOOLS_ROOT=%~dp0
set WindowsSDKDir=%BUILD_TOOLS_ROOT%Windows Kits\10
set VCToolsInstallDir=%BUILD_TOOLS_ROOT%VC\Tools\MSVC\14.44.35207
set WindowsSDKVersion=10.0.26100.0
set VSCMD_ARG_TGT_ARCH=x64
set VSCMD_ARG_HOST_ARCH=x64
set INCLUDE=%VCToolsInstallDir%\include;%WindowsSDKDir%\Include\%WindowsSDKVersion%\ucrt;%WindowsSDKDir%\Include\%WindowsSDKVersion%\shared;%WindowsSDKDir%\Include\%WindowsSDKVersion%\um;%WindowsSDKDir%\Include\%WindowsSDKVersion%\winrt;%WindowsSDKDir%\Include\%WindowsSDKVersion%\cppwinrt;
set LIB=%VCToolsInstallDir%\lib\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\Lib\%WindowsSDKVersion%\ucrt\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\Lib\%WindowsSDKVersion%\um\%VSCMD_ARG_TGT_ARCH%
set BUILD_TOOLS_BIN=%VCToolsInstallDir%\bin\Host%VSCMD_ARG_HOST_ARCH%\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\bin\%WindowsSDKVersion%\%VSCMD_ARG_TGT_ARCH%;%WindowsSDKDir%\bin\%WindowsSDKVersion%\%VSCMD_ARG_TGT_ARCH%\ucrt
set PATH=%BUILD_TOOLS_BIN%;%PATH%
"#;

/// The PowerShell counterpart of [`X64_BAT`].
const X64_PS1: &str = r##"#Requires -Version 5
param([string]$InstallPath = $PSScriptRoot)
$env:BUILD_TOOLS_ROOT = $InstallPath
$env:WindowsSDKDir = (Join-Path $InstallPath '\Windows Kits\10')
$VCToolsVersion = (Get-ChildItem -Directory (Join-Path $InstallPath '\VC\Tools\MSVC' | Sort-Object -Descending LastWriteTime | Select-Object -First 1) -ErrorAction SilentlyContinue).Name
if (!$VCToolsVersion) { throw 'VCToolsVersion cannot be determined.' }
$env:VCToolsInstallDir = Join-Path (Join-Path $InstallPath '\VC\Tools\MSVC') $VCToolsVersion
$env:WindowsSDKVersion = (Get-ChildItem -Directory (Join-Path $env:WindowsSDKDir 'bin') -ErrorAction SilentlyContinue | Sort-Object -Descending LastWriteTime | Select-Object -First 1).Name
if (!$env:WindowsSDKVersion ) { throw 'WindowsSDKVersion cannot be determined.' }
$env:VSCMD_ARG_TGT_ARCH = 'x64'
$env:VSCMD_ARG_HOST_ARCH = 'x64'
'Portable Build Tools environment started.'
'* BUILD_TOOLS_ROOT   : {0}' -f $env:BUILD_TOOLS_ROOT
'* WindowsSDKDir      : {0}' -f $env:WindowsSDKDir
'* WindowsSDKVersion  : {0}' -f $env:WindowsSDKVersion
'* VCToolsInstallDir  : {0}' -f $env:VCToolsInstallDir
'* VSCMD_ARG_TGT_ARCH : {0}' -f $env:VSCMD_ARG_TGT_ARCH
'* VSCMD_ARG_HOST_ARCH: {0}' -f $env:VSCMD_ARG_HOST_ARCH
$env:INCLUDE ="$env:VCToolsInstallDir\include;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\ucrt;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\shared;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\um;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\winrt;$env:WindowsSDKDir\Include\$env:WindowsSDKVersion\cppwinrt"
$env:LIB = "$env:VCToolsInstallDir\lib\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\Lib\$env:WindowsSDKVersion\ucrt\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\Lib\$env:WindowsSDKVersion\um\$env:VSCMD_ARG_TGT_ARCH"
$env:BUILD_TOOLS_BIN = "$env:VCToolsInstallDir\bin\Host$env:VSCMD_ARG_HOST_ARCH\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\bin\$env:WindowsSDKVersion\$env:VSCMD_ARG_TGT_ARCH;$env:WindowsSDKDir\bin\$env:WindowsSDKVersion\$env:VSCMD_ARG_TGT_ARCH\ucrt"
$env:PATH = "$env:BUILD_TOOLS_BIN;$env:PATH"
"##;

fn versions() -> Versions {
    Versions {
        msvc: "14.44.35207".to_string(),
        sdk: "10.0.26100.0".to_string(),
    }
}

#[test]
fn the_arm64_batch_script_matches_upstream() {
    assert_eq!(devcmd_bat(&versions(), "arm64", "x64"), ARM64_BAT);
}

#[test]
fn the_arm64_powershell_script_matches_upstream() {
    assert_eq!(devcmd_ps1("arm64", "x64"), ARM64_PS1);
}

#[test]
fn the_default_x64_scripts_match_upstream() {
    assert_eq!(devcmd_bat(&versions(), "x64", "x64"), X64_BAT);
    assert_eq!(devcmd_ps1("x64", "x64"), X64_PS1);
}

#[test]
fn a_second_target_keeps_the_primary_pair_and_gets_its_own() {
    let root =
        std::env::temp_dir().join(format!("ezbuildtools-golden-multi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    write_scripts(&root, &versions(), &[Arch::X64, Arch::X86], "x64").unwrap();

    // The primary target is still the byte-for-byte upstream pair.
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd.bat")).unwrap(),
        X64_BAT
    );
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd.ps1")).unwrap(),
        X64_PS1
    );

    // The extra target only differs in the variable that names the target architecture.
    let x86_bat = X64_BAT.replace("set VSCMD_ARG_TGT_ARCH=x64", "set VSCMD_ARG_TGT_ARCH=x86");
    let x86_ps1 = X64_PS1.replace(
        "$env:VSCMD_ARG_TGT_ARCH = 'x64'",
        "$env:VSCMD_ARG_TGT_ARCH = 'x86'",
    );
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd-x86.bat")).unwrap(),
        x86_bat
    );
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd-x86.ps1")).unwrap(),
        x86_ps1
    );
    assert_eq!(devcmd_bat(&versions(), "x86", "x64"), x86_bat);
    assert_eq!(devcmd_ps1("x86", "x64"), x86_ps1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_scripts_are_ascii_and_lf_terminated() {
    for (name, text) in [("devcmd.bat", X64_BAT), ("devcmd.ps1", X64_PS1)] {
        assert!(text.is_ascii(), "{name} must stay ASCII");
        assert!(!text.contains('\r'), "{name} uses LF, not CRLF");
        assert!(text.ends_with('\n'), "{name} ends with a newline");
    }
}

#[test]
fn the_batch_script_sets_every_documented_variable() {
    for variable in [
        "BUILD_TOOLS_ROOT",
        "WindowsSDKDir",
        "VCToolsInstallDir",
        "WindowsSDKVersion",
        "VSCMD_ARG_TGT_ARCH",
        "VSCMD_ARG_HOST_ARCH",
        "INCLUDE",
        "LIB",
        "BUILD_TOOLS_BIN",
        "PATH",
    ] {
        assert!(
            X64_BAT.contains(&format!("set {variable}=")),
            "{variable} missing"
        );
    }
}

#[test]
fn the_scripts_resolve_the_versions_from_the_installed_layout() {
    let root = std::env::temp_dir().join(format!("ezbuildtools-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    // The MSVC version comes from the extracted archive, as it does in a real run.
    std::fs::create_dir_all(root.join("temp")).unwrap();
    let archive = root.join("temp").join("tools.vsix");
    let file = std::fs::File::create(&archive).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(
        "Contents/VC/Tools/MSVC/14.44.35207/bin/HostX64/x64/cl.exe",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"cl").unwrap();
    zip.finish().unwrap();
    extract_archive(&archive, &root).unwrap();
    std::fs::create_dir_all(root.join("Windows Kits/10/bin/10.0.26100.0")).unwrap();

    let resolved = resolve_versions(&root).unwrap();
    assert_eq!(resolved, versions());

    write_scripts(&root, &resolved, &[Arch::X64], "x64").unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd.bat")).unwrap(),
        X64_BAT
    );
    assert_eq!(
        std::fs::read_to_string(root.join("devcmd.ps1")).unwrap(),
        X64_PS1
    );
    assert!(root.join("VC/Auxiliary/Build/vcvarsall.bat").is_file());
    assert!(root.join("VC/Auxiliary/Build/vcvars64.bat").is_file());
    let _ = std::fs::remove_dir_all(&root);
}
