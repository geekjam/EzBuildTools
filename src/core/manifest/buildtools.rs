//! The Build Tools manifest: every package Microsoft ships, with its payloads.
//!
//! Reproduces upstream `parse_manifest`, which keeps only two things from this 19 MB document: the
//! list of MSVC toolset versions and the list of Windows SDK versions. The packages themselves are
//! kept as well, because the installer needs to look a package up by id later.
//!
//! ## How a version is recognised
//!
//! Upstream lowercases the id, then:
//!
//! * trims `microsoft.vc.` from the left **and** `.tools.hostx64.targetx64.base` from the right, and
//!   requires that every remaining character is a digit or a dot — so
//!   `Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base` yields `14.44.17.14`;
//! * trims `microsoft.visualstudio.component.windows10sdk.` or `...windows11sdk.` from the left and
//!   applies the same digit-and-dot test — so `...Windows11SDK.26100` yields `26100`.
//!
//! Note that the SDK entry yields only the last component of the version (`26100`), which is what
//! upstream then matches against the SDK package ids. `14.44.17.14` is the toolset version, which is
//! *not* the same as the `14.44.35207` directory name in the installed layout; the installer derives
//! that one from the extracted files, exactly as upstream does.

use serde_json::Value;

use super::Payload;
use crate::core::manifest::{array_field, string_field};
use crate::error::{Error, Result};

/// The id prefix every MSVC package shares.
const MSVC_PREFIX: &str = "microsoft.vc.";
/// The id suffix of the package that carries the toolset for a host/target pair.
const MSVC_SUFFIX: &str = ".tools.hostx64.targetx64.base";
/// The id prefix of a Windows 10 SDK component.
const SDK10_PREFIX: &str = "microsoft.visualstudio.component.windows10sdk.";
/// The id prefix of a Windows 11 SDK component.
const SDK11_PREFIX: &str = "microsoft.visualstudio.component.windows11sdk.";

/// One entry of the manifest's `packages` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The package id, verbatim.
    pub id: String,
    /// The package version, verbatim.
    pub version: String,
    /// The language of the package, if it is language-specific.
    pub language: Option<String>,
    /// The ids this package depends on.
    pub dependencies: Vec<String>,
    /// The files this package delivers.
    pub payloads: Vec<Payload>,
}

impl Package {
    /// Reads one `packages[]` entry. Only `id` is required; everything else is optional, because
    /// Microsoft omits `payloads`, `language` and `dependencies` freely.
    pub fn parse(value: &Value) -> Result<Self> {
        let id = string_field(value, "id")?.to_string();
        let version = value
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let language = value
            .get("language")
            .and_then(Value::as_str)
            .map(str::to_string);
        let dependencies = value
            .get("dependencies")
            .and_then(Value::as_object)
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        let payloads = match value.get("payloads") {
            Some(_) => Payload::list(value)?,
            None => Vec::new(),
        };
        Ok(Self {
            id,
            version,
            language,
            dependencies,
            payloads,
        })
    }
}

/// The version lists and packages of one channel's Build Tools manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildToolsManifest {
    /// Every package, in document order.
    pub packages: Vec<Package>,
    /// MSVC toolset versions (`14.44.17.14`), oldest first.
    pub msvc_versions: Vec<String>,
    /// Windows SDK versions (`26100`), oldest first.
    pub sdk_versions: Vec<String>,
}

impl BuildToolsManifest {
    /// The package with this id, matched case-insensitively as upstream does.
    pub fn package(&self, id: &str) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.id.eq_ignore_ascii_case(id))
    }

    /// Every package whose id is in `ids`, matched case-insensitively.
    pub fn packages_in<'a>(&'a self, ids: &'a [String]) -> impl Iterator<Item = &'a Package> + 'a {
        self.packages
            .iter()
            .filter(move |package| ids.iter().any(|id| package.id.eq_ignore_ascii_case(id)))
    }
}

/// Parses a Build Tools manifest.
pub fn parse_buildtools(document: &Value) -> Result<BuildToolsManifest> {
    let packages = array_field(document, "packages")?;
    let mut manifest = BuildToolsManifest::default();

    for value in packages {
        let package = Package::parse(value)?;
        let id = package.id.to_ascii_lowercase();
        if let Some(version) = msvc_version(&id) {
            push_unique(&mut manifest.msvc_versions, version);
        }
        if let Some(version) = sdk_version(&id) {
            push_unique(&mut manifest.sdk_versions, version);
        }
        manifest.packages.push(package);
    }

    sort_versions(&mut manifest.msvc_versions);
    sort_versions(&mut manifest.sdk_versions);
    Ok(manifest)
}

/// The toolset version of an MSVC tools package, if the id is one.
fn msvc_version(id_lower: &str) -> Option<String> {
    let rest = id_lower.strip_prefix(MSVC_PREFIX)?;
    let rest = rest.strip_suffix(MSVC_SUFFIX)?;
    is_version_like(rest).then(|| rest.to_string())
}

/// The SDK version of an SDK component, if the id is one.
fn sdk_version(id_lower: &str) -> Option<String> {
    let rest = id_lower
        .strip_prefix(SDK10_PREFIX)
        .or_else(|| id_lower.strip_prefix(SDK11_PREFIX))?;
    is_version_like(rest).then(|| rest.to_string())
}

/// Whether every character is a digit or a dot, and there is at least one digit.
///
/// This is upstream's `string_has_only(id, ".0123456789")`, with the extra requirement that the
/// string is not empty — an empty version would otherwise slip through.
fn is_version_like(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
        && text.chars().any(|character| character.is_ascii_digit())
}

/// Appends `version` unless it is already there.
fn push_unique(versions: &mut Vec<String>, version: String) {
    if !versions.contains(&version) {
        versions.push(version);
    }
}

/// Sorts versions oldest first, comparing the numeric components.
///
/// The manifest happens to be ordered already, but relying on that would be fragile; upstream relies
/// on it and is therefore at the mercy of Microsoft's ordering.
pub fn sort_versions(versions: &mut [String]) {
    versions.sort_by(|left, right| compare_versions(left, right));
}

/// Compares two dotted version strings numerically, component by component.
///
/// A non-numeric component sorts below a numeric one, and a version that is a prefix of another is
/// the older one.
pub fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_parts = left.split('.').map(version_part);
    let mut right_parts = right.split('.').map(version_part);
    loop {
        match (left_parts.next(), right_parts.next()) {
            (Some(left_part), Some(right_part)) => match left_part.cmp(&right_part) {
                std::cmp::Ordering::Equal => continue,
                other => return other,
            },
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

/// One dotted component as a number, if it is one.
fn version_part(part: &str) -> Option<u64> {
    part.parse::<u64>().ok()
}

/// The newest version, which is what an empty `msvc=` / `sdk=` selects.
pub fn latest(versions: &[String]) -> Option<&String> {
    versions.last()
}

/// Rejects a manifest that lists no versions at all, which would make the installer useless.
pub fn require_versions(manifest: &BuildToolsManifest) -> Result<()> {
    if manifest.msvc_versions.is_empty() {
        return Err(Error::Manifest("no MSVC versions found".to_string()));
    }
    if manifest.sdk_versions.is_empty() {
        return Err(Error::Manifest("no SDK versions found".to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::parse_json;

    const RELEASE: &str = include_str!("../../../tests/fixtures/buildtools.release.json");
    const PREVIEW: &str = include_str!("../../../tests/fixtures/buildtools.preview.json");

    fn release() -> BuildToolsManifest {
        parse_buildtools(&parse_json(RELEASE).unwrap()).unwrap()
    }

    #[test]
    fn msvc_versions_come_from_the_tools_packages() {
        let manifest = release();
        assert_eq!(
            manifest.msvc_versions,
            vec!["14.29.16.11", "14.40.17.10", "14.42.17.12", "14.44.17.14"]
        );
    }

    #[test]
    fn sdk_versions_are_the_last_component_only() {
        let manifest = release();
        assert_eq!(manifest.sdk_versions, vec!["19041", "22621", "26100"]);
    }

    #[test]
    fn preview_fixture_lists_its_own_versions() {
        let manifest = parse_buildtools(&parse_json(PREVIEW).unwrap()).unwrap();
        assert!(manifest.msvc_versions.contains(&"14.50.0.0".to_string()));
        assert!(manifest.sdk_versions.contains(&"27000".to_string()));
        assert!(!manifest.msvc_versions.contains(&"14.44.17.14".to_string()));
    }

    #[test]
    fn non_version_packages_are_not_counted() {
        let manifest = release();
        // The DIA SDK and the redist packages share the msvc prefix but are not toolsets.
        assert!(
            !manifest
                .msvc_versions
                .iter()
                .any(|version| version.contains("dia"))
        );
        assert!(manifest.package("Microsoft.VisualCpp.DIA.SDK").is_some());
    }

    #[test]
    fn language_specific_packages_keep_their_language() {
        let manifest = release();
        let package = manifest
            .package("Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.de-de.base")
            .unwrap();
        assert_eq!(package.language.as_deref(), Some("de-DE"));
        let package = manifest
            .package("Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base")
            .unwrap();
        assert_eq!(package.language, None);
    }

    #[test]
    fn package_lookup_is_case_insensitive() {
        let manifest = release();
        assert!(manifest.package("microsoft.visualcpp.dia.sdk").is_some());
    }

    #[test]
    fn dependencies_are_read_as_ids() {
        let manifest = release();
        let package = manifest
            .package("Microsoft.VisualCpp.CRT.Redist.X64")
            .unwrap();
        assert!(
            package
                .dependencies
                .iter()
                .any(|id| id == "Microsoft.VC.14.44.17.14.CRT.Redist.X64.base")
        );
    }

    #[test]
    fn payloads_keep_their_installers_prefix() {
        let manifest = release();
        let package = manifest.package("Win11SDK_10.0.26100").unwrap();
        assert!(package.payloads.iter().any(Payload::is_installer));
        assert!(
            package
                .payloads
                .iter()
                .any(|payload| !payload.is_installer())
        );
    }

    #[test]
    fn a_manifest_without_versions_is_rejected_by_require_versions() {
        let document = parse_json(r#"{"packages": []}"#).unwrap();
        let manifest = parse_buildtools(&document).unwrap();
        assert!(manifest.msvc_versions.is_empty());
        let error = require_versions(&manifest).unwrap_err();
        assert_eq!(error.to_string(), "no MSVC versions found");
        let document = parse_json(
            r#"{"packages": [{"id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base"}]}"#,
        )
        .unwrap();
        let error = require_versions(&parse_buildtools(&document).unwrap()).unwrap_err();
        assert_eq!(error.to_string(), "no SDK versions found");
    }

    #[test]
    fn versions_compare_numerically_not_lexically() {
        let mut versions = vec![
            "14.9.0".to_string(),
            "14.44.17.14".to_string(),
            "14.40.17.10".to_string(),
        ];
        sort_versions(&mut versions);
        assert_eq!(versions, vec!["14.9.0", "14.40.17.10", "14.44.17.14"]);
        assert_eq!(latest(&versions).unwrap(), "14.44.17.14");
    }

    #[test]
    fn version_like_rejects_letters_and_empty_strings() {
        assert!(is_version_like("14.44.17.14"));
        assert!(is_version_like("26100"));
        assert!(!is_version_like("14.44.17.14.spectre"));
        assert!(!is_version_like(""));
        assert!(!is_version_like(".."));
    }

    #[test]
    fn duplicates_collapse() {
        let document = parse_json(
            r#"{"packages": [
                {"id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base"},
                {"id": "microsoft.vc.14.44.17.14.tools.hostx64.targetx64.base"}
            ]}"#,
        )
        .unwrap();
        let manifest = parse_buildtools(&document).unwrap();
        assert_eq!(manifest.msvc_versions, vec!["14.44.17.14"]);
    }
}
