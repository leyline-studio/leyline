//! Geotagging from a GPX track (ADR 0176 §6): a dry run unless `--write`.

use std::collections::HashSet;

use leyline_sdk::gpx::{TrackMatch, parse_gpx, parse_utc_offset};
use leyline_sdk::{GeotagOptions, GeotagOutcome};

use super::*;

/// The photographs a command acts on: a collection's, or the whole
/// library's current versions. One entry per asset.
pub(crate) fn target_assets(
    library: &Library,
    collection: Option<&str>,
) -> Result<Vec<AssetId>, String> {
    let mut query = GridQuery {
        collection: collection.map(collection_id).transpose()?,
        ..GridQuery::default()
    };
    let total = library.catalog().count(&query).map_err(|e| e.to_string())?;
    query.range = 0..u32::try_from(total).unwrap_or(u32::MAX);
    let items = library.catalog().grid(&query).map_err(|e| e.to_string())?;
    let mut seen = HashSet::new();
    Ok(items
        .into_iter()
        .map(|item| item.asset_id)
        .filter(|asset| seen.insert(*asset))
        .collect())
}

pub(crate) fn geotag(args: &[String]) -> Result<(), String> {
    let (positional, options) = parse(args, &["offset", "collection"])?;
    let [root, file] = positional.as_slice() else {
        return Err(
            "usage: leyline geotag <library> <track.gpx> [--offset ±HH:MM]\n\
                    \x20                    [--collection <id>] [--replace] [--write]"
                .to_owned(),
        );
    };
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let track = parse_gpx(&text).map_err(|e| format!("{file}: {e}"))?;
    let library = open(root)?;
    let assets = target_assets(&library, options.value("collection"))?;
    let geotag_options = GeotagOptions {
        camera_offset_minutes: options
            .value("offset")
            .map(|text| {
                parse_utc_offset(text)
                    .ok_or_else(|| format!("bad offset {text:?}: expected ±HH:MM, e.g. +02:00"))
            })
            .transpose()?,
        replace: options.switch("replace"),
        write: options.switch("write"),
    };
    let report = library
        .geotag(&assets, &track, &geotag_options)
        .map_err(|e| e.to_string())?;
    for (asset, outcome) in &report.entries {
        if let GeotagOutcome::Placed(position, how) = outcome {
            let how = match how {
                TrackMatch::Interpolated => "interpolated",
                TrackMatch::Nearest => "nearest point",
            };
            println!(
                "{asset}\t{:.6}, {:.6}\t{how}",
                position.latitude, position.longitude
            );
        }
    }
    let count = |kind: fn(&GeotagOutcome) -> bool| report.count(kind);
    println!(
        "{} {} on the track, {} already had a position, {} undated, {} outside the track",
        report.placed(),
        if report.written {
            "placed"
        } else {
            "would be placed"
        },
        count(|o| matches!(o, GeotagOutcome::AlreadyPlaced)),
        count(|o| matches!(o, GeotagOutcome::Undated)),
        count(|o| matches!(o, GeotagOutcome::OutsideTrack)),
    );
    if report.clock_read_as_utc > 0 {
        println!(
            "{} photos recorded no time zone and no --offset was given: their clock was read as UTC",
            report.clock_read_as_utc
        );
    }
    if !report.written && report.placed() > 0 {
        println!("dry run: add --write to place them");
    }
    Ok(())
}

pub(crate) fn geotag_clear(args: &[String]) -> Result<(), String> {
    let (positional, options) = parse(args, &["collection"])?;
    let [root] = positional.as_slice() else {
        return Err("usage: leyline geotag-clear <library> [--collection <id>]".to_owned());
    };
    let library = open(root)?;
    let assets = target_assets(&library, options.value("collection"))?;
    let cleared = library
        .clear_positions(&assets)
        .map_err(|e| e.to_string())?;
    println!("{cleared} placed positions removed; positions read from files are kept");
    Ok(())
}
