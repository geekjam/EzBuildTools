//! Error types for the whole program.
//!
//! Mirrors `Standards.md` §5: one variant family per failure kind, and the user-facing strings that
//! upstream `pbt.c` prints are frozen. [`Error::report`] turns any error into the [`ErrorReport`]
//! the GUI shows and the worker thread sends over the event channel.

use crate::event::Stage;

/// Result alias used across the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Every failure the program can report.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The arguments could not be understood; the payload is the usage block.
    #[error("{0}")]
    Usage(&'static str),

    /// A download failed after its retries.
    #[error("{0}")]
    Network(String),

    /// A manifest could not be downloaded, parsed, or did not contain a required key.
    #[error("{0}")]
    Manifest(String),

    /// The requested channel, version or architecture is not offered by the manifests.
    #[error("{0}")]
    Selection(String),

    /// The destination folder is unusable.
    #[error("{0}")]
    Layout(#[from] LayoutError),

    /// A payload archive could not be extracted.
    #[error("{0}")]
    Extract(String),

    /// `msiexec` failed or is unavailable.
    #[error("{0}")]
    Msi(String),

    /// Reading or writing environment variables failed.
    #[error("{0}")]
    Environment(String),

    /// The installed tree is missing something the later stages need; the message names it.
    #[error("{0}")]
    Install(String),

    /// The shell could not open a URL or a folder.
    #[error("{0}")]
    Shell(String),

    /// The window or the event loop could not be created.
    #[error("{0}")]
    Gui(String),

    /// The license was declined, on the console or in the dialog.
    #[error("{}", messages::LICENSE_NOT_ACCEPTED)]
    LicenseNotAccepted,

    /// The user cancelled the run.
    #[error("cancelled")]
    Cancelled,

    /// A filesystem operation failed; `context` says what was being attempted.
    #[error("{context}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
}

impl Error {
    /// Builds an [`Error::Io`] with a human-readable context.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// Whether the failure is a cancellation rather than a defect.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    /// Reduces the error to what a UI shows: a headline, optional technical detail, optional advice.
    pub fn report(&self, stage: Option<Stage>) -> ErrorReport {
        let (detail, hint) = match self {
            Self::Io { source, .. } => (Some(source.to_string()), None),
            Self::Network(_) => (None, Some("Check the network connection and try again.")),
            Self::Selection(_) => (
                None,
                Some("Run `ezbuildtools list` to see the available versions."),
            ),
            Self::Layout(LayoutError::NeedsAdmin) => {
                (None, Some("Restart the installer as administrator."))
            }
            _ => (None, None),
        };
        ErrorReport {
            stage,
            message: self.to_string(),
            detail,
            hint: hint.map(str::to_string),
        }
    }
}

/// The three ways a destination folder can be unusable, with the frozen upstream wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// The folder exists and contains something.
    #[error("{}", messages::DESTINATION_NOT_EMPTY)]
    NotEmpty,
    /// The folder exists but needs elevation to write into.
    #[error("{}", messages::DESTINATION_NEEDS_ADMIN)]
    NeedsAdmin,
    /// The folder is missing and cannot be created.
    #[error("{}", messages::DESTINATION_CANNOT_BE_MADE)]
    CannotCreate,
}

/// The report sent to the front ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorReport {
    /// The pipeline stage that failed, when known.
    pub stage: Option<Stage>,
    /// The primary line, keeping the upstream wording where one exists.
    pub message: String,
    /// Technical detail, shown on a second selectable line.
    pub detail: Option<String>,
    /// A short suggestion for what to do next.
    pub hint: Option<String>,
}

impl ErrorReport {
    /// Builds a report with a stage and a message only.
    pub fn new(stage: Option<Stage>, message: impl Into<String>) -> Self {
        Self {
            stage,
            message: message.into(),
            detail: None,
            hint: None,
        }
    }
}

/// Frozen user-facing messages, kept verbatim from upstream `pbt.c` (`Standards.md` §5).
pub mod messages {
    /// The destination exists and contains anything at all.
    pub const DESTINATION_NOT_EMPTY: &str = "Destination folder is not empty.";
    /// The destination exists but cannot be written to without elevation.
    pub const DESTINATION_NEEDS_ADMIN: &str =
        "No access to the destination folder, try running this program as administrator.";
    /// The destination is missing and cannot be created.
    pub const DESTINATION_CANNOT_BE_MADE: &str = "Destination folder cannot be made.";
    /// The license was declined on the console.
    pub const LICENSE_NOT_ACCEPTED: &str = "License was not accepted, cannot proceed further.";

    /// The requested target architecture is not one of x64/x86/arm/arm64.
    pub fn invalid_target(value: &str) -> String {
        format!("Invalid target architecture: {value}")
    }
    /// The requested host architecture is not one of x64/x86/arm64.
    pub fn invalid_host(value: &str) -> String {
        format!("Invalid host architecture: {value}")
    }
    /// The requested MSVC version is not in the selected channel.
    pub fn invalid_msvc(value: &str) -> String {
        format!("Invalid MSVC version: {value}")
    }
    /// The requested SDK version is not in the selected channel.
    pub fn invalid_sdk(value: &str) -> String {
        format!("Invalid SDK version: {value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_messages_are_the_frozen_upstream_text() {
        assert_eq!(
            LayoutError::NotEmpty.to_string(),
            "Destination folder is not empty."
        );
        assert_eq!(
            LayoutError::NeedsAdmin.to_string(),
            "No access to the destination folder, try running this program as administrator."
        );
        assert_eq!(
            LayoutError::CannotCreate.to_string(),
            "Destination folder cannot be made."
        );
    }

    #[test]
    fn selection_messages_match_upstream() {
        assert_eq!(
            messages::invalid_target("mips"),
            "Invalid target architecture: mips"
        );
        assert_eq!(
            messages::invalid_host("arm"),
            "Invalid host architecture: arm"
        );
        assert_eq!(messages::invalid_msvc("1.0"), "Invalid MSVC version: 1.0");
        assert_eq!(messages::invalid_sdk("9.9"), "Invalid SDK version: 9.9");
    }

    #[test]
    fn report_keeps_the_headline_and_adds_advice() {
        let report = Error::Layout(LayoutError::NeedsAdmin).report(None);
        assert_eq!(report.message, messages::DESTINATION_NEEDS_ADMIN);
        assert!(report.hint.is_some());
        assert!(report.detail.is_none());
    }

    #[test]
    fn io_errors_keep_the_source_as_detail() {
        let error = Error::io("cannot read the manifest", std::io::Error::other("boom"));
        let report = error.report(Some(Stage::ParsingManifests));
        assert_eq!(report.message, "cannot read the manifest");
        assert_eq!(report.detail.as_deref(), Some("boom"));
        assert_eq!(report.stage, Some(Stage::ParsingManifests));
    }

    #[test]
    fn cancellation_is_not_a_defect() {
        assert!(Error::Cancelled.is_cancelled());
        assert!(!Error::Network("timeout".into()).is_cancelled());
    }

    #[test]
    fn a_declined_license_keeps_the_frozen_message() {
        assert_eq!(
            Error::LicenseNotAccepted.to_string(),
            "License was not accepted, cannot proceed further."
        );
    }

    #[test]
    fn an_install_shape_problem_names_what_is_missing() {
        let error = Error::Install("no MSVC toolset in the destination".to_string());
        assert_eq!(error.to_string(), "no MSVC toolset in the destination");
    }
}
