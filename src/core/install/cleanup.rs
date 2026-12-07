//! The cleanup pass: what upstream deletes before the run reports success.
//!
//! The list is exactly upstream's — every `folder_delete` and `file_delete` in its `Cleanup...`
//! block, in the same order, with the same skip rules. Nothing here is allowed to fail the install:
//! a missing folder means a payload the manifest did not have, and `folder_delete` upstream is just
//! as tolerant, so every failure is swallowed.
//!
//! The two name filters are the fragile part, so they are separate, testable functions:
//!
//! * folders under `VC\Tools\MSVC\<msvc>\bin` are kept when their name *ends with* the host arch
//!   (`Hostx64` survives an x64 host, `Hostx86` does not), which is upstream's `string_ends_with`;
//! * folders under `Windows Kits\10\bin\<sdk>` are kept when their name *equals* the host arch;
//! * folders under `Windows Kits\10\Lib\<sdk>\{ucrt,um}` are kept when their name *equals* any of the
//!   target architectures the install serves — the union, not a single target (`Standards.md` §13).

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::options::Arch;

/// The telemetry shim upstream removes from the tool folder.
pub const VCTIP: &str = "vctip.exe";

/// How a folder name is compared with the architecture it must keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchMatch {
    /// Keep the folder whose name is exactly the architecture.
    Equals,
    /// Keep the folders whose name ends with the architecture (`Hostx64`).
    EndsWith,
}

/// Runs the whole cleanup pass over `install_path` and removes `workspace`.
pub fn run(
    install_path: &Path,
    workspace: &Path,
    msvc_version: &str,
    sdk_version: &str,
    host: &str,
    targets: &[Arch],
) {
    let root = install_path;
    // `folder_delete(redist_path)`: the debug binaries have been copied out already.
    remove_dir(&root.join("VC\\Redist"));

    // The top level: leftover MSIs, the DIA SDK, Common7.
    if let Ok(entries) = sorted_entries(root) {
        for entry in entries {
            let Some(name) = entry.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            match top_level_removal(name) {
                Some(true) => remove_dir(&entry),
                Some(false) => remove_file(&entry),
                None => {}
            }
        }
    }

    let msvc = root.join("VC\\Tools\\MSVC").join(msvc_version);
    let sdk = root.join("Windows Kits\\10");

    // The fixed folder list, in upstream order. The per-target entries are repeated for every
    // target the install serves; a missing one is not an error.
    let mut fixed = vec![msvc.join("Auxiliary")];
    for target in targets {
        let target = target.as_str();
        fixed.extend([
            msvc.join("bin")
                .join(format!("Host{target}"))
                .join(host)
                .join("onecore"),
            msvc.join("lib").join(target).join("store"),
            msvc.join("lib").join(target).join("uwp"),
            msvc.join("lib").join(target).join("enclave"),
            msvc.join("lib").join(target).join("onecore"),
        ]);
    }
    fixed.extend([
        sdk.join("Catalogs"),
        sdk.join("DesignTime"),
        sdk.join("bin").join(sdk_version).join("chpe"),
        sdk.join("Lib").join(sdk_version).join("ucrt_enclave"),
    ]);
    for path in &fixed {
        remove_dir(path);
    }

    // The SDK libraries: only the target architectures survive (upstream prunes `Lib` only; the
    // headers are architecture-neutral).
    let keep: Vec<&str> = targets.iter().map(|target| target.as_str()).collect();
    for family in ["ucrt", "um"] {
        prune_arch_folders_keep(
            &sdk.join("Lib").join(sdk_version).join(family),
            &keep,
            ArchMatch::Equals,
        );
    }

    // The tool binaries: only the folders ending in the host architecture survive.
    prune_arch_folders(&msvc.join("bin"), host, ArchMatch::EndsWith);

    // The SDK binaries: only the host architecture survives.
    prune_arch_folders(&sdk.join("bin").join(sdk_version), host, ArchMatch::Equals);

    // The telemetry shim, then the staging folder.
    for target in targets {
        remove_file(
            &msvc
                .join("bin")
                .join(format!("Host{host}"))
                .join(target.as_str())
                .join(VCTIP),
        );
    }
    remove_dir(workspace);
}

/// What the cleanup pass does with a name at the install root: `Some(true)` removes a folder,
/// `Some(false)` removes a file, `None` leaves it alone.
pub fn top_level_removal(name: &str) -> Option<bool> {
    if name.ends_with(".msi") {
        return Some(false);
    }
    if name.starts_with("DIA%20SDK") || name == "Common7" {
        return Some(true);
    }
    None
}

/// Deletes every child folder of `folder` whose name does not match `arch`.
///
/// Files are left alone: upstream only iterates directories here, and the `.msi` sweep already ran
/// over the top level.
pub fn prune_arch_folders(folder: &Path, arch: &str, rule: ArchMatch) {
    prune_arch_folders_keep(folder, &[arch], rule);
}

/// Deletes every child folder of `folder` whose name matches none of `keep` under `rule`.
///
/// This is the multi-target form of [`prune_arch_folders`]: the install keeps the union of the
/// targets it serves, which is what lets `x64+x86` survive one cleanup pass (`Standards.md` §13).
pub fn prune_arch_folders_keep(folder: &Path, keep: &[&str], rule: ArchMatch) {
    let Ok(entries) = sorted_entries(folder) else {
        return;
    };
    for entry in entries {
        if !entry.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let keep = keep.iter().any(|arch| match rule {
            ArchMatch::Equals => name == *arch,
            ArchMatch::EndsWith => name.ends_with(arch),
        });
        if !keep {
            remove_dir(&entry);
        }
    }
}

/// Removes a folder, tolerating a missing one and a locked file from an abandoned run.
fn remove_dir(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

/// Removes a file, tolerating a missing one.
fn remove_file(path: &Path) {
    let _ = std::fs::remove_file(path);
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
            "ezbuildtools-cleanup-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    /// A tree with one of everything the cleanup pass removes, plus one of everything it keeps.
    fn populated(name: &str) -> PathBuf {
        let root = scratch(name);
        for file in [
            "setup.msi",
            r"DIA%20SDK\bin\amd64\msdia140.dll",
            r"Common7\IDE\devenv.exe",
            r"VC\Redist\MSVC\14.44.35207\debug_nonredist\x64\cl.pdb",
            r"VC\Tools\MSVC\14.44.35207\Auxiliary\Build\nothing.txt",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx86\x64\cl.exe",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\cl.exe",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\vctip.exe",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\onecore\kept.txt",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\store\a.lib",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\uwp\a.lib",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\enclave\a.lib",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\onecore\a.lib",
            r"Windows Kits\10\Catalogs\catalog.xml",
            r"Windows Kits\10\DesignTime\a.txt",
            r"Windows Kits\10\bin\10.0.26100.0\chpe\a.dll",
            r"Windows Kits\10\bin\10.0.26100.0\x64\cl.exe",
            r"Windows Kits\10\bin\10.0.26100.0\x86\cl.exe",
            r"Windows Kits\10\Include\10.0.26100.0\um\a.h",
            r"Windows Kits\10\Include\10.0.26100.0\ucrt\a.h",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt_enclave\a.lib",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt\x64\a.lib",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt\x86\a.lib",
            r"Windows Kits\10\Lib\10.0.26100.0\um\x64\a.lib",
            r"Windows Kits\10\Lib\10.0.26100.0\um\arm64\a.lib",
            "devcmd.bat",
        ] {
            touch(&root.join(file));
        }
        root
    }

    #[test]
    fn everything_on_the_upstream_list_is_gone() {
        let root = populated("tree-removed");
        let workspace = scratch("workspace");
        touch(&workspace.join(r"msvc\a.vsix"));
        run(
            &root,
            &workspace,
            "14.44.35207",
            "10.0.26100.0",
            "x64",
            &[Arch::X64],
        );

        for gone in [
            "setup.msi",
            "DIA%20SDK",
            "Common7",
            r"VC\Redist",
            r"VC\Tools\MSVC\14.44.35207\Auxiliary",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx86",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\vctip.exe",
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\onecore",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\store",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\uwp",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\enclave",
            r"VC\Tools\MSVC\14.44.35207\lib\x64\onecore",
            r"Windows Kits\10\Catalogs",
            r"Windows Kits\10\DesignTime",
            r"Windows Kits\10\bin\10.0.26100.0\chpe",
            r"Windows Kits\10\bin\10.0.26100.0\x86",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt_enclave",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt\x86",
            r"Windows Kits\10\Lib\10.0.26100.0\um\arm64",
        ] {
            assert!(!root.join(gone).exists(), "{gone} should have been removed");
        }
        assert!(!workspace.exists(), "the workspace is removed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_the_toolchain_needs_survives() {
        let root = populated("tree-kept");
        run(
            &root,
            &scratch("workspace-keep"),
            "14.44.35207",
            "10.0.26100.0",
            "x64",
            &[Arch::X64],
        );
        for kept in [
            r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\cl.exe",
            r"Windows Kits\10\bin\10.0.26100.0\x64\cl.exe",
            r"Windows Kits\10\Include\10.0.26100.0\um\a.h",
            r"Windows Kits\10\Include\10.0.26100.0\ucrt\a.h",
            r"Windows Kits\10\Lib\10.0.26100.0\ucrt\x64\a.lib",
            r"Windows Kits\10\Lib\10.0.26100.0\um\x64\a.lib",
            "devcmd.bat",
        ] {
            assert!(root.join(kept).exists(), "{kept} should have survived");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_tree_is_not_an_error() {
        let root = scratch("missing");
        run(
            &root,
            &scratch("workspace-missing"),
            "14.44.35207",
            "10.0.26100.0",
            "x64",
            &[Arch::X64],
        );
    }

    #[test]
    fn the_target_union_survives_and_the_foreign_architectures_do_not() {
        let root = scratch("union");
        for family in ["ucrt", "um"] {
            for arch in ["x64", "x86", "arm", "arm64"] {
                touch(&root.join(format!(
                    r"Windows Kits\10\Lib\10.0.26100.0\{family}\{arch}\a.lib"
                )));
            }
        }
        for target in ["x64", "x86"] {
            touch(&root.join(format!(
                r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\{target}\cl.exe"
            )));
        }
        run(
            &root,
            &scratch("workspace-union"),
            "14.44.35207",
            "10.0.26100.0",
            "x64",
            &[Arch::X64, Arch::X86],
        );
        for family in ["ucrt", "um"] {
            for kept in ["x64", "x86"] {
                assert!(
                    root.join(format!(r"Windows Kits\10\Lib\10.0.26100.0\{family}\{kept}"))
                        .is_dir(),
                    "{family}/{kept} should have survived"
                );
            }
            for gone in ["arm", "arm64"] {
                assert!(
                    !root
                        .join(format!(r"Windows Kits\10\Lib\10.0.26100.0\{family}\{gone}"))
                        .exists(),
                    "{family}/{gone} should have been removed"
                );
            }
        }
        for kept in ["x64", "x86"] {
            assert!(
                root.join(format!(
                    r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\{kept}\cl.exe"
                ))
                .is_file(),
                "Hostx64/{kept} should have survived"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_union_filter_keeps_every_listed_architecture() {
        let root = scratch("union-filter");
        for name in ["x64", "x86", "arm", "arm64"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        prune_arch_folders_keep(&root, &["x86", "x64"], ArchMatch::Equals);
        for kept in ["x64", "x86"] {
            assert!(root.join(kept).is_dir(), "{kept} should have survived");
        }
        for gone in ["arm", "arm64"] {
            assert!(!root.join(gone).exists(), "{gone} should have been removed");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_host_filter_keeps_the_folder_ending_with_the_host() {
        let root = scratch("host-filter");
        for name in ["Hostx64", "Hostx86", "Hostarm64", "Hostarm"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        prune_arch_folders(&root, "x64", ArchMatch::EndsWith);
        assert!(root.join("Hostx64").is_dir());
        for gone in ["Hostx86", "Hostarm64", "Hostarm"] {
            assert!(!root.join(gone).exists(), "{gone} should have been removed");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_target_filter_keeps_only_the_exact_architecture() {
        let root = scratch("target-filter");
        for name in ["x64", "x86", "arm", "arm64", "ucrt_enclave"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        prune_arch_folders(&root, "arm64", ArchMatch::Equals);
        assert!(root.join("arm64").is_dir());
        for gone in ["x64", "x86", "arm", "ucrt_enclave"] {
            assert!(!root.join(gone).exists(), "{gone} should have been removed");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_are_never_pruned_by_the_architecture_filters() {
        let root = scratch("files");
        std::fs::create_dir_all(root.join("x64")).unwrap();
        touch(&root.join("readme.txt"));
        prune_arch_folders(&root, "x64", ArchMatch::Equals);
        assert!(root.join("readme.txt").is_file(), "only folders are pruned");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_top_level_rule_names_what_upstream_removes() {
        assert_eq!(
            top_level_removal("Windows SDK Desktop Libs x64-x86_en-us.msi"),
            Some(false),
            "an .msi is a file, not a folder"
        );
        assert_eq!(top_level_removal("DIA%20SDK"), Some(true));
        assert_eq!(top_level_removal("Common7"), Some(true));
        assert_eq!(top_level_removal("devcmd.bat"), None);
        assert_eq!(top_level_removal("VC"), None);
    }
}
