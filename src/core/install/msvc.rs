//! Extracting the MSVC payloads.
//!
//! Every MSVC package is delivered as a ZIP archive (`.vsix` on the wire) whose interesting entries
//! live under `Contents/`. Upstream walks the archive, skips directories, keeps the entries whose
//! name starts with `Contents/`, strips that prefix, turns `/` into `\` and writes the file into the
//! destination, creating parent folders as it goes.
//!
//! Only the entries are trusted: names that would escape the destination are refused before the
//! filesystem is touched (`Standards.md` §8).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::paths;
use crate::error::{Error, Result};

/// The folder inside an archive whose contents become the toolchain.
pub const CONTENT_PREFIX: &str = "Contents/";

/// Extracts every archive in `source` into `destination`, returning how many files were written.
///
/// Files that are not ZIP archives are skipped, as upstream's ignored `mz_zip_reader_init` result
/// does. Cancellation is checked between files, never mid-file: a half-written file is worse than a
/// late cancellation.
pub fn extract_archives(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    mut on_file: impl FnMut(&Path),
) -> Result<usize> {
    let mut archives: Vec<PathBuf> = std::fs::read_dir(source)
        .map_err(|error| Error::io(format!("cannot list {}", source.display()), error))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    archives.sort();

    let mut written = 0;
    for archive in archives {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        on_file(&archive);
        written += extract_archive(&archive, destination)?;
    }
    Ok(written)
}

/// Extracts one archive, keeping only the entries under [`CONTENT_PREFIX`].
pub fn extract_archive(archive: &Path, destination: &Path) -> Result<usize> {
    let file = std::fs::File::open(archive)
        .map_err(|error| Error::io(format!("cannot open {}", archive.display()), error))?;
    let mut zip = match zip::ZipArchive::new(file) {
        Ok(zip) => zip,
        // Not an archive: upstream's reader would simply report zero entries.
        Err(_) => return Ok(0),
    };
    let mut written = 0;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| Error::Extract(format!("{}: {error}", archive.display())))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| Error::Extract(format!("{}: {error}", archive.display())))?;
        let Some(relative) = name.strip_prefix(CONTENT_PREFIX).map(str::to_string) else {
            continue;
        };
        let relative = paths::reject_unsafe_relative(&relative.replace('/', "\\"))?;
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| Error::io(format!("cannot create {}", parent.display()), error))?;
        }
        let mut sink =
            std::io::BufWriter::new(std::fs::File::create(&target).map_err(|error| {
                Error::io(format!("cannot create {}", target.display()), error)
            })?);
        std::io::copy(&mut entry, &mut sink)
            .map_err(|error| Error::Extract(format!("{}: {error}", target.display())))?;
        sink.flush()
            .map_err(|error| Error::io(format!("cannot write {}", target.display()), error))?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-msvc-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn only_contents_entries_are_extracted_with_windows_separators() {
        let root = scratch("extract");
        let archive = root.join("payload.vsix");
        write_zip(
            &archive,
            &[
                (
                    "Contents/VC/Tools/MSVC/14.44.35207/bin/HostX64/x64/cl.exe",
                    b"cl",
                ),
                ("Contents/VC/Auxiliary/Build/vcvars64.bat", b"@echo off"),
                ("manifest.json", b"{}"),
                ("Contents/", b""),
            ],
        );
        let destination = root.join("destination");
        std::fs::create_dir_all(&destination).unwrap();

        let written = extract_archive(&archive, &destination).unwrap();
        assert_eq!(written, 2);
        assert_eq!(
            std::fs::read(
                destination
                    .join("VC")
                    .join("Tools")
                    .join("MSVC")
                    .join("14.44.35207")
                    .join("bin")
                    .join("HostX64")
                    .join("x64")
                    .join("cl.exe")
            )
            .unwrap(),
            b"cl"
        );
        assert!(!destination.join("manifest.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_entry_that_escapes_the_destination_is_refused() {
        let root = scratch("escape");
        let archive = root.join("payload.vsix");
        write_zip(&archive, &[("Contents/../../evil.exe", b"boom")]);
        let destination = root.join("destination");
        std::fs::create_dir_all(&destination).unwrap();
        let error = extract_archive(&archive, &destination).unwrap_err();
        assert!(
            error.to_string().contains("unsafe relative path"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_that_is_not_an_archive_is_skipped() {
        let root = scratch("not-a-zip");
        let archive = root.join("payload.vsix");
        std::fs::write(&archive, b"this is not a zip file").unwrap();
        assert_eq!(extract_archive(&archive, &root).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_archive_in_the_folder_is_extracted_in_name_order() {
        let root = scratch("all");
        let source = root.join("msvc");
        std::fs::create_dir_all(&source).unwrap();
        write_zip(&source.join("b.vsix"), &[("Contents/b.txt", b"b")]);
        write_zip(&source.join("a.vsix"), &[("Contents/a.txt", b"a")]);
        let destination = root.join("destination");
        std::fs::create_dir_all(&destination).unwrap();
        let mut seen = Vec::new();
        let written = extract_archives(&source, &destination, &AtomicBool::new(false), |path| {
            seen.push(path.file_name().unwrap().to_string_lossy().into_owned())
        })
        .unwrap();
        assert_eq!(written, 2);
        assert_eq!(seen, vec!["a.vsix", "b.vsix"]);
        assert!(destination.join("a.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cancelled_run_extracts_nothing() {
        let root = scratch("cancel");
        let source = root.join("msvc");
        std::fs::create_dir_all(&source).unwrap();
        write_zip(&source.join("a.vsix"), &[("Contents/a.txt", b"a")]);
        let destination = root.join("destination");
        std::fs::create_dir_all(&destination).unwrap();
        let error =
            extract_archives(&source, &destination, &AtomicBool::new(true), |_| {}).unwrap_err();
        assert!(error.is_cancelled());
        let _ = std::fs::remove_dir_all(&root);
    }
}
