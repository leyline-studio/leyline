//! Keyword lists in Lightroom's text format (ADR 0175): bring a vocabulary in,
//! take it out.

use super::*;

/// `leyline keywords-export <library> [<file>]`: the whole keyword tree, to
/// the file or to stdout.
pub(crate) fn keywords_export(args: &[String]) -> Result<(), String> {
    let (root, file) = match args {
        [root] => (root, None),
        [root, file] => (root, Some(file)),
        _ => return Err("usage: leyline keywords-export <library> [<file>]".to_owned()),
    };
    let text = open(root)?
        .export_keyword_list()
        .map_err(|e| e.to_string())?;
    match file {
        Some(file) => std::fs::write(file, text).map_err(|e| format!("{file}: {e}")),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

/// `leyline keywords-import <library> <file>`: merges the file's keywords,
/// then says what it created, found and skipped.
pub(crate) fn keywords_import(args: &[String]) -> Result<(), String> {
    let [root, file] = args else {
        return Err("usage: leyline keywords-import <library> <file>".to_owned());
    };
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{file}: not UTF-8 text"))?;
    let report = open(root)?
        .import_keyword_list(&text)
        .map_err(|e| e.to_string())?;
    println!(
        "{} created, {} already there",
        report.created, report.existing
    );
    if report.categories > 0 {
        println!(
            "{} [bracketed] keywords imported as ordinary keywords: exports will carry them",
            report.categories
        );
    }
    if report.synonyms_skipped > 0 {
        println!(
            "{} {{synonyms}} skipped: Leyline has none",
            report.synonyms_skipped
        );
    }
    for (line, reason) in &report.skipped {
        println!("line {line} skipped with what is under it: {reason}");
    }
    Ok(())
}
