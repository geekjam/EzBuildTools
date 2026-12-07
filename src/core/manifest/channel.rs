//! The channel manifest: where the Build Tools manifest and the license page live.
//!
//! Reproduces upstream `parse_vsmanifest`. The document has a `channelItems` array; two entries
//! matter:
//!
//! * `Microsoft.VisualStudio.Manifests.VisualStudio` (release) or
//!   `Microsoft.VisualStudio.Manifests.VisualStudioPreview` (preview) — its first payload URL is the
//!   Build Tools manifest;
//! * `Microsoft.VisualStudio.Product.BuildTools` — its `localizedResources` carry the license URL, of
//!   which upstream takes the `en-us` entry.

use serde_json::Value;

use super::{array_field, missing, string_field};
use crate::error::Result;
use crate::options::Channel;

/// The two URLs the channel manifest points at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelUrls {
    /// The Build Tools manifest (`VisualStudio.vsman`).
    pub manifest_url: String,
    /// The license page shown to the user.
    pub license_url: String,
}

/// The manifest id that names the Build Tools manifest, per channel.
fn manifest_id(channel: Channel) -> &'static str {
    match channel {
        Channel::Release => "Microsoft.VisualStudio.Manifests.VisualStudio",
        Channel::Preview => "Microsoft.VisualStudio.Manifests.VisualStudioPreview",
    }
}

/// The product id whose localized resources carry the license.
const BUILDTOOLS_ID: &str = "Microsoft.VisualStudio.Product.BuildTools";

/// The language upstream picks for the license.
const LICENSE_LANGUAGE: &str = "en-us";

/// Extracts the manifest and license URLs from a channel manifest.
///
/// Unrelated `channelItems` entries are skipped, and the first entry that matches wins, exactly as
/// upstream's loop does.
pub fn parse_channel(document: &Value, channel: Channel) -> Result<ChannelUrls> {
    let items = array_field(document, "channelItems")?;
    let manifest_id = manifest_id(channel);
    let mut manifest_url = None;
    let mut license = None;

    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if manifest_url.is_none() && id == manifest_id {
            manifest_url = Some(first_payload_url(item)?);
        }
        if license.is_none() && id == BUILDTOOLS_ID {
            license = license_url(item, LICENSE_LANGUAGE);
        }
        if manifest_url.is_some() && license.is_some() {
            break;
        }
    }

    Ok(ChannelUrls {
        manifest_url: manifest_url.ok_or_else(|| missing(&format!("{manifest_id} payloads")))?,
        license_url: license.ok_or_else(|| missing("license url"))?,
    })
}

/// The `url` of the first payload of a channel item.
fn first_payload_url(item: &Value) -> Result<String> {
    let payloads = array_field(item, "payloads")?;
    let payload = payloads.first().ok_or_else(|| missing("payloads"))?;
    Ok(string_field(payload, "url")?.to_string())
}

/// The license URL of one language, if the Build Tools product offers it.
fn license_url(item: &Value, language: &str) -> Option<String> {
    let resources = item.get("localizedResources").and_then(Value::as_array)?;
    let resource = resources
        .iter()
        .find(|resource| resource.get("language").and_then(Value::as_str) == Some(language))?;
    resource
        .get("license")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Lists the languages the Build Tools license is offered in, in document order.
pub fn license_languages(document: &Value) -> Result<Vec<String>> {
    let items = array_field(document, "channelItems")?;
    for item in items {
        if item.get("id").and_then(Value::as_str) != Some(BUILDTOOLS_ID) {
            continue;
        }
        let resources = array_field(item, "localizedResources")?;
        return Ok(resources
            .iter()
            .filter_map(|resource| resource.get("language").and_then(Value::as_str))
            .map(str::to_string)
            .collect());
    }
    Err(missing("localizedResources"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::parse_json;
    use crate::error::Error;

    const RELEASE: &str = include_str!("../../../tests/fixtures/channel.release.json");
    const PREVIEW: &str = include_str!("../../../tests/fixtures/channel.preview.json");

    #[test]
    fn release_manifest_and_license_urls_are_extracted() {
        let document = parse_json(RELEASE).unwrap();
        let urls = parse_channel(&document, Channel::Release).unwrap();
        assert!(urls.manifest_url.ends_with("VisualStudio.vsman"));
        assert_eq!(
            urls.license_url,
            "https://go.microsoft.com/fwlink/?LinkId=2179911"
        );
    }

    #[test]
    fn preview_channel_reads_the_preview_manifest_id() {
        let document = parse_json(PREVIEW).unwrap();
        let urls = parse_channel(&document, Channel::Preview).unwrap();
        assert!(urls.manifest_url.ends_with("VisualStudioPreview.vsman"));
        assert_eq!(
            urls.license_url,
            "https://go.microsoft.com/fwlink/?LinkId=2163307"
        );
    }

    #[test]
    fn the_wrong_channel_finds_no_manifest() {
        let document = parse_json(PREVIEW).unwrap();
        let error = parse_channel(&document, Channel::Release).unwrap_err();
        assert!(matches!(error, Error::Manifest(_)));
    }

    #[test]
    fn missing_items_are_manifest_errors() {
        let document = parse_json(r#"{"channelItems": []}"#).unwrap();
        let error = parse_channel(&document, Channel::Release).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Microsoft.VisualStudio.Manifests.VisualStudio payloads not found"
        );
    }

    #[test]
    fn license_languages_are_listed_in_document_order() {
        let document = parse_json(RELEASE).unwrap();
        let languages = license_languages(&document).unwrap();
        assert_eq!(languages, vec!["en-us", "zh-cn"]);
    }
}
