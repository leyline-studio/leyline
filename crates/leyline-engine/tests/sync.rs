//! Synchronising a folder with the disk ([ADR 0177](../../../docs/adr/0177-synchronising-a-folder.md)).

use std::path::Path;

use leyline_core::{AssetId, LeylineError};
use leyline_engine::{ImportOptions, Library, SyncOptions, SyncReport};

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn reference() -> ImportOptions {
    ImportOptions {
        copy_files: false,
        recursive: true,
        pair_companions: true,
        thumbnails: false,
    }
}

const DRY_RUN: SyncOptions = SyncOptions { write: false };
const WRITE: SyncOptions = SyncOptions { write: true };

/// A library whose own folder holds `files`, all imported in place.
fn library_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Library, Vec<AssetId>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Library");
    let library = Library::create(&root, "Test").unwrap();
    for (path, bytes) in files {
        write(&root.join(path), bytes);
    }
    let report = library
        .import(&root.join("Shoots"), &reference(), |_, _| {})
        .unwrap();
    assert_eq!(report.imported.len(), files.len(), "{:?}", report.skipped);
    let mut imported: Vec<_> = report.imported.into_iter().collect();
    imported.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let assets = imported.iter().map(|f| f.registered.asset).collect();
    (dir, library, assets)
}

fn shoots(dir: &tempfile::TempDir) -> std::path::PathBuf {
    dir.path().join("Library/Shoots")
}

fn missing(library: &Library, asset: AssetId) -> bool {
    library.catalog().is_missing(asset).unwrap()
}

fn paths(report: &SyncReport) -> Vec<&str> {
    report
        .marked_missing
        .iter()
        .map(|f| f.relative_path.as_str())
        .collect()
}

#[test]
fn a_deleted_file_is_reported_then_marked_missing_and_cleared_when_it_returns() {
    let (dir, library, assets) =
        library_with(&[("Shoots/a.png", b"first"), ("Shoots/b.png", b"second")]);
    std::fs::remove_file(shoots(&dir).join("b.png")).unwrap();

    let preview = library.synchronise_folder(&shoots(&dir), &DRY_RUN).unwrap();
    assert_eq!(paths(&preview), ["Shoots/b.png"]);
    assert!(!preview.written);
    assert!(!missing(&library, assets[1]), "a dry run writes nothing");

    let written = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert!(written.written);
    assert!(missing(&library, assets[1]));
    assert!(!missing(&library, assets[0]));

    // Synchronising again changes nothing and says so.
    let again = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert!(again.marked_missing.is_empty());
    assert_eq!(again.still_missing.len(), 1);

    write(&shoots(&dir).join("b.png"), b"second");
    let back = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert_eq!(back.found_again.len(), 1);
    assert!(!missing(&library, assets[1]));
}

#[test]
fn a_moved_file_is_relinked_by_its_bytes() {
    let (dir, library, assets) = library_with(&[("Shoots/a.png", b"the bytes of a")]);
    let moved = shoots(&dir).join("Iceland/glacier.png");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(shoots(&dir).join("a.png"), &moved).unwrap();

    let report = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert_eq!(report.relinked.len(), 1);
    assert_eq!(report.relinked[0].from, "Shoots/a.png");
    assert_eq!(report.relinked[0].to, "Shoots/Iceland/glacier.png");
    assert!(report.marked_missing.is_empty());
    assert!(report.new_files.is_empty(), "the moved file is not new");

    assert_eq!(
        library.locate(assets[0]).unwrap().canonicalize().unwrap(),
        moved.canonicalize().unwrap()
    );
    assert!(!missing(&library, assets[0]));
}

#[test]
fn a_file_with_the_same_name_but_other_bytes_is_not_a_move() {
    let (dir, library, assets) = library_with(&[("Shoots/DSC_0001.png", b"card one")]);
    std::fs::remove_file(shoots(&dir).join("DSC_0001.png")).unwrap();
    write(&shoots(&dir).join("Card2/DSC_0001.png"), b"card two");

    let report = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert!(report.relinked.is_empty());
    assert_eq!(paths(&report), ["Shoots/DSC_0001.png"]);
    assert_eq!(report.new_files, ["Shoots/Card2/DSC_0001.png"]);
    assert!(missing(&library, assets[0]));
}

#[test]
fn two_identical_copies_leave_the_photograph_missing() {
    let (dir, library, assets) = library_with(&[("Shoots/a.png", b"twice")]);
    std::fs::remove_file(shoots(&dir).join("a.png")).unwrap();
    write(&shoots(&dir).join("One/a.png"), b"twice");
    write(&shoots(&dir).join("Two/a.png"), b"twice");

    let report = library.synchronise_folder(&shoots(&dir), &WRITE).unwrap();
    assert!(report.relinked.is_empty());
    assert_eq!(report.ambiguous.len(), 1);
    assert_eq!(
        report.ambiguous[0].candidates,
        ["Shoots/One/a.png", "Shoots/Two/a.png"]
    );
    assert!(report.new_files.is_empty(), "both copies are accounted for");
    assert!(missing(&library, assets[0]));
}

#[test]
fn a_subfolder_does_not_take_in_a_sibling_sharing_its_prefix() {
    let (dir, library, assets) = library_with(&[
        ("Shoots/2019/a.png", b"in 2019"),
        ("Shoots/2019-bis/b.png", b"in 2019-bis"),
    ]);
    std::fs::remove_file(shoots(&dir).join("2019-bis/b.png")).unwrap();

    let report = library
        .synchronise_folder(&shoots(&dir).join("2019"), &WRITE)
        .unwrap();
    assert!(report.marked_missing.is_empty());
    assert!(!missing(&library, assets[1]));
}

#[test]
fn an_offline_root_is_never_swept() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Library");
    let archive = dir.path().join("Archive2019");
    write(&archive.join("glacier.png"), b"outside the library");
    let library = Library::create(&root, "Test").unwrap();
    library.add_root(&archive, "Archive 2019").unwrap();
    let report = library.import(&archive, &reference(), |_, _| {}).unwrap();
    let asset = report.imported[0].registered.asset;
    let folder = library
        .catalog()
        .folders()
        .unwrap()
        .into_iter()
        .find(|f| f.root != 1)
        .unwrap()
        .folder;

    // Unplugged: the marker and the files go away with the volume.
    std::fs::remove_dir_all(&archive).unwrap();

    assert!(matches!(
        library.folder_location(folder),
        Err(LeylineError::RootOffline { .. })
    ));
    std::fs::create_dir_all(&archive).unwrap();
    assert!(library.synchronise_folder(&archive, &WRITE).is_err());
    assert!(!missing(&library, asset), "offline is not missing");
}

/// ADR 0185: two folders synchronised in turn, the one the file left first.
#[test]
fn a_photograph_already_missing_is_found_in_the_folder_it_arrived_in() {
    let (dir, library, assets) = library_with(&[
        ("Shoots/Sea/a.png", b"the bytes of a"),
        ("Shoots/Sea/gone.png", b"deleted for good"),
        ("Shoots/Hills/b.png", b"the bytes of b, longer"),
    ]);
    // Assets come back sorted by path: Hills/b, Sea/a, Sea/gone.
    let (moved, gone) = (assets[1], assets[2]);
    let (sea, hills) = (shoots(&dir).join("Sea"), shoots(&dir).join("Hills"));
    std::fs::rename(sea.join("a.png"), hills.join("a.png")).unwrap();
    std::fs::remove_file(sea.join("gone.png")).unwrap();

    // Nobody has found it missing yet: here it is only a new file.
    let report = library.synchronise_folder(&hills, &WRITE).unwrap();
    assert_eq!(report.new_files, vec!["Shoots/Hills/a.png"]);
    assert!(report.relinked.is_empty());

    library.synchronise_folder(&sea, &WRITE).unwrap();
    assert!(missing(&library, moved) && missing(&library, gone));

    let report = library.synchronise_folder(&hills, &WRITE).unwrap();
    assert_eq!(report.relinked.len(), 1);
    assert_eq!(report.relinked[0].asset, moved);
    assert_eq!(report.relinked[0].to, "Shoots/Hills/a.png");
    assert!(report.new_files.is_empty());
    // The other folder's loss is not this report's to mention.
    assert!(report.still_missing.is_empty() && report.marked_missing.is_empty());
    assert!(!missing(&library, moved));
    assert!(missing(&library, gone));
}

/// ADR 0185 §2: back at its old place and copied here, it is not taken over.
#[test]
fn a_missing_photograph_back_in_its_folder_is_left_to_it() {
    let (dir, library, assets) = library_with(&[
        ("Shoots/Sea/a.png", b"the bytes of a"),
        ("Shoots/Hills/b.png", b"the bytes of b, longer"),
    ]);
    let a = assets[1];
    let (sea, hills) = (shoots(&dir).join("Sea"), shoots(&dir).join("Hills"));
    std::fs::remove_file(sea.join("a.png")).unwrap();
    library.synchronise_folder(&sea, &WRITE).unwrap();
    assert!(missing(&library, a));

    write(&sea.join("a.png"), b"the bytes of a");
    write(&hills.join("a.png"), b"the bytes of a");
    let report = library.synchronise_folder(&hills, &WRITE).unwrap();
    assert!(report.relinked.is_empty() && report.ambiguous.is_empty());
    assert_eq!(report.new_files, vec!["Shoots/Hills/a.png"]);

    let report = library.synchronise_folder(&sea, &WRITE).unwrap();
    assert_eq!(report.found_again.len(), 1);
    assert!(!missing(&library, a));
}
