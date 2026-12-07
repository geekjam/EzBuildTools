//! The debug-info and DIA copies that follow the SDK install.
//!
//! Upstream's two blocks, reproduced literally because their folder shapes are unusual:
//!
//! * `VC\Redist\MSVC\<version>\debug_nonredist\<container>\<group>\*` is copied into
//!   `VC\Tools\MSVC\<msvc>\bin\Host<host>\<container>\*`: the first level under
//!   `debug_nonredist` names the destination container (`x64`, `x86`, ...), and the group level below
//!   it is flattened away, so `x64\onecore\ntdll.pdb` lands next to `x64\cl.pdb`.
//! * `DIA%20SDK\bin\{amd64,arm,arm64}\msdia140.dll` (or `bin\msdia140.dll` for an x86 host) is copied
//!   as `msdia140.dll` into every folder under `VC\Tools\MSVC\<msvc>\bin\Host<host>`.
//!
//! Every lookup is tolerant: a missing `VC\Redist` or `DIA%20SDK` (upstream's `folder_exists` test)
//! is not an error, because the MSI payloads that produce them are not always present.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Where the debug binaries are staged before the SDK install reduces them.
pub const REDIST_DIR: &str = r"VC\Redist\MSVC";
/// The folder name inside a redist version that holds the non-redistributable debug binaries.
pub const DEBUG_DIR: &str = "debug_nonredist";
/// The DIA SDK folder the MSI unpacks into.
pub const DIA_DIR: &str = "DIA%20SDK";
/// The DLL the compiler and the tools load for debug information.
pub const MSDIA: &str = "msdia140.dll";

/// Copies the debug non-redist binaries into the toolset, if the SDK shipped them.
pub fn install_debug_info(install_path: &Path, msvc_version: &str, host_arch: &str) -> Result<()> {
    let redist = install_path.join(REDIST_DIR);
    if !redist.is_dir() {
        return Ok(());
    }
    let version = first_directory(&redist)?;
    let debug = version.join(DEBUG_DIR);
    if !debug.is_dir() {
        return Ok(());
    }
    let destination = install_path
        .join("VC\\Tools\\MSVC")
        .join(msvc_version)
        .join("bin")
        .join(format!("Host{host_arch}"));

    // Three levels, as upstream: `<container>` names the destination folder, the level below it is
    // flattened away: the group folder only groups the files, its name is not kept.
    for container in sorted_entries(&debug)? {
        if !container.is_dir() {
            continue;
        }
        let Some(container_name) = container.file_name() else {
            continue;
        };
        for group in sorted_entries(&container)? {
            if !group.is_dir() {
                continue;
            }
            for file in sorted_entries(&group)? {
                if !file.is_file() {
                    continue;
                }
                let target = destination
                    .join(container_name)
                    .join(file.file_name().ok_or_else(|| {
                        Error::Install(format!("no file name in {}", file.display()))
                    })?);
                copy(&file, &target)?;
            }
        }
    }
    Ok(())
}

/// Copies `msdia140.dll` into every toolset binaries folder.
pub fn install_dia(install_path: &Path, msvc_version: &str, host_arch: &str) -> Result<()> {
    let dia = install_path.join(DIA_DIR).join("bin");
    if !dia.is_dir() {
        return Ok(());
    }
    // Upstream maps the host to the subfolder that holds the matching ABI of the DLL.
    let source = match host_arch {
        "x86" => dia.join(MSDIA),
        "x64" => dia.join("amd64").join(MSDIA),
        "arm" => dia.join("arm").join(MSDIA),
        "arm64" => dia.join("arm64").join(MSDIA),
        other => {
            return Err(Error::Install(format!(
                "no DIA binary for host architecture {other}"
            )));
        }
    };
    if !source.is_file() {
        return Ok(());
    }
    let host_dir = install_path
        .join("VC\\Tools\\MSVC")
        .join(msvc_version)
        .join("bin")
        .join(format!("Host{host_arch}"));
    if !host_dir.is_dir() {
        return Ok(());
    }
    for target_dir in sorted_entries(&host_dir)? {
        if !target_dir.is_dir() {
            continue;
        }
        copy(&source, &target_dir.join(MSDIA))?;
    }
    Ok(())
}

/// Copies `from` to `to`, creating the parent folder.
fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| Error::io(format!("cannot create {}", parent.display()), error))?;
    }
    std::fs::copy(from, to).map_err(|error| {
        Error::io(
            format!("cannot copy {} to {}", from.display(), to.display()),
            error,
        )
    })?;
    Ok(())
}

/// The first directory inside `folder`, sorted by name; `None` when there is none.
fn first_directory(folder: &Path) -> Result<PathBuf> {
    Ok(sorted_entries(folder)?
        .into_iter()
        .find(|path| path.is_dir())
        .unwrap_or_else(|| folder.to_path_buf()))
}

/// The entries of `folder`, sorted by name for a deterministic order.
fn sorted_entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|error| Error::io(format!("cannot list {}", folder.display()), error))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-postprocess-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Removes a test tree, tolerating the antivirus scanner still holding a freshly copied DLL.
    fn cleanup(root: &Path) {
        for _ in 0..20 {
            if std::fs::remove_dir_all(root).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    #[test]
    fn debug_binaries_land_in_the_matching_container() {
        let root = scratch("debug");
        let redist = root.join(REDIST_DIR).join("14.44.35207").join(DEBUG_DIR);
        write(
            &redist
                .join("x64")
                .join("Microsoft.VC143.DebugCRT")
                .join("cl.pdb"),
            "pdb",
        );
        write(&redist.join("x64").join("onecore").join("ntdll.pdb"), "pdb");
        let destination = root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx64");
        std::fs::create_dir_all(&destination).unwrap();

        install_debug_info(&root, "14.44.35207", "x64").unwrap();

        assert!(destination.join("x64").join("cl.pdb").is_file());
        // Upstream flattens the group level: `onecore` files land next to the others.
        assert!(destination.join("x64").join("ntdll.pdb").is_file());
        cleanup(&root);
    }

    #[test]
    fn a_missing_redist_folder_is_not_an_error() {
        let root = scratch("no-redist");
        std::fs::create_dir_all(&root).unwrap();
        install_debug_info(&root, "14.44.35207", "x64").unwrap();
        install_dia(&root, "14.44.35207", "x64").unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn msdia_is_copied_into_every_host_bin_folder() {
        let root = scratch("dia");
        write(&root.join(r"DIA%20SDK\bin\amd64\msdia140.dll"), "dll");
        for container in ["x86", "x64", "onecore"] {
            std::fs::create_dir_all(
                root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx64")
                    .join(container),
            )
            .unwrap();
        }
        std::fs::create_dir_all(root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx86")).unwrap();

        install_dia(&root, "14.44.35207", "x64").unwrap();

        for container in ["x86", "x64", "onecore"] {
            assert!(
                root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx64")
                    .join(container)
                    .join(MSDIA)
                    .is_file(),
                "{container} received the DLL"
            );
        }
        assert!(
            !root
                .join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx86")
                .join(MSDIA)
                .exists(),
            "the x86 host folder is left alone"
        );
        cleanup(&root);
    }

    #[test]
    fn an_x86_host_reads_the_dll_from_the_bin_root() {
        let root = scratch("dia-x86");
        write(&root.join(r"DIA%20SDK\bin\msdia140.dll"), "dll");
        let container = root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx86\x86");
        std::fs::create_dir_all(&container).unwrap();
        install_dia(&root, "14.44.35207", "x86").unwrap();
        assert!(container.join(MSDIA).is_file());
        cleanup(&root);
    }

    #[test]
    fn every_host_architecture_maps_to_its_own_subfolder() {
        for (host, subfolder) in [
            ("x86", None),
            ("x64", Some("amd64")),
            ("arm", Some("arm")),
            ("arm64", Some("arm64")),
        ] {
            let root = scratch(&format!("dia-mapping-{host}"));
            let source = match subfolder {
                Some(subfolder) => root.join(DIA_DIR).join("bin").join(subfolder),
                None => root.join(DIA_DIR).join("bin"),
            };
            write(&source.join(MSDIA), "dll");
            let container = root
                .join(r"VC\Tools\MSVC\14.44.35207\bin")
                .join(format!("Host{host}"))
                .join("x64");
            std::fs::create_dir_all(&container).unwrap();
            install_dia(&root, "14.44.35207", host).unwrap();
            assert!(container.join(MSDIA).is_file(), "{host} resolved its DLL");
            cleanup(&root);
        }
    }
}
