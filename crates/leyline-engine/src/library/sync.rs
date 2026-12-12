//! Synchronising a folder with the disk (ADR 0177).
//!
//! Three conclusions and nothing else: a file is missing, a file is back, a
//! file has moved. Moves are recognised by their bytes, never by their name,
//! and nothing on disk is ever touched.

use std::collections::{HashMap, HashSet};

use leyline_catalog::{CHECKSUM_LEN, TrackedFile};
use leyline_core::FolderId;

use super::*;
use crate::import::{Skip, checksum, collect_files, media_type, reference_in_place};

/// What [`Library::synchronise_folder`] is asked to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncOptions {
    /// Write. Without it the call only reports (ADR 0177 §5).
    pub write: bool,
}

/// A photograph and its path within its root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedFile {
    /// The photograph.
    pub asset: AssetId,
    /// Its path within its root, forward-slashed.
    pub relative_path: String,
}

/// A photograph found again somewhere else under the folder (ADR 0177 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelinkedFile {
    /// The photograph.
    pub asset: AssetId,
    /// Where the catalog had it.
    pub from: String,
    /// Where its bytes are now.
    pub to: String,
}

/// A missing photograph whose bytes exist more than once under the folder:
/// it stays missing, because choosing a copy is the user's call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousMatch {
    /// The photograph, and where the catalog had it.
    pub file: SyncedFile,
    /// Every file carrying its bytes.
    pub candidates: Vec<String>,
}

/// A path the file system would not answer about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableFile {
    /// The path within its root.
    pub relative_path: String,
    /// What the file system said.
    pub reason: String,
}

/// The report of [`Library::synchronise_folder`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Photographs whose file is gone, newly marked missing.
    pub marked_missing: Vec<SyncedFile>,
    /// Photographs that were already missing and still are.
    pub still_missing: Vec<SyncedFile>,
    /// Photographs marked missing whose file is back where it was.
    pub found_again: Vec<SyncedFile>,
    /// Missing photographs whose bytes were found at another path.
    pub relinked: Vec<RelinkedFile>,
    /// Missing photographs whose bytes were found more than once. They are
    /// in `marked_missing` or `still_missing` as well.
    pub ambiguous: Vec<AmbiguousMatch>,
    /// Paths the file system would not answer about; nothing was concluded.
    pub unreadable: Vec<UnreadableFile>,
    /// Files no photograph points at, left for the import.
    pub new_files: Vec<String>,
    /// Whether the catalog was written.
    pub written: bool,
}

/// What a lookup of one tracked file said.
enum Presence {
    Present,
    Absent,
    Unreadable(String),
}

fn presence(path: &Path) -> Presence {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Presence::Present,
        Ok(_) => Presence::Absent,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Presence::Absent,
        Err(error) => Presence::Unreadable(error.to_string()),
    }
}

/// Joins a forward-slashed path within a root onto the root.
fn on_disk(base: &Path, relative: &str) -> PathBuf {
    base.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR))
}

/// Splits a path within a root into its folder and its filename.
fn split_relative(relative: &str) -> (&str, &str) {
    relative.rsplit_once('/').unwrap_or(("", relative))
}

impl Library {
    /// Where a catalog folder is on this machine right now (ADR 0085 §4).
    ///
    /// Fails with [`LeylineError::RootOffline`] when its root cannot be
    /// found, which is what keeps a client from synchronising an unplugged
    /// disk (ADR 0177 §1).
    pub fn folder_location(&self, folder: FolderId) -> Result<PathBuf> {
        let catalog = self.catalog();
        let node = catalog
            .folders()?
            .into_iter()
            .find(|node| node.folder == folder)
            .ok_or_else(|| LeylineError::Db(format!("no folder {folder} in this library")))?;
        let base = crate::roots::location_of(&catalog, &self.inner.root, node.root)?;
        Ok(on_disk(&base, &node.relative_path))
    }

    /// Synchronises the catalog with the folder at `folder` and everything
    /// under it (ADR 0177).
    ///
    /// The folder must sit inside a root of this library that is online.
    /// Writes only when `options.write`, and then only missing marks and
    /// relinks: no photograph is removed, no file touched. Before writing,
    /// the root is verified again, so a disk unplugged during the walk
    /// writes nothing rather than marking everything missing.
    pub fn synchronise_folder(&self, folder: &Path, options: &SyncOptions) -> Result<SyncReport> {
        let folder = folder.canonicalize()?;
        let roots = {
            let catalog = self.catalog();
            crate::import::referenceable_roots(&catalog, &self.inner.root)
        };
        let (root, relative) = reference_in_place(&roots, &folder).map_err(|Skip(reason)| {
            LeylineError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{}: {reason}", folder.display()),
            ))
        })?;
        let base = roots
            .iter()
            .find(|(id, _)| *id == root)
            .map(|(_, path)| path.clone())
            .ok_or_else(|| LeylineError::Db(format!("root {root} vanished")))?;
        // Folders that belong to another root nested inside this one: their
        // files are that root's business.
        let nested: Vec<&PathBuf> = roots
            .iter()
            .filter(|(id, path)| *id != root && path.starts_with(&base) && *path != base)
            .map(|(_, path)| path)
            .collect();

        let (tracked, missing_elsewhere) = {
            let catalog = self.catalog();
            let tracked = catalog.tracked_files(root, &relative)?;
            let inside: HashSet<AssetId> = tracked.iter().map(|file| file.asset).collect();
            // A photograph marked missing by the synchronisation of the
            // folder it left is looked for in the one it arrived in
            // (ADR 0185 §1). Only those: one nobody found missing is not
            // this folder's business.
            let missing: Vec<TrackedFile> = catalog
                .tracked_files(root, "")?
                .into_iter()
                .filter(|file| file.is_missing && !inside.contains(&file.asset))
                .collect();
            (tracked, missing)
        };
        let mut report = SyncReport::default();

        // What the catalog believes, checked file by file.
        let mut absent: Vec<&TrackedFile> = Vec::new();
        for file in &tracked {
            match presence(&on_disk(&base, &file.relative_path)) {
                Presence::Present if file.is_missing => report.found_again.push(SyncedFile {
                    asset: file.asset,
                    relative_path: file.relative_path.clone(),
                }),
                Presence::Present => {}
                Presence::Absent => absent.push(file),
                Presence::Unreadable(reason) => report.unreadable.push(UnreadableFile {
                    relative_path: file.relative_path.clone(),
                    reason,
                }),
            }
        }

        // What the disk holds that no photograph points at.
        let referenced: HashSet<&str> = tracked.iter().map(|f| f.relative_path.as_str()).collect();
        let mut unreferenced: Vec<(String, u64)> = Vec::new();
        for path in collect_files(&folder, true)? {
            let accepted = path
                .extension()
                .and_then(|e| e.to_str())
                .and_then(|e| media_type(&e.to_ascii_lowercase()))
                .is_some();
            if !accepted || nested.iter().any(|root| path.starts_with(root)) {
                continue;
            }
            let Ok(inside) = path.strip_prefix(&base) else {
                continue;
            };
            let Some(relative_path) = inside
                .components()
                .map(|c| c.as_os_str().to_str())
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join("/"))
            else {
                continue;
            };
            if referenced.contains(relative_path.as_str()) {
                continue;
            }
            match std::fs::metadata(&path) {
                Ok(metadata) => unreferenced.push((relative_path, metadata.len())),
                Err(error) => report.unreadable.push(UnreadableFile {
                    relative_path,
                    reason: error.to_string(),
                }),
            }
        }

        // Moves: same size first, then the same bytes, and exactly one copy.
        let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
        for (index, (_, size)) in unreferenced.iter().enumerate() {
            by_size.entry(*size).or_default().push(index);
        }
        let mut hashes: HashMap<usize, Option<[u8; CHECKSUM_LEN]>> = HashMap::new();
        let mut claimed: HashSet<usize> = HashSet::new();
        let mut moves: Vec<(&TrackedFile, usize)> = Vec::new();
        let elsewhere = missing_elsewhere.iter().map(|file| (file, false));
        for (file, in_folder) in absent.into_iter().map(|file| (file, true)).chain(elsewhere) {
            let mut matches = Vec::new();
            for &index in by_size.get(&file.file_size).into_iter().flatten() {
                let hash = *hashes.entry(index).or_insert_with(|| {
                    match checksum(&on_disk(&base, &unreferenced[index].0)) {
                        Ok((hash, _)) => Some(hash),
                        Err(Skip(reason)) => {
                            report.unreadable.push(UnreadableFile {
                                relative_path: unreferenced[index].0.clone(),
                                reason,
                            });
                            None
                        }
                    }
                });
                if hash == Some(file.checksum) {
                    matches.push(index);
                }
            }
            // Marked missing and back where it was: that folder's own
            // synchronisation clears it, and this one takes nothing over.
            if !in_folder
                && !matches.is_empty()
                && !matches!(
                    presence(&on_disk(&base, &file.relative_path)),
                    Presence::Absent
                )
            {
                continue;
            }
            let synced = SyncedFile {
                asset: file.asset,
                relative_path: file.relative_path.clone(),
            };
            if let [only] = matches[..]
                && claimed.insert(only)
            {
                moves.push((file, only));
                continue;
            }
            if !matches.is_empty() {
                claimed.extend(&matches);
                report.ambiguous.push(AmbiguousMatch {
                    file: synced.clone(),
                    candidates: matches.iter().map(|&i| unreferenced[i].0.clone()).collect(),
                });
            }
            if !in_folder {
                // Not under this folder: its absence is not this report's.
                continue;
            }
            if file.is_missing {
                report.still_missing.push(synced);
            } else {
                report.marked_missing.push(synced);
            }
        }
        for (file, index) in &moves {
            report.relinked.push(RelinkedFile {
                asset: file.asset,
                from: file.relative_path.clone(),
                to: unreferenced[*index].0.clone(),
            });
        }
        report.new_files = unreferenced
            .iter()
            .enumerate()
            .filter(|(index, _)| !claimed.contains(index))
            .map(|(_, (path, _))| path.clone())
            .collect();

        if options.write {
            self.write_sync(root, &report)?;
            report.written = true;
        }
        Ok(report)
    }

    /// Records a synchronisation's conclusions, after checking the root is
    /// still there (ADR 0177 §1).
    fn write_sync(&self, root: i64, report: &SyncReport) -> Result<()> {
        let mut catalog = self.catalog_mut();
        crate::roots::location_of(&catalog, &self.inner.root, root)?;
        let mut touched = Vec::new();
        for file in &report.marked_missing {
            catalog.set_missing(file.asset, true)?;
            touched.push(file.asset);
        }
        for file in &report.found_again {
            catalog.set_missing(file.asset, false)?;
            touched.push(file.asset);
        }
        for moved in &report.relinked {
            let (folder, filename) = split_relative(&moved.to);
            let folder = catalog.ensure_folder_in(root, folder)?;
            catalog.relink_asset(moved.asset, folder, filename)?;
            touched.push(moved.asset);
        }
        drop(catalog);
        if !touched.is_empty() {
            self.emit(Event::AssetsChanged { asset_ids: touched });
        }
        Ok(())
    }
}
