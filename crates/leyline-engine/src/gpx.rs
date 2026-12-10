//! GPX tracks and where a photograph was along one (ADR 0176 §1, §3).
//!
//! Pure: no catalog, no file. [`crate::Library::geotag`] does the reading
//! and the writing around it.

use leyline_catalog::PlacedPosition;

/// Two points further apart than this are a gap: nothing is interpolated
/// across it (ADR 0176 §3).
pub const MAX_INTERPOLATION_GAP_MS: i64 = 5 * 60 * 1000;
/// Outside an interpolable stretch, the nearest point is used only this
/// close in time (ADR 0176 §3).
pub const MAX_NEAREST_DISTANCE_MS: i64 = 60 * 1000;

/// One timed position of a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    /// UTC epoch milliseconds.
    pub time: i64,
    /// Decimal degrees.
    pub latitude: f64,
    /// Decimal degrees.
    pub longitude: f64,
    /// Metres, when the file had one.
    pub altitude: Option<f64>,
}

/// The timed points of a GPX file, sorted by time.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    points: Vec<TrackPoint>,
}

/// Why a text is not a track.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GpxError {
    /// Not well-formed XML.
    #[error("not XML: {0}")]
    Xml(String),
    /// The root element is not `<gpx>`.
    #[error("not a GPX file: the root element is <{0}>")]
    NotGpx(String),
    /// No point carries a time, so nothing can be matched.
    #[error("the file has no timed point")]
    NoTimedPoint,
}

/// How a position was found on the track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackMatch {
    /// Between two points close enough in time.
    Interpolated,
    /// On the nearest point, within [`MAX_NEAREST_DISTANCE_MS`].
    Nearest,
}

/// Reads every timed `trkpt`, `rtept` and `wpt` of a GPX 1.0 or 1.1 file.
pub fn parse_gpx(text: &str) -> Result<Track, GpxError> {
    let document = roxmltree::Document::parse(text).map_err(|e| GpxError::Xml(e.to_string()))?;
    let root = document.root_element();
    if root.tag_name().name() != "gpx" {
        return Err(GpxError::NotGpx(root.tag_name().name().to_owned()));
    }
    let mut points = Vec::new();
    for node in root.descendants() {
        if !matches!(node.tag_name().name(), "trkpt" | "rtept" | "wpt") {
            continue;
        }
        let coordinate = |name: &str, limit: f64| {
            node.attribute(name)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite() && v.abs() <= limit)
        };
        let (Some(latitude), Some(longitude)) = (coordinate("lat", 90.0), coordinate("lon", 180.0))
        else {
            continue;
        };
        let child = |name: &str| {
            node.children()
                .find(|c| c.tag_name().name() == name)
                .and_then(|c| c.text())
        };
        let Some(time) = child("time").and_then(parse_time) else {
            continue;
        };
        let altitude = child("ele")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite());
        points.push(TrackPoint {
            time,
            latitude,
            longitude,
            altitude,
        });
    }
    if points.is_empty() {
        return Err(GpxError::NoTimedPoint);
    }
    points.sort_by_key(|p| p.time);
    Ok(Track { points })
}

/// An ISO 8601 date-time as GPX writes it (`2024-06-01T10:20:30Z`, with
/// optional fractional seconds and `±HH:MM`), to UTC epoch milliseconds. A
/// time without a zone is UTC, as the GPX schema requires.
fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let number = |s: &str| -> Option<i64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let (date, rest) = text.split_once('T')?;
    let mut date_parts = date.splitn(3, '-');
    let year = number(date_parts.next()?)?;
    let month = u8::try_from(number(date_parts.next()?)?).ok()?;
    let day = u8::try_from(number(date_parts.next()?)?).ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // The zone: `Z`, `±HH:MM`, `±HHMM`, or none.
    let (clock, offset_minutes) = if let Some(clock) = rest.strip_suffix('Z') {
        (clock, 0)
    } else if let Some(at) = rest.rfind(['+', '-']) {
        let (clock, zone) = rest.split_at(at);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let digits = zone[1..].replace(':', "");
        if digits.len() != 4 {
            return None;
        }
        let hours = number(&digits[..2])?;
        let minutes = number(&digits[2..])?;
        (clock, sign * (hours * 60 + minutes))
    } else {
        (rest, 0)
    };
    let (whole, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let mut clock_parts = whole.splitn(3, ':');
    let hour = number(clock_parts.next()?)?;
    let minute = number(clock_parts.next()?)?;
    let second = number(clock_parts.next()?)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let millis = if fraction.is_empty() {
        0
    } else {
        let digits: String = fraction.chars().take(3).collect();
        let value = number(&digits)?;
        value * 10_i64.pow(3 - u32::try_from(digits.len()).ok()?)
    };
    let days = crate::exif::days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    Some(seconds * 1_000 + millis)
}

/// A UTC offset as a photographer types it: `+02:00`, `-0330`, `+5`. The
/// sign is required, so that "2" is never read as either direction. Minutes
/// east of UTC.
#[must_use]
pub fn parse_utc_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'+') => (1, &text[1..]),
        Some(b'-') => (-1, &text[1..]),
        _ => return None,
    };
    let (hours, minutes) = match rest.split_once(':') {
        Some(parts) => parts,
        None if rest.len() == 4 => rest.split_at(2),
        None => (rest, "0"),
    };
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    ((0..=14).contains(&hours) && (0..60).contains(&minutes))
        .then_some(sign * (hours * 60 + minutes))
}

impl Track {
    /// The timed points, sorted by time.
    #[must_use]
    pub fn points(&self) -> &[TrackPoint] {
        &self.points
    }

    /// Where the track was at `instant` (UTC epoch milliseconds), by the
    /// rules of ADR 0176 §3, or nothing.
    #[must_use]
    pub fn position_at(&self, instant: i64) -> Option<(PlacedPosition, TrackMatch)> {
        let after = self.points.partition_point(|p| p.time <= instant);
        let before = after.checked_sub(1).map(|i| self.points[i]);
        let next = self.points.get(after).copied();
        if let Some(before) = before
            && before.time == instant
        {
            return Some((placed(&before), TrackMatch::Interpolated));
        }
        if let (Some(a), Some(b)) = (before, next)
            && b.time - a.time <= MAX_INTERPOLATION_GAP_MS
        {
            // `b.time > instant > a.time`, so the span is never zero.
            #[allow(clippy::cast_precision_loss)]
            let share = (instant - a.time) as f64 / (b.time - a.time) as f64;
            let between = |x: f64, y: f64| x + (y - x) * share;
            return Some((
                PlacedPosition {
                    latitude: between(a.latitude, b.latitude),
                    longitude: between(a.longitude, b.longitude),
                    altitude: a.altitude.zip(b.altitude).map(|(x, y)| between(x, y)),
                },
                TrackMatch::Interpolated,
            ));
        }
        [before, next]
            .into_iter()
            .flatten()
            .map(|p| ((p.time - instant).abs(), p))
            .filter(|(distance, _)| *distance <= MAX_NEAREST_DISTANCE_MS)
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, p)| (placed(&p), TrackMatch::Nearest))
    }
}

fn placed(point: &TrackPoint) -> PlacedPosition {
    PlacedPosition {
        latitude: point.latitude,
        longitude: point.longitude,
        altitude: point.altitude,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="test" xmlns="http://www.topografix.com/GPX/1/1">
  <trk><trkseg>
    <trkpt lat="44.40" lon="8.90"><ele>10</ele><time>2024-06-01T10:00:00Z</time></trkpt>
    <trkpt lat="44.42" lon="8.94"><ele>30</ele><time>2024-06-01T10:02:00Z</time></trkpt>
    <trkpt lat="44.50" lon="9.00"><time>2024-06-01T11:00:00Z</time></trkpt>
    <trkpt lat="1" lon="1"></trkpt>
  </trkseg></trk>
</gpx>"#;

    fn at(h: i64, m: i64, s: i64) -> i64 {
        parse_time("2024-06-01T00:00:00Z").unwrap() + ((h * 60 + m) * 60 + s) * 1000
    }

    #[test]
    fn times_are_read_in_every_shape_gpx_writes() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("1970-01-01T00:00:01.5Z"), Some(1_500));
        assert_eq!(parse_time("1970-01-01T02:00:00+02:00"), Some(0));
        assert_eq!(parse_time("1970-01-01T00:00:00-0100"), Some(3_600_000));
        assert_eq!(parse_time("1970-01-01T00:00:00"), Some(0));
        assert_eq!(parse_time("1970-13-01T00:00:00Z"), None);
        assert_eq!(parse_time("yesterday"), None);
    }

    #[test]
    fn offsets_are_read_in_the_usual_shapes() {
        assert_eq!(parse_utc_offset("+02:00"), Some(120));
        assert_eq!(parse_utc_offset("-0330"), Some(-210));
        assert_eq!(parse_utc_offset("+5"), Some(300));
        assert_eq!(parse_utc_offset("02:00"), None);
        assert_eq!(parse_utc_offset("+25:00"), None);
    }

    #[test]
    fn untimed_points_are_dropped_and_the_rest_sorted() {
        let track = parse_gpx(GPX).unwrap();
        assert_eq!(track.points().len(), 3);
        assert!(track.points().windows(2).all(|w| w[0].time <= w[1].time));
        assert_eq!(parse_gpx("<gpx/>"), Err(GpxError::NoTimedPoint));
        assert!(matches!(parse_gpx("<kml/>"), Err(GpxError::NotGpx(_))));
        assert!(matches!(parse_gpx("not xml"), Err(GpxError::Xml(_))));
    }

    #[test]
    fn a_photo_between_close_points_is_interpolated() {
        let track = parse_gpx(GPX).unwrap();
        let (position, how) = track.position_at(at(10, 1, 0)).unwrap();
        assert_eq!(how, TrackMatch::Interpolated);
        assert!((position.latitude - 44.41).abs() < 1e-9);
        assert!((position.longitude - 8.92).abs() < 1e-9);
        assert_eq!(position.altitude, Some(20.0));
    }

    #[test]
    fn across_a_gap_only_a_close_point_answers() {
        let track = parse_gpx(GPX).unwrap();
        let (position, how) = track.position_at(at(10, 2, 45)).unwrap();
        assert_eq!(how, TrackMatch::Nearest);
        assert!((position.latitude - 44.42).abs() < 1e-9);
        assert_eq!(track.position_at(at(10, 30, 0)), None, "mid-gap");
        assert_eq!(track.position_at(at(9, 58, 0)), None, "before the start");
        assert!(
            track.position_at(at(11, 0, 30)).is_some(),
            "just after the end"
        );
    }
}
