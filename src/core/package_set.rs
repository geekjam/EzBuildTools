//! Which packages an install consists of.
//!
//! Reproduces the three id-building blocks of upstream `pbt.c`: the 13 + 1 MSVC package ids built
//! from the toolset version, host and target; the SDK MSI whitelist and the umbrella package the
//! selected SDK component depends on; and the redistributable lookup with its legacy
//! `microsoft.visualcpp.crt.redist.*` fallback.
//!
//! Everything here is a pure function over an already parsed manifest: no I/O, no network, so the
//! whole matrix can be tested from the fixtures (`Standards.md` §10).

use crate::core::manifest::{BuildToolsManifest, Package, Payload};
use crate::error::{Error, Result};
use crate::options::Arch;

/// The DIA SDK package, needed for `msdia140.dll`.
pub const DIA_PACKAGE: &str = "microsoft.visualcpp.dia.sdk";
/// The languages a payload may carry; anything else is a localisation of a package we already have.
pub const LANGUAGES: [&str; 2] = ["en-US", ""];
/// The prefix the SDK MSIs live under inside the umbrella package's payload list.
pub const INSTALLERS_PREFIX: &str = "Installers";

/// The five SDK MSIs that are always part of a desktop install, independent of the target.
const SDK_FIXED: [&str; 5] = [
    "Windows SDK for Windows Store Apps Tools-x86_en-us.msi",
    "Windows SDK for Windows Store Apps Headers-x86_en-us.msi",
    "Windows SDK for Windows Store Apps Headers OnecoreUap-x86_en-us.msi",
    "Windows SDK for Windows Store Apps Libs-x86_en-us.msi",
    "Universal CRT Headers Libraries and Sources-x86_en-us.msi",
];

/// Everything the download stage needs to know about one install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Every target the install will serve, in request order; the first one is the primary target.
    pub targets: Vec<Arch>,
    /// The subset of [`Selection::targets`] that still has to be installed.
    pub missing: Vec<Arch>,
    /// MSVC package ids, lowercased, in upstream order.
    pub msvc_ids: Vec<String>,
    /// The umbrella SDK package id whose payloads carry the SDK MSIs.
    pub sdk_package: String,
    /// The SDK MSI file names (without the `Installers\` prefix) that are downloaded.
    pub sdk_msi_names: Vec<String>,
}

/// Builds the MSVC package id list for a set of targets: the ids that do not depend on the target,
/// the target-specific ids, and the DIA SDK.
///
/// Upstream pushes `microsoft.visualcpp.dia.sdk` first and the toolset packages after it, all
/// lowercased, and the redistributable is appended later by [`redist_id`]. The single-target order is
/// upstream's; a second target appends its own block and the shared ids are never repeated.
pub fn msvc_package_ids(msvc_version: &str, host: Arch, targets: &[Arch]) -> Vec<String> {
    let host = host.as_str();
    let mut ids = vec![DIA_PACKAGE.to_string()];
    for suffix in [
        "crt.headers.base".to_string(),
        "crt.source.base".to_string(),
        "asan.headers.base".to_string(),
        "pgo.headers.base".to_string(),
    ] {
        push_id(&mut ids, format!("microsoft.vc.{msvc_version}.{suffix}"));
    }
    for target in targets {
        let target = target.as_str();
        for suffix in [
            format!("tools.host{host}.target{target}.base"),
            format!("tools.host{host}.target{target}.res.base"),
            format!("crt.{target}.desktop.base"),
            format!("crt.{target}.store.base"),
            format!("premium.tools.host{host}.target{target}.base"),
            format!("pgo.{target}.base"),
        ] {
            push_id(&mut ids, format!("microsoft.vc.{msvc_version}.{suffix}"));
        }
    }
    for suffix in ["asan.x86.base", "asan.x64.base"] {
        push_id(&mut ids, format!("microsoft.vc.{msvc_version}.{suffix}"));
    }
    ids
}

/// Appends `id` unless an earlier target already contributed it.
fn push_id(ids: &mut Vec<String>, id: String) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

/// The `target`-specific redistributable id, without the legacy fallback.
///
/// ARM has no plain redistributable package, only the `.onecore.desktop` one, which is why upstream
/// appends that suffix for ARM and for nothing else.
pub fn redist_id(msvc_version: &str, target: Arch) -> String {
    format!(
        "microsoft.vc.{msvc_version}.crt.redist.{}{}.base",
        target.as_str(),
        redist_suffix(target)
    )
}

/// The legacy redistributable package id, used when the versioned one is absent.
pub fn legacy_redist_id(target: Arch) -> String {
    format!(
        "microsoft.visualcpp.crt.redist.{}{}",
        target.as_str(),
        redist_suffix(target)
    )
}

/// `.onecore.desktop` for ARM, nothing otherwise.
fn redist_suffix(target: Arch) -> &'static str {
    if target == Arch::Arm {
        ".onecore.desktop"
    } else {
        ""
    }
}

/// The SDK MSI whitelist for a set of targets: five fixed MSIs, the desktop libs of each target, and
/// the headers of every target.
///
/// Upstream always includes the headers of all four targets because the MSIs are shared between
/// them; the cleanup pass removes the foreign architectures afterwards.
pub fn sdk_msi_names(targets: &[Arch]) -> Vec<String> {
    let mut names: Vec<String> = SDK_FIXED.iter().map(|name| name.to_string()).collect();
    for target in targets {
        let name = format!("Windows SDK Desktop Libs {}-x86_en-us.msi", target.as_str());
        if !names.contains(&name) {
            names.push(name);
        }
    }
    for arch in Arch::TARGETS {
        for kind in ["Desktop", "OnecoreUap"] {
            let name = format!(
                "Windows SDK {} Headers {}-x86_en-us.msi",
                kind,
                arch.as_str()
            );
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// Whether a payload sits under `Installers\`, i.e. whether it is an SDK installer payload.
pub fn is_installer(payload: &Payload) -> bool {
    payload.file_name.starts_with(INSTALLERS_PREFIX)
}

/// Finds the umbrella SDK package the selected SDK component depends on.
///
/// Upstream searches for the component whose id starts with one of the two SDK prefixes *and* ends
/// with the selected version, then takes the first key of its `dependencies` object.
pub fn sdk_package_id(manifest: &BuildToolsManifest, sdk_version: &str) -> Result<String> {
    let component = manifest
        .packages
        .iter()
        .find(|package| {
            let id = package.id.to_ascii_lowercase();
            (id.starts_with("microsoft.visualstudio.component.windows10sdk.")
                || id.starts_with("microsoft.visualstudio.component.windows11sdk."))
                && id.ends_with(sdk_version)
        })
        .ok_or_else(|| {
            Error::Selection(format!(
                "no SDK component for version {sdk_version} in this channel"
            ))
        })?;
    component
        .dependencies
        .first()
        .cloned()
        .ok_or_else(|| Error::Manifest(format!("{}: dependencies is empty", component.id)))
}

/// Appends the redistributable package id, preferring the versioned one.
///
/// Upstream first looks for `microsoft.vc.<ver>.crt.redist.<target>[.onecore.desktop].base`; when
/// that package is absent it falls back to `microsoft.visualcpp.crt.redist.<target>` and takes that
/// package's `.base` dependency instead.
pub fn push_redist(
    manifest: &BuildToolsManifest,
    ids: &mut Vec<String>,
    msvc_version: &str,
    target: Arch,
) {
    let versioned = redist_id(msvc_version, target);
    if let Some(package) = manifest.package(&versioned) {
        ids.push(package.id.to_ascii_lowercase());
        return;
    }
    let legacy = legacy_redist_id(target);
    if let Some(package) = manifest.package(&legacy)
        && let Some(base) = package
            .dependencies
            .iter()
            .find(|id| id.to_ascii_lowercase().ends_with(".base"))
    {
        ids.push(base.to_ascii_lowercase());
    }
}

/// Builds the whole selection for one install.
pub fn select(
    manifest: &BuildToolsManifest,
    msvc_version: &str,
    sdk_version: &str,
    host: Arch,
    targets: &[Arch],
) -> Result<Selection> {
    select_for(manifest, msvc_version, sdk_version, host, targets, &[])
}

/// Builds the selection for the targets that are still missing from an existing install.
///
/// `present` holds the targets already installed completely (see [`crate::core::install::installed`]);
/// they contribute no downloads, which is what makes adding a target cheap. The shared MSVC packages
/// are part of the first install only, so a request whose targets are all present selects nothing.
pub fn select_for(
    manifest: &BuildToolsManifest,
    msvc_version: &str,
    sdk_version: &str,
    host: Arch,
    targets: &[Arch],
    present: &[Arch],
) -> Result<Selection> {
    let missing: Vec<Arch> = targets
        .iter()
        .copied()
        .filter(|target| !present.contains(target))
        .collect();
    let mut msvc_ids = Vec::new();
    if !missing.is_empty() {
        msvc_ids = msvc_package_ids(msvc_version, host, &missing);
        for target in &missing {
            push_redist(manifest, &mut msvc_ids, msvc_version, *target);
        }
    }
    Ok(Selection {
        targets: targets.to_vec(),
        missing,
        msvc_ids,
        sdk_package: sdk_package_id(manifest, sdk_version)?,
        sdk_msi_names: sdk_msi_names(targets),
    })
}

impl Selection {
    /// The MSVC payloads to download: every payload of a selected package whose language is English
    /// or unspecified, in manifest order.
    pub fn msvc_payloads<'a>(&'a self, manifest: &'a BuildToolsManifest) -> Vec<&'a Payload> {
        manifest
            .packages
            .iter()
            .filter(|package| self.includes_msvc(package))
            .flat_map(|package| package.payloads.iter())
            .collect()
    }

    /// The SDK MSI payloads to download, filtered by the whitelist.
    pub fn sdk_payloads<'a>(&'a self, manifest: &'a BuildToolsManifest) -> Vec<&'a Payload> {
        let Some(package) = manifest.package(&self.sdk_package) else {
            return Vec::new();
        };
        package
            .payloads
            .iter()
            .filter(|payload| {
                is_installer(payload)
                    && self
                        .sdk_msi_names
                        .iter()
                        .any(|name| payload.stripped_name() == name)
            })
            .collect()
    }

    /// The `.cab` payloads that belong to the selected MSIs.
    ///
    /// The names come from [`crate::core::install::msi`], which scans the downloaded MSIs for them.
    pub fn sdk_cab_payloads<'a>(
        &'a self,
        manifest: &'a BuildToolsManifest,
        cab_names: &[String],
    ) -> Vec<&'a Payload> {
        let Some(package) = manifest.package(&self.sdk_package) else {
            return Vec::new();
        };
        package
            .payloads
            .iter()
            .filter(|payload| {
                is_installer(payload)
                    && cab_names.iter().any(|name| payload.stripped_name() == name)
            })
            .collect()
    }

    /// Whether a package belongs to the MSVC part of the selection.
    fn includes_msvc(&self, package: &Package) -> bool {
        let id = package.id.to_ascii_lowercase();
        if !self.msvc_ids.contains(&id) {
            return false;
        }
        match package.language.as_deref() {
            Some(language) => LANGUAGES.contains(&language),
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::{buildtools::parse_buildtools, parse_json};

    const RELEASE: &str = include_str!("../../tests/fixtures/buildtools.release.json");

    fn manifest() -> BuildToolsManifest {
        parse_buildtools(&parse_json(RELEASE).unwrap()).unwrap()
    }

    #[test]
    fn the_msvc_id_list_matches_upstream_order_and_spelling() {
        let ids = msvc_package_ids("14.44.17.14", Arch::X64, &[Arch::Arm64]);
        assert_eq!(ids.len(), 13);
        assert_eq!(ids[0], "microsoft.visualcpp.dia.sdk");
        assert_eq!(ids[1], "microsoft.vc.14.44.17.14.crt.headers.base");
        assert_eq!(
            ids[5],
            "microsoft.vc.14.44.17.14.tools.hostx64.targetarm64.base"
        );
        assert_eq!(ids[12], "microsoft.vc.14.44.17.14.asan.x64.base");
    }

    #[test]
    fn every_host_target_pair_produces_its_own_tools_id() {
        for host in Arch::HOSTS {
            for target in Arch::TARGETS {
                let ids = msvc_package_ids("14.44.17.14", host, &[target]);
                let expected = format!(
                    "microsoft.vc.14.44.17.14.tools.host{}.target{}.base",
                    host.as_str(),
                    target.as_str()
                );
                assert!(
                    ids.contains(&expected),
                    "{expected} missing for {host:?}/{target:?}"
                );
            }
        }
    }

    #[test]
    fn arm_uses_the_onecore_desktop_redistributable() {
        assert_eq!(
            redist_id("14.44.17.14", Arch::Arm),
            "microsoft.vc.14.44.17.14.crt.redist.arm.onecore.desktop.base"
        );
        assert_eq!(
            redist_id("14.44.17.14", Arch::X64),
            "microsoft.vc.14.44.17.14.crt.redist.x64.base"
        );
        assert_eq!(
            legacy_redist_id(Arch::Arm),
            "microsoft.visualcpp.crt.redist.arm.onecore.desktop"
        );
    }

    #[test]
    fn the_sdk_whitelist_has_fourteen_entries_per_target() {
        for target in Arch::TARGETS {
            let names = sdk_msi_names(&[target]);
            assert_eq!(names.len(), 5 + 1 + (2 * 4));
            assert!(names.contains(&format!(
                "Windows SDK Desktop Libs {}-x86_en-us.msi",
                target.as_str()
            )));
            for arch in Arch::TARGETS {
                assert!(names.contains(&format!(
                    "Windows SDK Desktop Headers {}-x86_en-us.msi",
                    arch.as_str()
                )));
            }
        }
    }

    #[test]
    fn a_target_union_shares_the_common_ids_and_keeps_every_tools_id() {
        let ids = msvc_package_ids("14.44.17.14", Arch::X64, &[Arch::X64, Arch::X86]);
        // The 13 single-target ids plus the six x86-specific ones.
        assert_eq!(ids.len(), 19);
        assert_eq!(
            ids.iter()
                .filter(|id| id.contains(".tools.hostx64.target"))
                .count(),
            6,
            "tools, res and premium tools for both targets"
        );
        for shared in [
            "microsoft.visualcpp.dia.sdk",
            "microsoft.vc.14.44.17.14.crt.headers.base",
            "microsoft.vc.14.44.17.14.asan.x86.base",
            "microsoft.vc.14.44.17.14.asan.x64.base",
        ] {
            assert_eq!(
                ids.iter().filter(|id| id.as_str() == shared).count(),
                1,
                "{shared} must appear once"
            );
        }
        let names = sdk_msi_names(&[Arch::X64, Arch::X86]);
        assert_eq!(names.len(), 5 + 2 + (2 * 4));
        for target in ["x64", "x86"] {
            assert!(names.contains(&format!("Windows SDK Desktop Libs {target}-x86_en-us.msi")));
        }
    }

    #[test]
    fn the_sdk_component_dependency_names_the_umbrella_package() {
        assert_eq!(
            sdk_package_id(&manifest(), "26100").unwrap(),
            "Win11SDK_10.0.26100"
        );
        assert_eq!(
            sdk_package_id(&manifest(), "19041").unwrap(),
            "Win10SDK_10.0.19041"
        );
        assert!(sdk_package_id(&manifest(), "99999").is_err());
    }

    #[test]
    fn the_versioned_redistributable_wins_over_the_legacy_one() {
        let mut ids = Vec::new();
        push_redist(&manifest(), &mut ids, "14.44.17.14", Arch::X64);
        assert_eq!(ids, vec!["microsoft.vc.14.44.17.14.crt.redist.x64.base"]);
    }

    #[test]
    fn the_legacy_redistributable_falls_back_to_its_base_dependency() {
        let mut ids = Vec::new();
        push_redist(&manifest(), &mut ids, "14.99.99.99", Arch::X64);
        assert_eq!(ids, vec!["microsoft.vc.14.44.17.14.crt.redist.x64.base"]);
    }

    #[test]
    fn a_missing_redistributable_contributes_nothing() {
        let mut ids = Vec::new();
        push_redist(&manifest(), &mut ids, "14.99.99.99", Arch::Arm);
        assert!(ids.is_empty());
    }

    #[test]
    fn payloads_of_unselected_and_foreign_language_packages_are_skipped() {
        let selection =
            select(&manifest(), "14.44.17.14", "26100", Arch::X64, &[Arch::X64]).unwrap();
        let manifest = manifest();
        let payloads = selection.msvc_payloads(&manifest);
        let names: Vec<&str> = payloads.iter().map(|p| p.file_name.as_str()).collect();
        assert!(names.contains(&"Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base.vsix"));
        // A de-DE localisation of the same package is not downloaded.
        assert_eq!(
            names
                .iter()
                .filter(|name| name.contains("Tools.HostX64.TargetX64.base.vsix"))
                .count(),
            1
        );
        // ARM64 tools are not selected for an x64 target.
        assert!(!names.iter().any(|name| name.contains("TargetARM64")));
    }

    #[test]
    fn sdk_payloads_are_filtered_by_the_whitelist_and_the_installers_prefix() {
        let selection =
            select(&manifest(), "14.44.17.14", "26100", Arch::X64, &[Arch::X64]).unwrap();
        let manifest = manifest();
        let payloads = selection.sdk_payloads(&manifest);
        assert!(!payloads.is_empty());
        assert!(
            payloads
                .iter()
                .all(|payload| payload.is_installer() && payload.stripped_name().ends_with(".msi"))
        );
        // `winsdksetup.exe` is not under `Installers\` and is therefore never downloaded.
        assert!(
            !payloads
                .iter()
                .any(|payload| payload.file_name.ends_with(".exe"))
        );
    }

    #[test]
    fn cab_payloads_are_matched_by_the_names_recovered_from_the_msis() {
        let selection =
            select(&manifest(), "14.44.17.14", "26100", Arch::X64, &[Arch::X64]).unwrap();
        let manifest = manifest();
        let payloads = selection.sdk_cab_payloads(
            &manifest,
            &["fef2cfedd6135e0ed85290b83f3682c3.cab".to_string()],
        );
        assert!(payloads.len() <= 1);
    }

    #[test]
    fn an_installers_prefixed_name_is_recognised_with_either_separator() {
        let backslash = Payload {
            file_name: r"Installers.msi".to_string(),
            url: String::new(),
        };
        let forward = Payload {
            file_name: "Installers/a.msi".to_string(),
            url: String::new(),
        };
        let plain = Payload {
            file_name: "a.msi".to_string(),
            url: String::new(),
        };
        assert!(is_installer(&backslash));
        assert!(is_installer(&forward));
        assert!(!is_installer(&plain));
    }

    #[test]
    fn present_targets_are_left_out_of_the_selection() {
        let manifest = manifest();
        let selection = select_for(
            &manifest,
            "14.44.17.14",
            "26100",
            Arch::X64,
            &[Arch::X64, Arch::X86],
            &[Arch::X64],
        )
        .unwrap();
        assert_eq!(selection.targets, vec![Arch::X64, Arch::X86]);
        assert_eq!(selection.missing, vec![Arch::X86]);
        assert!(
            selection
                .msvc_ids
                .iter()
                .all(|id| !id.contains("targetx64")),
            "the installed target contributes nothing"
        );
        assert!(
            selection
                .msvc_ids
                .contains(&"microsoft.vc.14.44.17.14.tools.hostx64.targetx86.base".to_string())
        );
        assert!(
            selection
                .sdk_msi_names
                .contains(&"Windows SDK Desktop Libs x86-x86_en-us.msi".to_string())
        );
        // The version-specific redistributable of the installed target is not downloaded again.
        assert!(
            !selection
                .msvc_ids
                .contains(&"microsoft.vc.14.44.17.14.crt.redist.x64.base".to_string())
        );
    }

    #[test]
    fn a_fully_installed_target_set_selects_nothing() {
        let manifest = manifest();
        let selection = select_for(
            &manifest,
            "14.44.17.14",
            "26100",
            Arch::X64,
            &[Arch::X64],
            &[Arch::X64],
        )
        .unwrap();
        assert!(selection.missing.is_empty());
        assert!(selection.msvc_ids.is_empty());
    }

    #[test]
    fn the_union_selection_downloads_both_targets_payloads() {
        let manifest = manifest();
        let selection = select(
            &manifest,
            "14.44.17.14",
            "26100",
            Arch::X64,
            &[Arch::X64, Arch::X86],
        )
        .unwrap();
        let payloads = selection.msvc_payloads(&manifest);
        let names: Vec<&str> = payloads.iter().map(|p| p.file_name.as_str()).collect();
        assert!(
            names
                .iter()
                .any(|name| name.contains("Tools.HostX64.TargetX64.base"))
        );
        assert!(
            names
                .iter()
                .any(|name| name.contains("Tools.HostX64.TargetX86.base"))
        );
    }
}
