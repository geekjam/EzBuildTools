//! Running the SDK installers.
//!
//! The SDK arrives as a set of MSIs. Upstream runs each one as an *administrative install*
//! (`msiexec /a "<msi>" /quiet TARGETDIR="<install>"`), which unpacks the files instead of
//! registering the product, and waits for the process to exit. That is what makes the result
//! portable: nothing is written to `Program Files` or to the installer database.
//!
//! Upstream ignores the exit code; a non-zero one becomes [`Error::Msi`] here, because a silently
//! skipped MSI only shows up much later as a missing library.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::process::run_and_wait;
use crate::error::{Error, Result};

/// The extension the SDK installers carry.
pub const MSI_EXTENSION: &str = ".msi";

/// Installs every MSI in `source` into `destination`, in file-name order.
pub fn install_all(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    mut on_file: impl FnMut(&Path),
) -> Result<usize> {
    let mut installers: Vec<PathBuf> = std::fs::read_dir(source)
        .map_err(|error| Error::io(format!("cannot list {}", source.display()), error))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && has_msi_extension(path))
        .collect();
    installers.sort();

    let mut installed = 0;
    for installer in installers {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        on_file(&installer);
        install_one(&installer, destination)?;
        installed += 1;
    }
    Ok(installed)
}

/// Runs one administrative install and waits for it.
pub fn install_one(msi: &Path, destination: &Path) -> Result<()> {
    let msi_path = msi.to_string_lossy().into_owned();
    let destination = destination.to_string_lossy().into_owned();
    run_and_wait(
        Path::new("msiexec.exe"),
        &[
            "/a",
            &msi_path,
            "/quiet",
            &format!("TARGETDIR={destination}"),
        ],
    )
    .map_err(|error| match error {
        Error::Msi(message) => Error::Msi(format!("{}: {message}", msi.display())),
        other => other,
    })
}

/// Whether a path carries the `.msi` extension, case-insensitively as Windows compares names.
fn has_msi_extension(path: &Path) -> bool {
    path.extension()
        .map(|extension| extension.eq_ignore_ascii_case("msi"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-sdk-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn only_msi_files_are_considered() {
        let root = scratch("filter");
        std::fs::write(root.join("a.msi"), "").unwrap();
        std::fs::write(root.join("b.cab"), "").unwrap();
        std::fs::write(root.join("c.txt"), "").unwrap();
        assert!(has_msi_extension(&root.join("a.msi")));
        assert!(!has_msi_extension(&root.join("b.cab")));
        assert!(!has_msi_extension(&root.join("c.txt")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_without_msis_installs_nothing() {
        let root = scratch("empty");
        let installed = install_all(&root, &root, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(installed, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cancelled_run_stops_before_the_first_installer() {
        let root = scratch("cancel");
        std::fs::write(root.join("a.msi"), "").unwrap();
        let error = install_all(&root, &root, &AtomicBool::new(true), |_| {}).unwrap_err();
        assert!(error.is_cancelled());
        let _ = std::fs::remove_dir_all(&root);
    }
}
