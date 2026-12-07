//! One file listed by the Build Tools manifest.
//!
//! Upstream `extract_payload_info` reads `fileName` and `url` and ignores everything else. The
//! `sha256` field is deliberately **not** enforced: upstream carries a `TODO` noting that the hashes
//! in the Microsoft manifests do not match the delivered files, so verifying them would reject
//! legitimate downloads.

use serde_json::Value;

use crate::core::manifest::{missing, string_field};
use crate::error::Result;

/// A downloadable file: what it is called and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    /// The file name, including any `Installers\` prefix the manifest uses.
    pub file_name: String,
    /// The URL to download it from.
    pub url: String,
}

impl Payload {
    /// Reads a payload object, naming the missing key when one is absent.
    pub fn parse(value: &Value) -> Result<Self> {
        Ok(Self {
            file_name: string_field(value, "fileName")?.to_string(),
            url: string_field(value, "url")?.to_string(),
        })
    }

    /// The payloads of a package, in document order.
    pub fn list(package: &Value) -> Result<Vec<Self>> {
        let payloads = package
            .get("payloads")
            .and_then(Value::as_array)
            .ok_or_else(|| missing("payloads"))?;
        payloads.iter().map(Self::parse).collect()
    }

    /// The file name with any `Installers\` prefix removed, as upstream's `string_trim_left` does.
    pub fn stripped_name(&self) -> &str {
        self.file_name
            .strip_prefix("Installers\\")
            .or_else(|| self.file_name.strip_prefix("Installers/"))
            .unwrap_or(&self.file_name)
    }

    /// Whether the manifest places this file under `Installers\`.
    pub fn is_installer(&self) -> bool {
        self.stripped_name().len() != self.file_name.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::parse_json;

    #[test]
    fn a_payload_keeps_the_file_name_verbatim() {
        let value = parse_json(
            r#"{"fileName": "Installers\\Windows SDK Desktop Libs x64-x86_en-us.msi", "url": "https://example/a.msi"}"#,
        )
        .unwrap();
        let payload = Payload::parse(&value).unwrap();
        assert!(payload.is_installer());
        assert_eq!(
            payload.stripped_name(),
            "Windows SDK Desktop Libs x64-x86_en-us.msi"
        );
        assert_eq!(payload.url, "https://example/a.msi");
    }

    #[test]
    fn forward_slashes_are_also_accepted_as_a_prefix() {
        let payload = Payload {
            file_name: "Installers/foo.cab".to_string(),
            url: String::new(),
        };
        assert_eq!(payload.stripped_name(), "foo.cab");
        assert!(payload.is_installer());
    }

    #[test]
    fn names_without_the_prefix_are_left_alone() {
        let payload = Payload {
            file_name: "Microsoft.VC.14.44.Tools.HostX64.TargetX64.base.vsix".to_string(),
            url: String::new(),
        };
        assert_eq!(
            payload.stripped_name(),
            "Microsoft.VC.14.44.Tools.HostX64.TargetX64.base.vsix"
        );
        assert!(!payload.is_installer());
    }

    #[test]
    fn missing_fields_name_themselves() {
        let value = parse_json(r#"{"url": "https://example/a"}"#).unwrap();
        assert_eq!(
            Payload::parse(&value).unwrap_err().to_string(),
            "fileName not found"
        );
    }
}
