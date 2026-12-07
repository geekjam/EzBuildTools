//! The manifests Microsoft publishes, parsed into the types the installer needs.
//!
//! Two documents matter, and upstream `pbt.c` reads them in two passes:
//!
//! * the **channel manifest** (`https://aka.ms/vs/17/{release,pre}/channel`) names the URL of the
//!   Build Tools manifest and the license page;
//! * the **Build Tools manifest** (`VisualStudio.vsman`) lists every package with its payloads.
//!
//! Both are large JSON documents with no useful schema, so the parsers walk `serde_json::Value`
//! directly, keyed by the same strings upstream searches for. Keys never have a guaranteed order and
//! unknown items must be skipped, which is why this is a walk and not a `derive(Deserialize)`.

pub mod buildtools;
pub mod channel;
pub mod payload;

use serde_json::Value;

pub use buildtools::{BuildToolsManifest, Package};
pub use channel::ChannelUrls;
pub use payload::Payload;

use crate::error::{Error, Result};

/// A manifest that could not be read as the shape Microsoft publishes.
pub(crate) fn missing(key: &str) -> Error {
    Error::Manifest(format!("{key} not found"))
}

/// Reads a JSON document, mapping a syntax error onto [`Error::Manifest`].
pub fn parse_json(text: &str) -> Result<Value> {
    serde_json::from_str(text)
        .map_err(|error| Error::Manifest(format!("manifest is not valid JSON: {error}")))
}

/// The string at `key`, or [`Error::Manifest`] naming the key.
pub(crate) fn string_field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| missing(key))
}

/// The array at `key`, or [`Error::Manifest`] naming the key.
pub(crate) fn array_field<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| missing(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_json_reports_syntax_errors_as_manifest_errors() {
        let error = parse_json("{ not json").unwrap_err();
        assert!(matches!(error, Error::Manifest(_)));
        assert!(error.to_string().contains("not valid JSON"));
    }

    #[test]
    fn missing_keys_name_themselves() {
        let value = parse_json(r#"{"a": 1}"#).unwrap();
        assert_eq!(
            string_field(&value, "b").unwrap_err().to_string(),
            "b not found"
        );
        assert_eq!(
            array_field(&value, "c").unwrap_err().to_string(),
            "c not found"
        );
    }
}
