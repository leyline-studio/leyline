//! The catalog half of synchronising a folder (ADR 0177).
//!
//! Reads what the catalog believes is under a folder, and records the three
//! things a synchronisation may conclude: a file is missing, a file is back,
//! a file has moved. Looking at the disk is the engine's job; nothing here
//! touches a file.

use leyline_core::{AssetId, FolderId, LeylineError, Result};
use rusqlite::OptionalExtension;

use crate::{CHECKSUM_LEN, Catalog, db_err};

/// One photograph under a synchronised folder, as the catalog knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedFile {
    /// The photograph.
    pub asset: AssetId,
    /// Its path within its root, forward-slashed.
    pub relative_path: String,
    /// Its size in bytes when it was imported.
    pub file_size: u64,
    /// The BLAKE3 of its bytes when it was imported.
    pub checksum: [u8; CHECKSUM_LEN],
    /// Whether it is currently marked missing.
    pub is_missing: bool,
}

impl Catalog {
    /// Every photograph in `root` whose folder is `relative_path` or lies
    /// under it, ordered by path.
    ///
    /// The empty path is the whole root. Matching is by path segment, so
    /// `2019` does not take in `2019-bis`.
    pub fn tracked_files(&self, root: i64, relative_path: &str) -> Result<Vec<TrackedFile>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT a.id, f.relative_path, a.filename, a.file_size, a.checksum, a.is_missing
                 FROM assets a JOIN folders f ON f.id = a.folder_id
                 WHERE f.root_id = ?1
                   AND (?2 = '' OR f.relative_path = ?2
                        OR substr(f.relative_path, 1, length(?2) + 1) = ?2 || '/')
                 ORDER BY f.relative_path, a.filename",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(rusqlite::params![root, relative_path], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Vec<u8>>(4)?,
                    row.get::<_, bool>(5)?,
                ))
            })
            .map_err(db_err)?;
        let mut files = Vec::new();
        for row in rows {
            let (id, folder, filename, size, checksum, is_missing) = row.map_err(db_err)?;
            let asset = AssetId::new(id);
            let checksum = checksum
                .try_into()
                .map_err(|_| LeylineError::Db(format!("asset {asset} has a malformed checksum")))?;
            let relative_path = if folder.is_empty() {
                filename
            } else {
                format!("{folder}/{filename}")
            };
            files.push(TrackedFile {
                asset,
                relative_path,
                file_size: u64::try_from(size).unwrap_or_default(),
                checksum,
                is_missing,
            });
        }
        Ok(files)
    }

    /// Marks a photograph missing, or clears the mark (ADR 0177 §2).
    ///
    /// Never called because a root is offline: the engine refuses to
    /// synchronise an offline root before it reads anything (ADR 0085 §5).
    pub fn set_missing(&mut self, asset: AssetId, missing: bool) -> Result<()> {
        self.ensure_writable()?;
        let changed = self
            .conn
            .execute(
                "UPDATE assets SET is_missing = ?2 WHERE id = ?1",
                rusqlite::params![asset.get(), missing],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(LeylineError::AssetMissing(asset));
        }
        Ok(())
    }

    /// Records that a photograph's file now lives at `filename` in `folder`,
    /// and clears its missing mark (ADR 0177 §3).
    ///
    /// The catalog half only: the file was moved by somebody else, and the
    /// caller has checked its bytes. The searchable filename follows, as it
    /// does for a rename.
    pub fn relink_asset(&mut self, asset: AssetId, folder: FolderId, filename: &str) -> Result<()> {
        self.ensure_writable()?;
        let extension = std::path::Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let changed = self
            .conn
            .execute(
                "UPDATE assets SET folder_id = ?2, filename = ?3, extension = ?4, is_missing = 0
                 WHERE id = ?1",
                rusqlite::params![asset.get(), folder.get(), filename, extension],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(LeylineError::AssetMissing(asset));
        }
        self.conn
            .execute(
                "UPDATE search_index SET filename = ?2 WHERE asset_id = ?1",
                rusqlite::params![asset.get(), filename],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Whether a photograph is marked missing.
    pub fn is_missing(&self, asset: AssetId) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT is_missing FROM assets WHERE id = ?1",
                [asset.get()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?
            .ok_or(LeylineError::AssetMissing(asset))
    }
}
