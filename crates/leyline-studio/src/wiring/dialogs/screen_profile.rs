//! Preferences ▸ Screen profile (ADR 0174 §4–§6).
//!
//! Applied at start-up before the first thumbnail is decoded, and again on
//! every change, after which the photographs already on screen are drawn
//! again so none of them is left in the previous profile.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, Global, SharedString};

use super::preferences::with_preferences;
use crate::app::{App, report_error};
use crate::preferences::SharedPreferences;
use crate::screen::{self, Choice, Status};
use crate::ui::{GridState, PreferencesState, StudioWindow};

fn stored_choice(preferences: &SharedPreferences) -> Choice {
    with_preferences(preferences, |file| {
        let values = file.values();
        Choice::from_stored(
            values.screen_profile.as_deref(),
            values.screen_profile_file.as_deref(),
        )
    })
}

fn show(window: &StudioWindow, choice: &Choice, status: &Status) {
    let state = PreferencesState::get(window);
    state.set_screen_profile(choice.index());
    state.set_screen_profile_status(SharedString::from(status.word()));
    state.set_screen_profile_name(SharedString::from(status.name()));
}

/// Puts the stored choice into effect. Called before the grid first loads,
/// when the window does not exist yet and has no monitor: the watch below
/// corrects it within a tick if the monitor's name changes the answer.
pub(crate) fn apply_startup_screen_profile(window: &StudioWindow, preferences: &SharedPreferences) {
    let choice = stored_choice(preferences);
    let status = screen::apply(&choice, None);
    show(window, &choice, &status);
}

/// winit's name for the monitor the window is on, once the window exists.
fn monitor_name(window: &StudioWindow) -> Option<String> {
    use slint::winit_030::WinitWindowAccessor;
    window
        .window()
        .with_winit_window(|winit| winit.current_monitor().and_then(|m| m.name()))
        .flatten()
}

/// How often *Automatic* looks at which monitor the window is on (ADR 0174
/// §5). Slint 1.13 hands application code no move or focus event, so the
/// question is asked on a timer; asking costs a winit call, and the system
/// profile is only read again when the answer changes.
const MONITOR_WATCH: std::time::Duration = std::time::Duration::from_secs(2);

/// Draws again every photograph a view is showing: the grid's cells, the
/// loupe (which follows the selection), compare or survey, and develop.
fn redraw_photographs(app: &mut App, window: &StudioWindow) {
    if let Err(error) = crate::wiring::grid::reload(app, window) {
        report_error(window, &error);
    }
    let selected = GridState::get(window).get_selected();
    crate::wiring::grid::show_details(app, window, selected);
    crate::wiring::views::redraw_open_view(app, window);
    if let Err(error) = crate::wiring::develop::refresh_develop(app, window) {
        report_error(window, &error);
    }
}

pub(crate) fn wire_screen_profile(
    app: &Rc<RefCell<App>>,
    window: &StudioWindow,
    preferences: &SharedPreferences,
) {
    let app = Rc::clone(app);
    let handle = window.as_weak();
    let preferences = preferences.clone();
    PreferencesState::get(window).on_choose_screen_profile(move |index| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let choice = match index {
            0 => Choice::Automatic,
            1 => Choice::Srgb,
            _ => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("ICC profile", &["icc", "icm"])
                    .pick_file()
                else {
                    return;
                };
                Choice::File(path)
            }
        };
        if let Err(error) = with_preferences(&preferences, |file| {
            file.update(|values| {
                values.screen_profile = choice.stored_kind();
                if let Choice::File(path) = &choice {
                    values.screen_profile_file = Some(path.clone());
                }
            })
        }) {
            report_error(&window, &error);
        }
        let status = screen::apply(&choice, monitor_name(&window).as_deref());
        show(&window, &choice, &status);
        redraw_photographs(&mut app.borrow_mut(), &window);
    });
}

/// Follows the window from monitor to monitor while *Automatic* is chosen.
/// Kept alive by the caller: dropping the timer stops the watch.
pub(crate) fn watch_monitor(
    app: &Rc<RefCell<App>>,
    window: &StudioWindow,
    preferences: &SharedPreferences,
) -> slint::Timer {
    let app = Rc::clone(app);
    let handle = window.as_weak();
    let preferences = preferences.clone();
    let seen: RefCell<Option<String>> = RefCell::new(None);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, MONITOR_WATCH, move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let choice = stored_choice(&preferences);
        if choice != Choice::Automatic {
            return;
        }
        let monitor = monitor_name(&window);
        if monitor.is_none() || *seen.borrow() == monitor {
            return;
        }
        seen.replace(monitor.clone());
        let before = PreferencesState::get(&window).get_screen_profile_name();
        let was = PreferencesState::get(&window).get_screen_profile_status();
        let status = screen::apply(&choice, monitor.as_deref());
        show(&window, &choice, &status);
        // The first tick names the monitor the start-up guess could not:
        // redraw only if that changed the answer.
        if status.word() != was.as_str() || status.name() != before.as_str() {
            redraw_photographs(&mut app.borrow_mut(), &window);
        }
    });
    timer
}
