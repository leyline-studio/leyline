//! Keyword lists in Lightroom's text format against a real library (ADR 0175).

use leyline_engine::Library;

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::create(&dir.path().join("lib"), "Keywords").unwrap();
    (dir, library)
}

const LIGHTROOM: &str = "Places\r\n\tItaly\r\n\t\tGenoa\r\n\t\t\t{Genova}\r\n[People]\r\n\tFamily\r\nA/B\r\n\tUnder\r\n";

#[test]
fn an_import_creates_what_is_missing_and_says_what_it_skipped() {
    let (_dir, library) = library();
    let places = library.create_keyword(None, "Places").unwrap();
    let report = library.import_keyword_list(LIGHTROOM).unwrap();
    assert_eq!(report.created, 4, "Italy, Genoa, People, Family");
    assert_eq!(report.existing, 1, "Places was already there");
    assert_eq!(report.synonyms_skipped, 1);
    assert_eq!(report.categories, 1);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].0, 7);
    let tree = library.keyword_tree().unwrap();
    let kept = tree.iter().find(|n| n.name == "Places").unwrap();
    assert_eq!(kept.keyword, places, "an existing keyword is left as it is");
    assert_eq!(kept.children[0].children[0].path, "Places/Italy/Genoa");
}

#[test]
fn importing_twice_changes_nothing_the_second_time() {
    let (_dir, library) = library();
    library.import_keyword_list(LIGHTROOM).unwrap();
    let before = library.export_keyword_list().unwrap();
    let again = library.import_keyword_list(LIGHTROOM).unwrap();
    assert_eq!(again.created, 0);
    assert_eq!(library.export_keyword_list().unwrap(), before);
}

#[test]
fn an_export_rebuilds_the_same_tree_in_an_empty_library() {
    let (_dir, first) = library();
    first.import_keyword_list(LIGHTROOM).unwrap();
    let text = first.export_keyword_list().unwrap();
    assert_eq!(text, "People\n\tFamily\nPlaces\n\tItaly\n\t\tGenoa\n");
    let (_other, second) = library();
    second.import_keyword_list(&text).unwrap();
    assert_eq!(second.export_keyword_list().unwrap(), text);
}

#[test]
fn a_text_that_is_not_a_keyword_list_writes_nothing() {
    let (_dir, library) = library();
    assert!(library.import_keyword_list("Fine\n\t\tToo deep\n").is_err());
    assert!(library.keyword_tree().unwrap().is_empty());
}
