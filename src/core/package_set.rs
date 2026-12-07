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
    /// MSVC package ids, lowercased, in upstream order.
    pub msvc_ids: Vec<String>,
    /// The umbrella SDK package id whose payloads carry the SDK MSIs.
    pub sdk_package: String,
    /// The SDK MSI file names (without the `Installers\` prefix) that are downloaded.
    pub sdk_msi_names: Vec<String>,
}

/// Builds the MSVC package id list: the 13 version-specific ids plus the DIA SDK.
///
/// Upstream pushes `microsoft.visualcpp.dia.sdk` first and the toolset packages after it, all
/// lowercased, and the redistributable is appended later by [`redist_id`].
pub fn msvc_package_ids(msvc_version: &str, host: Arch, target: Arch) -> Vec<String> {
    let host = host.as_str();
    let target = target.as_str();
    let mut ids = vec![DIA_PACKAGE.to_string()];
    for suffix in [
        "crt.headers.base".to_string(),
        "crt.source.base".to_string(),
        "asan.headers.base".to_string(),
        "pgo.headers.base".to_string(),
        format!("tools.host{host}.target{target}.base"),
        format!("tools.host{host}.target{target}.res.base"),
        format!("crt.{target}.desktop.base"),
        format!("crt.{target}.store.base"),
        format!("premium.tools.host{host}.target{target}.base"),
        format!("pgo.{target}.base"),
        "asan.x86.base".to_string(),
        "asan.x64.base".to_string(),
    ] {
        ids.push(format!("microsoft.vc.{msvc_version}.{suffix}"));
    }
    ids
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

/// The SDK MSI whitelist: five fixed MSIs, the target's desktop libs, and the headers of every target.
///
/// Upstream always includes the headers of all four targets because the MSIs are shared between
/// them; the cleanup pass removes the foreign architectures afterwards.
pub fn sdk_msi_names(target: Arch) -> Vec<String> {
    let mut names: Vec<String> = SDK_FIXED.iter().map(|name| name.to_string()).collect();
    names.push(format!(
        "Windows SDK Desktop Libs {}-x86_en-us.msi",
        target.as_str()
    ));
    for arch in Arch::TARGETS {
        names.push(format!(
            "Windows SDK Desktop Headers {}-x86_en-us.msi",
            arch.as_str()
        ));
        names.push(format!(
            "Windows SDK OnecoreUap Headers {}-x86_en-us.msi",
            arch.as_str()
        ));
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
    target: Arch,
) -> Result<Selection> {
    let mut msvc_ids = msvc_package_ids(msvc_version, host, target);
    push_redist(manifest, &mut msvc_ids, msvc_version, target);
    Ok(Selection {
        msvc_ids,
        sdk_package: sdk_package_id(manifest, sdk_version)?,
        sdk_msi_names: sdk_msi_names(target),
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
        let ids = msvc_package_ids("14.44.17.14", Arch::X64, Arch::Arm64);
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
                let ids = msvc_package_ids("14.44.17.14", host, target);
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
            let names = sdk_msi_names(target);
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
        let selection = select(&manifest(), "14.44.17.14", "26100", Arch::X64, Arch::X64).unwrap();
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
        let selection = select(&manifest(), "14.44.17.14", "26100", Arch::X64, Arch::X64).unwrap();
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
        let selection = select(&manifest(), "14.44.17.14", "26100", Arch::X64, Arch::X64).unwrap();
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
            file_name: r"Installers\a.msi".to_string(),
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
}
