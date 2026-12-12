//! Photo ▸ Fill Places from Position… (ADR 0179 §6).
//!
//! The selection is described by the engine; this side reports in the
//! dialog's result line.

use std::cell::RefCell;
use std::rc::Rc;

use leyline_sdk::{PlaceOutcome, PlacesOptions};
use slint::{ComponentHandle, Global, SharedString};

use crate::app::{App, selected_assets};
use crate::ui::{DialogState, GridState, StudioWindow, Tr};

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

pub(crate) fn wire_places(app: &Rc<RefCell<App>>, window: &StudioWindow) {
    {
        let handle = window.as_weak();
        DialogState::get(window).on_open_places(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            DialogState::get(&window).set_dialog_result(SharedString::default());
            DialogState::get(&window).set_dialog(SharedString::from("places"));
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        DialogState::get(window).on_run_places(move |write| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let state = DialogState::get(&window);
            let app = app.borrow();
            let assets = selected_assets(&app, GridState::get(&window).get_selected());
            if assets.is_empty() {
                state.set_dialog_result(Tr::get(&window).invoke_select_photo_first());
                return;
            }
            let options = PlacesOptions {
                replace: state.get_places_replace(),
                write,
            };
            let message = match app.library.fill_places(&assets, &options) {
                Ok(report) => Tr::get(&window).invoke_places_report(
                    report.written,
                    count(report.changed()),
                    count(report.count(|o| matches!(o, PlaceOutcome::NoPosition))),
                    count(report.count(|o| matches!(o, PlaceOutcome::NothingNearby))),
                ),
                Err(error) => SharedString::from(error.to_string()),
            };
            state.set_dialog_result(message);
        });
    }
}
