//! Filling city, state and country from a photograph's position (ADR 0179).

use leyline_catalog::{AssetDescription, gps_fix};

use super::*;
use crate::places::{Gazetteer, Place};

/// What [`Library::fill_places`] is asked to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlacesOptions {
    /// Overwrite city, state and country already written. Without it only
    /// empty fields are filled (ADR 0179 §4).
    pub replace: bool,
    /// Write. Without it the call only reports (ADR 0179 §5).
    pub write: bool,
}

/// What happened, or would happen, to one photograph.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaceOutcome {
    /// The nearest place, its distance in kilometres, and whether any field
    /// was (or would be) written.
    Named {
        /// The place found.
        place: Place,
        /// How far it is from the photograph's position.
        distance_km: f64,
        /// Whether at least one field changes.
        changes: bool,
    },
    /// Neither a placed nor an EXIF position.
    NoPosition,
    /// No place within the distance limit.
    NothingNearby,
}

/// The report of [`Library::fill_places`], one line per photograph asked
/// about.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlacesReport {
    /// Each photograph and its outcome, in the order given.
    pub entries: Vec<(AssetId, PlaceOutcome)>,
    /// Whether the catalog was written.
    pub written: bool,
}

impl PlacesReport {
    /// How many photographs have (or would have) a field written.
    #[must_use]
    pub fn changed(&self) -> usize {
        self.count(|o| matches!(o, PlaceOutcome::Named { changes: true, .. }))
    }

    /// How many entries match `kind`.
    pub fn count(&self, kind: impl Fn(&PlaceOutcome) -> bool) -> usize {
        self.entries.iter().filter(|(_, o)| kind(o)).count()
    }
}

/// `description` with the place written into it: empty fields only, unless
/// `replace`. An empty division writes no state.
fn with_place(description: &AssetDescription, place: &Place, replace: bool) -> AssetDescription {
    let fill = |current: &Option<String>, value: &str| {
        if value.is_empty() || (current.is_some() && !replace) {
            current.clone()
        } else {
            Some(value.to_owned())
        }
    };
    AssetDescription {
        city: fill(&description.city, &place.name),
        state: fill(&description.state, &place.division),
        country: fill(&description.country, &place.country),
        ..description.clone()
    }
}

impl Library {
    /// Names where each photograph was taken from its position (ADR 0179).
    ///
    /// The placed position wins over the EXIF one. The nearest populated
    /// place within 25 km fills the authored city, state and country; fields
    /// already written are kept unless `options.replace`. Writes only when
    /// `options.write`, and never into a file.
    pub fn fill_places(&self, assets: &[AssetId], options: &PlacesOptions) -> Result<PlacesReport> {
        let gazetteer = Gazetteer::bundled()?;
        let mut report = PlacesReport {
            written: options.write,
            ..PlacesReport::default()
        };
        let mut updates = Vec::new();
        {
            let catalog = self.catalog();
            for &asset in assets {
                let position = match catalog.placed_position(asset)? {
                    Some(placed) => Some((placed.latitude, placed.longitude)),
                    None => catalog
                        .metadata(asset)?
                        .and_then(|m| gps_fix(m.gps_latitude, m.gps_longitude)),
                };
                let outcome = match position {
                    None => PlaceOutcome::NoPosition,
                    Some((latitude, longitude)) => match gazetteer.nearest(latitude, longitude) {
                        None => PlaceOutcome::NothingNearby,
                        Some((place, distance_km)) => {
                            let current = catalog.description(asset)?.unwrap_or_default();
                            let next = with_place(&current, place, options.replace);
                            let changes = next != current;
                            if changes {
                                updates.push((asset, next));
                            }
                            PlaceOutcome::Named {
                                place: place.clone(),
                                distance_km,
                                changes,
                            }
                        }
                    },
                };
                report.entries.push((asset, outcome));
            }
        }
        if options.write && !updates.is_empty() {
            let mut catalog = self.catalog_mut();
            for (asset, description) in &updates {
                catalog.set_description(*asset, description)?;
            }
            drop(catalog);
            self.emit(Event::AssetsChanged {
                asset_ids: updates.iter().map(|(asset, _)| *asset).collect(),
            });
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Place {
        Place {
            latitude: 44.4,
            longitude: 8.9,
            name: "Genoa".into(),
            division: "Liguria".into(),
            country: "Italy".into(),
        }
    }

    #[test]
    fn only_empty_fields_are_filled_unless_replacing() {
        let written = AssetDescription {
            city: Some("Genova".into()),
            ..AssetDescription::default()
        };
        let kept = with_place(&written, &place(), false);
        assert_eq!(kept.city.as_deref(), Some("Genova"));
        assert_eq!(kept.state.as_deref(), Some("Liguria"));
        assert_eq!(kept.country.as_deref(), Some("Italy"));

        let replaced = with_place(&written, &place(), true);
        assert_eq!(replaced.city.as_deref(), Some("Genoa"));
    }

    #[test]
    fn a_place_without_a_division_writes_no_state() {
        let mut nowhere = place();
        nowhere.division.clear();
        let filled = with_place(&AssetDescription::default(), &nowhere, true);
        assert_eq!(filled.state, None);
    }
}
