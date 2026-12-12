//! The folder tree and its colour labels (ADR 0178 §4).

use leyline_sdk::FolderId;

use super::*;

/// Lists every folder: id, label, photo count, root and path.
pub(crate) fn folders(args: &[String]) -> Result<(), String> {
    let (positional, _) = parse(args, &[])?;
    let [root] = positional.as_slice() else {
        return Err("usage: leyline folders <library>".to_owned());
    };
    for node in open(root)?.folders().map_err(|e| e.to_string())? {
        let path = if node.relative_path.is_empty() {
            "(root)"
        } else {
            node.relative_path.as_str()
        };
        println!(
            "{}\t{}\t{}\troot {}\t{path}",
            node.folder,
            color_label_name(node.label),
            node.photo_count,
            node.root,
        );
    }
    Ok(())
}

/// Sets or clears the colour label of folders.
pub(crate) fn folder_label(args: &[String]) -> Result<(), String> {
    let (positional, _) = parse(args, &[])?;
    let [root, color, ids @ ..] = positional.as_slice() else {
        return Err(
            "usage: leyline folder-label <library> <red|yellow|green|blue|purple|none> <folder-id>..."
                .to_owned(),
        );
    };
    if ids.is_empty() {
        return Err("name at least one folder id (see `leyline folders`)".to_owned());
    }
    let label = parse_color_label(color)?;
    let folders = ids
        .iter()
        .map(|id| {
            id.parse::<i64>()
                .map(FolderId::new)
                .map_err(|_| format!("bad folder id {id:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let library = open(root)?;
    let mut catalog = library.catalog_mut();
    for folder in &folders {
        catalog
            .set_folder_label(*folder, label)
            .map_err(|e| e.to_string())?;
    }
    println!(
        "{} folder(s) labelled {}",
        folders.len(),
        color_label_name(label)
    );
    Ok(())
}
