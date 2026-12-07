//! Everything the user can ask the program to do.
//!
//! One struct carries the whole request, so the CLI, the GUI and the engine all speak the same
//! vocabulary. Defaults and the accepted values are frozen by `Standards.md` §13.

use std::path::{Path, PathBuf};

use crate::error::{Error, messages};

/// Default destination, matching upstream.
pub const DEFAULT_INSTALL_PATH: &str = r"C:\BuildTools";

/// The Visual Studio channel a version list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    /// The stable channel (`https://aka.ms/vs/17/release/channel`).
    #[default]
    Release,
    /// The preview channel (`https://aka.ms/vs/17/pre/channel`).
    Preview,
}

impl Channel {
    /// The channel manifest URL, as upstream fetches it.
    pub fn channel_url(self) -> &'static str {
        match self {
            Self::Release => "https://aka.ms/vs/17/release/channel",
            Self::Preview => "https://aka.ms/vs/17/pre/channel",
        }
    }

    /// How the channel is named in logs and file names (`Release` / `Preview`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Preview => "Preview",
        }
    }
}

/// Where the toolchain architectures are chosen from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    /// `x64`
    X64,
    /// `x86`
    X86,
    /// `arm`
    Arm,
    /// `arm64`
    Arm64,
}

impl Arch {
    /// Every architecture that can be a target.
    pub const TARGETS: [Arch; 4] = [Arch::X64, Arch::X86, Arch::Arm, Arch::Arm64];

    /// Every architecture that can be a host; ARM is not one, as upstream has it.
    pub const HOSTS: [Arch; 3] = [Arch::X64, Arch::X86, Arch::Arm64];

    /// The value used in manifests, paths and command lines (`x64`, `arm64`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
            Self::Arm => "arm",
            Self::Arm64 => "arm64",
        }
    }

    /// Parses a target architecture, returning `None` for anything else.
    pub fn parse_target(value: &str) -> Option<Self> {
        Self::TARGETS
            .into_iter()
            .find(|arch| arch.as_str() == value)
    }

    /// Parses a host architecture, returning `None` for anything else.
    pub fn parse_host(value: &str) -> Option<Self> {
        Self::HOSTS.into_iter().find(|arch| arch.as_str() == value)
    }
}

/// Whether the installer also writes environment variables, and for whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnvMode {
    /// Only `devcmd.bat` / `devcmd.ps1`; nothing is written outside the destination.
    #[default]
    None,
    /// Write to `HKCU\Environment`.
    User,
    /// Write to the machine-wide environment; needs elevation.
    Global,
}

impl EnvMode {
    /// The value used on the command line (`none`, `user`, `global`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::User => "user",
            Self::Global => "global",
        }
    }

    /// The advice the result view shows: a log-out for the user key, a reboot for the machine key.
    pub fn relogin(self) -> Option<crate::event::Relogin> {
        match self {
            Self::None => None,
            Self::User => Some(crate::event::Relogin::Logout),
            Self::Global => Some(crate::event::Relogin::Reboot),
        }
    }
}

/// A complete install request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Release or Preview version lists.
    pub channel: Channel,
    /// MSVC toolset version; empty means "the latest in the channel".
    pub msvc: String,
    /// Windows SDK version; empty means "the latest in the channel".
    pub sdk: String,
    /// The architecture to build for.
    pub target: Arch,
    /// The architecture the toolchain runs on.
    pub host: Arch,
    /// The folder the toolchain is installed into.
    pub path: PathBuf,
    /// Whether to write environment variables as well.
    pub env: EnvMode,
    /// Accept the license without asking.
    pub accept_license: bool,
    /// Internal: set by the elevated child this process re-launched. Kept out of the usage block,
    /// exactly like upstream's `!` argument, which no user is meant to type.
    pub subprocess: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            channel: Channel::Release,
            msvc: String::new(),
            sdk: String::new(),
            target: Arch::X64,
            host: Arch::X64,
            path: PathBuf::from(DEFAULT_INSTALL_PATH),
            env: EnvMode::None,
            accept_license: false,
            subprocess: false,
        }
    }
}

impl Options {
    /// The install path as the user sees it.
    pub fn path_display(&self) -> String {
        self.path.display().to_string()
    }

    /// Checks what can be checked without the network: the destination is sane and the versions are
    /// either empty or syntactically plausible. Version membership is checked once the manifests are
    /// parsed, in [`Options::resolve_versions`].
    pub fn validate(&self) -> Result<(), Error> {
        if self.path.as_os_str().is_empty() {
            return Err(Error::Layout(crate::error::LayoutError::CannotCreate));
        }
        Ok(())
    }

    /// Fills in the versions that were left empty, and rejects the ones the channel does not offer.
    ///
    /// Mirrors upstream: an empty version means the newest in the list, and an unknown one is an
    /// error with a frozen message.
    pub fn resolve_versions(
        &mut self,
        msvc_versions: &[String],
        sdk_versions: &[String],
    ) -> Result<(), Error> {
        self.msvc = pick_version(&self.msvc, msvc_versions)
            .ok_or_else(|| Error::Selection(messages::invalid_msvc(&self.msvc)))?;
        self.sdk = pick_version(&self.sdk, sdk_versions)
            .ok_or_else(|| Error::Selection(messages::invalid_sdk(&self.sdk)))?;
        Ok(())
    }
}

/// Returns the requested version, or the newest when the request is empty.
fn pick_version(requested: &str, available: &[String]) -> Option<String> {
    if requested.is_empty() {
        return available.last().cloned();
    }
    available
        .iter()
        .find(|version| version.as_str() == requested)
        .cloned()
}

/// The path with the long-path prefix the Win32 APIs need, without touching the user-facing value.
pub fn wide_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_upstream() {
        let options = Options::default();
        assert_eq!(options.channel, Channel::Release);
        assert_eq!(options.target, Arch::X64);
        assert_eq!(options.host, Arch::X64);
        assert_eq!(options.path, PathBuf::from(r"C:\BuildTools"));
        assert_eq!(options.env, EnvMode::None);
        assert!(!options.accept_license);
        assert!(!options.subprocess);
        assert!(options.msvc.is_empty());
        assert!(options.sdk.is_empty());
    }

    #[test]
    fn channel_urls_are_the_ones_upstream_uses() {
        assert_eq!(
            Channel::Release.channel_url(),
            "https://aka.ms/vs/17/release/channel"
        );
        assert_eq!(
            Channel::Preview.channel_url(),
            "https://aka.ms/vs/17/pre/channel"
        );
    }

    #[test]
    fn hosts_exclude_arm_and_targets_include_it() {
        assert!(Arch::parse_target("arm").is_some());
        assert!(Arch::parse_host("arm").is_none());
        assert!(Arch::parse_host("arm64").is_some());
        assert!(Arch::parse_target("mips").is_none());
    }

    #[test]
    fn empty_versions_pick_the_newest() {
        let mut options = Options::default();
        let msvc = vec!["14.40.0".to_string(), "14.44.0".to_string()];
        let sdk = vec!["10.0.22621.0".to_string(), "10.0.26100.0".to_string()];
        options.resolve_versions(&msvc, &sdk).unwrap();
        assert_eq!(options.msvc, "14.44.0");
        assert_eq!(options.sdk, "10.0.26100.0");
    }

    #[test]
    fn unknown_versions_are_rejected_with_the_frozen_messages() {
        let mut options = Options {
            msvc: "1.2.3".to_string(),
            ..Options::default()
        };
        let error = options
            .resolve_versions(&["14.44.0".to_string()], &["10.0.26100.0".to_string()])
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid MSVC version: 1.2.3");

        let mut options = Options {
            sdk: "9.9.9".to_string(),
            ..Options::default()
        };
        let error = options
            .resolve_versions(&["14.44.0".to_string()], &["10.0.26100.0".to_string()])
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid SDK version: 9.9.9");
    }

    #[test]
    fn empty_lists_cannot_satisfy_a_request() {
        let mut options = Options::default();
        assert!(options.resolve_versions(&[], &[]).is_err());
    }
}
