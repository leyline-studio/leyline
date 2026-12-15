//! Application state shared by every wiring module (ADR 0045 §4).
//!
//! `App` is the Rust half of what the UI shows: the open library, the loaded
//! window of grid rows, the edit session and the jobs in flight. It knows
//! nothing of Slint beyond the handles it holds.

use std::collections::HashSet;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::map_view;
use crate::ui::{Cell, LibraryState, StudioWindow, Tr};
use leyline_sdk::{
    AssetId, CollectionId, ContactSheetPreset, Event, ExportPreset, ExportRecipe, FolderId,
    GridItem, GridQuery, ImportCandidate, JobId, KeywordId, Library, MapPin, Preset, PresetFolder,
    PresetFolderId, PresetId, PresetSettings, PrintPreset, RevisionRow, Sort, VersionId,
};
use slint::{Global, SharedString, Timer, VecModel};

/// The orders the filter bar offers (ADR 0148 §1).
///
/// Bare orders and no labels: the words belong to the interface, which
/// translates them (`Tr.sort-name`). They carried English prose here until
/// ADR 0148 §2, and a French window said « Tri : filename A–Z ».
pub(crate) const SORTS: [Sort; 8] = [
    Sort::CaptureDate { ascending: false },
    Sort::CaptureDate { ascending: true },
    Sort::Filename { ascending: true },
    Sort::Filename { ascending: false },
    Sort::ImportedAt { ascending: false },
    Sort::ImportedAt { ascending: true },
    Sort::Rating { ascending: false },
    Sort::Rating { ascending: true },
];

/// The stable name of a sort order, for `preferences.json` (ADR 0136 §5).
///
/// Written out rather than derived from the display label: the label is
/// prose and will one day be translated, and a stored value must survive
/// that. Paired with [`sort_from_key`], which is its only reader.
pub(crate) fn sort_key(sort: Sort) -> &'static str {
    match sort {
        Sort::CaptureDate { ascending: false } => "capture-desc",
        Sort::CaptureDate { ascending: true } => "capture-asc",
        Sort::Filename { ascending: true } => "filename-asc",
        Sort::Filename { ascending: false } => "filename-desc",
        Sort::ImportedAt { ascending: false } => "imported-desc",
        Sort::ImportedAt { ascending: true } => "imported-asc",
        Sort::Rating { ascending: false } => "rating-desc",
        Sort::Rating { ascending: true } => "rating-asc",
        // Not in `SORTS` and not reachable from the header button: a
        // collection's own order applies when a collection is open, and it
        // is a property of that view rather than a sort anyone chose.
        Sort::CollectionOrder => "collection",
    }
}

/// The sort a stored name refers to, or `None` for a name this build does
/// not know — a preferences file written by a version with one more sort is
/// not an error, it is simply an order this binary cannot restore.
pub(crate) fn sort_from_key(key: &str) -> Option<Sort> {
    SORTS.iter().copied().find(|sort| sort_key(*sort) == key)
}

/// An order as the two things the filter bar asks about (ADR 0148 §1): what
/// to order by, and which way.
///
/// The key is an index the interface turns into a word — 0 capture date,
/// 1 file name, 2 import date, 3 rating. `CollectionOrder` is none of them
/// (Studio never sets it, and a collection's own order is a property of that
/// view) and falls back to the default, as every other reader of an
/// unexpected sort here does.
pub(crate) fn sort_parts(sort: Sort) -> (i32, bool) {
    match sort {
        Sort::CaptureDate { ascending } => (0, ascending),
        Sort::Filename { ascending } => (1, ascending),
        Sort::ImportedAt { ascending } => (2, ascending),
        Sort::Rating { ascending } => (3, ascending),
        Sort::CollectionOrder => sort_parts(SORTS[0]),
    }
}

/// The order those two answers name, or `None` for a key no build of this
/// interface sends.
pub(crate) fn sort_from_parts(key: i32, ascending: bool) -> Option<Sort> {
    Some(match key {
        0 => Sort::CaptureDate { ascending },
        1 => Sort::Filename { ascending },
        2 => Sort::ImportedAt { ascending },
        3 => Sort::Rating { ascending },
        _ => return None,
    })
}

#[cfg(test)]
mod sort_tests {
    use super::{SORTS, sort_from_key, sort_from_parts, sort_key, sort_parts};

    /// Every order the bar offers survives the round trip through the two
    /// answers the strip collects — which is what makes eight orders
    /// reachable from four chips and two.
    #[test]
    fn every_order_round_trips_through_its_two_answers() {
        for sort in SORTS {
            let (key, ascending) = sort_parts(sort);
            assert_eq!(sort_from_parts(key, ascending), Some(sort));
        }
        assert_eq!(sort_from_parts(4, true), None);
    }

    /// And through the name `preferences.json` stores, which ADR 0148 §2
    /// leaves untouched precisely so no file needs migrating.
    #[test]
    fn every_order_round_trips_through_its_stored_name() {
        for sort in SORTS {
            assert_eq!(sort_from_key(sort_key(sort)), Some(sort));
        }
    }
}

/// Cells kept loaded beyond each edge of the visible window; a new window
/// is fetched once the viewport gets within half this margin of an edge.
pub(crate) const OVERSCAN: usize = 48;

/// What the generic confirmation dialog is currently asking about.
///
/// The dialog has one accept callback, so the action it will run has to be
/// parked somewhere: this is that somewhere. A new confirmed action adds a
/// variant here and a branch in `wiring::confirm`, and touches nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingConfirm {
    /// Take these assets out of the catalog, and their files to the trash
    /// when `trash_files` (ADR 0060).
    Removal {
        /// The assets the user confirmed, resolved when the dialog opened.
        assets: Vec<AssetId>,
        /// Whether the files go to the system trash as well.
        trash_files: bool,
    },
    /// Pair every RAW+JPEG couple in the library (ADR 0079 §7).
    PairLibrary,
}

/// Application state shared by every UI callback.
pub(crate) struct App {
    pub(crate) library: Library,
    pub(crate) query: GridQuery,
    /// Rows of the loaded window, parallel to the grid cell model;
    /// `items[0]` is grid row `window_start` (virtual scrolling).
    pub(crate) items: Vec<GridItem>,
    /// Grid index of the first loaded row.
    pub(crate) window_start: usize,
    /// Total rows matching the query, loaded or not.
    pub(crate) total: u64,
    /// Last viewport reported by the UI: first visible cell, cell capacity.
    /// In the justified layout, derived from the pixel band it scrolls to.
    pub(crate) viewport: (usize, usize),
    /// The justified layout of the whole query while it is the grid's
    /// layout, `None` in the square one (ADR 0161).
    pub(crate) justified: Option<crate::wiring::justified::JustifiedGrid>,
    /// Grid indices additionally selected via Ctrl/Shift-click, beyond the
    /// single `selected` focus/anchor the UI tracks itself. Empty means
    /// "just `selected`" — batch actions (rate/label/flag/export) fall back
    /// to the lone focused photo whenever this is empty. Indices scroll out
    /// of the loaded window are simply dropped from any batch action, since
    /// only currently-loaded `items` can resolve to a `VersionId`.
    pub(crate) multi_selected: std::collections::BTreeSet<usize>,
    /// The photo open in the develop view, when in develop mode.
    pub(crate) develop: Option<(AssetId, VersionId)>,
    /// The neutral-settings render of the photo currently open in develop,
    /// fetched once per develop session and reused for every Compare
    /// Before/After toggle — `None` until the first toggle actually needs
    /// it, reset back to `None` whenever the develop target changes.
    pub(crate) dev_before: Option<slint::Image>,
    /// The screen soft proof in effect, if any (ADR 0034): while it is set,
    /// the develop preview is shown *through* this destination profile.
    /// Nothing about it is stored — it is a way of looking, and it lives
    /// exactly as long as the window does.
    pub(crate) soft_proof: Option<leyline_sdk::SoftProof>,
    /// The render the develop viewer is showing, kept for the R/G/B readout
    /// (ADR 0112 §2): the unpainted one, so a mask overlay's red never leaks
    /// into a number. It existed one line before the displayed image was
    /// built; what is new is that it is not dropped straight away.
    pub(crate) dev_pixels: Option<leyline_sdk::Rgb8>,
    /// The loupe-sized upgrades of the develop view and the generation of
    /// the view on screen (ADR 0166 §2).
    pub(crate) loupe: crate::wiring::develop::loupe::Loupe,
    /// Whether the selected mask's coverage is painted over the develop
    /// preview (ADR 0071). Interface state, never written to a revision.
    pub(crate) show_mask_overlay: bool,
    /// Whether clipped highlights (channel at 255) are painted red over the
    /// develop preview (ADR 0092). Interface state, like the mask overlay.
    pub(crate) clip_highlights: bool,
    /// Whether crushed shadows (all channels at 0) are painted blue.
    pub(crate) clip_shadows: bool,
    /// The guide lines drawn for a keystone (ADR 0119), each kept twice:
    /// once in the frame the `perspective` stage sees, which is what the
    /// solver is given, and once in the displayed frame's own units, which
    /// is what the overlay draws. Interface state — ADR 0119 §5 keeps them
    /// out of every revision, preset and fingerprint, because they render
    /// nothing.
    pub(crate) keystone: Vec<(leyline_sdk::GuideLine, [f64; 4])>,
    /// When the last live render of a slider drag started (ADR 0074 §3).
    /// The renders are synchronous, so this is all the throttling needed:
    /// a move arriving too soon is dropped, never queued — what matters is
    /// where the slider *is*, not the path it took to get there.
    pub(crate) last_live_render: Option<std::time::Instant>,
    /// Develop settings copied from one photo (White Balance/Tone/Presence/
    /// Lens Correction/Detail — the same default groups a saved preset
    /// captures, Geometry excluded), waiting to be pasted onto the current
    /// grid selection.
    pub(crate) dev_clipboard: Option<PresetSettings>,
    /// The open photo's versions, parallel to the `dev-versions` chip row
    /// (ADR 0094 §2): the chips carry names, a switch needs the id.
    pub(crate) dev_versions: Vec<leyline_sdk::VersionId>,
    /// Rows of the develop history panel, parallel to the `dev-history`
    /// display model, sorted by `created_at` ascending — merged across
    /// refreshes rather than replaced by each one, since
    /// `EditSession::history()` only walks *backward* from the current head
    /// (`docs/catalog.md` §16): after jumping back and browsing, a plain
    /// replace would make already-shown rows vanish from the panel just
    /// because the fresh backward walk from the new head doesn't reach them
    /// (they're still real, still reachable by redo — just not *behind* the
    /// new head). Reset to just the fresh fetch when the develop target
    /// itself changes (`dev_history_version`).
    pub(crate) dev_history: Vec<RevisionRow>,
    /// Which version `dev_history` was accumulated for.
    pub(crate) dev_history_version: Option<VersionId>,
    /// Stored export presets, parallel to the dialog's preset chips.
    pub(crate) presets: Vec<ExportPreset>,
    /// Stored print presets (ADR 0036), parallel to the print dialog's
    /// preset chips.
    pub(crate) print_presets: Vec<PrintPreset>,
    /// Stored contact-sheet presets (ADR 0110), parallel to the sheet
    /// dialog's preset chips.
    pub(crate) sheet_presets: Vec<ContactSheetPreset>,
    /// Stored develop presets, in the order the menu bar's submenus and the
    /// panel's `index` both address them.
    pub(crate) dev_presets: Vec<Preset>,
    /// The preset folders (ADR 0058 §2), in the order the panel and the
    /// save dialog both address them.
    pub(crate) preset_folders: Vec<PresetFolder>,
    /// Which folders of the panel are open. A folder, not a row: the rows
    /// are rebuilt on every filter keystroke, and an expansion keyed on a
    /// row index would jump to another folder as the list shortened.
    /// `None` is the root row, which has no folder to key on.
    pub(crate) preset_expanded: HashSet<Option<PresetFolderId>>,
    /// The folder each panel row belongs to, parallel to the rows — the
    /// root's rows carry `None`. Kept because a row's own `index` names its
    /// *preset*, and a folder toggle needs the folder.
    pub(crate) preset_rows: Vec<Option<PresetFolderId>>,
    /// What the panel's search box holds. Filtering is Rust's, so the rows
    /// it produces are already the answer.
    pub(crate) preset_filter: String,
    /// The quarter-second wait before a hovered preset is rendered
    /// (ADR 0058 §4): restarted on entering a row, stopped on leaving it,
    /// so running down the list triggers nothing.
    ///
    /// The decision's other two safeguards need no machinery here: the
    /// render is synchronous on this thread, so there is never a second one
    /// in flight, and a result can never arrive for a preset no longer
    /// hovered because it arrives before anything else can happen.
    pub(crate) preset_trial: Timer,
    /// Flattened collection ids, parallel to the sidebar rows.
    pub(crate) collections: Vec<CollectionId>,
    /// Depth of each sidebar row, parallel to `collections` — kept because
    /// the subtree of a row is the run of following rows deeper than it,
    /// which is how a deletion knows what it would take before doing it
    /// (`docs/catalog.md` §24).
    pub(crate) collection_depths: Vec<i32>,
    /// Where the collection being moved may land, parallel to
    /// `CollectionState.move-targets`; `None` is the root.
    pub(crate) move_targets: Vec<Option<CollectionId>>,
    /// Folder ids of the sidebar's folder tree, in the order it lists them
    /// (ADR 0055 §2) — the index a click reports is an index into this.
    pub(crate) folders: Vec<FolderId>,
    /// Grid index of the compare view's *candidate* (ADR 0057 §3), the photo
    /// challenging the selected one. `None` outside compare, and whenever the
    /// grid holds nothing to challenge with.
    pub(crate) compare_candidate: Option<i32>,
    /// Grid indices shown by the survey view, in display order (ADR 0057 §4)
    /// — the index a removal reports is an index into this.
    pub(crate) survey: Vec<usize>,
    /// Keywords of the selected photo, parallel to the panel's rows.
    pub(crate) keywords: Vec<KeywordId>,
    /// The keyword the grid is filtered to, when one is active.
    pub(crate) keyword_filter: Option<KeywordId>,
    /// The keyword tree's **visible** rows, parallel to the sidebar panel's
    /// (ADR 0134 §2): every root, plus the children of every open parent.
    pub(crate) keyword_panel: Vec<KeywordId>,
    /// Which parents are open. By id, not by row, so the tree keeps its
    /// shape across a rename, a delete or a new keyword.
    pub(crate) keyword_expanded: std::collections::BTreeSet<KeywordId>,
    /// The keyword the rename or delete dialog is asking about.
    pub(crate) keyword_target: Option<KeywordId>,
    /// The removal the confirmation dialog is currently asking about
    /// (ADR 0060) or library-wide pairing (ADR 0079 §7).
    /// Held here rather than re-derived on accept because the selection can
    /// change under an open dialog — what the user confirmed is what must
    /// happen, not whatever is selected a moment later.
    pub(crate) pending_confirm: Option<PendingConfirm>,
    /// The asset the loupe is waiting on a render for, if any. The loupe
    /// no longer blocks the event loop to render (ADR 0055 §3): it shows
    /// what exists now and swaps in the fresh file when `PreviewReady`
    /// names this asset. Cleared as soon as it lands, or when the loupe
    /// moves to another photo — a late event for a photo the user has
    /// already left must not overwrite what they are looking at.
    pub(crate) loupe_pending: Option<AssetId>,
    /// The live cell model, so thumbnails can be filled in row by row.
    pub(crate) cells: Rc<VecModel<Cell>>,
    /// Grid rows still waiting for a thumbnail, drained by the event pump.
    pub(crate) pending: VecDeque<usize>,
    /// Engine event stream, polled by the pump timer (Slint is
    /// single-threaded: pull, don't push across threads).
    pub(crate) events: std::sync::mpsc::Receiver<Event>,
    /// The import job the dialog is waiting on, when one runs.
    pub(crate) import_job: Option<JobId>,
    /// The import scan the dialog is waiting on (ADR 0065 §5).
    pub(crate) scan_job: Option<JobId>,
    /// What the last scan found, each line with the tick the user gave it.
    /// Empty until a scan runs: the dialog then still means "import this
    /// whole folder", exactly as it did before.
    pub(crate) candidates: Vec<(ImportCandidate, bool)>,
    /// The folder those candidates came from — what an import of a chosen
    /// list needs to place the files under `Photos/`.
    pub(crate) candidate_source: std::path::PathBuf,
    /// What a drop on the window asked to be ticked (ADR 0146 §4), consumed
    /// by the scan it started. Empty every other time, which is every scan
    /// someone ran by hand.
    pub(crate) drop_picks: Vec<std::path::PathBuf>,
    /// What is being typed in a description field, as (photograph, field,
    /// text), until it is written.
    /// The photograph shown before the one shown now, for *Paste Settings
    /// from Previous*: the last one looked at, not the neighbour in the grid.
    pub(crate) previous_version: Option<VersionId>,
    pub(crate) shown_version: Option<VersionId>,
    pub(crate) description_draft: Option<(AssetId, String, String)>,
    /// The export job the dialog is waiting on, when one runs.
    pub(crate) export_job: Option<JobId>,
    /// What the last export of this session was made with, for *Export
    /// Again*. Not kept across sessions: a recipe someone wants back next
    /// week is a preset, which has a name.
    pub(crate) last_export: Option<(ExportRecipe, std::path::PathBuf)>,
    /// The print job the dialog is waiting on, when one runs (ADR 0036).
    pub(crate) print_job: Option<JobId>,
    /// The contact sheet the dialog is waiting on, when one runs (ADR 0110).
    pub(crate) sheet_job: Option<JobId>,
    /// The derivation running, when one is (ADR 0107). Not a dialog's job:
    /// it takes minutes and the window stays usable throughout, so what it
    /// owns is the status line and nothing else.
    pub(crate) derive_job: Option<JobId>,
    /// The culling run in flight, when one is (ADR 0084).
    pub(crate) cull_job: Option<JobId>,
    /// The library-wide reprocess in flight, when one is (ADR 0139 §5).
    /// A job and not a call: it walks every photograph of the library, and
    /// it used to do so on the UI thread.
    pub(crate) reprocess_job: Option<JobId>,
    /// The job the task bar is showing, and the one its Cancel acts on
    /// (ADR 0139 §4).
    pub(crate) task_job: Option<JobId>,
    /// Set by an event that invalidates the grid, cleared by the one reload
    /// the pump then does for the whole batch (ADR 0141 §5). A rating
    /// applied to sixty photographs emits sixty `VersionChanged`, and
    /// reloading once per event was sixty reloads — each of them re-reading
    /// the catalog and re-requesting every visible thumbnail.
    pub(crate) pending_reload: bool,
    /// The proposal currently under review, and **nowhere else**: it lives
    /// here and dies with the window. ADR 0084 §2 refuses to persist it —
    /// a second, unversioned source of truth about a photo's status is
    /// exactly what `catalog.md` §18 exists to prevent, and a re-run is
    /// cheap.
    pub(crate) proposal: Option<leyline_sdk::CullProposal>,
    /// Thumbnail render jobs currently in flight.
    pub(crate) preview_jobs: HashSet<JobId>,
    /// Whether a tether session (`docs/adr/0038`) is currently open.
    pub(crate) tether_connected: bool,
    /// Shots captured by the current tether session, for the bar's counter.
    pub(crate) tether_captured: u32,
    /// The photo the camera-profile browser's thumbnails were rendered for
    /// (ADR 0089 §1), `None` when none have been. Every entry costs a
    /// render, so they are built once per photo and kept while it stays
    /// open — a profile library is a handful of files, not a catalog.
    pub(crate) profile_thumbs_for: Option<AssetId>,
    /// The library-relative path of each browser row, parallel to the rows.
    /// The first is empty: "no profile" is a real choice and sits in the
    /// grid rather than being a state reached by removing something.
    pub(crate) profile_paths: Vec<String>,
    /// The develop presets offered as "Develop Settings" (ADR 0087 §5),
    /// re-read whenever the connect dialog or the bar's picker opens: a
    /// list cached across a session would offer a preset since deleted.
    pub(crate) tether_presets: Vec<(PresetId, String)>,
    /// The preset the running session applies to arriving shots.
    pub(crate) tether_preset: Option<PresetId>,
    /// Whether a watched-folder session (`docs/adr/0039`) is currently
    /// active.
    pub(crate) watch_active: bool,
    /// Files imported by the current watch session, for the panel's
    /// counter.
    pub(crate) watch_imported: u32,
    /// GPS map view state (`docs/adr/0040-gps-map-view.md`), `None` outside
    /// map mode — reset (pins re-fetched, view re-centered) every time the
    /// map is entered.
    pub(crate) map: Option<MapSession>,
    /// The map canvas's size in pixels, as the layout last reported it —
    /// kept *outside* the session because the canvas exists, and has a
    /// size, long before the map is ever opened.
    ///
    /// The panel reports its size on every layout change, and entering map
    /// mode changes nothing about that size, so the report does not fire
    /// then. A session that started at the fallback size would therefore
    /// composite its first frame for a canvas nobody is looking at: tiles
    /// at the wrong scale, and pins projected onto them landing hundreds of
    /// kilometres from where the photo was taken, until the first window
    /// resize happened to correct it.
    pub(crate) map_canvas: (u32, u32),
    /// The dabs of the brush stroke being traced, in image fractions
    /// (ADR 0049 §2). Held here for the length of one drag: the panel draws
    /// them as it goes, and the release commits the lot as **one** revision.
    /// A dab per mouse event would be a revision per mouse event.
    pub(crate) brush_stroke: Vec<leyline_sdk::BrushStroke>,
    /// Files the photographer attached to a problem report (ADR 0123 §3) —
    /// their own screenshot, taken with whatever tool they use. Optional: a
    /// description on its own is a report. Paths only, so nothing is copied
    /// until the folder is created.
    pub(crate) report_files: Vec<std::path::PathBuf>,
    /// What the library's `Ctrl+Z` steps through (ADR 0129).
    ///
    /// Studio's, not the engine's: the four operations it covers replace
    /// catalog state the client already holds — the grid rows carry rating,
    /// label and flag, the detail panel carries the description it is about
    /// to overwrite — so an undo is the same public call with the values
    /// read a moment earlier. Develop's `Ctrl+Z` is untouched and is not
    /// this: it walks the revision graph (ADR 0007).
    pub(crate) undo: crate::undo::History,
}

/// Live state of the GPS map view while it's open.
///
/// Named for the session rather than the state because `MapState` is now the
/// Slint global carrying what the map view shows (ADR 0045 §1); this struct is
/// the Rust-side half, and none of it crosses to the UI as-is.
pub(crate) struct MapSession {
    pub(crate) view: map_view::View,
    /// Fetched once on entry, not re-queried per pan/zoom — a GPS tag never
    /// changes while the map is open.
    pub(crate) pins: Vec<MapPin>,
    /// The active pack's declared zoom range (`docs/adr/0040`), clamping
    /// `map-zoom-in`/`map-zoom-out`.
    pub(crate) min_zoom: u8,
    pub(crate) max_zoom: u8,
    /// The pins actually on screen after the last `render_map`, in the
    /// same order as the `map-pins` Slint model — what `map-pin-clicked`'s
    /// index resolves against.
    pub(crate) visible_pins: Vec<(AssetId, VersionId)>,
    /// Canvas size in pixels, as the layout last reported it. The map fills
    /// the window, so this is the size tiles are composited at — it stays
    /// at the fallback only until the first layout pass.
    pub(crate) canvas: (u32, u32),
}

/// Thumbnail render jobs kept in flight at once: enough to hide latency,
/// few enough to leave the catalog responsive for the UI thread.
pub(crate) const MAX_PREVIEW_JOBS: usize = 3;

pub(crate) fn report_error(window: &StudioWindow, message: &str) {
    eprintln!("error: {message}");
    LibraryState::get(window)
        .set_status_line(Tr::get(window).invoke_error_prefix(SharedString::from(message)));
}

/// The window worth loading for a viewport: the visible cells plus the
/// overscan margin on each side, clamped to the grid.
pub(crate) fn desired_window(viewport: (usize, usize), total: u64) -> std::ops::Range<usize> {
    let (first, capacity) = viewport;
    let total = usize::try_from(total).unwrap_or(usize::MAX);
    let start = first.saturating_sub(OVERSCAN).min(total);
    let end = first
        .saturating_add(capacity)
        .saturating_add(OVERSCAN)
        .min(total);
    start..end.max(start)
}

/// True when the loaded window no longer serves the viewport: part of the
/// visible range is missing, or an edge with more rows beyond it is closer
/// than half the overscan margin.
pub(crate) fn window_is_stale(
    viewport: (usize, usize),
    loaded: &std::ops::Range<usize>,
    total: u64,
) -> bool {
    let (first, capacity) = viewport;
    let total = usize::try_from(total).unwrap_or(usize::MAX);
    let visible_end = first.saturating_add(capacity).min(total);
    first < loaded.start
        || visible_end > loaded.end
        || (loaded.start > 0 && first < loaded.start + OVERSCAN / 2)
        || (loaded.end < total && visible_end + OVERSCAN / 2 > loaded.end)
}

/// The grid item shown at a whole-grid index, when it is loaded.
pub(crate) fn item_at(app: &App, index: i32) -> Option<&GridItem> {
    usize::try_from(index)
        .ok()?
        .checked_sub(app.window_start)
        .and_then(|i| app.items.get(i))
}

/// The whole-grid indices a batch action should act on: `multi_selected`
/// when it holds more than the lone `focused` index, otherwise just
/// `focused` alone — so every existing single-photo call site keeps working
/// unchanged when nothing is multi-selected.
pub(crate) fn selected_indices(app: &App, focused: i32) -> Vec<usize> {
    if app.multi_selected.len() > 1 {
        return app.multi_selected.iter().copied().collect();
    }
    match usize::try_from(focused) {
        Ok(index) => vec![index],
        Err(_) => Vec::new(),
    }
}

/// The catalog rows a batch action should act on.
///
/// Rows inside the loaded window are read from it. The others — a selection
/// made with `Ctrl+A` names tens of thousands of rows the window never
/// loaded (ADR 0141 §2) — are fetched with **one** grid query over the span
/// they cover, under the query the grid is showing, so a selection means the
/// same photographs the eye was looking at.
///
/// A failing query drops those rows rather than failing the action: what is
/// on screen still works, which is the behaviour this had before the
/// selection could leave the window at all.
pub(crate) fn selected_items(app: &App, focused: i32) -> Vec<GridItem> {
    let indices = selected_indices(app, focused);
    let loaded = app.window_start..app.window_start + app.items.len();
    // `indices` arrives sorted — a `BTreeSet`, or a single index — so the
    // span below is the tightest one covering what is missing.
    let outside: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|index| !loaded.contains(index))
        .collect();
    let mut fetched: std::collections::HashMap<usize, GridItem> = std::collections::HashMap::new();
    if let (Some(&first), Some(&last)) = (outside.first(), outside.last()) {
        let query = GridQuery {
            range: u32::try_from(first).unwrap_or(u32::MAX)
                ..u32::try_from(last.saturating_add(1)).unwrap_or(u32::MAX),
            ..app.query.clone()
        };
        if let Ok(rows) = app.library.catalog().grid(&query) {
            for (offset, row) in rows.into_iter().enumerate() {
                fetched.insert(first + offset, row);
            }
        }
    }
    indices
        .into_iter()
        .filter_map(|index| match loaded.contains(&index) {
            true => app.items.get(index - app.window_start).cloned(),
            false => fetched.remove(&index),
        })
        .collect()
}

/// The version ids of [`selected_indices`], fetched from the catalog when the
/// selection reaches past the loaded window.
pub(crate) fn selected_versions(app: &App, focused: i32) -> Vec<VersionId> {
    selected_items(app, focused)
        .into_iter()
        .map(|item| item.version_id)
        .collect()
}

/// The asset ids of [`selected_indices`], deduplicated: several versions of
/// one photo occupy several grid cells but name a single asset, and ADR 0060
/// removes *assets*, so a multi-selection spanning two versions of the same
/// photo must not ask the engine to remove it twice.
pub(crate) fn selected_assets(app: &App, focused: i32) -> Vec<leyline_sdk::AssetId> {
    let mut assets = Vec::new();
    for item in selected_items(app, focused) {
        if !assets.contains(&item.asset_id) {
            assets.push(item.asset_id);
        }
    }
    assets
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn desired_window_pads_the_viewport_and_clamps_to_the_grid() {
        assert_eq!(desired_window((0, 30), 10_000), 0..30 + OVERSCAN);
        assert_eq!(
            desired_window((500, 30), 10_000),
            500 - OVERSCAN..530 + OVERSCAN
        );
        assert_eq!(desired_window((980, 30), 1_000), 980 - OVERSCAN..1_000);
        assert_eq!(desired_window((0, 30), 10), 0..10);
    }

    #[test]
    fn window_goes_stale_near_an_edge_with_rows_beyond_it() {
        let loaded = 452..578; // desired_window((500, 30), 10_000)
        assert!(!window_is_stale((500, 30), &loaded, 10_000));
        // Drifting towards an edge crosses the half-overscan threshold.
        assert!(window_is_stale((460, 30), &loaded, 10_000));
        assert!(window_is_stale((530, 30), &loaded, 10_000));
        // A jump lands entirely outside the loaded window.
        assert!(window_is_stale((2_000, 30), &loaded, 10_000));
        // At the ends of the grid the margin has nothing left to fetch.
        assert!(!window_is_stale((0, 30), &(0..126), 10_000));
        assert!(!window_is_stale((970, 30), &(922..1_000), 1_000));
    }
}
