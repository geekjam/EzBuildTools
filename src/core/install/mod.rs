//! The install pipeline: payloads, installation, scripts.
//!
//! The order is upstream's: download the selected MSVC and SDK payloads into
//! `%TEMP%\BuildTools\{msvc,sdk}`, unzip the MSVC archives into the destination, run the SDK MSIs as
//! administrative installs, copy the debug binaries and the DIA DLL, resolve the two version strings,
//! write the scripts, run the cleanup pass and, when asked, write the environment variables.
//!
//! Cancellation is checked between files and between stages (`Standards.md` §7); a cancelled run
//! reports [`Error::Cancelled`] and leaves the temp folder for the cleanup pass.

pub mod cleanup;
pub mod msi;
pub mod msvc;
pub mod postprocess;
pub mod scripts;
pub mod sdk;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::download::{Fetcher, download_to_file};
use crate::core::package_set;
use crate::core::{Session, env, paths};
use crate::error::{Error, Result};
use crate::event::{Event, Outcome, Stage};
use crate::options::EnvMode;

/// The subfolder of `%TEMP%\BuildTools` that holds the MSVC payloads.
pub const MSVC_DIR: &str = "msvc";
/// The subfolder of `%TEMP%\BuildTools` that holds the SDK payloads.
pub const SDK_DIR: &str = "sdk";

/// Downloads the packages, installs them and writes the scripts.
pub fn run(
    session: &Session,
    fetcher: &dyn Fetcher,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<Outcome> {
    let options = &session.options;
    let entry = session.channel_entry()?;
    let selection = package_set::select(
        &entry.manifest,
        &options.msvc,
        &options.sdk,
        options.host,
        options.target,
    )?;

    let msvc_dir = session.temp.join(MSVC_DIR);
    let sdk_dir = session.temp.join(SDK_DIR);
    for folder in [&msvc_dir, &sdk_dir] {
        std::fs::create_dir_all(folder)
            .map_err(|error| Error::io(format!("cannot create {}", folder.display()), error))?;
    }

    emit(Event::Stage(Stage::DownloadingPackages));
    let msvc_payloads = selection.msvc_payloads(&entry.manifest);
    download_batch(
        fetcher,
        msvc_payloads
            .iter()
            .map(|payload| (payload.file_name.as_str(), payload.url.as_str())),
        &msvc_dir,
        emit,
        cancel,
    )?;

    let sdk_payloads = selection.sdk_payloads(&entry.manifest);
    let installers = download_batch(
        fetcher,
        sdk_payloads
            .iter()
            .map(|payload| (payload.stripped_name(), payload.url.as_str())),
        &sdk_dir,
        emit,
        cancel,
    )?;

    let cab_names = scan_cabs(&installers)?;
    let cab_payloads = selection.sdk_cab_payloads(&entry.manifest, &cab_names);
    download_batch(
        fetcher,
        cab_payloads
            .iter()
            .map(|payload| (payload.stripped_name(), payload.url.as_str())),
        &sdk_dir,
        emit,
        cancel,
    )?;

    check_cancel(cancel)?;
    std::fs::create_dir_all(&options.path)
        .map_err(|error| Error::io(format!("cannot create {}", options.path.display()), error))?;

    emit(Event::Stage(Stage::InstallingMsvc));
    let mut extracted = 0;
    msvc::extract_archives(&msvc_dir, &options.path, cancel, |archive| {
        extracted += 1;
        emit(Event::File {
            name: file_name(archive),
            index: extracted,
            total: 0,
        });
    })?;

    emit(Event::Stage(Stage::InstallingSdk));
    let mut installed = 0;
    sdk::install_all(&sdk_dir, &options.path, cancel, |installer| {
        installed += 1;
        emit(Event::File {
            name: file_name(installer),
            index: installed,
            total: 0,
        });
    })?;

    let versions = scripts::resolve_versions(&options.path)?;

    // The debug binaries and the DIA DLL come out of the payloads that were just extracted, so they
    // are copied before the cleanup pass removes their staging folders, as upstream does.
    check_cancel(cancel)?;
    emit(Event::Stage(Stage::InstallingDebugInfo));
    postprocess::install_debug_info(&options.path, &versions.msvc, options.host.as_str())?;
    check_cancel(cancel)?;
    emit(Event::Stage(Stage::InstallingDia));
    postprocess::install_dia(&options.path, &versions.msvc, options.host.as_str())?;

    check_cancel(cancel)?;
    emit(Event::Stage(Stage::WritingScripts));
    scripts::write_scripts(
        &options.path,
        &versions,
        options.target.as_str(),
        options.host.as_str(),
    )?;

    check_cancel(cancel)?;
    emit(Event::Stage(Stage::Cleanup));
    cleanup::run(
        &options.path,
        &session.temp,
        &versions.msvc,
        &versions.sdk,
        options.host.as_str(),
        options.target.as_str(),
    );

    let relogin_required = options.env.relogin();
    if options.env != EnvMode::None {
        check_cancel(cancel)?;
        emit(Event::Stage(Stage::SettingEnvironment));
        let environment = env::Environment::new(
            &options.path,
            &versions.msvc,
            &versions.sdk,
            options.host.as_str(),
            options.target.as_str(),
        );
        env::write(options.env, &environment)?;
    }

    emit(Event::Stage(Stage::Done));
    Ok(Outcome {
        install_path: options.path.clone(),
        msvc_version: versions.msvc,
        sdk_version: versions.sdk,
        relogin_required,
    })
}

/// Downloads a batch of payloads into `directory`, reporting progress per file.
///
/// The names come from the manifest and are therefore untrusted: each one is validated before it is
/// joined onto the destination (`Standards.md` §8). Files are numbered per batch, 1-based.
fn download_batch<'a>(
    fetcher: &dyn Fetcher,
    items: impl Iterator<Item = (&'a str, &'a str)>,
    directory: &Path,
    emit: &mut dyn FnMut(Event),
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>> {
    let items: Vec<(&str, &str)> = items.collect();
    let total = items.len();
    let mut downloaded = Vec::with_capacity(total);
    for (index, (name, url)) in items.into_iter().enumerate() {
        check_cancel(cancel)?;
        let relative = paths::reject_unsafe_relative(name)?;
        let target = directory.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| Error::io(format!("cannot create {}", parent.display()), error))?;
        }
        emit(Event::File {
            name: name.to_string(),
            index: index + 1,
            total,
        });
        download_to_file(fetcher, url, &target, &mut |done, total| {
            emit(Event::Bytes { done, total });
            true
        })?;
        downloaded.push(target);
    }
    Ok(downloaded)
}

/// Recovers the `.cab` names every downloaded MSI references, without duplicates.
fn scan_cabs(installers: &[PathBuf]) -> Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for installer in installers {
        for name in msi::scan_cab_names(installer)? {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    Ok(names)
}

/// The file name of a path, for the progress label.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Returns [`Error::Cancelled`] when the flag is set.
fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::catalog::{Catalog, ChannelEntry};
    use crate::core::download::StaticFetcher;
    use crate::core::manifest::{buildtools::parse_buildtools, parse_json};
    use crate::options::{Arch, Options};
    use std::sync::atomic::AtomicBool;

    const MANIFEST: &str = r#"{
      "packages": [
        {
          "id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base",
          "payloads": [
            {"fileName": "tools.vsix", "url": "https://example/tools.vsix"}
          ]
        },
        {
          "id": "Microsoft.VisualCpp.DIA.SDK",
          "payloads": [
            {"fileName": "dia.vsix", "url": "https://example/dia.vsix"}
          ]
        },
        {
          "id": "Microsoft.VisualStudio.Component.Windows11SDK.26100",
          "dependencies": {"Win11SDK_10.0.26100": {}}
        },
        {
          "id": "Win11SDK_10.0.26100",
          "payloads": [
            {"fileName": "winsdksetup.exe", "url": "https://example/winsdksetup.exe"}
          ]
        }
      ]
    }"#;

    fn catalog() -> Catalog {
        let manifest = parse_buildtools(&parse_json(MANIFEST).unwrap()).unwrap();
        Catalog {
            release: ChannelEntry {
                urls: Default::default(),
                manifest,
            },
            preview: ChannelEntry::default(),
        }
    }

    fn session(name: &str) -> Session {
        let temp = std::env::temp_dir().join(format!(
            "ezbuildtools-install-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp);
        let destination = temp.join("destination");
        let options = Options {
            msvc: "14.44.17.14".to_string(),
            sdk: "26100".to_string(),
            path: destination,
            ..Options::default()
        };
        let mut session = Session::with_workspace(options, temp.join("workspace"));
        session.catalog = Some(catalog());
        session
    }

    /// A zip archive holding the toolset folder `resolve_versions` looks for.
    fn toolchain_zip() -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(
            "Contents/VC/Tools/MSVC/14.44.35207/bin/Hostx64/x64/cl.exe",
            options,
        )
        .unwrap();
        zip.write_all(b"cl").unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn fetcher() -> StaticFetcher {
        StaticFetcher::new()
            .with("https://example/tools.vsix", toolchain_zip())
            .with("https://example/dia.vsix", toolchain_zip())
    }

    #[test]
    fn the_pipeline_installs_offline_and_writes_devcmd_last() {
        let session = session("offline");
        // The SDK MSI stage has nothing to do, but `resolve_versions` still needs a bin folder.
        std::fs::create_dir_all(
            session
                .options
                .path
                .join("Windows Kits/10/bin/10.0.26100.0"),
        )
        .unwrap();

        let mut events = Vec::new();
        let outcome = run(
            &session,
            &fetcher(),
            &mut |event| events.push(event),
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(outcome.msvc_version, "14.44.35207");
        assert_eq!(outcome.sdk_version, "10.0.26100.0");
        assert!(session.options.path.join("devcmd.bat").is_file());
        assert!(session.options.path.join("devcmd.ps1").is_file());
        assert!(
            !session.temp.exists(),
            "the cleanup pass removed the workspace"
        );
        assert!(
            !session
                .options
                .path
                .join("Windows Kits/10/Catalogs")
                .exists(),
            "the cleanup pass removed the SDK catalog folder"
        );
        assert_eq!(outcome.relogin_required, None, "env=none needs no relogin");
        assert!(
            session
                .options
                .path
                .join("VC/Tools/MSVC/14.44.35207/bin/Hostx64/x64/cl.exe")
                .is_file()
        );
        assert!(events.contains(&Event::Stage(Stage::InstallingMsvc)));
        assert!(events.contains(&Event::Stage(Stage::InstallingDebugInfo)));
        assert!(events.contains(&Event::Stage(Stage::InstallingDia)));
        assert!(events.contains(&Event::Stage(Stage::WritingScripts)));
        assert!(events.contains(&Event::Stage(Stage::Cleanup)));
        assert!(!events.contains(&Event::Stage(Stage::SettingEnvironment)));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::File { name, .. } if name == "tools.vsix"))
        );
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn a_cancelled_run_stops_before_downloading() {
        let session = session("cancelled");
        let error = run(
            &session,
            &StaticFetcher::new(),
            &mut |_| {},
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert!(error.is_cancelled());
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn an_unsafe_payload_name_is_refused() {
        let manifest = r#"{
          "packages": [
            {
              "id": "Microsoft.VisualCpp.DIA.SDK",
              "payloads": [{"fileName": "..\\evil.exe", "url": "https://example/evil.exe"}]
            },
            {
              "id": "Microsoft.VisualStudio.Component.Windows11SDK.26100",
              "dependencies": {"Win11SDK_10.0.26100": {}}
            },
            {"id": "Win11SDK_10.0.26100", "payloads": []}
          ]
        }"#;
        let mut session = session("unsafe");
        session.catalog = Some(Catalog {
            release: ChannelEntry {
                urls: Default::default(),
                manifest: parse_buildtools(&parse_json(manifest).unwrap()).unwrap(),
            },
            preview: ChannelEntry::default(),
        });
        let error = run(
            &session,
            &StaticFetcher::new(),
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("unsafe relative path"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn the_selection_matches_the_requested_architectures() {
        let session = session("selection");
        let mut options = session.options.clone();
        options.target = Arch::Arm64;
        let entry = session.channel_entry().unwrap();
        let selection = package_set::select(
            &entry.manifest,
            &options.msvc,
            &options.sdk,
            options.host,
            options.target,
        )
        .unwrap();
        assert!(
            selection
                .msvc_ids
                .contains(&"microsoft.vc.14.44.17.14.tools.hostx64.targetarm64.base".to_string())
        );
        assert_eq!(selection.sdk_package, "Win11SDK_10.0.26100");
        let _ = std::fs::remove_dir_all(&session.temp);
    }
}
