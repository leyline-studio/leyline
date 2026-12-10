//! Positions placed on photographs from a GPX track (ADR 0176 §4).
//!
//! `metadata.gps_*` is what the file said, replaced at every re-read; a
//! position placed from a track lives here so that no re-read can erase it.
//! Where both exist, the placed one wins and the EXIF one stays answerable.

use leyline_core::{AssetId, LeylineError, Result};
use rusqlite::OptionalExtension;

use crate::{Catalog, db_err, now_ms};

/// A position placed on a photograph rather than read from its file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedPosition {
    /// Decimal degrees, [-90, 90].
    pub latitude: f64,
    /// Decimal degrees, [-180, 180].
    pub longitude: f64,
    /// Metres, when the source had one.
    pub altitude: Option<f64>,
}

impl Catalog {
    /// Places a position on an asset, replacing a placed one. The EXIF
    /// position in `metadata` is not touched. `source` names where the
    /// position came from (`gpx`).
    pub fn set_position(
        &mut self,
        asset: AssetId,
        position: PlacedPosition,
        source: &str,
    ) -> Result<()> {
        self.ensure_writable()?;
        if !(-90.0..=90.0).contains(&position.latitude)
            || !(-180.0..=180.0).contains(&position.longitude)
        {
            return Err(LeylineError::InvalidSettings(format!(
                "position out of range: {}, {}",
                position.latitude, position.longitude
            )));
        }
        let tx = self.conn.transaction().map_err(db_err)?;
        tx.query_row("SELECT 1 FROM assets WHERE id = ?1", [asset.get()], |_| {
            Ok(())
        })
        .optional()
        .map_err(db_err)?
        .ok_or(LeylineError::AssetMissing(asset))?;
        tx.execute(
            "INSERT INTO asset_positions
                 (asset_id, latitude, longitude, altitude, source, placed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(asset_id) DO UPDATE SET
                 latitude = excluded.latitude, longitude = excluded.longitude,
                 altitude = excluded.altitude, source = excluded.source,
                 placed_at = excluded.placed_at",
            rusqlite::params![
                asset.get(),
                position.latitude,
                position.longitude,
                position.altitude,
                source,
                now_ms(),
            ],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)
    }

    /// The position placed on an asset, if any.
    pub fn placed_position(&self, asset: AssetId) -> Result<Option<PlacedPosition>> {
        self.conn
            .query_row(
                "SELECT latitude, longitude, altitude FROM asset_positions WHERE asset_id = ?1",
                [asset.get()],
                |row| {
                    Ok(PlacedPosition {
                        latitude: row.get(0)?,
                        longitude: row.get(1)?,
                        altitude: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// Removes placed positions; the EXIF ones come back into view. Returns
    /// how many assets had one.
    pub fn clear_positions(&mut self, assets: &[AssetId]) -> Result<usize> {
        self.ensure_writable()?;
        let tx = self.conn.transaction().map_err(db_err)?;
        let mut cleared = 0;
        for asset in assets {
            cleared += tx
                .execute(
                    "DELETE FROM asset_positions WHERE asset_id = ?1",
                    [asset.get()],
                )
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(cleared)
    }
}
