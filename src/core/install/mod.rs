//! The install pipeline: payloads, installation, scripts.
//!
//! The order is upstream's: download the selected MSVC and SDK payloads into
//! `%TEMP%\BuildTools\{msvc,sdk}`, unzip the MSVC archives into the destination, run the SDK MSIs as
//! administrative installs, copy the debug binaries and the DIA DLL, resolve the two version strings,
//! write the scripts, run the cleanup pass and, when asked, write the environment variables.
//!
//! Cancellation is checked between files and between stages (`Standards.md` §7); a cancelled run
//! reports [`Error::Cancelled`] and leaves the temp folder for the cleanup pass.
//!
//! Multi-target installs (scheme C) add two behaviours: the selection covers the union of the targets
//! and only the ones still missing from an existing install, and the scripts, cleanup and environment
//! steps treat `targets[0]` as the primary target so the single-target contract survives
//! (`Standards.md` §13).

pub mod cleanup;
pub mod installed;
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
    let mode = installed::mode(&options.path, options);
    if let installed::InstallMode::Conflict(_) = mode {
        return Err(Error::Layout(crate::error::LayoutError::NotEmpty));
    }
    let present = mode.complete();
    let selection = package_set::select_for(
        &entry.manifest,
        &options.msvc,
        &options.sdk,
        options.host,
        &options.targets,
        present,
    )?;

    // An up-to-date install has nothing to download; the versions are still resolved so the caller
    // can report what is installed.
    if selection.missing.is_empty() {
        let versions = scripts::resolve_versions(&options.path)?;
        emit(Event::Log(
            "All requested targets are already installed.".to_string(),
        ));
        emit(Event::Stage(Stage::Done));
        return Ok(Outcome {
            install_path: options.path.clone(),
            msvc_version: versions.msvc,
            sdk_version: versions.sdk,
            targets: options.targets.clone(),
            relogin_required: None,
        });
    }
    if !present.is_empty() {
        emit(Event::Log(format!(
            "Adding targets: {}",
            selection
                .missing
                .iter()
                .map(|arch| arch.as_str())
                .collect::<Vec<_>>()
                .join("+")
        )));
    }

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
    if !present.is_empty() {
        // The add pass can only trust the layout it just extended: a payload that landed in another
        // display version folder would leave a toolset that `devcmd` never points at.
        installed::verify_targets(
            &options.path,
            &versions.msvc,
            options.host,
            &selection.missing,
        )
        .map_err(Error::Install)?;
    }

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
        &options.targets,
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
        &options.targets,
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
            options.primary_target().as_str(),
        );
        env::write(options.env, &environment)?;
    }

    emit(Event::Stage(Stage::Done));
    Ok(Outcome {
        install_path: options.path.clone(),
        msvc_version: versions.msvc,
        sdk_version: versions.sdk,
        targets: options.targets.clone(),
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
    ///
    /// It also carries one file under the SDK bin folder: the offline run has no SDK MSI to create
    /// that folder, and `resolve_versions` needs it. The destination itself starts empty, which is
    /// what the scheme C destination check requires of a fresh install.
    fn toolchain_zip() -> Vec<u8> {
        toolchain_zip_for("x64")
    }

    /// The same archive, with the toolset folder named for `target`.
    fn toolchain_zip_for(target: &str) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(
            format!("Contents/VC/Tools/MSVC/14.44.35207/bin/Hostx64/{target}/cl.exe"),
            options,
        )
        .unwrap();
        zip.write_all(b"cl").unwrap();
        zip.start_file(
            "Contents/Windows Kits/10/bin/10.0.26100.0/sdk-tools.txt",
            options,
        )
        .unwrap();
        zip.write_all(b"sdk").unwrap();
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

    /// A manifest whose MSVC packages exist for both x64 and x86 targets.
    const ADD_MANIFEST: &str = r#"{
      "packages": [
        {
          "id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX64.base",
          "payloads": [{"fileName": "x64-tools.vsix", "url": "https://example/x64-tools.vsix"}]
        },
        {
          "id": "Microsoft.VC.14.44.17.14.Tools.HostX64.TargetX86.base",
          "payloads": [{"fileName": "x86-tools.vsix", "url": "https://example/x86-tools.vsix"}]
        },
        {
          "id": "Microsoft.VisualCpp.DIA.SDK",
          "payloads": [{"fileName": "dia.vsix", "url": "https://example/dia.vsix"}]
        },
        {
          "id": "Microsoft.VisualStudio.Component.Windows11SDK.26100",
          "dependencies": {"Win11SDK_10.0.26100": {}}
        },
        {"id": "Win11SDK_10.0.26100", "payloads": []}
      ]
    }"#;

    fn add_session(name: &str) -> Session {
        let mut session = session(name);
        let manifest = parse_buildtools(&parse_json(ADD_MANIFEST).unwrap()).unwrap();
        session.catalog = Some(Catalog {
            release: ChannelEntry {
                urls: Default::default(),
                manifest,
            },
            preview: ChannelEntry::default(),
        });
        session
    }

    /// A destination that looks like a finished x64 install of the same release.
    fn pretend_complete_x64(root: &std::path::Path) {
        let toolset = root
            .join("VC")
            .join("Tools")
            .join("MSVC")
            .join("14.44.35207")
            .join("bin")
            .join("Hostx64")
            .join("x64");
        std::fs::create_dir_all(&toolset).unwrap();
        std::fs::write(toolset.join("cl.exe"), "cl").unwrap();
        let sdk = root.join("Windows Kits").join("10");
        std::fs::create_dir_all(sdk.join("bin").join("10.0.26100.0")).unwrap();
        for family in ["ucrt", "um"] {
            std::fs::create_dir_all(
                sdk.join("Lib")
                    .join("10.0.26100.0")
                    .join(family)
                    .join("x64"),
            )
            .unwrap();
        }
        std::fs::write(root.join("devcmd.bat"), "old").unwrap();
    }

    #[test]
    fn adding_a_target_downloads_only_the_missing_payloads_and_keeps_both_targets() {
        let mut session = add_session("add");
        pretend_complete_x64(&session.options.path);
        // The SDK MSIs are not run offline, so the x86 lib folders an MSI would create are staged
        // by hand; the point of the test is that the cleanup pass keeps them.
        for family in ["ucrt", "um"] {
            std::fs::create_dir_all(
                session
                    .options
                    .path
                    .join("Windows Kits")
                    .join("10")
                    .join("Lib")
                    .join("10.0.26100.0")
                    .join(family)
                    .join("x86"),
            )
            .unwrap();
        }
        session.options.targets = vec![Arch::X64, Arch::X86];

        let fetcher = StaticFetcher::new()
            .with("https://example/x86-tools.vsix", toolchain_zip_for("x86"))
            .with("https://example/dia.vsix", toolchain_zip());
        let mut names = Vec::new();
        let outcome = run(
            &session,
            &fetcher,
            &mut |event| {
                if let Event::File { name, .. } = event {
                    names.push(name);
                }
            },
            &AtomicBool::new(false),
        )
        .unwrap();

        assert!(names.contains(&"x86-tools.vsix".to_string()));
        assert!(
            !names.contains(&"x64-tools.vsix".to_string()),
            "the complete x64 toolset must not be downloaded again"
        );
        assert_eq!(outcome.targets, vec![Arch::X64, Arch::X86]);
        let root = &session.options.path;
        let bin = root
            .join("VC")
            .join("Tools")
            .join("MSVC")
            .join("14.44.35207")
            .join("bin")
            .join("Hostx64");
        assert!(bin.join("x64").join("cl.exe").is_file());
        assert!(bin.join("x86").join("cl.exe").is_file());
        for arch in ["x64", "x86"] {
            for family in ["ucrt", "um"] {
                assert!(
                    root.join("Windows Kits")
                        .join("10")
                        .join("Lib")
                        .join("10.0.26100.0")
                        .join(family)
                        .join(arch)
                        .is_dir(),
                    "{family}/{arch} should have survived the cleanup"
                );
            }
        }
        let versions = scripts::resolve_versions(root).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("devcmd.bat")).unwrap(),
            scripts::devcmd_bat(&versions, "x64", "x64")
        );
        assert!(root.join("devcmd-x86.bat").is_file());
        assert!(root.join("devcmd-x86.ps1").is_file());
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn a_different_release_in_an_existing_install_is_refused() {
        let mut session = add_session("add-conflict");
        pretend_complete_x64(&session.options.path);
        session.options.targets = vec![Arch::X64, Arch::X86];
        session.options.msvc = "14.50.0.0".to_string();
        let error = run(
            &session,
            &StaticFetcher::new(),
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Destination folder is not empty.");
        let _ = std::fs::remove_dir_all(&session.temp);
    }

    #[test]
    fn the_selection_matches_the_requested_architectures() {
        let session = session("selection");
        let mut options = session.options.clone();
        options.targets = vec![Arch::Arm64];
        let entry = session.channel_entry().unwrap();
        let selection = package_set::select(
            &entry.manifest,
            &options.msvc,
            &options.sdk,
            options.host,
            &options.targets,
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
