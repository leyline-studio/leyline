//! Place names from a position (ADR 0179 §6): a dry run unless `--write`.

use leyline_sdk::{PlaceOutcome, PlacesOptions};

use super::*;

pub(crate) fn places(args: &[String]) -> Result<(), String> {
    let (positional, options) = parse(args, &["collection"])?;
    let [root] = positional.as_slice() else {
        return Err(
            "usage: leyline places <library> [--collection <id>] [--replace] [--write]".to_owned(),
        );
    };
    let library = open(root)?;
    let assets = target_assets(&library, options.value("collection"))?;
    let report = library
        .fill_places(
            &assets,
            &PlacesOptions {
                replace: options.switch("replace"),
                write: options.switch("write"),
            },
        )
        .map_err(|e| e.to_string())?;
    for (asset, outcome) in &report.entries {
        if let PlaceOutcome::Named {
            place,
            distance_km,
            changes,
        } = outcome
        {
            let mark = if *changes { "" } else { "\t(already written)" };
            println!(
                "{asset}\t{}, {}, {}\t{distance_km:.1} km{mark}",
                place.name, place.division, place.country
            );
        }
    }
    println!(
        "{} {}, {} without a position, {} with no town within 25 km",
        report.changed(),
        if report.written {
            "described"
        } else {
            "would be described"
        },
        report.count(|o| matches!(o, PlaceOutcome::NoPosition)),
        report.count(|o| matches!(o, PlaceOutcome::NothingNearby)),
    );
    if !report.written && report.changed() > 0 {
        println!("dry run: add --write to fill city, state and country");
    }
    Ok(())
}
