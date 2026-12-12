//! Library ▸ Synchronise Folder… (ADR 0177 §6).
//!
//! The folder is the one the grid is filtered to; the engine walks it and
//! reports, and this side words the report in the dialog's result line.

use std::cell::RefCell;
use std::rc::Rc;

use leyline_sdk::SyncOptions;
use slint::{ComponentHandle, Global, SharedString};

use crate::app::{App, report_error};
use crate::ui::{DialogState, StudioWindow, Tr};
use crate::wiring::folders::refresh_folders;
use crate::wiring::grid::reload;

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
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
            say(Tr::get(&window).invoke_sync_report(
                report.written,
                count(report.marked_missing.len()),
                count(report.still_missing.len()),
                count(report.found_again.len()),
                count(report.relinked.len()),
                count(report.ambiguous.len()),
                count(report.unreadable.len()),
                count(report.new_files.len()),
            ));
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
