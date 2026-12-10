//! Library ▸ Import Keyword List… / Export Keyword List… (ADR 0175 §5).
//!
//! The file is picked, read or written here; the merge is the engine's. The
//! outcome goes to the status line as a sentence the `.slint` side owns, so it
//! is translated like every other (ADR 0078 §3).

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, Global, SharedString};

use crate::app::{App, report_error};
use crate::ui::{KeywordState, LibraryState, StudioWindow, Tr};
use crate::wiring::keywords::refresh_keyword_panel;

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

pub(crate) fn wire_keyword_list(app: &Rc<RefCell<App>>, window: &StudioWindow) {
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        KeywordState::get(window).on_import_list(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Keyword list", &["txt"])
                .pick_file()
            else {
                return;
            };
            let text = match std::fs::read(&path) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(_) => {
                        report_error(&window, &format!("{}: not UTF-8 text", path.display()));
                        return;
                    }
                },
                Err(error) => {
                    report_error(&window, &format!("{}: {error}", path.display()));
                    return;
                }
            };
            let mut app = app.borrow_mut();
            match app.library.import_keyword_list(&text) {
                Ok(report) => {
                    for (line, reason) in &report.skipped {
                        eprintln!("keyword list line {line} skipped: {reason}");
                    }
                    refresh_keyword_panel(&mut app, &window);
                    LibraryState::get(&window).set_status_line(
                        Tr::get(&window).invoke_keyword_list_imported(
                            count(report.created),
                            count(report.existing),
                            count(report.synonyms_skipped),
                            count(report.categories),
                            count(report.skipped.len()),
                        ),
                    );
                }
                Err(error) => report_error(&window, &error.to_string()),
            }
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        KeywordState::get(window).on_export_list(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Keyword list", &["txt"])
                .set_file_name("keywords.txt")
                .save_file()
            else {
                return;
            };
            let text = match app.borrow().library.export_keyword_list() {
                Ok(text) => text,
                Err(error) => {
                    report_error(&window, &error.to_string());
                    return;
                }
            };
            match std::fs::write(&path, &text) {
                Ok(()) => LibraryState::get(&window).set_status_line(
                    Tr::get(&window).invoke_keyword_list_exported(
                        count(text.lines().count()),
                        SharedString::from(path.display().to_string()),
                    ),
                ),
                Err(error) => report_error(&window, &format!("{}: {error}", path.display())),
            }
        });
    }
}
