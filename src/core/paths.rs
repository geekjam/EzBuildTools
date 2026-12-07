//! Destination validation and payload path safety.
//!
//! Reproduces the checks upstream `pbt.c` performs around the install path — `is_folder_empty`, the
//! CLI validation in `start()` and the `dialog_path_update` probe the GUI uses for its elevation
//! hint — and adds [`reject_unsafe_relative`] for the untrusted `fileName` strings that arrive from
//! the Microsoft manifests (`Standards.md` §8).

use std::path::{Component, Path, PathBuf};

use crate::error::{Error, LayoutError, Result};

/// Whether a folder is missing or empty.
///
/// Upstream's `is_folder_empty` opens the folder and asks for one entry; a folder that cannot be
/// opened counts as empty, which is what makes the "create it" branch of the destination check work.
pub fn is_folder_empty(path: &Path) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => true,
    }
}

/// Validates the destination exactly in upstream order.
///
/// This is the single-target, upstream rule, kept for callers that only know a path. The installer's
/// own destination check lives in [`crate::core::check_destination`], which first asks
/// [`crate::core::install::installed::mode`] whether the folder is one of our installs to extend
/// (`Standards.md` §13); this function still refuses every non-empty folder.
///
/// * the folder exists and is empty → fine;
/// * the folder exists and contains anything → [`LayoutError::NotEmpty`];
/// * the folder is missing → create it; access denied becomes [`LayoutError::NeedsAdmin`] and any
///   other failure [`LayoutError::CannotCreate`].
///
/// The created folder is kept: the install writes into it immediately afterwards, and the GUI probe
/// that deletes its probe folder is [`can_write`].
pub fn ensure_destination(path: &Path) -> Result<()> {
    if path.exists() {
        if !is_folder_empty(path) {
            return Err(Error::Layout(LayoutError::NotEmpty));
        }
        return Ok(());
    }
    std::fs::create_dir(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => Error::Layout(LayoutError::NeedsAdmin),
        _ => Error::Layout(LayoutError::CannotCreate),
    })
}

/// Reproduces the `dialog_path_update` probe the GUI uses for its elevation hint.
///
/// It answers three questions without leaving anything behind: is the folder usable as it is, does
/// it need administrator rights, or does it contain something already. The created-then-removed
/// probe of [`can_write`] is what makes it side-effect free, which is why the GUI can run it while
/// the user types a destination (`Standards.md` §4: never inside `App::ui`, hence the worker).
pub fn probe_destination(path: &Path) -> Result<()> {
    if path.exists() {
        if !is_folder_empty(path) {
            return Err(Error::Layout(LayoutError::NotEmpty));
        }
        return if can_write(path) {
            Ok(())
        } else {
            Err(Error::Layout(LayoutError::NeedsAdmin))
        };
    }
    match std::fs::create_dir(path) {
        Ok(()) => {
            // The probe folder is not the destination yet: leave the disk as it was found.
            let _ = std::fs::remove_dir(path);
            Ok(())
        }
        Err(error) => Err(Error::Layout(match error.kind() {
            std::io::ErrorKind::PermissionDenied => LayoutError::NeedsAdmin,
            _ => LayoutError::CannotCreate,
        })),
    }
}

/// Reproduces the `dialog_path_update` probe: can the destination be written without elevation?
///
/// It never fails the caller — the GUI only uses the answer to decide whether to draw the shield on
/// the install button.
pub fn can_write(path: &Path) -> bool {
    if path.exists() {
        let probe = path.join("~");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = std::fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    } else {
        match std::fs::create_dir(path) {
            Ok(()) => {
                let _ = std::fs::remove_dir(path);
                true
            }
            Err(_) => false,
        }
    }
}

/// Rejects a manifest file name that would escape the destination.
///
/// The manifests are JSON documents written by Microsoft; `fileName` is data, not a path we chose.
/// Absolute paths, drive/UNC prefixes, `..` components and embedded NUL bytes are refused before the
/// name is ever joined onto a destination (`Standards.md` §8).
pub fn reject_unsafe_relative(name: &str) -> Result<PathBuf> {
    if name.is_empty() || name.contains('\0') {
        return Err(unsafe_relative(name));
    }
    let path = Path::new(name);
    let escapes = path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        });
    if escapes {
        return Err(unsafe_relative(name));
    }
    Ok(path.to_path_buf())
}

/// The one error every rejected name maps to.
fn unsafe_relative(name: &str) -> Error {
    Error::Extract(format!("unsafe relative path: {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-paths-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn a_missing_folder_is_empty() {
        assert!(is_folder_empty(&scratch("missing")));
    }

    #[test]
    fn a_folder_with_one_entry_is_not_empty() {
        let path = scratch("full");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("a.txt"), "x").unwrap();
        assert!(!is_folder_empty(&path));
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn an_empty_destination_is_accepted_and_a_used_one_is_not() {
        let path = scratch("destination");
        ensure_destination(&path).unwrap();
        assert!(path.is_dir());
        std::fs::write(path.join("a.txt"), "x").unwrap();
        let error = ensure_destination(&path).unwrap_err();
        assert_eq!(error.to_string(), "Destination folder is not empty.");
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn an_uncreatable_destination_reports_the_frozen_message() {
        // A child of a regular file can never be created.
        let file = scratch("file");
        std::fs::write(&file, "x").unwrap();
        let error = ensure_destination(&file.join("child")).unwrap_err();
        assert_eq!(error.to_string(), "Destination folder cannot be made.");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn can_write_probes_without_leaving_anything_behind() {
        let path = scratch("probe");
        assert!(can_write(&path));
        assert!(!path.exists(), "the probe folder is removed again");
        std::fs::create_dir_all(&path).unwrap();
        assert!(can_write(&path));
        assert!(!path.join("~").exists(), "the probe file is removed again");
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn probe_destination_leaves_no_folder_behind_and_reports_the_three_outcomes() {
        let path = scratch("probe-destination");
        probe_destination(&path).unwrap();
        assert!(!path.exists(), "the probe folder is removed again");

        std::fs::create_dir_all(&path).unwrap();
        probe_destination(&path).unwrap();
        std::fs::write(path.join("stale.txt"), "x").unwrap();
        let error = probe_destination(&path).unwrap_err();
        assert_eq!(error.to_string(), "Destination folder is not empty.");
        let _ = std::fs::remove_dir_all(&path);

        let file = scratch("probe-file");
        std::fs::write(&file, "x").unwrap();
        let error = probe_destination(&file.join("child")).unwrap_err();
        assert_eq!(error.to_string(), "Destination folder cannot be made.");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn plain_relative_names_are_accepted() {
        assert_eq!(
            reject_unsafe_relative(r"Installers\a.msi").unwrap(),
            PathBuf::from(r"Installers\a.msi")
        );
        assert_eq!(
            reject_unsafe_relative("foo/bar.cab").unwrap(),
            PathBuf::from("foo/bar.cab")
        );
    }

    #[test]
    fn escaping_names_are_rejected() {
        for name in [
            r"..\evil.exe",
            "../evil.exe",
            r"C:\Windows\evil.exe",
            r"\\server\share\evil.exe",
            "a/b/../../evil.exe",
            "",
        ] {
            assert!(
                reject_unsafe_relative(name).is_err(),
                "{name:?} should be rejected"
            );
        }
    }

    #[test]
    fn embedded_nul_bytes_are_rejected() {
        assert!(reject_unsafe_relative("a\0b.cab").is_err());
    }
}
