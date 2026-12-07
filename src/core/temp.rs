//! The `%TEMP%\BuildTools` workspace.
//!
//! Upstream stages the manifests and every payload in `%TEMP%\BuildTools` and deletes the folder in
//! its cleanup pass. The same path is used here, so a run interrupted in the middle leaves the same
//! evidence behind.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The folder name inside the system temp directory.
pub const WORKSPACE: &str = "BuildTools";

/// `%TEMP%\BuildTools`, without touching the filesystem.
pub fn default_workspace() -> PathBuf {
    std::env::temp_dir().join(WORKSPACE)
}

/// Creates the workspace, tolerating one left behind by an interrupted run.
pub fn create(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)
        .map_err(|error| Error::io(format!("cannot create {}", path.display()), error))
}

/// Removes the workspace. Missing is success: cleanup must never fail the run.
///
/// A folder that cannot be deleted outright — a virus scanner or a still-running `msiexec` holding a
/// payload from a previous abandoned run — is renamed out of the way instead, so the next run starts
/// from a clean path without waiting for the lock to clear.
pub fn remove(path: &Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            let stale = path.with_extension(format!("stale-{}", std::process::id()));
            if std::fs::rename(path, &stale).is_ok() {
                let _ = std::fs::remove_dir_all(&stale);
            }
        }
    }
}

/// A file inside the workspace.
pub fn file(path: &Path, name: &str) -> PathBuf {
    path.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ezbuildtools-temp-test-{}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn the_default_workspace_is_under_the_temp_folder() {
        let workspace = default_workspace();
        assert_eq!(workspace.file_name().unwrap(), WORKSPACE);
        assert_eq!(workspace.parent().unwrap(), std::env::temp_dir().as_path());
    }

    #[test]
    fn a_locked_workspace_is_renamed_out_of_the_way() {
        let path = scratch("locked");
        create(&path).unwrap();
        std::fs::write(file(&path, "a.txt"), "x").unwrap();
        // Hold the file open, which is what keeps `remove_dir_all` from succeeding on Windows.
        let held = std::fs::File::open(file(&path, "a.txt")).unwrap();
        remove(&path);
        assert!(
            !path.exists(),
            "the workspace path is clear for the next run"
        );
        drop(held);
        let _ =
            std::fs::remove_dir_all(path.with_extension(format!("stale-{}", std::process::id())));
    }

    #[test]
    fn create_is_idempotent_and_remove_tolerates_missing() {
        let path = scratch("create");
        remove(&path);
        create(&path).unwrap();
        create(&path).unwrap();
        std::fs::write(file(&path, "a.txt"), "x").unwrap();
        assert!(file(&path, "a.txt").is_file());
        remove(&path);
        assert!(!path.exists());
        remove(&path);
    }
}
