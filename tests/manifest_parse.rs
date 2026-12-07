//! Offline parsing tests for the two manifest documents.
//!
//! Everything here runs against the trimmed real manifests in `tests/fixtures/`. No test opens a
//! socket, and `download_manifests` is only exercised through `StaticFetcher`.

use std::path::PathBuf;

use ezbuildtools::core::catalog::{self, Catalog};
use ezbuildtools::core::manifest::{self, buildtools, channel};
use ezbuildtools::error::Error;
use ezbuildtools::options::Channel;

const CHANNEL_RELEASE: &str = include_str!("fixtures/channel.release.json");
const CHANNEL_PREVIEW: &str = include_str!("fixtures/channel.preview.json");
const BUILDTOOLS_RELEASE: &str = include_str!("fixtures/buildtools.release.json");
const BUILDTOOLS_PREVIEW: &str = include_str!("fixtures/buildtools.preview.json");

fn release_catalog() -> Catalog {
    catalog::catalog_from_documents(
        CHANNEL_RELEASE,
        BUILDTOOLS_RELEASE,
        CHANNEL_PREVIEW,
        BUILDTOOLS_PREVIEW,
    )
    .unwrap()
}

#[test]
fn channel_urls_are_read_from_both_channels() {
    let document = manifest::parse_json(CHANNEL_RELEASE).unwrap();
    let urls = channel::parse_channel(&document, Channel::Release).unwrap();
    assert!(urls.manifest_url.ends_with("VisualStudio.vsman"));
    assert_eq!(
        urls.license_url,
        "https://go.microsoft.com/fwlink/?LinkId=2179911"
    );

    let document = manifest::parse_json(CHANNEL_PREVIEW).unwrap();
    let urls = channel::parse_channel(&document, Channel::Preview).unwrap();
    assert!(urls.manifest_url.ends_with("VisualStudioPreview.vsman"));
    assert_eq!(
        urls.license_url,
        "https://go.microsoft.com/fwlink/?LinkId=2163307"
    );
}

#[test]
fn version_lists_are_complete_and_ordered_oldest_first() {
    let manifest =
        buildtools::parse_buildtools(&manifest::parse_json(BUILDTOOLS_RELEASE).unwrap()).unwrap();
    assert_eq!(
        manifest.msvc_versions,
        vec!["14.29.16.11", "14.40.17.10", "14.42.17.12", "14.44.17.14"]
    );
    assert_eq!(manifest.sdk_versions, vec!["19041", "22621", "26100"]);
    assert!(buildtools::require_versions(&manifest).is_ok());
}

#[test]
fn premium_and_language_packages_do_not_add_versions() {
    let manifest =
        buildtools::parse_buildtools(&manifest::parse_json(BUILDTOOLS_RELEASE).unwrap()).unwrap();
    assert!(
        !manifest
            .msvc_versions
            .iter()
            .any(|version| version.contains("premium") || version.contains("de-de"))
    );
    assert!(manifest.msvc_versions.len() == 4);
}

#[test]
fn channel_isolation_holds_for_versions_and_urls() {
    let catalog = release_catalog();
    assert!(
        catalog
            .release
            .manifest
            .msvc_versions
            .contains(&"14.44.17.14".to_string())
    );
    assert!(
        catalog
            .preview
            .manifest
            .msvc_versions
            .contains(&"14.50.0.0".to_string())
    );
    assert!(
        !catalog
            .release
            .manifest
            .msvc_versions
            .contains(&"14.50.0.0".to_string())
    );
    assert_ne!(
        catalog.release.urls.license_url,
        catalog.preview.urls.license_url
    );
}

#[test]
fn malformed_manifests_are_rejected_without_panicking() {
    assert!(matches!(
        manifest::parse_json("}{").unwrap_err(),
        Error::Manifest(_)
    ));
    assert_eq!(
        buildtools::parse_buildtools(&manifest::parse_json("{}").unwrap())
            .unwrap_err()
            .to_string(),
        "packages not found"
    );
    assert_eq!(
        channel::parse_channel(&manifest::parse_json("{}").unwrap(), Channel::Release)
            .unwrap_err()
            .to_string(),
        "channelItems not found"
    );
}

#[test]
fn a_manifest_without_versions_fails_the_catalog() {
    let error = catalog::catalog_from_documents(
        CHANNEL_RELEASE,
        r#"{"packages": [{"id": "Microsoft.VC.14.44.17.14.CRT.Redist.X64.base"}]}"#,
        CHANNEL_PREVIEW,
        BUILDTOOLS_PREVIEW,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "no MSVC versions found");
}

#[test]
fn a_workspace_of_the_four_documents_parses_back_into_the_same_catalog() {
    let temp = scratch("catalog");
    std::fs::create_dir_all(&temp).unwrap();
    std::fs::write(temp.join(catalog::MANIFEST_RELEASE), CHANNEL_RELEASE).unwrap();
    std::fs::write(temp.join(catalog::MANIFEST_PREVIEW), CHANNEL_PREVIEW).unwrap();
    std::fs::write(temp.join(catalog::BUILDTOOLS_RELEASE), BUILDTOOLS_RELEASE).unwrap();
    std::fs::write(temp.join(catalog::BUILDTOOLS_PREVIEW), BUILDTOOLS_PREVIEW).unwrap();

    let parsed = catalog::parse_catalog(&temp).unwrap();
    assert_eq!(parsed, release_catalog());

    std::fs::remove_dir_all(&temp).unwrap();
}

#[test]
fn parsing_a_workspace_with_missing_files_names_the_file() {
    let temp = scratch("missing");
    std::fs::create_dir_all(&temp).unwrap();
    let error = catalog::parse_catalog(&temp).unwrap_err();
    assert!(matches!(error, Error::Io { .. }));
    assert!(error.to_string().contains(catalog::MANIFEST_RELEASE));
    std::fs::remove_dir_all(&temp).unwrap();
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ezbuildtools-manifest-parse-{}-{name}",
        std::process::id()
    ))
}
