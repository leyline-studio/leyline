//! Placing photographs on a GPX track (ADR 0176).

use leyline_catalog::{Metadata, NewAsset, PlacedPosition};
use leyline_core::{AssetId, MediaType, Settings};
use leyline_engine::gpx::parse_gpx;
use leyline_engine::{GeotagOptions, GeotagOutcome, Library};

const TRACK: &str = r#"<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1"><trk><trkseg>
<trkpt lat="44.40" lon="8.90"><time>2024-06-01T10:00:00Z</time></trkpt>
<trkpt lat="44.42" lon="8.94"><time>2024-06-01T10:02:00Z</time></trkpt>
</trkseg></trk></gpx>"#;

/// 2024-06-01 10:01:00 UTC.
const TEN_OH_ONE_UTC: i64 = 1_717_236_060_000;

fn add(library: &Library, name: &str, capture: Option<i64>, offset: Option<i32>) -> AssetId {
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
        capture_date: capture,
        capture_offset_minutes: offset,
    };
    catalog.add_asset(&new, &Settings::default()).unwrap().asset
}

#[test]
fn a_dry_run_reports_and_writing_puts_photos_on_the_map() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::create(&dir.path().join("lib"), "Geo").unwrap();
    // The camera's clock said 12:01 in Genoa (+02:00), and the RAW did not
    // record the offset: it is stored as 12:01 read as UTC.
    let raw = add(
        &library,
        "a.CR3",
        Some(TEN_OH_ONE_UTC + 2 * 3_600_000),
        None,
    );
    // This one recorded its offset: the stored value is the UTC instant.
    let jpeg = add(&library, "bb.CR3", Some(TEN_OH_ONE_UTC), Some(120));
    let undated = add(&library, "ccc.CR3", None, None);
    let far = add(
        &library,
        "dddd.CR3",
        Some(TEN_OH_ONE_UTC + 3_600_000),
        Some(0),
    );
    let track = parse_gpx(TRACK).unwrap();
    let assets = [raw, jpeg, undated, far];

    let mut options = GeotagOptions {
        camera_offset_minutes: Some(120),
        ..GeotagOptions::default()
    };
    let dry = library.geotag(&assets, &track, &options).unwrap();
    assert_eq!(dry.placed(), 2);
    assert_eq!(dry.clock_read_as_utc, 0);
    assert_eq!(dry.entries[2].1, GeotagOutcome::Undated);
    assert_eq!(dry.entries[3].1, GeotagOutcome::OutsideTrack);
    assert!(
        library.map_pins().unwrap().is_empty(),
        "a dry run writes nothing"
    );

    options.write = true;
    library.geotag(&assets, &track, &options).unwrap();
    let pins = library.map_pins().unwrap();
    assert_eq!(pins.len(), 2);
    assert!(pins.iter().all(|p| (p.latitude - 44.41).abs() < 1e-9));

    let again = library.geotag(&assets, &track, &options).unwrap();
    assert_eq!(again.entries[0].1, GeotagOutcome::AlreadyPlaced);
}

#[test]
fn a_placed_position_wins_over_the_file_s_and_clearing_brings_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::create(&dir.path().join("lib"), "Geo").unwrap();
    let photo = add(&library, "a.CR3", Some(TEN_OH_ONE_UTC), Some(0));
    library
        .catalog_mut()
        .set_metadata(
            photo,
            &Metadata {
                gps_latitude: Some(10.0),
                gps_longitude: Some(20.0),
                ..Metadata::default()
            },
        )
        .unwrap();
    let track = parse_gpx(TRACK).unwrap();
    let write = GeotagOptions {
        write: true,
        ..GeotagOptions::default()
    };
    let kept = library.geotag(&[photo], &track, &write).unwrap();
    assert_eq!(kept.entries[0].1, GeotagOutcome::AlreadyPlaced);
    assert_eq!(library.map_pins().unwrap()[0].latitude, 10.0);

    let replace = GeotagOptions {
        replace: true,
        ..write
    };
    library.geotag(&[photo], &track, &replace).unwrap();
    assert!((library.map_pins().unwrap()[0].latitude - 44.41).abs() < 1e-9);
    // A re-read of the file replaces `metadata`, not the placed position.
    library
        .catalog_mut()
        .set_metadata(photo, &Metadata::default())
        .unwrap();
    assert_eq!(library.map_pins().unwrap().len(), 1);

    library
        .catalog_mut()
        .set_metadata(
            photo,
            &Metadata {
                gps_latitude: Some(10.0),
                gps_longitude: Some(20.0),
                ..Metadata::default()
            },
        )
        .unwrap();
    assert_eq!(library.clear_positions(&[photo]).unwrap(), 1);
    assert_eq!(library.map_pins().unwrap()[0].latitude, 10.0);
    assert_eq!(
        library.catalog().placed_position(photo).unwrap(),
        None::<PlacedPosition>
    );
}
