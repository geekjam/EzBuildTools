//! Downloading the four manifest files and parsing them into a [`Catalog`].
//!
//! Upstream does this in one block at the start of `start()`: fetch both channel manifests, parse
//! them for the Build Tools manifest and license URLs, fetch both Build Tools manifests, parse the
//! version lists. The file names are the ones upstream writes into `%TEMP%\BuildTools`, so a stale
//! workspace behaves the same way.
//!
//! Downloading and parsing are separate functions: [`download_manifests`] needs the network, while
//! [`parse_catalog`] only reads the files it produced. Tests use the second one exclusively.

use std::path::{Path, PathBuf};

use crate::core::download::Fetcher;
use crate::core::manifest::{self, BuildToolsManifest, buildtools, channel};
use crate::error::{Error, Result};
use crate::event::{Event, Stage};
use crate::options::Channel;

/// The four file names upstream uses inside its temp folder.
pub const MANIFEST_RELEASE: &str = "Manifest.Release.json";
/// Preview counterpart of [`MANIFEST_RELEASE`].
pub const MANIFEST_PREVIEW: &str = "Manifest.Preview.json";
/// The release Build Tools manifest.
pub const BUILDTOOLS_RELEASE: &str = "BuildToolsManifest.Release.json";
/// The preview Build Tools manifest.
pub const BUILDTOOLS_PREVIEW: &str = "BuildToolsManifest.Preview.json";

/// Everything the installer knows after reading the manifests: both channels, parsed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    /// The stable channel.
    pub release: ChannelEntry,
    /// The preview channel.
    pub preview: ChannelEntry,
}

/// One channel: where its documents live, and what they list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelEntry {
    /// The Build Tools manifest URL and the license URL.
    pub urls: channel::ChannelUrls,
    /// The parsed Build Tools manifest.
    pub manifest: BuildToolsManifest,
}

impl Catalog {
    /// The entry for a channel.
    pub fn entry(&self, channel: Channel) -> &ChannelEntry {
        match channel {
            Channel::Release => &self.release,
            Channel::Preview => &self.preview,
        }
    }

    /// The entry for a channel, mutably.
    pub fn entry_mut(&mut self, channel: Channel) -> &mut ChannelEntry {
        match channel {
            Channel::Release => &mut self.release,
            Channel::Preview => &mut self.preview,
        }
    }
}

/// Fetches and parses both channels, writing the four documents into `temp` as upstream does.
pub fn download_manifests(
    fetcher: &dyn Fetcher,
    temp: &Path,
    emit: &mut dyn FnMut(Event),
) -> Result<Catalog> {
    emit(Event::Stage(Stage::DownloadingManifests));
    std::fs::create_dir_all(temp)
        .map_err(|error| Error::io(format!("cannot create {}", temp.display()), error))?;

    let mut catalog = Catalog::default();
    for channel in [Channel::Release, Channel::Preview] {
        let (manifest_file, buildtools_file) = file_names(channel);
        emit(Event::Log(format!(
            "Downloading {} channel manifest...",
            channel.name()
        )));
        let channel_text = fetch_text(fetcher, channel.channel_url())?;
        write(temp.join(manifest_file), &channel_text)?;

        emit(Event::Stage(Stage::ParsingManifests));
        let document = manifest::parse_json(&channel_text)?;
        let urls = channel::parse_channel(&document, channel)?;

        emit(Event::Log(format!(
            "Downloading {} Build Tools manifest...",
            channel.name()
        )));
        let buildtools_text = fetch_text(fetcher, &urls.manifest_url)?;
        write(temp.join(buildtools_file), &buildtools_text)?;
        let document = manifest::parse_json(&buildtools_text)?;
        let parsed = buildtools::parse_buildtools(&document)?;
        buildtools::require_versions(&parsed)?;

        let entry = catalog.entry_mut(channel);
        entry.urls = urls;
        entry.manifest = parsed;
    }
    Ok(catalog)
}

/// Reads the four documents a previous [`download_manifests`] left in `temp`.
pub fn parse_catalog(temp: &Path) -> Result<Catalog> {
    let mut catalog = Catalog::default();
    for channel in [Channel::Release, Channel::Preview] {
        let (manifest_file, buildtools_file) = file_names(channel);
        let channel_text = read_text(&temp.join(manifest_file))?;
        let document = manifest::parse_json(&channel_text)?;
        let urls = channel::parse_channel(&document, channel)?;

        let buildtools_text = read_text(&temp.join(buildtools_file))?;
        let document = manifest::parse_json(&buildtools_text)?;
        let parsed = buildtools::parse_buildtools(&document)?;
        buildtools::require_versions(&parsed)?;

        let entry = catalog.entry_mut(channel);
        entry.urls = urls;
        entry.manifest = parsed;
    }
    Ok(catalog)
}

/// Parses a catalog straight from document text, for tests and for callers that already hold bytes.
pub fn catalog_from_documents(
    release_channel: &str,
    release_buildtools: &str,
    preview_channel: &str,
    preview_buildtools: &str,
) -> Result<Catalog> {
    let mut catalog = Catalog::default();
    let pairs = [
        (Channel::Release, release_channel, release_buildtools),
        (Channel::Preview, preview_channel, preview_buildtools),
    ];
    for (channel, channel_text, buildtools_text) in pairs {
        let document = manifest::parse_json(channel_text)?;
        let urls = channel::parse_channel(&document, channel)?;
        let document = manifest::parse_json(buildtools_text)?;
        let parsed = buildtools::parse_buildtools(&document)?;
        buildtools::require_versions(&parsed)?;
        let entry = catalog.entry_mut(channel);
        entry.urls = urls;
        entry.manifest = parsed;
    }
    Ok(catalog)
}

/// The manifest file names of a channel.
fn file_names(channel: Channel) -> (&'static str, &'static str) {
    match channel {
        Channel::Release => (MANIFEST_RELEASE, BUILDTOOLS_RELEASE),
        Channel::Preview => (MANIFEST_PREVIEW, BUILDTOOLS_PREVIEW),
    }
}

/// Fetches a URL and decodes it as UTF-8, naming the URL when it is not text.
fn fetch_text(fetcher: &dyn Fetcher, url: &str) -> Result<String> {
    let bytes = fetcher.fetch(url)?;
    String::from_utf8(bytes)
        .map_err(|_| Error::Manifest(format!("{url}: the document is not UTF-8")))
}

/// Writes a document, naming the path on failure.
fn write(path: PathBuf, text: &str) -> Result<()> {
    std::fs::write(&path, text)
        .map_err(|error| Error::io(format!("cannot write {}", path.display()), error))
}

/// Reads a document, naming the path on failure.
fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .map_err(|error| Error::io(format!("cannot read {}", path.display()), error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::download::StaticFetcher;

    const FIXTURE_CHANNEL_RELEASE: &str = include_str!("../../tests/fixtures/channel.release.json");
    const FIXTURE_CHANNEL_PREVIEW: &str = include_str!("../../tests/fixtures/channel.preview.json");
    const FIXTURE_BUILDTOOLS_RELEASE: &str =
        include_str!("../../tests/fixtures/buildtools.release.json");
    const FIXTURE_BUILDTOOLS_PREVIEW: &str =
        include_str!("../../tests/fixtures/buildtools.preview.json");

    fn catalog() -> Catalog {
        catalog_from_documents(
            FIXTURE_CHANNEL_RELEASE,
            FIXTURE_BUILDTOOLS_RELEASE,
            FIXTURE_CHANNEL_PREVIEW,
            FIXTURE_BUILDTOOLS_PREVIEW,
        )
        .unwrap()
    }

    #[test]
    fn both_channels_are_parsed_independently() {
        let catalog = catalog();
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
        assert_eq!(
            catalog.release.urls.license_url,
            "https://go.microsoft.com/fwlink/?LinkId=2179911"
        );
        assert_eq!(
            catalog.preview.urls.license_url,
            "https://go.microsoft.com/fwlink/?LinkId=2163307"
        );
    }

    #[test]
    fn entry_lookup_follows_the_channel() {
        let catalog = catalog();
        assert_eq!(catalog.entry(Channel::Release), &catalog.release);
        assert_eq!(catalog.entry(Channel::Preview), &catalog.preview);
    }

    #[test]
    fn a_missing_packages_key_is_a_manifest_error() {
        let error = catalog_from_documents(
            FIXTURE_CHANNEL_RELEASE,
            r#"{"nope": []}"#,
            FIXTURE_CHANNEL_PREVIEW,
            FIXTURE_BUILDTOOLS_PREVIEW,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "packages not found");
    }

    #[test]
    fn malformed_json_is_a_manifest_error() {
        let error = catalog_from_documents(
            "{",
            FIXTURE_BUILDTOOLS_RELEASE,
            FIXTURE_CHANNEL_PREVIEW,
            FIXTURE_BUILDTOOLS_PREVIEW,
        )
        .unwrap_err();
        assert!(matches!(error, Error::Manifest(_)));
    }

    #[test]
    fn a_manifest_with_no_versions_is_rejected() {
        let error = catalog_from_documents(
            FIXTURE_CHANNEL_RELEASE,
            r#"{"packages": [{"id": "unrelated"}]}"#,
            FIXTURE_CHANNEL_PREVIEW,
            FIXTURE_BUILDTOOLS_PREVIEW,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "no MSVC versions found");
    }

    #[test]
    fn downloading_writes_the_four_upstream_file_names() {
        let temp = std::env::temp_dir().join(format!("ezbuildtools-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let fetcher = StaticFetcher::new()
            .with(Channel::Release.channel_url(), FIXTURE_CHANNEL_RELEASE)
            .with(Channel::Preview.channel_url(), FIXTURE_CHANNEL_PREVIEW)
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/da49c304df0f/VisualStudio.vsman",
                FIXTURE_BUILDTOOLS_RELEASE,
            )
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/87b3bd8d4e56/VisualStudioPreview.vsman",
                FIXTURE_BUILDTOOLS_PREVIEW,
            );

        let mut events = Vec::new();
        let downloaded =
            download_manifests(&fetcher, &temp, &mut |event| events.push(event)).unwrap();

        for name in [
            MANIFEST_RELEASE,
            MANIFEST_PREVIEW,
            BUILDTOOLS_RELEASE,
            BUILDTOOLS_PREVIEW,
        ] {
            assert!(temp.join(name).is_file(), "{name} was not written");
        }
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Stage(Stage::DownloadingManifests)))
        );
        assert!(
            downloaded
                .release
                .manifest
                .msvc_versions
                .contains(&"14.44.17.14".to_string())
        );

        // The same files parse back into the same catalog.
        let reparsed = parse_catalog(&temp).unwrap();
        assert_eq!(reparsed, downloaded);

        std::fs::remove_dir_all(&temp).unwrap();
    }

    #[test]
    fn a_failed_fetch_is_a_network_error() {
        let temp =
            std::env::temp_dir().join(format!("ezbuildtools-test-fail-{}", std::process::id()));
        let error = download_manifests(&StaticFetcher::new(), &temp, &mut |_| {}).unwrap_err();
        assert!(matches!(error, Error::Network(_)));
        let _ = std::fs::remove_dir_all(&temp);
    }
}
