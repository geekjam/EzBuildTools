//! Package selection against the real-shaped fixtures.
//!
//! These are the rules that decide what gets downloaded, so they are tested as a matrix: every host
//! and target pair, the redistributable fallback, the language filter, the SDK whitelist and the
//! refusal of a payload whose `fileName` would escape the destination.

use ezbuildtools::core::manifest::{BuildToolsManifest, buildtools::parse_buildtools, parse_json};
use ezbuildtools::core::package_set::{
    self, Selection, is_installer, legacy_redist_id, msvc_package_ids, redist_id, sdk_msi_names,
};
use ezbuildtools::core::paths::reject_unsafe_relative;
use ezbuildtools::options::Arch;

const RELEASE: &str = include_str!("fixtures/buildtools.release.json");
const PREVIEW: &str = include_str!("fixtures/buildtools.preview.json");

fn release() -> BuildToolsManifest {
    parse_buildtools(&parse_json(RELEASE).unwrap()).unwrap()
}

fn preview() -> BuildToolsManifest {
    parse_buildtools(&parse_json(PREVIEW).unwrap()).unwrap()
}

fn select(
    manifest: &BuildToolsManifest,
    msvc: &str,
    sdk: &str,
    host: Arch,
    target: Arch,
) -> Selection {
    package_set::select(manifest, msvc, sdk, host, &[target]).unwrap()
}

fn select_targets(
    manifest: &BuildToolsManifest,
    msvc: &str,
    sdk: &str,
    host: Arch,
    targets: &[Arch],
) -> Selection {
    package_set::select(manifest, msvc, sdk, host, targets).unwrap()
}

#[test]
fn every_host_and_target_pair_selects_its_own_tools_package() {
    for host in Arch::HOSTS {
        for target in Arch::TARGETS {
            let ids = msvc_package_ids("14.44.17.14", host, &[target]);
            let tools = format!(
                "microsoft.vc.14.44.17.14.tools.host{}.target{}.base",
                host.as_str(),
                target.as_str()
            );
            let res = format!(
                "microsoft.vc.14.44.17.14.tools.host{}.target{}.res.base",
                host.as_str(),
                target.as_str()
            );
            assert!(
                ids.contains(&tools),
                "{tools} missing for {host:?}/{target:?}"
            );
            assert!(ids.contains(&res), "{res} missing for {host:?}/{target:?}");
            // The tools and res ids of this pair, plus the premium tools id.
            assert_eq!(
                ids.iter().filter(|id| id.contains(".tools.host")).count(),
                3
            );
            assert_eq!(
                ids.iter()
                    .filter(|id| id.ends_with(&format!(".target{}.base", target.as_str())))
                    .count(),
                2,
                "tools and premium tools for {host:?}/{target:?}"
            );
        }
    }
}

#[test]
fn the_redistributable_is_appended_when_the_channel_offers_one() {
    let manifest = release();
    for host in Arch::HOSTS {
        for target in Arch::TARGETS {
            let selection = select(&manifest, "14.44.17.14", "26100", host, target);
            // 13 version-specific ids; the fixture ships redistributables for X64 and ARM64 only.
            let expected = match target {
                Arch::X64 | Arch::Arm64 => 14,
                Arch::X86 | Arch::Arm => 13,
            };
            assert_eq!(selection.msvc_ids.len(), expected, "{host:?}/{target:?}");
            assert_eq!(selection.msvc_ids[0], "microsoft.visualcpp.dia.sdk");
            if expected == 14 {
                assert_eq!(
                    selection.msvc_ids.last().unwrap(),
                    &redist_id("14.44.17.14", target)
                );
            }
        }
    }
}

#[test]
fn arm_targets_use_the_onecore_desktop_redistributable() {
    assert_eq!(
        redist_id("14.44.17.14", Arch::Arm),
        "microsoft.vc.14.44.17.14.crt.redist.arm.onecore.desktop.base"
    );
    assert_eq!(
        legacy_redist_id(Arch::Arm),
        "microsoft.visualcpp.crt.redist.arm.onecore.desktop"
    );
    for target in [Arch::X64, Arch::X86, Arch::Arm64] {
        assert_eq!(
            redist_id("14.44.17.14", target),
            format!(
                "microsoft.vc.14.44.17.14.crt.redist.{}.base",
                target.as_str()
            )
        );
    }
}

#[test]
fn the_versioned_redistributable_is_preferred_over_the_legacy_one() {
    let manifest = release();
    let mut ids = Vec::new();
    package_set::push_redist(&manifest, &mut ids, "14.44.17.14", Arch::Arm64);
    assert_eq!(
        ids,
        vec!["microsoft.vc.14.44.17.14.crt.redist.arm64.base".to_string()]
    );
}

#[test]
fn an_unknown_toolset_falls_back_to_the_legacy_redistributable_dependency() {
    let manifest = release();
    let mut ids = Vec::new();
    package_set::push_redist(&manifest, &mut ids, "14.77.1.1", Arch::X64);
    // `Microsoft.VisualCpp.CRT.Redist.X64` depends on this `.base` package.
    assert_eq!(
        ids,
        vec!["microsoft.vc.14.44.17.14.crt.redist.x64.base".to_string()]
    );
}

#[test]
fn language_specific_packages_are_filtered_to_english_and_neutral() {
    let manifest = release();
    let selection = select(&manifest, "14.44.17.14", "26100", Arch::X64, Arch::X64);
    let payloads = selection.msvc_payloads(&manifest);
    let tools_payloads: Vec<&str> = payloads
        .iter()
        .map(|payload| payload.file_name.as_str())
        .filter(|name| name.contains("Tools.HostX64.TargetX64.base"))
        .collect();
    assert_eq!(
        tools_payloads,
        vec!["Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base.vsix"],
        "the de-DE localisation must not be downloaded"
    );
}

#[test]
fn unselected_packages_contribute_no_payloads() {
    let manifest = release();
    let selection = select(&manifest, "14.44.17.14", "26100", Arch::X64, Arch::X64);
    let names: Vec<&str> = selection
        .msvc_payloads(&manifest)
        .iter()
        .map(|payload| payload.file_name.as_str())
        .collect();
    assert!(!names.iter().any(|name| name.contains("14.29.16.11")));
    assert!(!names.iter().any(|name| name.contains("TargetARM64")));
    assert!(names.contains(&"Microsoft.VisualCpp.DIA.SDK.vsix"));
}

#[test]
fn the_sdk_whitelist_is_target_dependent_and_shared_across_targets() {
    for target in Arch::TARGETS {
        let names = sdk_msi_names(&[target]);
        assert_eq!(names.len(), 14);
        assert!(names.contains(&format!(
            "Windows SDK Desktop Libs {}-x86_en-us.msi",
            target.as_str()
        )));
        // Headers for every target are always present, because the MSIs are shared.
        for arch in Arch::TARGETS {
            assert!(names.contains(&format!(
                "Windows SDK Desktop Headers {}-x86_en-us.msi",
                arch.as_str()
            )));
            assert!(names.contains(&format!(
                "Windows SDK OnecoreUap Headers {}-x86_en-us.msi",
                arch.as_str()
            )));
        }
        assert!(
            names
                .contains(&"Universal CRT Headers Libraries and Sources-x86_en-us.msi".to_string())
        );
    }
}

#[test]
fn the_umbrella_package_comes_from_the_component_dependency() {
    let manifest = release();
    assert_eq!(
        package_set::sdk_package_id(&manifest, "26100").unwrap(),
        "Win11SDK_10.0.26100"
    );
    assert_eq!(
        package_set::sdk_package_id(&manifest, "22621").unwrap(),
        "Win11SDK_10.0.22621"
    );
    assert_eq!(
        package_set::sdk_package_id(&manifest, "19041").unwrap(),
        "Win10SDK_10.0.19041"
    );
    // The `IpOverUsb` decoy is a component whose id ends with a non-version suffix.
    let error = package_set::sdk_package_id(&manifest, "IpOverUsb").unwrap_err();
    assert!(error.to_string().contains("no SDK component"), "{error}");
}

#[test]
fn sdk_payloads_are_the_whitelisted_installers_only() {
    let manifest = release();
    let selection = select(&manifest, "14.44.17.14", "26100", Arch::X64, Arch::X64);
    let payloads = selection.sdk_payloads(&manifest);
    assert!(!payloads.is_empty(), "the fixture ships SDK installers");
    for payload in &payloads {
        assert!(
            payload.is_installer(),
            "{} is not an installer",
            payload.file_name
        );
        assert!(
            selection
                .sdk_msi_names
                .contains(&payload.stripped_name().to_string()),
            "{} is not whitelisted",
            payload.file_name
        );
        assert_eq!(
            reject_unsafe_relative(payload.stripped_name())
                .unwrap()
                .components()
                .count(),
            1
        );
    }
    // `winsdksetup.exe` and `Redistributable/...` are not under `Installers\` and are never taken.
    assert!(
        !payloads
            .iter()
            .any(|payload| payload.file_name.ends_with(".exe"))
    );
    assert!(
        !payloads
            .iter()
            .any(|payload| payload.file_name.starts_with("Redistributable"))
    );
}

#[test]
fn cab_payloads_are_selected_by_the_names_scanned_out_of_the_msis() {
    let manifest = release();
    let selection = select(&manifest, "14.44.17.14", "26100", Arch::X64, Arch::X64);
    let cabs = ["fef2cfedd6135e0ed85290b83f3682c3.cab".to_string()];
    let payloads = selection.sdk_cab_payloads(&manifest, &cabs);
    assert_eq!(payloads.len(), 1);
    assert_eq!(
        payloads[0].stripped_name(),
        "fef2cfedd6135e0ed85290b83f3682c3.cab"
    );
    // A name that is not in the manifest selects nothing rather than panicking.
    assert!(
        selection
            .sdk_cab_payloads(&manifest, &["deadbeef.cab".to_string()])
            .is_empty()
    );
}

#[test]
fn the_preview_channel_selects_its_own_versions() {
    let manifest = preview();
    let selection = select(&manifest, "14.50.0.0", "27000", Arch::X64, Arch::X64);
    assert_eq!(selection.sdk_package, "Win11SDK_10.0.27000");
    assert!(
        selection
            .msvc_ids
            .contains(&"microsoft.vc.14.50.0.0.tools.hostx64.targetx64.base".to_string())
    );
    assert!(!selection.sdk_payloads(&manifest).is_empty());
}

#[test]
fn a_payload_whose_file_name_escapes_the_destination_is_rejected() {
    for name in [
        r"..\evil.exe",
        "../../evil.exe",
        r"C:\Windows\System32\evil.dll",
        r"\\attacker\share\evil.dll",
        "sub/../../evil.dll",
    ] {
        assert!(
            reject_unsafe_relative(name).is_err(),
            "{name:?} should not be joinable onto the destination"
        );
    }
    // The names the manifests actually use are fine.
    assert!(reject_unsafe_relative("Microsoft.VisualCpp.DIA.SDK.vsix").is_ok());
    assert!(reject_unsafe_relative("Windows SDK Desktop Libs x64-x86_en-us.msi").is_ok());
}

#[test]
fn the_installers_prefix_is_recognised_with_either_separator() {
    let manifest = release();
    let sdk = manifest.package("Win11SDK_10.0.26100").unwrap();
    assert!(sdk.payloads.iter().any(is_installer));
    assert!(
        sdk.payloads
            .iter()
            .filter(|payload| payload.is_installer())
            .all(|payload| !payload.stripped_name().starts_with("Installers"))
    );
}

#[test]
fn every_manifest_payload_stays_inside_the_destination() {
    let manifest = release();
    let selection = select(&manifest, "14.44.17.14", "26100", Arch::X64, Arch::X64);
    for payload in selection
        .msvc_payloads(&manifest)
        .into_iter()
        .chain(selection.sdk_payloads(&manifest))
    {
        let relative = reject_unsafe_relative(payload.stripped_name()).unwrap();
        let joined = std::path::Path::new(r"C:\BuildTools").join(&relative);
        assert!(joined.starts_with(r"C:\BuildTools"), "{joined:?}");
    }
}

#[test]
fn a_target_union_selects_both_targets_and_never_repeats_the_shared_ids() {
    let manifest = release();
    let selection = select_targets(
        &manifest,
        "14.44.17.14",
        "26100",
        Arch::X64,
        &[Arch::X64, Arch::X86],
    );
    assert_eq!(selection.targets, vec![Arch::X64, Arch::X86]);
    assert_eq!(selection.missing, vec![Arch::X64, Arch::X86]);
    for target in ["x64", "x86"] {
        assert!(selection.msvc_ids.contains(&format!(
            "microsoft.vc.14.44.17.14.tools.hostx64.target{target}.base"
        )));
        assert!(selection.msvc_ids.contains(&format!(
            "microsoft.vc.14.44.17.14.premium.tools.hostx64.target{target}.base"
        )));
    }
    // One DIA package, one set of headers, one ASAN pair, whatever the target count.
    for shared in [
        "microsoft.visualcpp.dia.sdk",
        "microsoft.vc.14.44.17.14.crt.headers.base",
        "microsoft.vc.14.44.17.14.crt.source.base",
        "microsoft.vc.14.44.17.14.asan.headers.base",
        "microsoft.vc.14.44.17.14.pgo.headers.base",
        "microsoft.vc.14.44.17.14.asan.x86.base",
        "microsoft.vc.14.44.17.14.asan.x64.base",
    ] {
        assert_eq!(
            selection
                .msvc_ids
                .iter()
                .filter(|id| id.as_str() == shared)
                .count(),
            1,
            "{shared} must be selected once"
        );
    }
    // The redistributable is per target.
    assert!(
        selection
            .msvc_ids
            .contains(&"microsoft.vc.14.44.17.14.crt.redist.x64.base".to_string())
    );
    // The SDK whitelist carries one desktop-libs MSI per target, and the headers once.
    assert!(
        selection
            .sdk_msi_names
            .contains(&"Windows SDK Desktop Libs x86-x86_en-us.msi".to_string())
    );
    assert_eq!(
        selection
            .sdk_msi_names
            .iter()
            .filter(|name| name.starts_with("Windows SDK Desktop Headers x64"))
            .count(),
        1
    );
}

#[test]
fn targets_already_installed_contribute_no_downloads() {
    let manifest = release();
    let selection = package_set::select_for(
        &manifest,
        "14.44.17.14",
        "26100",
        Arch::X64,
        &[Arch::X64, Arch::X86],
        &[Arch::X64],
    )
    .unwrap();
    assert_eq!(selection.missing, vec![Arch::X86]);
    assert!(
        selection
            .msvc_ids
            .iter()
            .all(|id| !id.contains("targetx64")),
        "the installed target must not be downloaded again"
    );
    assert!(
        selection
            .msvc_ids
            .contains(&"microsoft.vc.14.44.17.14.tools.hostx64.targetx86.base".to_string())
    );
}
