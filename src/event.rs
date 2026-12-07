//! Progress reporting between the installer engine and its front ends.
//!
//! The engine in [`crate::core`] is UI-agnostic: it never knows whether a console or a CPUI window is
//! watching. It emits [`Event`]s, and each front end renders them its own way (`Standards.md` §3).

use std::path::PathBuf;

use crate::error::ErrorReport;
use crate::options::Arch;

/// The stages of an install run, in upstream order and with upstream wording (`Standards.md` §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Fetching the channel and Build Tools manifests.
    DownloadingManifests,
    /// Parsing the manifests and listing versions.
    ParsingManifests,
    /// Downloading the selected MSVC and SDK payloads.
    DownloadingPackages,
    /// Extracting the MSVC archives.
    InstallingMsvc,
    /// Running the SDK installers.
    InstallingSdk,
    /// Copying the debug non-redist binaries.
    InstallingDebugInfo,
    /// Copying `msdia140.dll`.
    InstallingDia,
    /// Writing `devcmd.bat` and `devcmd.ps1`.
    WritingScripts,
    /// Removing the components this tool does not need.
    Cleanup,
    /// Writing environment variables, when asked to.
    SettingEnvironment,
    /// The run finished successfully.
    Done,
}

impl Stage {
    /// The text shown for this stage, matching the upstream console output.
    pub fn label(self) -> &'static str {
        match self {
            Self::DownloadingManifests => "Downloading manifest files...",
            Self::ParsingManifests => "Parsing manifest files...",
            Self::DownloadingPackages => "Downloading the packages...",
            Self::InstallingMsvc => "Installing MSVC...",
            Self::InstallingSdk => "Installing SDK...",
            Self::InstallingDebugInfo => "Installing debug info...",
            Self::InstallingDia => "Installing DIA...",
            Self::WritingScripts => "Creating the setup scripts...",
            Self::Cleanup => "Cleanup...",
            Self::SettingEnvironment => "Setting up the environment...",
            Self::Done => "Done!",
        }
    }
}

/// One progress report from the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A new stage began.
    Stage(Stage),
    /// A file is being worked on; `index` is 1-based and `total` is 0 when the batch size is not
    /// known yet (the extraction and installer stages know it only as they go).
    File {
        /// The file name shown to the user.
        name: String,
        /// 1-based position in the current batch.
        index: usize,
        /// How many files the batch contains, or 0 when unknown.
        total: usize,
    },
    /// Bytes transferred for the current file.
    Bytes {
        /// Bytes transferred so far.
        done: u64,
        /// Total size, when the server reported one.
        total: Option<u64>,
    },
    /// A line of log output.
    Log(String),
    /// The run finished successfully.
    Finished(Outcome),
    /// The run failed.
    Failed(ErrorReport),
}

/// What a successful run produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// The folder the toolchain was installed into.
    pub install_path: PathBuf,
    /// The MSVC toolset version that was installed.
    pub msvc_version: String,
    /// The Windows SDK version that was installed.
    pub sdk_version: String,
    /// The target architectures the install serves, in request order; the first is the primary one.
    pub targets: Vec<Arch>,
    /// Whether the user has to log out (or reboot) before the environment is visible.
    pub relogin_required: Option<Relogin>,
}

/// How the user has to pick up the new environment variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relogin {
    /// `env=user`: a new logon session is enough.
    Logout,
    /// `env=global`: the machine has to be restarted.
    Reboot,
}

impl Relogin {
    /// The advice shown after a successful run, matching the upstream message box.
    pub fn advice(self) -> &'static str {
        match self {
            Self::Logout => "Please log out and back in to finish installation.",
            Self::Reboot => "Please reboot the machine to finish installation.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_labels_follow_the_upstream_console_output() {
        assert_eq!(
            Stage::DownloadingManifests.label(),
            "Downloading manifest files..."
        );
        assert_eq!(Stage::InstallingDia.label(), "Installing DIA...");
        assert_eq!(Stage::Cleanup.label(), "Cleanup...");
        assert_eq!(Stage::Done.label(), "Done!");
    }

    #[test]
    fn stages_are_ordered_like_the_pipeline() {
        assert!(Stage::DownloadingManifests < Stage::DownloadingPackages);
        assert!(Stage::InstallingSdk < Stage::WritingScripts);
        assert!(Stage::Cleanup < Stage::Done);
    }

    #[test]
    fn relogin_advice_matches_upstream() {
        assert_eq!(
            Relogin::Logout.advice(),
            "Please log out and back in to finish installation."
        );
        assert_eq!(
            Relogin::Reboot.advice(),
            "Please reboot the machine to finish installation."
        );
    }
}
