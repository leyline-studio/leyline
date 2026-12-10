//! Photo ▸ Geotag from GPX Track… and Clear GPX Positions (ADR 0176 §6).
//!
//! The selection is placed by the engine; this side reads the file and the
//! offset, and reports in the dialog's result line, or in the status line for
//! the clearing, which has no dialog.

use std::cell::RefCell;
use std::rc::Rc;

use leyline_sdk::gpx::{parse_gpx, parse_utc_offset};
use leyline_sdk::{GeotagOptions, GeotagOutcome};
use slint::{ComponentHandle, Global, SharedString};

use crate::app::{App, report_error, selected_assets};
use crate::ui::{DialogState, GridState, LibraryState, StudioWindow, Tr};
use crate::wiring::map::refresh_map_pins;

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

pub(crate) fn wire_geotag(app: &Rc<RefCell<App>>, window: &StudioWindow) {
    {
        let handle = window.as_weak();
        DialogState::get(window).on_open_geotag(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            DialogState::get(&window).set_dialog_result(SharedString::default());
            DialogState::get(&window).set_dialog(SharedString::from("geotag"));
        });
    }
    {
        let handle = window.as_weak();
        DialogState::get(window).on_browse_geotag_track(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("GPX", &["gpx", "GPX"])
                .pick_file()
            {
                DialogState::get(&window)
                    .set_geotag_track_text(SharedString::from(path.display().to_string()));
            }
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        DialogState::get(window).on_run_geotag(move |write| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let state = DialogState::get(&window);
            let say = |text: SharedString| state.set_dialog_result(text);
            let offset_text = state.get_geotag_offset_text();
            let camera_offset_minutes = if offset_text.trim().is_empty() {
                None
            } else {
                match parse_utc_offset(&offset_text) {
                    Some(minutes) => Some(minutes),
                    None => {
                        say(Tr::get(&window).invoke_geotag_bad_offset(offset_text));
                        return;
                    }
                }
            };
            let file = state.get_geotag_track_text();
            if file.trim().is_empty() {
                say(Tr::get(&window).invoke_choose_gpx_first());
                return;
            }
            let track = match std::fs::read_to_string(file.as_str())
                .map_err(|e| e.to_string())
                .and_then(|text| parse_gpx(&text).map_err(|e| e.to_string()))
            {
                Ok(track) => track,
                Err(error) => {
                    say(SharedString::from(format!("{file}: {error}")));
                    return;
                }
            };
            let mut app = app.borrow_mut();
            let assets = selected_assets(&app, GridState::get(&window).get_selected());
            if assets.is_empty() {
                say(Tr::get(&window).invoke_select_photo_first());
                return;
            }
            let options = GeotagOptions {
                camera_offset_minutes,
                replace: state.get_geotag_replace(),
                write,
            };
            let report = match app.library.geotag(&assets, &track, &options) {
                Ok(report) => report,
                Err(error) => {
                    say(SharedString::from(error.to_string()));
                    return;
                }
            };
            let tr = Tr::get(&window);
            let mut message = tr.invoke_geotag_report(
                write,
                count(report.placed()),
                count(report.count(|o| matches!(o, GeotagOutcome::AlreadyPlaced))),
                count(report.count(|o| matches!(o, GeotagOutcome::Undated))),
                count(report.count(|o| matches!(o, GeotagOutcome::OutsideTrack))),
            );
            if report.clock_read_as_utc > 0 {
                message = SharedString::from(format!(
                    "{message} {}",
                    tr.invoke_geotag_clock_as_utc(count(report.clock_read_as_utc))
                ));
            }
            say(message);
            if write {
                refresh_map_pins(&mut app, &window);
            }
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        DialogState::get(window).on_clear_positions(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let mut app = app.borrow_mut();
            let assets = selected_assets(&app, GridState::get(&window).get_selected());
            match app.library.clear_positions(&assets) {
                Ok(cleared) => {
                    LibraryState::get(&window)
                        .set_status_line(Tr::get(&window).invoke_positions_cleared(count(cleared)));
                    refresh_map_pins(&mut app, &window);
                }
                Err(error) => report_error(&window, &error.to_string()),
            }
        });
    }
}
