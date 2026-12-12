//! Library ▸ Synchronise Folder… (ADR 0177 §6).
//!
//! The folder is the one the grid is filtered to; the engine walks it and
//! reports, and this side words the report in the dialog's result line.

use std::cell::RefCell;
use std::rc::Rc;

use leyline_sdk::{SyncOptions, SyncReport};
use slint::{ComponentHandle, Global, SharedString};

use crate::app::{App, report_error};
use crate::ui::{DialogState, StudioWindow, Tr};
use crate::wiring::folders::refresh_folders;
use crate::wiring::grid::reload;

/// The report as one line, the findings that are zero left out.
fn report_words(window: &StudioWindow, report: &SyncReport) -> SharedString {
    let tr = Tr::get(window);
    let (marked, found, relinked) = if report.written {
        ("marked", "found", "relinked")
    } else {
        ("would-mark", "would-find", "would-relink")
    };
    let parts: Vec<String> = [
        (marked, report.marked_missing.len()),
        ("still", report.still_missing.len()),
        (found, report.found_again.len()),
        (relinked, report.relinked.len()),
        ("ambiguous", report.ambiguous.len()),
        ("unreadable", report.unreadable.len()),
        ("new", report.new_files.len()),
    ]
    .into_iter()
    .filter(|&(_, n)| n > 0)
    .map(|(kind, n)| {
        tr.invoke_sync_part(
            SharedString::from(kind),
            i32::try_from(n).unwrap_or(i32::MAX),
        )
        .to_string()
    })
    .collect();
    if parts.is_empty() {
        tr.invoke_sync_nothing()
    } else {
        SharedString::from(format!("{}.", parts.join(", ")))
    }
}

pub(crate) fn wire_sync_folder(app: &Rc<RefCell<App>>, window: &StudioWindow) {
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        DialogState::get(window).on_open_sync_folder(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let app = app.borrow();
            let Some(folder) = app.query.folder else {
                return;
            };
            let name = match app.library.folders() {
                Ok(tree) => tree
                    .into_iter()
                    .find(|node| node.folder == folder)
                    .map(|node| node.relative_path)
                    .unwrap_or_default(),
                Err(error) => {
                    report_error(&window, &error.to_string());
                    return;
                }
            };
            let state = DialogState::get(&window);
            state.set_sync_folder_name(SharedString::from(name));
            state.set_dialog_result(SharedString::default());
            state.set_dialog(SharedString::from("sync-folder"));
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        DialogState::get(window).on_run_sync_folder(move |write| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let state = DialogState::get(&window);
            let say = |text: SharedString| state.set_dialog_result(text);
            let mut app = app.borrow_mut();
            let Some(folder) = app.query.folder else {
                return;
            };
            // An offline root fails here, before anything is read
            // (ADR 0177 §1), and the error names the root.
            let report = match app.library.folder_location(folder).and_then(|path| {
                app.library
                    .synchronise_folder(&path, &SyncOptions { write })
            }) {
                Ok(report) => report,
                Err(error) => {
                    say(SharedString::from(error.to_string()));
                    return;
                }
            };
            say(report_words(&window, &report));
            if report.written {
                // Counts leave missing photos out, and a relink can create a
                // folder: the sidebar and the grid are both stale.
                let refreshed =
                    refresh_folders(&mut app, &window).and_then(|()| reload(&mut app, &window));
                if let Err(error) = refreshed {
                    report_error(&window, &error);
                }
            }
        });
    }
}
