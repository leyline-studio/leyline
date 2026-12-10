//! Placing photographs on a GPX track (ADR 0176).

use leyline_catalog::{PlacedPosition, gps_fix};

use super::*;
use crate::gpx::{Track, TrackMatch};

/// What [`Library::geotag`] is asked to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GeotagOptions {
    /// The camera clock's offset from UTC, in minutes, for photographs whose
    /// file did not record one (ADR 0176 §2). `None` reads their clock as UTC.
    pub camera_offset_minutes: Option<i32>,
    /// Place photographs that already have a position too. The EXIF
    /// position is never erased (ADR 0176 §4).
    pub replace: bool,
    /// Write. Without it the call only reports (ADR 0176 §5).
    pub write: bool,
}

/// What happened, or would happen, to one photograph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GeotagOutcome {
    /// Placed on the track (or would be, in a dry run).
    Placed(PlacedPosition, TrackMatch),
    /// It already had a position and replacing was not asked for.
    AlreadyPlaced,
    /// No capture time: nothing to match.
    Undated,
    /// Its time falls in a gap or outside the track.
    OutsideTrack,
}

/// The report of [`Library::geotag`], one line per photograph asked about.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeotagReport {
    /// Each photograph and its outcome, in the order given.
    pub entries: Vec<(AssetId, GeotagOutcome)>,
    /// Placed photographs whose clock was read as UTC because neither the
    /// file nor the caller gave an offset (ADR 0176 §2).
    pub clock_read_as_utc: usize,
    /// Whether the positions were written.
    pub written: bool,
}

impl GeotagReport {
    /// How many photographs were placed (or would be).
    #[must_use]
    pub fn placed(&self) -> usize {
        self.count(|o| matches!(o, GeotagOutcome::Placed(..)))
    }

    /// How many photographs carry the given outcome kind.
    #[must_use]
    pub fn count(&self, kind: impl Fn(&GeotagOutcome) -> bool) -> usize {
        self.entries.iter().filter(|(_, o)| kind(o)).count()
    }
}

/// The source name stored with a position placed from a track.
const GPX_SOURCE: &str = "gpx";

impl Library {
    /// Places `assets` on `track` (ADR 0176 §2–§5). Writes only with
    /// `options.write`; a position the file recorded is never erased.
    pub fn geotag(
        &self,
        assets: &[AssetId],
        track: &Track,
        options: &GeotagOptions,
    ) -> Result<GeotagReport> {
        let mut report = GeotagReport {
            written: options.write,
            ..GeotagReport::default()
        };
        {
            let catalog = self.catalog();
            for &asset in assets {
                let outcome = {
                    let has_position = catalog.placed_position(asset)?.is_some()
                        || catalog
                            .metadata(asset)?
                            .and_then(|m| gps_fix(m.gps_latitude, m.gps_longitude))
                            .is_some();
                    let (capture, recorded_offset) = catalog.capture_moment(asset)?;
                    if has_position && !options.replace {
                        GeotagOutcome::AlreadyPlaced
                    } else if let Some(capture) = capture {
                        // With a recorded offset the stored value is the UTC
                        // instant; without, it is the wall clock read as UTC
                        // (`docs/catalog.md` §9).
                        let offset = match recorded_offset {
                            Some(_) => 0,
                            None => options.camera_offset_minutes.unwrap_or(0),
                        };
                        let instant = capture - i64::from(offset) * 60_000;
                        match track.position_at(instant) {
                            Some((position, how)) => {
                                if recorded_offset.is_none()
                                    && options.camera_offset_minutes.is_none()
                                {
                                    report.clock_read_as_utc += 1;
                                }
                                GeotagOutcome::Placed(position, how)
                            }
                            None => GeotagOutcome::OutsideTrack,
                        }
                    } else {
                        GeotagOutcome::Undated
                    }
                };
                report.entries.push((asset, outcome));
            }
        }
        if options.write {
            let mut catalog = self.catalog_mut();
            for (asset, outcome) in &report.entries {
                if let GeotagOutcome::Placed(position, _) = outcome {
                    catalog.set_position(*asset, *position, GPX_SOURCE)?;
                }
            }
        }
        Ok(report)
    }

    /// Removes the positions placed on `assets`; what their files recorded
    /// comes back into view (ADR 0176 §4). Returns how many had one.
    pub fn clear_positions(&self, assets: &[AssetId]) -> Result<usize> {
        self.catalog_mut().clear_positions(assets)
    }
}
