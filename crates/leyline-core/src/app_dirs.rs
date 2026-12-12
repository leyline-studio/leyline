//! Where Leyline keeps what lives outside any library (ADR 0181).
//!
//! The one place that names a per-user folder: preferences, the recent
//! libraries, the panic record, installed processors and detectors, and the
//! extracted guide all go through here. A `portable.txt` beside the program
//! moves both folders into `Leyline Data/` next to it.

use std::path::{Path, PathBuf};

/// The file whose presence beside the program turns portable mode on.
pub const PORTABLE_MARKER: &str = "portable.txt";

/// The folder created beside the program in portable mode.
pub const PORTABLE_FOLDER: &str = "Leyline Data";

/// The configuration folder: preferences, recent libraries, processors,
/// detectors. `None` only when the platform names no home at all.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    match portable_root() {
        Some(root) => Some(root.join("config")),
        None => directories::ProjectDirs::from("", "", "Leyline")
            .map(|dirs| dirs.config_dir().to_path_buf()),
    }
}

/// The cache folder: copies the program can always write again.
#[must_use]
pub fn cache_dir() -> Option<PathBuf> {
    match portable_root() {
        Some(root) => Some(root.join("cache")),
        None => directories::ProjectDirs::from("", "", "Leyline")
            .map(|dirs| dirs.cache_dir().to_path_buf()),
    }
}

/// `Leyline Data/` beside the program, when the marker is there.
fn portable_root() -> Option<PathBuf> {
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let executable = std::env::current_exe().ok();
    portable_root_for(appimage.as_deref(), executable.as_deref())
}

/// The decision itself, with the program's location given (ADR 0181 §2): an
/// AppImage's own folder wins over the read-only mount its executable runs
/// from.
fn portable_root_for(appimage: Option<&Path>, executable: Option<&Path>) -> Option<PathBuf> {
    let program = appimage.or(executable)?;
    let folder = program.parent()?;
    folder
        .join(PORTABLE_MARKER)
        .is_file()
        .then(|| folder.join(PORTABLE_FOLDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_marker_nothing_is_portable() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("leyline-studio");
        assert_eq!(portable_root_for(None, Some(&program)), None);
    }

    #[test]
    fn the_marker_beside_the_program_moves_the_folders_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PORTABLE_MARKER), "").unwrap();
        let program = dir.path().join("leyline-studio.exe");
        assert_eq!(
            portable_root_for(None, Some(&program)),
            Some(dir.path().join(PORTABLE_FOLDER))
        );
    }

    #[test]
    fn an_appimage_is_judged_by_its_own_folder_not_its_mount() {
        let stick = tempfile::tempdir().unwrap();
        let mount = tempfile::tempdir().unwrap();
        std::fs::write(stick.path().join(PORTABLE_MARKER), "").unwrap();
        // The marker is beside the AppImage, not inside the mount.
        let found = portable_root_for(
            Some(&stick.path().join("Leyline.AppImage")),
            Some(&mount.path().join("usr/bin/leyline-studio")),
        );
        assert_eq!(found, Some(stick.path().join(PORTABLE_FOLDER)));

        // And a marker inside the mount does not count when the AppImage's
        // folder has none.
        std::fs::write(mount.path().join(PORTABLE_MARKER), "").unwrap();
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(
            portable_root_for(
                Some(&plain.path().join("Leyline.AppImage")),
                Some(&mount.path().join("leyline-studio")),
            ),
            None
        );
    }
}
