//! Place names from a position, offline (ADR 0179).
//!
//! A gazetteer of GeoNames' populated places, embedded and read once, and a
//! nearest-place lookup bounded by distance. Pure: nothing here touches the
//! catalog.

use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

use leyline_core::{LeylineError, Result};

/// The gzipped gazetteer, rebuilt by `data/build-places.py` (ADR 0179 §1).
const BUNDLED: &[u8] = include_bytes!("../data/places.tsv.gz");

/// Beyond this distance no place is proposed (ADR 0179 §2).
pub const MAX_DISTANCE_KM: f64 = 25.0;

/// Mean Earth radius, in kilometres.
const EARTH_RADIUS_KM: f64 = 6371.0;

/// One populated place.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Latitude, in degrees.
    pub latitude: f64,
    /// Longitude, in degrees.
    pub longitude: f64,
    /// The place's usual name.
    pub name: String,
    /// Its first-level division (region, state, province); empty when
    /// GeoNames names none.
    pub division: String,
    /// Its country, in English.
    pub country: String,
}

/// Places indexed by one-degree cell, for a lookup that reads a handful of
/// cells rather than every place.
#[derive(Debug, Default)]
pub struct Gazetteer {
    places: Vec<Place>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

fn cell(latitude: f64, longitude: f64) -> (i32, i32) {
    // Degrees fit an i32 by far; `floor` keeps -0.5 in the cell below 0.
    #[allow(clippy::cast_possible_truncation)]
    (latitude.floor() as i32, longitude.floor() as i32)
}

/// Great-circle distance between two positions, in kilometres.
#[must_use]
pub fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lon1) = (a.0.to_radians(), a.1.to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let h = ((lat2 - lat1) / 2.0).sin().powi(2)
        + lat1.cos() * lat2.cos() * ((lon2 - lon1) / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_KM * h.sqrt().min(1.0).asin()
}

impl Gazetteer {
    /// The gazetteer embedded in the engine, decompressed on first use.
    ///
    /// Fails only if the embedded file is damaged, which a test rules out;
    /// the failure is remembered rather than retried.
    pub fn bundled() -> Result<&'static Gazetteer> {
        static GAZETTEER: OnceLock<std::result::Result<Gazetteer, String>> = OnceLock::new();
        GAZETTEER
            .get_or_init(|| {
                let mut text = String::new();
                flate2::read::GzDecoder::new(BUNDLED)
                    .read_to_string(&mut text)
                    .map_err(|e| format!("the embedded gazetteer is unreadable: {e}"))?;
                Gazetteer::parse(&text).map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| LeylineError::Db(e.clone()))
    }

    /// Reads the tab-separated format `build-places.py` writes: latitude,
    /// longitude, name, division, country.
    pub fn parse(text: &str) -> Result<Gazetteer> {
        let mut gazetteer = Gazetteer::default();
        for (number, line) in text.lines().enumerate() {
            let bad = || LeylineError::Db(format!("gazetteer line {}: {line:?}", number + 1));
            let mut fields = line.split('\t');
            let mut next = || fields.next().ok_or_else(bad);
            let latitude: f64 = next()?.parse().map_err(|_| bad())?;
            let longitude: f64 = next()?.parse().map_err(|_| bad())?;
            let place = Place {
                latitude,
                longitude,
                name: next()?.to_owned(),
                division: next()?.to_owned(),
                country: next()?.to_owned(),
            };
            gazetteer
                .cells
                .entry(cell(latitude, longitude))
                .or_default()
                .push(gazetteer.places.len());
            gazetteer.places.push(place);
        }
        Ok(gazetteer)
    }

    /// How many places it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The nearest place within [`MAX_DISTANCE_KM`], and its distance.
    #[must_use]
    pub fn nearest(&self, latitude: f64, longitude: f64) -> Option<(&Place, f64)> {
        let (row, column) = cell(latitude, longitude);
        // A degree of longitude shrinks with latitude: widen the columns
        // read so the search still covers the full distance.
        let degree_km = 111.2 * latitude.to_radians().cos().abs();
        #[allow(clippy::cast_possible_truncation)]
        let span = if degree_km < 1.0 {
            180
        } else {
            ((MAX_DISTANCE_KM / degree_km).ceil() as i32).clamp(1, 180)
        };
        let mut best: Option<(&Place, f64)> = None;
        for r in row - 1..=row + 1 {
            for offset in -span..=span {
                let c = (column + offset + 180).rem_euclid(360) - 180;
                for &index in self.cells.get(&(r, c)).into_iter().flatten() {
                    let place = &self.places[index];
                    let distance =
                        distance_km((latitude, longitude), (place.latitude, place.longitude));
                    if distance <= MAX_DISTANCE_KM && best.is_none_or(|(_, d)| distance < d) {
                        best = Some((place, distance));
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_gazetteer_reads_and_names_a_known_village() {
        let gazetteer = Gazetteer::bundled().unwrap();
        assert!(gazetteer.len() > 100_000, "{}", gazetteer.len());
        let (place, distance) = gazetteer.nearest(48.958, 3.022).unwrap();
        assert_eq!(place.name, "Changis-sur-Marne");
        assert_eq!(place.division, "Île-de-France");
        assert_eq!(place.country, "France");
        assert!(distance < 1.0, "{distance}");
    }

    #[test]
    fn nothing_is_proposed_far_from_every_place() {
        // The middle of the South Pacific.
        assert!(
            Gazetteer::bundled()
                .unwrap()
                .nearest(-40.0, -130.0)
                .is_none()
        );
    }

    #[test]
    fn the_antimeridian_is_crossed() {
        let gazetteer = Gazetteer::parse("0.0000\t179.9000\tEast\t\tKiribati\n").unwrap();
        let (place, _) = gazetteer.nearest(0.0, -179.95).unwrap();
        assert_eq!(place.name, "East");
    }

    #[test]
    fn a_malformed_line_is_refused_with_its_number() {
        let error = Gazetteer::parse("1.0\t2.0\tA\t\tB\nnot a line\n").unwrap_err();
        assert!(error.to_string().contains("line 2"), "{error}");
    }

    #[test]
    fn distances_are_great_circle() {
        // Paris to London is about 344 km.
        let d = distance_km((48.8566, 2.3522), (51.5074, -0.1278));
        assert!((d - 344.0).abs() < 2.0, "{d}");
    }
}
