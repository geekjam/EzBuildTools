//! The installer engine, shared by the command-line and the graphical front ends.
//!
//! Nothing in here knows about CPUI or about the console: progress leaves through the [`Event`]
//! callback and cancellation arrives as an atomic flag (`Standards.md` §3, §7).
//!
//! The module tree is the one described in `FileTree.md`.

pub mod catalog;
pub mod download;
pub mod env;
pub mod install;
pub mod manifest;
pub mod package_set;
pub mod paths;
pub mod process;
pub mod temp;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::catalog::Catalog;
use crate::core::download::Fetcher;
use crate::core::install::installed::InstallMode;
use crate::error::{Error, LayoutError, Result};
use crate::event::{Event, Outcome};
use crate::options::{Channel, Options};

/// The single mutable context of an install run: the request, the workspace, the resolved catalog.
#[derive(Debug, Clone)]
pub struct Session {
    /// What the user asked for.
    pub options: Options,
    /// `%TEMP%\BuildTools`, where manifests and payloads are staged.
    pub temp: PathBuf,
    /// The manifests of both channels, once they have been read.
    pub catalog: Option<Catalog>,
}

impl Session {
    /// Builds a session with the upstream temp folder. Does not touch the filesystem yet.
    pub fn new(options: Options) -> Self {
        Self {
            options,
            temp: temp::default_workspace(),
            catalog: None,
        }
    }

    /// Builds a session that stages into `temp` instead of the system temp folder.
    pub fn with_workspace(options: Options, temp: PathBuf) -> Self {
        Self {
            options,
            temp,
            catalog: None,
        }
    }

    /// The catalog entry of the channel this run uses.
    pub fn channel_entry(&self) -> Result<&catalog::ChannelEntry> {
        self.catalog
            .as_ref()
            .map(|catalog| catalog.entry(self.options.channel))
            .ok_or_else(|| Error::Manifest("the manifests have not been read yet".to_string()))
    }
}

/// Asks the user to accept the license, given its URL; `false` means the run stops.
///
/// The engine never reads the console or draws a dialog itself: the CLI passes a closure that reads
/// stdin, the GUI passes one that answers from its checkbox (`Standards.md` §3).
pub type LicensePrompt<'a> = dyn FnMut(&str) -> Result<bool> + 'a;

/// Downloads both channels' manifests and keeps them in the session.
pub fn load_catalog(
    session: &mut Session,
    fetcher: &dyn Fetcher,
    emit: &mut dyn FnMut(Event),
) -> Result<()> {
    let catalog = catalog::download_manifests(fetcher, &session.temp, emit)?;
    session.catalog = Some(catalog);
    Ok(())
}

/// Prints the version lists of both channels, as `list` does.
pub fn list_versions(
    session: &mut Session,
    fetcher: &dyn Fetcher,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<()> {
    load_catalog(session, fetcher, emit)?;
    let catalog = session
        .catalog
        .as_ref()
        .ok_or_else(|| Error::Manifest("the manifests have not been read yet".to_string()))?;

    for channel in [Channel::Release, Channel::Preview] {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let entry = catalog.entry(channel);
        emit(Event::Log(format!("MSVC Versions ({}): ", channel.name())));
        for version in entry.manifest.msvc_versions.iter().rev() {
            emit(Event::Log(version.clone()));
        }
        emit(Event::Log(format!("SDK Versions ({}): ", channel.name())));
        for version in entry.manifest.sdk_versions.iter().rev() {
            emit(Event::Log(version.clone()));
        }
    }
    Ok(())
}

/// Everything that happens before the destination is touched and before any payload is downloaded.
///
/// Reads the manifests and resolves the versions the user left empty. The caller echoes the resolved
/// request, validates the destination with [`check_destination`] and then either asks for the license
/// itself (the GUI checkbox) or calls [`install`] — the upstream console order.
pub fn prepare(
    session: &mut Session,
    fetcher: &dyn Fetcher,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    load_catalog(session, fetcher, emit)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }

    let entry = session.channel_entry()?.clone();
    session
        .options
        .resolve_versions(&entry.manifest.msvc_versions, &entry.manifest.sdk_versions)?;
    Ok(())
}

/// Validates the destination and reports how the install has to proceed.
///
/// The upstream rules are kept for everything that is not one of our own installs: a missing folder
/// is created, an empty one is accepted, and anything else is [`LayoutError::NotEmpty`]. The one
/// relaxation (scheme C, `Standards.md` §13) is an existing install of the same toolset release and
/// host, which is extended instead of refused.
pub fn check_destination(path: &std::path::Path, options: &Options) -> Result<InstallMode> {
    match install::installed::mode(path, options) {
        InstallMode::Conflict(_) => Err(Error::Layout(LayoutError::NotEmpty)),
        mode @ InstallMode::Add { .. } => Ok(mode),
        InstallMode::Fresh => {
            paths::ensure_destination(path)?;
            Ok(InstallMode::Fresh)
        }
    }
}

/// Downloads the payloads, installs the toolchain and writes the scripts.
///
/// [`prepare`] must have run first; the session supplies the parsed catalog and the resolved
/// versions.
pub fn install(
    session: &Session,
    fetcher: &dyn Fetcher,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<Outcome> {
    install::run(session, fetcher, emit, cancel)
}

/// The whole run, including the license question.
///
/// The license is only asked when `accept_license` is not set, and only after the destination has
/// been validated, which is the order upstream uses.
pub fn run_pipeline(
    session: &mut Session,
    fetcher: &dyn Fetcher,
    license: &mut LicensePrompt<'_>,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<Outcome> {
    prepare(session, fetcher, emit, cancel)?;
    let mode = check_destination(&session.options.path, &session.options)?;
    if mode.needs_work() && !session.options.accept_license {
        let url = session.channel_entry()?.urls.license_url.clone();
        if !license(&url)? {
            return Err(Error::LicenseNotAccepted);
        }
    }
    install(session, fetcher, emit, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::download::StaticFetcher;
    use crate::options::Arch;

    const CHANNEL_RELEASE: &str = include_str!("../../tests/fixtures/channel.release.json");
    const CHANNEL_PREVIEW: &str = include_str!("../../tests/fixtures/channel.preview.json");
    const BUILDTOOLS_RELEASE: &str = include_str!("../../tests/fixtures/buildtools.release.json");
    const BUILDTOOLS_PREVIEW: &str = include_str!("../../tests/fixtures/buildtools.preview.json");

    fn fetcher() -> StaticFetcher {
        StaticFetcher::new()
            .with(Channel::Release.channel_url(), CHANNEL_RELEASE)
            .with(Channel::Preview.channel_url(), CHANNEL_PREVIEW)
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/da49c304df0f/VisualStudio.vsman",
                BUILDTOOLS_RELEASE,
            )
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/87b3bd8d4e56/VisualStudioPreview.vsman",
                BUILDTOOLS_PREVIEW,
            )
    }

    fn session(name: &str) -> Session {
        let root = std::env::temp_dir().join(format!(
            "ezbuildtools-session-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        // The destination lives inside the scratch folder: a test must never touch `C:\BuildTools`.
        let options = Options {
            path: root.join("destination"),
            ..Options::default()
        };
        Session::with_workspace(options, root.join("workspace"))
    }

    #[test]
    fn listing_prints_both_channels_newest_first() {
        let mut session = session("list");
        let mut lines = Vec::new();
        load_catalog(&mut session, &fetcher(), &mut |_| {}).unwrap();
        let catalog = session.catalog.clone().unwrap();

        for channel in [Channel::Release, Channel::Preview] {
            let entry = catalog.entry(channel);
            lines.push(format!("MSVC Versions ({}): ", channel.name()));
            lines.extend(entry.manifest.msvc_versions.iter().rev().cloned());
        }

        assert_eq!(lines[0], "MSVC Versions (Release): ");
        assert_eq!(lines[1], "14.44.17.14");
        assert_eq!(lines[5], "MSVC Versions (Preview): ");
        assert_eq!(lines[6], "14.50.0.0");
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn an_empty_version_request_is_resolved_from_the_channel() {
        let mut session = session("resolve");
        load_catalog(&mut session, &fetcher(), &mut |_| {}).unwrap();
        let entry = session.channel_entry().unwrap().clone();
        session
            .options
            .resolve_versions(&entry.manifest.msvc_versions, &entry.manifest.sdk_versions)
            .unwrap();
        assert_eq!(session.options.msvc, "14.44.17.14");
        assert_eq!(session.options.sdk, "26100");
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn preview_channel_selects_preview_versions() {
        let mut session = session("preview");
        session.options.channel = Channel::Preview;
        load_catalog(&mut session, &fetcher(), &mut |_| {}).unwrap();
        let entry = session.channel_entry().unwrap().clone();
        session
            .options
            .resolve_versions(&entry.manifest.msvc_versions, &entry.manifest.sdk_versions)
            .unwrap();
        assert_eq!(session.options.msvc, "14.50.0.0");
        assert_eq!(session.options.sdk, "27000");
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn a_cancelled_run_stops_before_the_network() {
        let mut session = session("cancel");
        let cancel = AtomicBool::new(true);
        let error = run_pipeline(
            &mut session,
            &fetcher(),
            &mut |_| Ok(true),
            &mut |_| {},
            &cancel,
        )
        .unwrap_err();
        assert!(error.is_cancelled());
    }

    #[test]
    fn prepare_resolves_the_versions_without_touching_the_destination() {
        let mut session = session("prepared");
        let cancel = AtomicBool::new(false);
        prepare(&mut session, &fetcher(), &mut |_| {}, &cancel).unwrap();
        assert_eq!(session.options.msvc, "14.44.17.14");
        assert_eq!(session.options.sdk, "26100");
        assert!(
            !session.options.path.exists(),
            "the destination is only created by `check_destination`"
        );
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn the_destination_check_creates_an_empty_folder_and_refuses_a_used_one() {
        let session = session("destination");
        // Upstream's `CreateDirectory` makes one level, so the parent has to exist already.
        std::fs::create_dir_all(session.temp.parent().unwrap()).unwrap();
        let mode = check_destination(&session.options.path, &session.options).unwrap();
        assert_eq!(mode, InstallMode::Fresh);
        assert!(session.options.path.is_dir());
        std::fs::write(session.options.path.join("stale.txt"), "x").unwrap();
        let error = check_destination(&session.options.path, &session.options).unwrap_err();
        assert_eq!(error.to_string(), "Destination folder is not empty.");
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn a_matching_install_is_extended_instead_of_refused() {
        let mut session = session("extend");
        std::fs::create_dir_all(session.temp.parent().unwrap()).unwrap();
        let root = &session.options.path;
        std::fs::create_dir_all(root.join(r"VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64")).unwrap();
        std::fs::create_dir_all(root.join(r"Windows Kits\10\bin\10.0.26100.0")).unwrap();
        for family in ["ucrt", "um"] {
            std::fs::create_dir_all(
                root.join(r"Windows Kits\10\Lib\10.0.26100.0")
                    .join(family)
                    .join("x64"),
            )
            .unwrap();
        }
        session.options.targets = vec![Arch::X64, Arch::X86];
        session.options.msvc = "14.44.17.14".to_string();
        session.options.sdk = "26100".to_string();
        let mode = check_destination(&session.options.path, &session.options).unwrap();
        assert_eq!(
            mode,
            InstallMode::Add {
                complete: vec![Arch::X64],
                missing: vec![Arch::X86],
            }
        );
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn a_declined_license_stops_the_run_before_downloading() {
        let mut session = session("license");
        let cancel = AtomicBool::new(false);
        let mut asked = String::new();
        let error = run_pipeline(
            &mut session,
            &fetcher(),
            &mut |url| {
                asked = url.to_string();
                Ok(false)
            },
            &mut |_| {},
            &cancel,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "License was not accepted, cannot proceed further."
        );
        assert_eq!(asked, "https://go.microsoft.com/fwlink/?LinkId=2179911");
        // Nothing was downloaded: the package payloads are absent from the workspace.
        assert!(!session.temp.join("msvc").exists());
        let _ = std::fs::remove_dir_all(&session.options.path);
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn the_license_is_not_asked_when_it_is_accepted() {
        let mut session = session("accepted");
        session.options.accept_license = true;
        // An empty destination, so the run gets past the validation and reaches the install stage.
        std::fs::create_dir_all(&session.options.path).unwrap();
        let cancel = AtomicBool::new(false);
        let mut asked = false;
        // The packages have no payloads, so the run reaches the installation stage without any
        // download and fails there: what matters is that the license gate was skipped.
        let error = run_pipeline(
            &mut session,
            &payloadless_fetcher(),
            &mut |_| {
                asked = true;
                Ok(false)
            },
            &mut |_| {},
            &cancel,
        )
        .unwrap_err();
        assert!(!asked, "an accepted license must not be asked for");
        // The run reached the install stage: the payload folders were created in the workspace.
        assert!(session.temp.join("msvc").is_dir());
        // …and then failed, because the payload-less manifest installs no toolset.
        assert!(error.to_string().contains("MSVC"), "{error}");
        let _ = std::fs::remove_dir_all(&session.options.path);
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    /// A fetcher whose Build Tools manifest selects real ids but ships no payloads: the run gets all
    /// the way to the install stage without touching the network.
    fn payloadless_fetcher() -> StaticFetcher {
        const PAYLOADLESS: &str = r#"{
          "packages": [
            {"id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base"},
            {
              "id": "Microsoft.VisualStudio.Component.Windows11SDK.26100",
              "dependencies": {"Win11SDK_10.0.26100": {}}
            },
            {"id": "Win11SDK_10.0.26100"}
          ]
        }"#;
        StaticFetcher::new()
            .with(Channel::Release.channel_url(), CHANNEL_RELEASE)
            .with(Channel::Preview.channel_url(), CHANNEL_PREVIEW)
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/da49c304df0f/VisualStudio.vsman",
                PAYLOADLESS,
            )
            .with(
                "https://download.visualstudio.microsoft.com/download/pr/00000000-0000-0000-0000-000000000000/87b3bd8d4e56/VisualStudioPreview.vsman",
                PAYLOADLESS,
            )
    }
}
