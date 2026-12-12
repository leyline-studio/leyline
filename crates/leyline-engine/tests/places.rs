//! Place names from a position, offline (ADR 0179).

use leyline_catalog::{AssetDescription, NewAsset, PlacedPosition};
use leyline_core::{AssetId, MediaType, Settings};
use leyline_engine::{Library, PlaceOutcome, PlacesOptions};

fn add(library: &Library, name: &str, position: Option<(f64, f64)>) -> AssetId {
    let mut catalog = library.catalog_mut();
    let folder = catalog.ensure_folder("Trip").unwrap();
    let new = NewAsset {
        folder,
        filename: name.to_owned(),
        extension: "CR3".to_owned(),
        media_type: MediaType::Raw,
        file_size: 1,
        checksum: [name.len() as u8; 32],
        width: None,
        height: None,
        capture_date: None,
        capture_offset_minutes: None,
    };
    let asset = catalog.add_asset(&new, &Settings::default()).unwrap().asset;
    if let Some((latitude, longitude)) = position {
        catalog
            .set_position(
                asset,
                PlacedPosition {
                    latitude,
                    longitude,
                    altitude: None,
                },
                "gpx",
            )
            .unwrap();
    }
    asset
}

#[test]
fn a_dry_run_names_places_and_writing_fills_only_empty_fields() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::create(&dir.path().join("lib"), "Places").unwrap();
    let genoa = add(&library, "a.CR3", Some((44.405, 8.945)));
    let written = add(&library, "bb.CR3", Some((44.405, 8.945)));
    let at_sea = add(&library, "ccc.CR3", Some((-40.0, -130.0)));
    let nowhere = add(&library, "dddd.CR3", None);
    library
        .set_description(
            written,
            &AssetDescription {
                city: Some("Genova".into()),
                ..AssetDescription::default()
            },
        )
        .unwrap();
    let assets = [genoa, written, at_sea, nowhere];

    let dry = library
        .fill_places(&assets, &PlacesOptions::default())
        .unwrap();
    assert!(!dry.written);
    assert_eq!(dry.changed(), 2);
    assert!(matches!(dry.entries[2].1, PlaceOutcome::NothingNearby));
    assert!(matches!(dry.entries[3].1, PlaceOutcome::NoPosition));
    assert_eq!(library.catalog().description(genoa).unwrap(), None);

    let report = library
        .fill_places(
            &assets,
            &PlacesOptions {
                replace: false,
                write: true,
            },
        )
        .unwrap();
    assert!(report.written);
    let filled = library.catalog().description(genoa).unwrap().unwrap();
    assert_eq!(filled.city.as_deref(), Some("Genoa"));
    assert_eq!(filled.state.as_deref(), Some("Liguria"));
    assert_eq!(filled.country.as_deref(), Some("Italy"));
    let kept = library.catalog().description(written).unwrap().unwrap();
    assert_eq!(
        kept.city.as_deref(),
        Some("Genova"),
        "written by hand, kept"
    );
    assert_eq!(kept.country.as_deref(), Some("Italy"));

    let again = library
        .fill_places(&assets, &PlacesOptions::default())
        .unwrap();
    assert_eq!(again.changed(), 0, "a second run has nothing left to fill");
}
