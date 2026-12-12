//! SQLite catalog: libraries, assets, versions and revisions.
//!
//! This crate owns `catalog.db`: opening and creating it, applying the
//! per-connection configuration (`docs/catalog.md` §6) and the incremental
//! `user_version` migrations (§34). The catalog is an implementation detail of
//! the engine, never a public interface (`docs/engine-api.md` §14): clients go
//! through `leyline-sdk`.

// ADR 0152: no panic on a production path.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
#![forbid(unsafe_code)]

mod assets;
mod collections;
mod connection;
mod contact_sheets;
mod derived;
mod descriptions;
mod details;
mod exports;
mod folders;
mod grid;
mod justify;
mod keyword_list;
mod keywords;
mod map;
mod metadata;
mod migrations;
mod pairs;
mod positions;
mod presets;
mod previews;
mod prints;
mod revisions;
mod roots;
mod search;
mod sync;
mod tree;
mod versions;

pub use assets::{CHECKSUM_LEN, DeletedAssets, NewAsset, RegisteredAsset};
pub use collections::{CollectionNode, RatingRule, SmartRules};
pub use contact_sheets::ContactSheetPreset;
pub use descriptions::AssetDescription;
pub use details::AssetDetails;
pub use exports::{ExportPreset, ExportProvenance, ExportRecord};
pub use folders::FolderNode;
pub use grid::{GRID_COLUMNS, GridItem, GridQuery, GridShape, ShotRange, Sort};
pub use justify::{
    JustifiedCell, JustifiedLayout, JustifiedRow, JustifyFrame, justify, step_vertical,
};
pub use keyword_list::{KeywordList, KeywordListError, parse_keyword_list, write_keyword_list};
pub use keywords::KeywordNode;
pub use map::MapPin;
pub use metadata::{CameraInfo, LensInfo, Metadata, Rational, ShotFacets, gps_fix};
pub use pairs::Pairing;
pub use positions::PlacedPosition;
pub use presets::{Preset, PresetFolder};
pub use previews::{NewPreview, PreviewRow};
pub use prints::PrintPreset;
pub use revisions::{Amendment, RevisionRow};
pub use roots::{LIBRARY_ROOT, Root};
pub use sync::TrackedFile;
pub use versions::VersionInfo;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OpenFlags};

use leyline_core::{LeylineError, Result, RevisionOrigin};

/// Identity row of a library (`docs/catalog.md` §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryInfo {
    /// Stable unique identifier of the library.
    pub uuid: String,
    /// Human-readable library name.
    pub name: String,
    /// Creation time, UTC Unix epoch milliseconds.
    pub created_at: i64,
    /// Last update time, UTC Unix epoch milliseconds.
    pub updated_at: i64,
}

/// An open `catalog.db` connection, configured and migrated.
#[derive(Debug)]
pub struct Catalog {
    conn: Connection,
    read_only: bool,
    /// Stamped on every revision this handle writes (ADR 0154 §6).
    origin: Option<RevisionOrigin>,
}

impl Catalog {
    /// The schema version this crate produces and supports.
    pub const SCHEMA_VERSION: u32 = migrations::SCHEMA_VERSION;

    /// Creates a new catalog at `path` (the `catalog.db` file itself) and
    /// inserts the single `library` row. Fails if the file already exists.
    pub fn create(path: &Path, name: &str) -> Result<Catalog> {
        if path.exists() {
            return Err(LeylineError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("a catalog already exists at {}", path.display()),
            )));
        }
        let mut conn = Connection::open(path).map_err(db_err)?;
        connection::configure(&conn)?;
        migrations::migrate(&mut conn)?;

        let now = now_ms();
        // The library row and root 1 are one fact written twice, so they are
        // written together and share a uuid (ADR 0085 §3). A migrated catalog
        // gets the same invariant from SCHEMA_V9, which reads the uuid the
        // library already had; a fresh one cannot, because the migration runs
        // before this insert and finds `library` empty.
        let uuid = uuid::Uuid::new_v4().to_string();
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "INSERT INTO library (uuid, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            rusqlite::params![uuid, name, now],
        )
        .map_err(db_err)?;
        tx.execute(
            "INSERT INTO roots (id, uuid, name, created_at) VALUES (1, ?1, ?2, ?3)",
            rusqlite::params![uuid, name, now],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;

        Ok(Catalog {
            conn,
            read_only: false,
            origin: None,
        })
    }

    /// Opens an existing catalog and applies any pending migration.
    ///
    /// A catalog written by a newer engine is refused with
    /// [`LeylineError::NewerCatalog`]: use [`Catalog::open_read_only`] instead.
    pub fn open(path: &Path) -> Result<Catalog> {
        if !path.is_file() {
            return Err(LeylineError::LibraryNotFound(path.to_owned()));
        }
        let mut conn = Connection::open(path).map_err(db_err)?;
        connection::configure(&conn)?;

        let found = migrations::user_version(&conn)?;
        if found > Self::SCHEMA_VERSION {
            return Err(LeylineError::NewerCatalog {
                found,
                supported: Self::SCHEMA_VERSION,
            });
        }
        // Once, before the first migration — not once per migration: what a
        // restore wants back is the state before the update, not a halfway
        // one (ADR 0077 §4).
        if found < Self::SCHEMA_VERSION {
            snapshot_before_migration(&conn, path, found)?;
        }
        migrations::migrate(&mut conn)?;

        Ok(Catalog {
            conn,
            read_only: false,
            origin: None,
        })
    }

    /// Opens an existing catalog without any write access.
    ///
    /// Accepts catalogs newer than [`Catalog::SCHEMA_VERSION`]: a newer schema
    /// is readable but must never be modified (`docs/pipeline.md` §3.4).
    pub fn open_read_only(path: &Path) -> Result<Catalog> {
        if !path.is_file() {
            return Err(LeylineError::LibraryNotFound(path.to_owned()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        connection::configure(&conn)?;

        Ok(Catalog {
            conn,
            read_only: true,
            origin: None,
        })
    }

    /// Returns the schema version (`PRAGMA user_version`) of the open catalog.
    pub fn user_version(&self) -> Result<u32> {
        migrations::user_version(&self.conn)
    }

    /// Declares which program holds this handle (ADR 0154 §6): every revision
    /// written from now on records it. A handle that never declares one
    /// writes revisions of unknown origin.
    pub fn declare_origin(&mut self, origin: RevisionOrigin) {
        self.origin = Some(origin);
    }

    /// The origin this handle stamps on the revisions it writes.
    pub fn origin(&self) -> Option<&RevisionOrigin> {
        self.origin.as_ref()
    }

    /// Whether this handle was opened without write access.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Refuses write operations on a read-only handle with a clear error,
    /// before SQLite would.
    fn ensure_writable(&self) -> Result<()> {
        if self.read_only {
            Err(LeylineError::Db(
                "catalog opened read-only; writes are refused".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    /// Reads the single `library` identity row.
    pub fn library(&self) -> Result<LibraryInfo> {
        self.conn
            .query_row(
                "SELECT uuid, name, created_at, updated_at FROM library",
                [],
                |row| {
                    Ok(LibraryInfo {
                        uuid: row.get("uuid")?,
                        name: row.get("name")?,
                        created_at: row.get("created_at")?,
                        updated_at: row.get("updated_at")?,
                    })
                },
            )
            .map_err(db_err)
    }

    /// The underlying SQLite connection.
    ///
    /// For use by the engine crates only: the catalog schema is not a public
    /// interface (`docs/engine-api.md` §14).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

/// Snapshots the catalog into the library's `Backups/` before an
/// irreversible migration ([ADR 0077](../../../docs/adr/0077-application-updates.md) §4).
///
/// Migrations have no down script, and [`Catalog::open`] refuses a catalog
/// newer than this build — so once a newer Leyline has migrated a library,
/// the older one can no longer open it. With updates a click away that
/// sequence becomes reachable by accident, and this file is what it takes to
/// come back from it.
///
/// **A snapshot, not a file copy.** Connections run in WAL mode
/// (`connection::configure`), so committed pages may still live in
/// `catalog.db-wal` rather than in `catalog.db`: copying the one file could
/// silently produce a backup missing the most recent work. `VACUUM INTO`
/// asks SQLite itself for a consistent single-file image of the whole
/// database, which is the thing worth keeping.
///
/// The destination is `<library>/Backups/`, the directory every library has
/// carried since ADR 0010 (`docs/catalog.md` §3) without anything ever
/// writing to it. The file is named for the schema version being *left*, so a
/// restore is unambiguous about what it restores to.
fn snapshot_before_migration(conn: &Connection, path: &Path, from: u32) -> Result<()> {
    let backups = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("Backups");
    std::fs::create_dir_all(&backups).map_err(LeylineError::Io)?;

    // `VACUUM INTO` refuses to overwrite. Replacing a same-version snapshot is
    // right: it is the state before *this* migration that a restore wants, and
    // an older snapshot of the same schema is strictly staler work.
    let destination = backups.join(format!("catalog-schema-{from}.db"));
    if destination.exists() {
        std::fs::remove_file(&destination).map_err(LeylineError::Io)?;
    }
    conn.execute("VACUUM INTO ?1", [destination.to_string_lossy().as_ref()])
        .map_err(db_err)?;
    Ok(())
}

/// Maps a SQLite error to the platform error type.
fn db_err(error: rusqlite::Error) -> LeylineError {
    match &error {
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(e.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) =>
        {
            LeylineError::LibraryLocked
        }
        _ => LeylineError::Db(error.to_string()),
    }
}

/// Current time as UTC Unix epoch milliseconds (`docs/catalog.md` §7).
fn now_ms() -> i64 {
    epoch_ms(SystemTime::now())
}

/// Milliseconds from the Unix epoch, negative before it. A clock set before
/// 1970 is a wrong setting, not a reason to stop (ADR 0152 §1): the date is
/// stored as the clock gives it, and saturates far beyond any real date.
fn epoch_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::epoch_ms;

    #[test]
    fn a_clock_before_1970_gives_a_negative_date() {
        assert_eq!(epoch_ms(UNIX_EPOCH + Duration::from_millis(1_500)), 1_500);
        assert_eq!(epoch_ms(UNIX_EPOCH - Duration::from_millis(1_500)), -1_500);
        assert_eq!(epoch_ms(UNIX_EPOCH), 0);
        assert!(epoch_ms(SystemTime::now()) > 0);
    }
}
