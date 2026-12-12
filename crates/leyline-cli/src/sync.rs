//! Synchronising a folder with the disk (ADR 0177 §6): a dry run unless
//! `--write`.

use leyline_sdk::SyncOptions;

use super::*;

pub(crate) fn sync(args: &[String]) -> Result<(), String> {
    let (positional, options) = parse(args, &[])?;
    let [root, folder] = positional.as_slice() else {
        return Err("usage: leyline sync <library> <folder> [--write]".to_owned());
    };
    let library = open(root)?;
    let report = library
        .synchronise_folder(
            std::path::Path::new(folder),
            &SyncOptions {
                write: options.switch("write"),
            },
        )
        .map_err(|e| e.to_string())?;

    for file in &report.marked_missing {
        println!("missing\t{}", file.relative_path);
    }
    for file in &report.found_again {
        println!("found\t{}", file.relative_path);
    }
    for moved in &report.relinked {
        println!("moved\t{}\t{}", moved.from, moved.to);
    }
    for ambiguous in &report.ambiguous {
        println!(
            "ambiguous\t{}\t{}",
            ambiguous.file.relative_path,
            ambiguous.candidates.join("\t")
        );
    }
    for file in &report.unreadable {
        println!("unreadable\t{}\t{}", file.relative_path, file.reason);
    }
    for path in &report.new_files {
        println!("new\t{path}");
    }

    let verb = |done: &'static str, would: &'static str| if report.written { done } else { would };
    println!(
        "{} {}, {} still missing, {} {}, {} {}, {} ambiguous, {} unreadable, {} not imported",
        report.marked_missing.len(),
        verb("marked missing", "would be marked missing"),
        report.still_missing.len(),
        report.found_again.len(),
        verb("found again", "would be found again"),
        report.relinked.len(),
        verb("relinked", "would be relinked"),
        report.ambiguous.len(),
        report.unreadable.len(),
        report.new_files.len(),
    );
    let changes = report.marked_missing.len() + report.found_again.len() + report.relinked.len();
    if !report.written && changes > 0 {
        println!("dry run: add --write to record it");
    }
    if !report.new_files.is_empty() {
        println!("new files are left for `leyline import`");
    }
    Ok(())
}
