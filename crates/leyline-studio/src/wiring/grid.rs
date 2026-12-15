//! Wires `GridState`: selection, the loaded window of rows, and the detail
//! panel that follows the focus (ADR 0045 §4).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::app::{App, desired_window, item_at, report_error};
use crate::format;
use crate::models::label_color;
use crate::ui::{Cell, DetailState, DevelopState, GridState, LibraryState, StudioWindow, Tr};
use crate::wiring::keywords::keyword_rows;
use leyline_sdk::{GridItem, GridQuery, PickState, Preview, PreviewKind, VersionId};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, VecModel};

/// Fills the side panel when a cell is clicked or reached with the arrows.
pub(crate) fn wire_select(app: &Rc<RefCell<App>>, window: &StudioWindow) {
    {
        // The loupe was turned on or off (ADR 0055 §3). Nothing is opened
        // and nothing is written: a cached preview is read into the view,
        // and dropped on the way out so a photo that has since been edited
        // is not still hanging around in memory. What is *not* cached is
        // rendered by a job rather than inline — see `show_loupe`.
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_loupe_mode_changed(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let mut app = app.borrow_mut();
            let selected = GridState::get(&window).get_selected();
            match (
                GridState::get(&window).get_loupe_mode(),
                item_at(&app, selected).map(|item| item.asset_id),
            ) {
                (true, Some(asset)) => show_loupe(&mut app, &window, asset),
                _ => GridState::get(&window).set_loupe_image(slint::Image::default()),
            }
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_select(move |index| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // Every other path to `select` (arrow keys, double-click,
            // right-click menu actions) is a single-photo intention: it
            // always replaces whatever was multi-selected, exactly like
            // clicking a cell plainly does.
            {
                let mut app = app.borrow_mut();
                app.multi_selected.clear();
                refresh_multi_selected_cells(&app, &window);
                refresh_status_line(&app, &window);
            }
            show_details(&mut app.borrow_mut(), &window, index);
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_select_all(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let mut app = app.borrow_mut();
            // Every row the *query* matches, not every row the window
            // loaded (ADR 0141 §1): the count under the grid is what this
            // selects, filters included.
            app.multi_selected = (0..usize::try_from(app.total).unwrap_or(usize::MAX)).collect();
            // A grid with nothing in it has nothing to focus either.
            if GridState::get(&window).get_selected() < 0 && app.total > 0 {
                GridState::get(&window).set_selected(0);
            }
            refresh_multi_selected_cells(&app, &window);
            refresh_status_line(&app, &window);
        });
    }
    {
        // Photo ▸ Show in Folder: the original where the desktop keeps it —
        // the photograph on screen in Develop, the focused one elsewhere.
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_show_in_folder(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let app = app.borrow();
            let asset = match app.develop {
                Some((asset, _)) if DevelopState::get(&window).get_develop_mode() => Some(asset),
                _ => crate::app::selected_assets(&app, GridState::get(&window).get_selected())
                    .first()
                    .copied(),
            };
            let Some(asset) = asset else {
                return;
            };
            match app.library.locate(asset) {
                Ok(path) => crate::guide::reveal(&path),
                Err(error) => report_error(&window, &error.to_string()),
            }
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_select_by(move |kind| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let mut app = app.borrow_mut();
            let Some(keep) = SelectBy::parse(&kind) else {
                return;
            };
            // One query over the whole grid, under the query it shows: the
            // photographs off screen are part of what is selected, as with
            // Select All (ADR 0141 §1).
            let query = GridQuery {
                range: 0..u32::try_from(app.total).unwrap_or(u32::MAX),
                ..app.query.clone()
            };
            let rows = match app.library.catalog().grid(&query) {
                Ok(rows) => rows,
                Err(error) => {
                    report_error(&window, &error.to_string());
                    return;
                }
            };
            app.multi_selected = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| keep.matches(row))
                .map(|(index, _)| index)
                .collect();
            // The focus moves onto the first match, so a lone match is the
            // photograph every command acts on, and none leaves none.
            let first = app.multi_selected.first().copied();
            if app.multi_selected.len() < 2 {
                app.multi_selected.clear();
            }
            let focus = first.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1);
            GridState::get(&window).set_selected(focus);
            refresh_multi_selected_cells(&app, &window);
            refresh_status_line(&app, &window);
            // The details and the loupe follow the focus as after a click —
            // not through `select`, which would drop the selection made.
            show_details(&mut app, &window, focus);
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_select_none(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let mut app = app.borrow_mut();
            app.multi_selected.clear();
            refresh_multi_selected_cells(&app, &window);
            refresh_status_line(&app, &window);
        });
    }
    {
        let app = Rc::clone(app);
        let handle = window.as_weak();
        GridState::get(window).on_cell_clicked(move |index, ctrl, shift| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let focused = GridState::get(&window).get_selected();
            {
                let mut app = app.borrow_mut();
                if ctrl {
                    if let Ok(index) = usize::try_from(index) {
                        // The previously lone focus joins the set it's
                        // about to be toggled within, so a first Ctrl-click
                        // right after a plain click still keeps that photo.
                        if let Ok(focused) = usize::try_from(focused) {
                            app.multi_selected.insert(focused);
                        }
                        if !app.multi_selected.remove(&index) {
                            app.multi_selected.insert(index);
                        }
                    }
                } else if shift {
                    if let (Ok(from), Ok(to)) = (usize::try_from(focused), usize::try_from(index)) {
                        let (from, to) = (from.min(to), from.max(to));
                        app.multi_selected.extend(from..=to);
                    }
                } else {
                    app.multi_selected.clear();
                }
                refresh_multi_selected_cells(&app, &window);
                refresh_status_line(&app, &window);
            }
            GridState::get(&window).set_selected(index);
            show_details(&mut app.borrow_mut(), &window, index);
        });
    }
}

/// What the line under the filter bar says: how many photographs the grid
/// holds, and — when several are selected — how many of them a batch action
/// would act on (ADR 0141 §3).
///
/// Said there rather than in a bar of its own: it is the same sentence, one
/// clause longer, and the place a photographer already looks to know how
/// many photographs are in front of them.
pub(crate) fn refresh_status_line(app: &App, window: &StudioWindow) {
    let total = i32::try_from(app.total).unwrap_or(i32::MAX);
    let tr = Tr::get(window);
    let line = match i32::try_from(app.multi_selected.len()).unwrap_or(i32::MAX) {
        selected if selected > 1 => tr.invoke_photo_selection(selected, total),
        _ => tr.invoke_photo_count(total),
    };
    LibraryState::get(window).set_status_line(line);
}

/// Re-marks every loaded cell's `multi-selected` flag from
/// `app.multi_selected`, without refetching anything from the catalog —
/// called after every Ctrl/Shift-click.
pub(crate) fn refresh_multi_selected_cells(app: &App, window: &StudioWindow) {
    // How many photographs a batch action would act on, which is what the
    // label under a drag says (ADR 0130 §1). Set from the one place the
    // selection ever changes, so it cannot drift: an empty multi-selection
    // means the lone focused photo, exactly as `selected_indices` reads it.
    let size = if app.multi_selected.len() > 1 {
        app.multi_selected.len()
    } else {
        usize::from(GridState::get(window).get_selected() >= 0)
    };
    GridState::get(window).set_selection_size(i32::try_from(size).unwrap_or(i32::MAX));
    for i in 0..app.cells.row_count() {
        let Some(mut cell) = app.cells.row_data(i) else {
            continue;
        };
        let selected = app.multi_selected.contains(&(app.window_start + i));
        if cell.multi_selected != selected {
            cell.multi_selected = selected;
            app.cells.set_row_data(i, cell);
        }
    }
}

/// The assistant's verdict on one frame, in words (ADR 0145 §1).
///
/// A rejection says **what was measured**, never « rejected »: the proposal
/// writes nothing, and a photographer accepts or ignores it on the strength
/// of the reason. `Keep` has no words — most photographs are keepers, and a
/// badge on nearly every cell says nothing at all.
fn verdict_words(window: &StudioWindow, verdict: leyline_sdk::Verdict) -> SharedString {
    let tr = Tr::get(window);
    match verdict {
        leyline_sdk::Verdict::Keep => SharedString::default(),
        leyline_sdk::Verdict::Pick => tr.invoke_cull_sharpest(),
        leyline_sdk::Verdict::Reject(leyline_sdk::RejectReason::Softer { .. }) => {
            tr.invoke_cull_softer()
        }
        leyline_sdk::Verdict::Reject(leyline_sdk::RejectReason::Blown) => tr.invoke_cull_blown(),
        leyline_sdk::Verdict::Reject(leyline_sdk::RejectReason::Black) => tr.invoke_cull_black(),
    }
}

/// Fetches the window of rows serving the current viewport and rebuilds
/// the cell model from it (virtual scrolling: the rest of the grid only
/// exists as the scrollbar's extent).
pub(crate) fn load_window(app: &mut App, window: &StudioWindow) -> Result<(), String> {
    let range = desired_window(app.viewport, app.total);
    app.query.range = u32::try_from(range.start).unwrap_or(u32::MAX)
        ..u32::try_from(range.end).unwrap_or(u32::MAX);
    let items = app
        .library
        .catalog()
        .grid(&app.query)
        .map_err(|e| e.to_string())?;

    // Only thumbnails already cached are loaded here, so the window appears
    // instantly; the rest are queued and rendered by the thumbnail timer,
    // visible cells before the overscan rows above them.
    let first_visible = app.viewport.0.saturating_sub(range.start);
    // Asked once per page, not once per cell. Almost always empty — a library
    // with every volume plugged in is the normal case — and when it is, no
    // cell is tested at all.
    let offline = crate::wiring::dialogs::roots::offline_root_ids(app);
    let mut cells = Vec::with_capacity(items.len());
    let mut missing = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let thumbnail = app
            .library
            .cached_preview(item.asset_id, PreviewKind::Thumbnail)
            .ok()
            .flatten()
            .and_then(|file| crate::screen::image_from_path(&file.path).ok());
        // Not for a file a synchronisation found gone: the render can only
        // fail, and an error on every reload says less than the badge the
        // cell already carries (ADR 0182 §1).
        if thumbnail.is_none() && !item.missing {
            missing.push(index);
        }
        // What the assisted culling says about this frame, if a proposal is
        // under review (ADR 0145 §1). Read from the proposal the window
        // holds — nothing of it is in the catalog, by ADR 0084 §2.
        let entry = app
            .proposal
            .as_ref()
            .and_then(|proposal| proposal.entries.iter().find(|e| e.asset == item.asset_id));
        let keeper = entry.is_some_and(|e| e.verdict == leyline_sdk::Verdict::Pick);
        let verdict = entry.map(|e| verdict_words(window, e.verdict));
        let (x, y, w, h) = crate::wiring::justified::cell_rectangle(app, range.start + index);
        cells.push(Cell {
            thumbnail: thumbnail.unwrap_or_default(),
            filename: SharedString::from(item.filename.as_str()),
            stars: SharedString::from(format::stars(item.rating)),
            label: label_color(item.color_label),
            has_label: item.color_label.is_some(),
            multi_selected: app.multi_selected.contains(&(range.start + index)),
            flagged: item.pick == PickState::Pick,
            rejected: item.pick == PickState::Reject,
            edited: item.edited,
            paired: item.paired,
            version_count: i32::try_from(item.version_count).unwrap_or(1),
            offline: !offline.is_empty() && offline.contains(&item.root_id),
            missing: item.missing,
            proposal: verdict.clone().unwrap_or_default(),
            proposal_keep: keeper,
            x,
            y,
            w,
            h,
        });
    }
    let (visible, above): (VecDeque<usize>, VecDeque<usize>) = missing
        .into_iter()
        .partition(|&index| index >= first_visible);
    app.items = items;
    app.window_start = range.start;
    app.pending = visible.into_iter().chain(above).collect();
    app.cells = Rc::new(VecModel::from(cells));

    GridState::get(window).set_cells(ModelRc::from(Rc::clone(&app.cells)));
    GridState::get(window).set_window_start(i32::try_from(range.start).unwrap_or(i32::MAX));
    // Here as well as on every selection change, because a window loaded
    // without one — at startup, or coming back from Develop — would leave
    // the count at its default and a drag would offer "0 photos" while
    // filing one (ADR 0130 §1).
    refresh_multi_selected_cells(app, window);

    // The selection may have just scrolled into the loaded window (arrow
    // navigation past the edge): fill the side panel now that its row exists.
    let selected = GridState::get(window).get_selected();
    if item_at(app, selected).is_some() {
        show_details(app, window, selected);
    }
    Ok(())
}

/// Re-runs the grid query — count plus the visible window — and rebuilds
/// the cell model, keeping the current selection when the same version is
/// still in the loaded window.
pub(crate) fn reload(app: &mut App, window: &StudioWindow) -> Result<(), String> {
    let keep: Option<VersionId> =
        item_at(app, GridState::get(window).get_selected()).map(|item| item.version_id);

    app.total = app
        .library
        .catalog()
        .count(&app.query)
        .map_err(|e| e.to_string())?;
    let total = i32::try_from(app.total).unwrap_or(i32::MAX);
    GridState::get(window).set_total_cells(total);
    // An empty grid means two different things, and only the query knows
    // which: nothing imported yet, or criteria matching nothing (ADR 0054 §1).
    GridState::get(window).set_narrowed(app.query.narrows());
    refresh_status_line(app, window);
    crate::wiring::justified::refetch_shapes(app, window)?;
    load_window(app, window)?;

    let selected = keep
        .and_then(|version| app.items.iter().position(|item| item.version_id == version))
        .and_then(|i| i32::try_from(i + app.window_start).ok())
        .unwrap_or(-1);
    GridState::get(window).set_selected(selected);
    if selected >= 0 {
        show_details(app, window, selected);
    }
    Ok(())
}

/// One photo's `Small` preview, ready to display.
///
/// The same size the develop view reads, on purpose: the loupe, the compare
/// view, the survey and develop all share one cache entry, so looking at a
/// photo before working on it costs the render once rather than four times. A
/// preview that cannot be produced comes back empty and says so in the log —
/// looking at a photo is never a reason to interrupt what the user was doing.
pub(crate) fn preview_image(app: &mut App, asset: leyline_sdk::AssetId) -> slint::Image {
    match app
        .library
        .preview(asset, PreviewKind::Small)
        .map_err(|e| e.to_string())
        .and_then(|file| crate::screen::image_from_path(&file.path))
    {
        Ok(image) => image,
        Err(error) => {
            eprintln!("error: {error}");
            slint::Image::default()
        }
    }
}

/// The size class the loupe displays. Named here rather than spelled at
/// each call site so the loupe's kind and the pump's filter cannot drift
/// apart — a mismatch would leave the loupe permanently waiting for an
/// event that names another kind.
///
/// `Medium` (2048 px) rather than `Small` (1024): the loupe fills the
/// window, and 1024 px upscaled onto a 1920-wide screen is visibly soft —
/// which defeats the point of a view whose whole job is to look closely.
/// The extra render cost is affordable now that it no longer blocks the
/// event loop (`show_loupe`) and that the stage cache absorbs the repeat
/// (ADR 0041 §3).
pub(crate) const LOUPE_KIND: PreviewKind = PreviewKind::Medium;

/// Puts one photo in the loupe (ADR 0055 §3), without ever blocking the
/// event loop.
///
/// The loupe used to call `Library::preview`, which renders the whole
/// pipeline inline when nothing is cached — on the UI thread, so every
/// first look at a photo froze the window for as long as the render took.
/// `preview_state` is the engine's answer to exactly that (`engine-api.md`
/// §11): it hands back whatever can be shown *now* and queues the rest.
///
/// A stale preview is shown rather than withheld: a slightly out-of-date
/// image beats a blank window, and the fresh one replaces it the moment
/// `PreviewReady` arrives.
fn show_loupe(app: &mut App, window: &StudioWindow, asset: leyline_sdk::AssetId) {
    let state = match app.library.preview_state(asset, LOUPE_KIND) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("error: {error}");
            return;
        }
    };
    match state {
        Preview::Ready(path) => {
            app.loupe_pending = None;
            set_loupe_image(window, &path);
        }
        Preview::Stale { path, .. } => {
            // Still pending: the job under way will render the head
            // revision, and the pump swaps it in.
            app.loupe_pending = Some(asset);
            set_loupe_image(window, &path);
        }
        Preview::Generating(_) => {
            // Nothing to show yet. Clearing beats leaving the previous
            // photo on screen, which would read as "this is that photo".
            app.loupe_pending = Some(asset);
            GridState::get(window).set_loupe_image(slint::Image::default());
        }
    }
}

/// Loads a cache file into the loupe, or leaves it blank on failure.
fn set_loupe_image(window: &StudioWindow, path: &std::path::Path) {
    match crate::screen::image_from_path(path) {
        Ok(image) => GridState::get(window).set_loupe_image(image),
        Err(error) => eprintln!("error: {error}"),
    }
}

/// Fills the loupe when the render it was waiting for lands.
pub(crate) fn loupe_preview_ready(
    app: &mut App,
    window: &StudioWindow,
    asset: leyline_sdk::AssetId,
) {
    if app.loupe_pending != Some(asset) || !GridState::get(window).get_loupe_mode() {
        return;
    }
    app.loupe_pending = None;
    if let Ok(Some(file)) = app.library.cached_preview(asset, LOUPE_KIND) {
        set_loupe_image(window, &file.path);
    }
}

/// Reads and formats everything the side panel shows for one grid row.
pub(crate) fn show_details(app: &mut App, window: &StudioWindow, index: i32) {
    let Some((asset, version)) = item_at(app, index).map(|item| (item.asset_id, item.version_id))
    else {
        return;
    };
    if app.shown_version != Some(version) {
        app.previous_version = app.shown_version.replace(version);
        DevelopState::get(window).set_has_previous(app.previous_version.is_some());
    }
    // The loupe follows the selection rather than holding one of its own
    // (ADR 0055 §3), so moving through the filmstrip or the arrows changes
    // the photo it shows.
    if GridState::get(window).get_loupe_mode() {
        show_loupe(app, window, asset);
    }
    let details = match app.library.catalog().asset_details(asset) {
        Ok(details) => details,
        Err(error) => {
            eprintln!("error: {error}");
            return;
        }
    };
    match keyword_rows(app, asset) {
        Ok((ids, paths)) => {
            app.keywords = ids;
            DetailState::get(window)
                .set_detail_keywords(ModelRc::from(Rc::new(VecModel::from(paths))));
        }
        Err(error) => eprintln!("error: {error}"),
    }
    // The sidebar tree marks the keywords this photograph carries, so it
    // follows the selection too (ADR 0134 §2). After `app.keywords` above,
    // which is what it reads.
    crate::wiring::keywords::refresh_keyword_panel(app, window);
    let meta = details.metadata.as_ref();
    DetailState::get(window).set_detail_filename(SharedString::from(details.filename.as_str()));
    DetailState::get(window).set_detail_path(SharedString::from(details.relative_path.as_str()));
    DetailState::get(window).set_detail_capture(SharedString::from(
        details
            .capture_wall_clock()
            .map_or_else(|| "—".to_owned(), format::wall_clock),
    ));
    DetailState::get(window).set_detail_dimensions(SharedString::from(format::dimensions(
        details.width,
        details.height,
    )));
    DetailState::get(window)
        .set_detail_file_size(SharedString::from(format::file_size(details.file_size)));
    DetailState::get(window).set_detail_camera(SharedString::from(
        meta.and_then(|m| m.camera.as_ref()).map_or_else(
            || "—".to_owned(),
            |c| format::maker_and_model(&c.manufacturer, &c.model),
        ),
    ));
    DetailState::get(window).set_detail_lens(SharedString::from(
        meta.and_then(|m| m.lens.as_ref()).map_or_else(
            || "—".to_owned(),
            |l| format::maker_and_model(&l.manufacturer, &l.model),
        ),
    ));
    DetailState::get(window).set_detail_exposure(SharedString::from(
        meta.map_or_else(|| "—".to_owned(), format::exposure_line),
    ));
    // A paired photo says so, and names the file (ADR 0079 §6): the JPEG
    // left the grid, it did not leave the library, and the one place that
    // can tell the user where it went is here.
    let companion = details
        .companions
        .iter()
        .filter_map(|id| app.library.catalog().asset_details(*id).ok())
        .map(|details| details.filename)
        .collect::<Vec<_>>()
        .join(", ");
    DetailState::get(window).set_detail_companion(SharedString::from(companion));
    // What someone wrote (ADR 0099) — absent until someone has.
    let written = app
        .library
        .catalog()
        .description(asset)
        .ok()
        .flatten()
        .unwrap_or_default();
    let state = DetailState::get(window);
    // A reload can come at any time — a watched folder, a finished import —
    // and must not wipe a title someone is in the middle of typing.
    let being_typed = app
        .description_draft
        .as_ref()
        .is_some_and(|(drafted, ..)| *drafted == asset);
    if !being_typed {
        state.set_detail_serial(state.get_detail_serial().wrapping_add(1));
    }
    state.set_written_title(SharedString::from(written.title.unwrap_or_default()));
    state.set_written_caption(SharedString::from(written.caption.unwrap_or_default()));
    state.set_written_creator(SharedString::from(written.creator.unwrap_or_default()));
    state.set_written_copyright(SharedString::from(written.copyright.unwrap_or_default()));
    // And what the file already said about those two (ADR 0147 §1). A hint
    // for the empty box, never a value: this is what the export writes to
    // `dc:creator` when nobody has written anything, so the box stops being
    // silent about a fallback that already exists.
    let tr = Tr::get(window);
    state.set_file_creator_hint(file_hint(&tr, meta.and_then(|m| m.artist.as_deref())));
    state.set_file_copyright_hint(file_hint(&tr, meta.and_then(|m| m.copyright.as_deref())));
    crate::wiring::dialogs::verify::show_export_history(app, window, asset);
}

/// What a file says about an authored field, as the sentence its empty box
/// shows (ADR 0147 §1) — nothing at all when the file says nothing.
fn file_hint(tr: &Tr, value: Option<&str>) -> SharedString {
    match said(value) {
        Some(value) => tr.invoke_from_the_file(SharedString::from(value)),
        None => SharedString::default(),
    }
}

/// Whether a tag says anything. EXIF text fields are routinely padded with
/// spaces by the body that wrote them, and a hint reading « — d'après le
/// fichier » with nothing in front of it is worse than no hint.
fn said(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod hint_tests {
    use super::said;

    #[test]
    fn a_tag_of_spaces_says_nothing() {
        assert_eq!(said(Some("Blackmorth")), Some("Blackmorth"));
        assert_eq!(said(Some("  Blackmorth  ")), Some("Blackmorth"));
        // What a body writes when its owner never filled the field in.
        assert_eq!(said(Some("      ")), None);
        assert_eq!(said(Some("")), None);
        assert_eq!(said(None), None);
    }
}

/// Which photographs Lightroom's Edit ▸ Select by keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectBy {
    Picks,
    Rejects,
    Unflagged,
    /// This many stars or more.
    RatedAtLeast(u8),
    Unrated,
}

impl SelectBy {
    fn parse(kind: &str) -> Option<SelectBy> {
        Some(match kind {
            "picks" => SelectBy::Picks,
            "rejects" => SelectBy::Rejects,
            "unflagged" => SelectBy::Unflagged,
            "unrated" => SelectBy::Unrated,
            other => SelectBy::RatedAtLeast(
                other
                    .strip_prefix("rated-")?
                    .parse()
                    .ok()
                    .filter(|n| (1..=5).contains(n))?,
            ),
        })
    }

    fn matches(self, row: &GridItem) -> bool {
        match self {
            SelectBy::Picks => row.pick == PickState::Pick,
            SelectBy::Rejects => row.pick == PickState::Reject,
            SelectBy::Unflagged => row.pick == PickState::None,
            SelectBy::RatedAtLeast(stars) => row.rating.is_some_and(|r| r >= stars),
            SelectBy::Unrated => row.rating.is_none_or(|r| r == 0),
        }
    }
}

#[cfg(test)]
mod select_by_tests {
    use super::SelectBy;

    #[test]
    fn the_menu_names_parse_and_nothing_else_does() {
        assert_eq!(SelectBy::parse("picks"), Some(SelectBy::Picks));
        assert_eq!(SelectBy::parse("rated-3"), Some(SelectBy::RatedAtLeast(3)));
        assert_eq!(SelectBy::parse("rated-0"), None);
        assert_eq!(SelectBy::parse("rated-6"), None);
        assert_eq!(SelectBy::parse("stars"), None);
    }
}
