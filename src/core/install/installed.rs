//! What an existing install already provides.
//!
//! Adding a target to an install that exists (scheme C) must not download what is already on disk.
//! There is no state file: the install layout *is* the state (`Standards.md` §13), exactly like the
//! layout the scripts and `cleanup` already rely on.
//!
//! A target counts as **complete** only when all three paths a build needs are present — the tool
//! binaries, the SDK's `ucrt` libs and the SDK's `um` libs — so a half-deleted install is simply
//! re-installed instead of trusted. Foreign folders (an unrelated toolchain, a user's documents) never
//! look like an install, and [`mode`] reports them as [`Conflict::Foreign`], which the destination
//! check turns into the frozen "not empty" message.
//!
//! The version comparison is deliberately coarse: the installed folder names are *display* versions
//! (`14.44.35207`, `10.0.26100.0`) while the request carries manifest versions (`14.44.17.14`,
//! `26100`), and no payload records the mapping (`Standards.md` §13). Toolset releases therefore match
//! on `major.minor` and SDKs on their build component, which is enough to refuse a different release
//! while accepting the exact same install.

use std::path::{Path, PathBuf};

use crate::core::paths::is_folder_empty;
use crate::options::{Arch, Options};

/// The toolset root, whose subfolders are the display versions.
pub const MSVC_DIR: &str = r"VC\Tools\MSVC";
/// The SDK root whose subfolders are the display versions.
pub const SDK_BIN_DIR: &str = r"Windows Kits\10\bin";
/// The SDK libraries root, whose `ucrt` and `um` folders hold the per-target libs.
pub const SDK_LIB_DIR: &str = r"Windows Kits\10\Lib";

/// What the destination currently holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstallState {
    /// The toolset display version folder, when one exists (`14.44.35207`).
    pub msvc: Option<String>,
    /// The SDK display version folder, when one exists (`10.0.26100.0`).
    pub sdk: Option<String>,
    /// The host architecture the tool binaries were installed for.
    pub host: Option<Arch>,
    /// Targets whose toolset folder and SDK libs are all present.
    pub complete: Vec<Arch>,
    /// Targets that are present but incomplete, and will therefore be installed again.
    pub incomplete: Vec<Arch>,
}

/// How a request relates to what the destination already holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMode {
    /// The destination is missing or empty: a full install.
    Fresh,
    /// The destination holds a compatible install; `missing` is what still has to be installed.
    Add {
        /// Targets the destination already serves completely.
        complete: Vec<Arch>,
        /// Requested targets that are absent or incomplete.
        missing: Vec<Arch>,
    },
    /// The destination holds something this installer must not touch.
    Conflict(Conflict),
}

/// Why an existing destination cannot be extended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// The folder does not look like an install of this tool at all.
    Foreign,
    /// The installed toolset belongs to a different release.
    Msvc,
    /// The installed SDK is a different version.
    Sdk,
    /// The installed tools run on a different host architecture.
    Host,
}

impl InstallMode {
    /// Whether the request still has something to install.
    pub fn needs_work(&self) -> bool {
        match self {
            Self::Fresh => true,
            Self::Add { missing, .. } => !missing.is_empty(),
            Self::Conflict(_) => false,
        }
    }

    /// The targets already installed completely, for the selection's subtraction.
    pub fn complete(&self) -> &[Arch] {
        match self {
            Self::Add { complete, .. } => complete,
            _ => &[],
        }
    }
}

/// Reads the destination's layout into an [`InstallState`]. Never fails: an unreadable folder is
/// simply empty, like [`is_folder_empty`] treats it.
pub fn detect(install_path: &Path) -> InstallState {
    let msvc = first_folder(&install_path.join(MSVC_DIR));
    let sdk = first_folder(&install_path.join(SDK_BIN_DIR));
    let host = msvc
        .as_ref()
        .and_then(|version| detect_host(&install_path.join(MSVC_DIR).join(version)));
    let (complete, incomplete) = match (&msvc, &sdk, host) {
        (Some(version), Some(sdk), Some(host)) => {
            let bin = install_path.join(MSVC_DIR).join(version).join("bin");
            let lib = install_path.join(SDK_LIB_DIR).join(sdk);
            classify(&bin, &lib, host)
        }
        _ => (Vec::new(), Vec::new()),
    };
    InstallState {
        msvc,
        sdk,
        host,
        complete,
        incomplete,
    }
}

/// Decides what has to happen in `install_path` for `options`.
pub fn mode(install_path: &Path, options: &Options) -> InstallMode {
    if !install_path.exists() || is_folder_empty(install_path) {
        return InstallMode::Fresh;
    }
    let state = detect(install_path);
    let (Some(msvc), Some(sdk), Some(host)) = (&state.msvc, &state.sdk, state.host) else {
        return InstallMode::Conflict(Conflict::Foreign);
    };
    if !same_toolset_release(msvc, &options.msvc) {
        return InstallMode::Conflict(Conflict::Msvc);
    }
    if !same_sdk_release(sdk, &options.sdk) {
        return InstallMode::Conflict(Conflict::Sdk);
    }
    if host != options.host {
        return InstallMode::Conflict(Conflict::Host);
    }
    let missing: Vec<Arch> = options
        .targets
        .iter()
        .copied()
        .filter(|target| !state.complete.contains(target))
        .collect();
    InstallMode::Add {
        complete: state.complete,
        missing,
    }
}

/// Whether `folder` belongs to the same toolset release as the requested manifest version.
///
/// The display version (`14.44.35207`) shares its first two components with the manifest version
/// (`14.44.17.14`); the build component differs by design and cannot be predicted.
pub fn same_toolset_release(folder: &str, requested: &str) -> bool {
    let folder: Vec<&str> = folder.split('.').collect();
    let requested: Vec<&str> = requested.split('.').collect();
    folder.len() >= 2
        && requested.len() >= 2
        && folder[0] == requested[0]
        && folder[1] == requested[1]
}

/// Whether `folder` (`10.0.26100.0`) is the SDK version `26100` asked for.
pub fn same_sdk_release(folder: &str, requested: &str) -> bool {
    !requested.is_empty() && folder.split('.').nth(2) == Some(requested)
}

/// The first child folder name of `folder`, sorted, or `None` when unreadable or empty.
fn first_folder(folder: &Path) -> Option<String> {
    folder_names(folder).into_iter().next()
}

/// The host architecture of the `bin\Host<arch>` folders inside one toolset version.
fn detect_host(version_dir: &Path) -> Option<Arch> {
    folder_names(&version_dir.join("bin"))
        .into_iter()
        .filter_map(|name| {
            let suffix = name.strip_prefix("Host")?;
            Arch::parse_host(suffix)
        })
        .next()
}

/// Splits the target folders under `bin\Host<host>` into complete and incomplete ones.
///
/// A target is complete when the SDK ships both `Lib\<sdk>\ucrt\<target>` and `Lib\<sdk>\um\<target>`:
/// those are the two paths a link step cannot work without, and the ones `cleanup` prunes per target.
fn classify(bin: &Path, sdk_lib: &Path, host: Arch) -> (Vec<Arch>, Vec<Arch>) {
    let mut complete = Vec::new();
    let mut incomplete = Vec::new();
    for name in folder_names(&bin.join(format!("Host{}", host.as_str()))) {
        let Some(target) = Arch::parse_target(&name) else {
            continue;
        };
        let has = |family: &str| sdk_lib.join(family).join(target.as_str()).is_dir();
        if has("ucrt") && has("um") {
            complete.push(target);
        } else {
            incomplete.push(target);
        }
    }
    (complete, incomplete)
}

/// The names of the child folders of `folder`, sorted, empty when it cannot be listed.
fn folder_names(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// Whether every target of `targets` has its toolset folder under one version, with `host` tools.
///
/// The add pass uses this after extracting, so a payload that landed in a *different* display version
/// folder (a same-release rebuild) is reported instead of leaving a silently broken install.
pub fn verify_targets(
    install_path: &Path,
    msvc_version: &str,
    host: Arch,
    targets: &[Arch],
) -> Result<(), String> {
    let host_dir = PathBuf::from(MSVC_DIR)
        .join(msvc_version)
        .join("bin")
        .join(format!("Host{}", host.as_str()));
    for target in targets {
        let folder = install_path.join(&host_dir).join(target.as_str());
        if !folder.is_dir() {
            return Err(format!(
                "{} is missing after installing target {}",
                folder.display(),
                target.as_str()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-installed-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    /// A toolset with `targets` installed for `host`, plus the SDK libs of `complete`.
    fn install(name: &str, host: Arch, targets: &[Arch], complete: &[Arch]) -> PathBuf {
        let root = scratch(name);
        for target in targets {
            std::fs::create_dir_all(
                root.join(MSVC_DIR)
                    .join("14.44.35207")
                    .join("bin")
                    .join(format!("Host{}", host.as_str()))
                    .join(target.as_str()),
            )
            .unwrap();
        }
        std::fs::create_dir_all(root.join(SDK_BIN_DIR).join("10.0.26100.0")).unwrap();
        for target in complete {
            for family in ["ucrt", "um"] {
                std::fs::create_dir_all(
                    root.join(SDK_LIB_DIR)
                        .join("10.0.26100.0")
                        .join(family)
                        .join(target.as_str()),
                )
                .unwrap();
            }
        }
        std::fs::write(root.join("devcmd.bat"), "").unwrap();
        root
    }

    fn options(targets: Vec<Arch>) -> Options {
        Options {
            msvc: "14.44.17.14".to_string(),
            sdk: "26100".to_string(),
            targets,
            host: Arch::X64,
            ..Options::default()
        }
    }

    #[test]
    fn an_empty_or_missing_destination_is_a_fresh_install() {
        assert_eq!(
            mode(&scratch("missing"), &options(vec![Arch::X64])),
            InstallMode::Fresh
        );
        let empty = scratch("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(mode(&empty, &options(vec![Arch::X64])), InstallMode::Fresh);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn an_unrelated_folder_is_a_conflict() {
        let root = scratch("foreign");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("notes.txt"), "x").unwrap();
        assert_eq!(
            mode(&root, &options(vec![Arch::X64])),
            InstallMode::Conflict(Conflict::Foreign)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_complete_install_reports_its_targets_and_the_missing_ones() {
        let root = install("complete", Arch::X64, &[Arch::X64], &[Arch::X64]);
        let state = detect(&root);
        assert_eq!(state.msvc.as_deref(), Some("14.44.35207"));
        assert_eq!(state.sdk.as_deref(), Some("10.0.26100.0"));
        assert_eq!(state.host, Some(Arch::X64));
        assert_eq!(state.complete, vec![Arch::X64]);
        assert!(state.incomplete.is_empty());

        assert_eq!(
            mode(&root, &options(vec![Arch::X64, Arch::X86])),
            InstallMode::Add {
                complete: vec![Arch::X64],
                missing: vec![Arch::X86],
            }
        );
        assert_eq!(
            mode(&root, &options(vec![Arch::X64])),
            InstallMode::Add {
                complete: vec![Arch::X64],
                missing: Vec::new(),
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_target_without_its_sdk_libs_is_incomplete_and_installed_again() {
        let root = install("incomplete", Arch::X64, &[Arch::X64], &[]);
        let state = detect(&root);
        assert!(state.complete.is_empty());
        assert_eq!(state.incomplete, vec![Arch::X64]);
        assert_eq!(
            mode(&root, &options(vec![Arch::X64])),
            InstallMode::Add {
                complete: Vec::new(),
                missing: vec![Arch::X64],
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_different_release_or_host_is_a_conflict() {
        let root = install("mismatch", Arch::X64, &[Arch::X64], &[Arch::X64]);
        let newer = Options {
            msvc: "14.50.0.0".to_string(),
            ..options(vec![Arch::X64])
        };
        assert_eq!(mode(&root, &newer), InstallMode::Conflict(Conflict::Msvc));
        let newer_sdk = Options {
            sdk: "19041".to_string(),
            ..options(vec![Arch::X64])
        };
        assert_eq!(
            mode(&root, &newer_sdk),
            InstallMode::Conflict(Conflict::Sdk)
        );
        let other_host = Options {
            host: Arch::X86,
            ..options(vec![Arch::X64])
        };
        assert_eq!(
            mode(&root, &other_host),
            InstallMode::Conflict(Conflict::Host)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_version_rules_compare_the_components_the_layout_makes_comparable() {
        assert!(same_toolset_release("14.44.35207", "14.44.17.14"));
        assert!(!same_toolset_release("14.50.35207", "14.44.17.14"));
        assert!(!same_toolset_release("14.44.35207", ""));
        assert!(same_sdk_release("10.0.26100.0", "26100"));
        assert!(!same_sdk_release("10.0.26100.0", "19041"));
        assert!(!same_sdk_release("10.0.26100.0", ""));
    }

    #[test]
    fn verify_targets_names_the_folder_that_is_missing() {
        let root = install("verify", Arch::X64, &[Arch::X64], &[Arch::X64]);
        assert!(verify_targets(&root, "14.44.35207", Arch::X64, &[Arch::X64]).is_ok());
        let error = verify_targets(&root, "14.44.35207", Arch::X64, &[Arch::X86]).unwrap_err();
        assert!(error.contains("Hostx64\\x86"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
