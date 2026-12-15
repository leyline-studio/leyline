//! Edit sessions: the coalescence policy (`docs/engine-api.md` §10.1).
//!
//! A session materializes the rule of `docs/catalog.md` §17: a revision is a
//! *user intention*, never a UI event. `set` only updates the in-memory
//! state — called on every cursor movement, it writes nothing. `commit` is
//! called at commit points (control released, tool changed...) and decides
//! alone between a new revision and an amendment of the head: successive
//! adjustments of the *same* parameter within the amendment window coalesce
//! into one revision.
//!
//! Dropping a session commits any pending state: nothing is ever lost.

use std::time::{Duration, Instant};

use leyline_catalog::{Catalog, RevisionRow};
use leyline_core::{
    Backdrop, CURRENT_SCHEMA, CameraProfile, ColorGrading, Crop, Defringe, Demosaic, Grain,
    HighlightReconstruction, HslBand, LensCorrection, LeylineError, LocalAdjustment, Lut,
    NoiseReduction, Perspective, PresetId, QuarterTurn, RedEye, ReshapePoint, Result, RevisionId,
    Settings, Sharpening, SpotRemoval, ToneCurve, VersionId, Vignette, WhiteBalance,
};

/// Default amendment window of `docs/catalog.md` §17.
pub const DEFAULT_AMEND_WINDOW: Duration = Duration::from_secs(2);

/// One user-facing develop parameter (`docs/pipeline.md` §3.2, schema 1).
///
/// The granularity is the *control*: successive changes to the same `Param`
/// are one intention and coalesce; changing `Param` is a new intention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    /// White balance override (temperature + tint together: one tool).
    WhiteBalance,
    /// Exposure compensation in EV.
    Exposure,
    /// Contrast slider.
    Contrast,
    /// Highlights recovery slider.
    Highlights,
    /// Shadows lift slider.
    Shadows,
    /// White point slider.
    Whites,
    /// Black point slider.
    Blacks,
    /// Local contrast at a large blur radius (ADR 0033).
    Clarity,
    /// Local contrast at a small blur radius (ADR 0033).
    Texture,
    /// Dark-channel-prior haze removal (ADR 0033).
    Dehaze,
    /// How far the highlight shoulder reaches when the working buffer
    /// becomes a display signal (ADR 0044 §3).
    HighlightRolloff,
    /// What the decoder does with channels that saturated at the sensor
    /// (ADR 0050) — a decoder configuration rather than an operator, so a
    /// revision pinned at `input: 1` refuses it instead of dropping it.
    HighlightReconstruction,
    /// Which interpolation the decoder uses (ADR 0061).
    Demosaic,
    /// Vibrance slider.
    Vibrance,
    /// Saturation slider.
    Saturation,
    /// Black and white (ADR 0088 §3): one flag, and nothing else moves.
    Monochrome,
    /// Tone curve step.
    ToneCurve,
    /// Spot removal clones (the whole list, replaced atomically).
    SpotRemoval,
    /// Red-eye corrections, the whole list replaced atomically like
    /// `SpotRemoval`'s (ADR 0103).
    RedEye,
    /// The backdrop extension, replaced whole (ADR 0172).
    Backdrop,
    /// One local adjustment (ADR 0029): geometry and re-parameterized
    /// values together as one tool, addressed by its index in
    /// `local_adjustments` — the same grouping [`Param::WhiteBalance`]
    /// already applies to temperature + tint.
    LocalAdjustment(usize),
    /// The **whole list** of local adjustments, replacing whatever the
    /// target held (ADR 0132 §4).
    ///
    /// Not a duplicate of [`Param::LocalAdjustment`]: the indexed one is
    /// what the mask tools use, one gesture at a time, and it cannot express
    /// "make this photograph's layers be these" without knowing the target's
    /// current length — which a captured set of settings, built once and
    /// applied to many photographs, does not know.
    LocalAdjustments,
    /// Lens correction step.
    LensCorrection,
    /// Defringe (ADR 0113), the whole struct as one commit unit like
    /// [`Param::LensCorrection`] beside it.
    Defringe,
    /// The parametric tone curve (ADR 0137): the whole struct as one commit
    /// unit, like [`Param::ToneCurve`] beside it — four regions and three
    /// splits are one decision about the tone of a photograph.
    ParametricCurve,
    /// Colour moiré reduction (ADR 0165), 0–100.
    Moire,
    /// Levels (ADR 0164): the five numbers as one commit unit — a black, a
    /// gamma and a white point are one decision about the tonal range.
    Levels,
    /// The whole list of reshape handles (ADR 0109), like
    /// [`Param::SpotRemoval`] and [`Param::RedEye`] beside it.
    Reshape,
    /// One band of the 8-band HSL mixer (ADR 0031), addressed by its index
    /// in `hsl` (always `0..8`) — the same per-index coalescing
    /// [`Param::LocalAdjustment`] applies.
    HslBand(usize),
    /// Shadows/midtones/highlights color grading (ADR 0031): the whole
    /// struct as one commit unit, like [`Param::LensCorrection`].
    ColorGrading,
    /// Noise reduction step.
    NoiseReduction,
    /// Sharpening step.
    Sharpening,
    /// Rotation in degrees, clockwise.
    Rotation,
    /// Perspective correction (ADR 0052): the two sliders as one tool, since
    /// they drive one transform; `None` returns to neutral.
    Perspective,
    /// Creative LUT (ADR 0053): the reference, its enabled flag and its dose
    /// as one commit unit — the same whole-struct grouping
    /// [`Param::CameraProfile`] applies to the other referenced resource.
    Lut,
    /// Crop rectangle; `None` clears it.
    Crop,
    /// The vignette drawn on the composed frame (ADR 0090 §2): the four
    /// fields as one commit unit, the same whole-struct grouping
    /// [`Param::Sharpening`] applies — a shape and a strength are one tool.
    Vignette,
    /// Film grain (ADR 0090 §3), likewise as one commit unit.
    Grain,
    /// Camera profile (ADR 0035): the referenced `.dcp` file, its
    /// checksum, and whether it's enabled, all as one commit unit — the
    /// same whole-struct grouping [`Param::LensCorrection`] applies.
    CameraProfile,
}

/// A value for one [`Param`]. The pairing is type-checked by
/// [`EditSession::set`]: a mismatch is an [`LeylineError::InvalidSettings`].
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// For [`Param::Exposure`] and [`Param::Rotation`].
    Float(f64),
    /// For the unitless [-100, +100] sliders.
    Int(i32),
    /// For [`Param::Monochrome`].
    Bool(bool),
    /// For [`Param::WhiteBalance`]; `None` returns to as-shot.
    WhiteBalance(Option<WhiteBalance>),
    /// For [`Param::ToneCurve`].
    ToneCurve(ToneCurve),
    /// For [`Param::SpotRemoval`].
    SpotRemoval(Vec<SpotRemoval>),
    /// For [`Param::RedEye`].
    RedEye(Vec<RedEye>),
    /// For [`Param::Backdrop`].
    Backdrop(Backdrop),
    /// For [`Param::LocalAdjustment`]: `Some` replaces the whole entry at
    /// that index (or appends, if the index equals the current length —
    /// there is no separate `add_mask` method, ADR 0029); `None` removes
    /// the entry at that index.
    LocalAdjustment(Option<LocalAdjustment>),
    /// For [`Param::LocalAdjustments`]: the whole list.
    LocalAdjustments(Vec<LocalAdjustment>),
    /// For [`Param::LensCorrection`].
    LensCorrection(LensCorrection),
    /// For [`Param::Defringe`].
    Defringe(Defringe),
    /// For [`Param::ParametricCurve`].
    ParametricCurve(leyline_core::ParametricCurve),
    /// For [`Param::Levels`].
    Levels(leyline_core::Levels),
    /// For [`Param::Reshape`].
    Reshape(Vec<ReshapePoint>),
    /// For [`Param::HslBand`].
    HslBand(HslBand),
    /// For [`Param::ColorGrading`].
    ColorGrading(ColorGrading),
    /// For [`Param::NoiseReduction`].
    NoiseReduction(NoiseReduction),
    /// For [`Param::Vignette`].
    Vignette(Vignette),
    /// For [`Param::Grain`].
    Grain(Grain),
    /// For [`Param::Sharpening`].
    Sharpening(Sharpening),
    /// For [`Param::Crop`]; `None` returns to the full frame.
    Crop(Option<Crop>),
    /// For [`Param::CameraProfile`]; `None` returns to no camera profile
    /// (the decoder's default sRGB rendering).
    CameraProfile(Option<CameraProfile>),
    /// For [`Param::HighlightReconstruction`].
    HighlightReconstruction(HighlightReconstruction),
    /// For [`Param::Demosaic`].
    Demosaic(Demosaic),
    /// For [`Param::Perspective`]; `None` returns to neutral.
    Perspective(Option<Perspective>),
    /// For [`Param::Lut`]; `None` removes the reference.
    Lut(Option<Lut>),
}

/// What changed since the last commit point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// Nothing to commit.
    Clean,
    /// Exactly one parameter changed: an amendment candidate.
    One(Param),
    /// Several parameters changed: always a new revision.
    Many,
}

/// Callback invoked after every write to the version's history.
type Notifier = Box<dyn FnMut(VersionId) + Send>;

/// How a session reaches the catalog (ADR 0120 §1).
///
/// The seam this replaces was `DerefMut<Target = Catalog>`, which forced the
/// session to *hold* a write handle for its whole life — and the only shared
/// handle in the façade is the catalog's mutex guard, so a session froze
/// every other call on the library until it was dropped.
///
/// A closure instead of a reference is what lets a handle take the lock **per
/// operation** and give it back, which is the rule `CatalogWrite` states for
/// everything else in the façade.
pub trait CatalogAccess {
    /// Runs one operation against the catalog.
    fn with<R>(&mut self, operation: impl FnOnce(&mut Catalog) -> R) -> R;
}

/// A borrowed catalog, for a caller that already holds one — the engine's own
/// batches (`presets`, `reprocess`) and the tests.
impl CatalogAccess for &mut Catalog {
    fn with<R>(&mut self, operation: impl FnOnce(&mut Catalog) -> R) -> R {
        operation(self)
    }
}

/// An open edit session on one develop version (`docs/engine-api.md` §10.1).
///
/// While it lives, its in-memory state is the authoritative one for **that
/// version**: a second session on the same version is refused by name, and
/// the batches that would write to it step around it (ADR 0120 §2). Every
/// other photograph in the library is unaffected, and so is every other call
/// on the library.
///
/// Generic over how the catalog is reached — a plain `&mut Catalog` for a
/// caller that already holds one, or the claim a shared [`crate::Library`]
/// hands out, which takes the lock for one operation at a time.
pub struct EditSession<C: CatalogAccess> {
    catalog: C,
    version: VersionId,
    settings: Settings,
    pending: Pending,
    /// Last commit, when it changed exactly one parameter: the §17
    /// amendment chain. `None` after undo/redo or a multi-parameter commit.
    last_commit: Option<(Param, Instant)>,
    amend_window: Duration,
    /// Called after each commit, amendment, undo or redo that actually
    /// wrote — the `Library` plugs `VersionChanged` in here (§3.2).
    notify: Option<Notifier>,
}

impl<C: CatalogAccess> std::fmt::Debug for EditSession<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditSession")
            .field("version", &self.version)
            .field("settings", &self.settings)
            .field("pending", &self.pending)
            .field("last_commit", &self.last_commit)
            .field("amend_window", &self.amend_window)
            .field("notify", &self.notify.as_ref().map(|_| "…"))
            .finish_non_exhaustive()
    }
}

impl<C: CatalogAccess> EditSession<C> {
    /// Opens a session on the version's head.
    ///
    /// A head written by a newer engine (newer `schema` or `process`) is
    /// refused with [`LeylineError::NewerSettings`]: the client shows the
    /// best cached preview with a warning instead (`docs/pipeline.md` §3.4).
    pub fn open(mut catalog: C, version: VersionId) -> Result<EditSession<C>> {
        let settings = catalog.with(|catalog| {
            let head = catalog.version_head(version)?;
            Settings::parse(&catalog.revision(head)?.settings_json)
        })?;
        if settings.schema > CURRENT_SCHEMA {
            return Err(LeylineError::NewerSettings {
                schema: settings.schema,
            });
        }
        // Also refuses a revision that predates the stage map: `process`
        // survives parsing as an unknown field, and rendering it as if it
        // were absent would silently give it another engine's pixels
        // (ADR 0043 §5).
        settings.validate()?;
        crate::stages::check_known(&settings)?;
        Ok(EditSession {
            catalog,
            version,
            settings,
            pending: Pending::Clean,
            last_commit: None,
            amend_window: DEFAULT_AMEND_WINDOW,
            notify: None,
        })
    }

    /// Registers a callback invoked after every write to the version's
    /// history (commit, amendment, undo, redo). One callback at most.
    pub fn with_notifier(mut self, notify: impl FnMut(VersionId) + Send + 'static) -> Self {
        self.notify = Some(Box::new(notify));
        self
    }

    /// Overrides the amendment window (§17: 2 seconds, configurable).
    pub fn set_amend_window(&mut self, window: Duration) {
        self.amend_window = window;
    }

    /// The version this session edits.
    pub fn version(&self) -> VersionId {
        self.version
    }

    /// The complete current develop state, pending changes included.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Updates one parameter in memory — no catalog write, real-time preview
    /// only. Called on every cursor movement.
    ///
    /// The value is validated immediately: an out-of-range or mistyped value
    /// leaves the state untouched.
    pub fn set(&mut self, param: Param, value: Value) -> Result<()> {
        let previous = self.settings.clone();
        apply(&mut self.settings, param, value)?;
        if let Err(invalid) = self.settings.validate() {
            self.settings = previous;
            return Err(invalid);
        }
        self.pending = match self.pending {
            Pending::Clean => Pending::One(param),
            Pending::One(p) if p == param => Pending::One(param),
            _ => Pending::Many,
        };
        Ok(())
    }

    /// Turns the photograph a quarter, with its crop, masks and spots
    /// (`Settings::quarter_turned`). In memory, like [`EditSession::set`];
    /// the caller commits. Several fields move at once, so it is never
    /// folded into the previous revision.
    pub fn quarter_turn(&mut self, turn: QuarterTurn) -> Result<()> {
        let turned = self.settings.quarter_turned(turn)?;
        turned.validate()?;
        self.settings = turned;
        self.pending = Pending::Many;
        Ok(())
    }

    /// Commit point: persists the pending state and returns the head.
    ///
    /// The session decides alone between amendment and new revision (§17):
    /// when the pending change touches exactly the parameter of the previous
    /// commit, within the amendment window, and the catalog guards allow it,
    /// the head is amended in place. Otherwise a new revision is committed.
    /// With nothing pending, the current head is returned unchanged.
    pub fn commit(&mut self) -> Result<RevisionId> {
        self.commit_from(None)
    }

    /// [`EditSession::commit`], attributing the revision to the preset that
    /// produced it (ADR 0058 §5).
    ///
    /// A commit carrying a preset is never an amendment: applying a preset is
    /// a new revision by specification (`docs/presets.md` §5.1), and folding
    /// it into the previous one would lose exactly the provenance being
    /// recorded.
    pub fn commit_from(&mut self, from_preset: Option<(PresetId, u32)>) -> Result<RevisionId> {
        let now = Instant::now();
        let version = self.version;
        let head = match self.pending {
            Pending::Clean => return self.catalog.with(|c| c.version_head(version)),
            Pending::One(param) => {
                // Only ever on the way to a write: pinning a state nobody
                // persists would tell the session it had recorded versions
                // the catalog never saw.
                crate::stages::pin(&mut self.settings);
                let in_window = from_preset.is_none()
                    && self.last_commit.is_some_and(|(p, at)| {
                        p == param && now.duration_since(at) <= self.amend_window
                    });
                // Disjoint fields: the settings are read while the handle is
                // borrowed for the write, which is what lets the lock be
                // taken and given back inside `with` (ADR 0120 §1).
                let settings = &self.settings;
                let amended = if in_window {
                    self.catalog.with(|c| c.try_amend_head(version, settings))?
                } else {
                    None
                };
                let head = match amended {
                    Some(amendment) => amendment.revision,
                    None => self
                        .catalog
                        .with(|c| c.commit_revision_from(version, settings, from_preset))?,
                };
                self.last_commit = Some((param, now));
                head
            }
            Pending::Many => {
                crate::stages::pin(&mut self.settings);
                let settings = &self.settings;
                let head = self
                    .catalog
                    .with(|c| c.commit_revision_from(version, settings, from_preset))?;
                self.last_commit = None;
                head
            }
        };
        self.pending = Pending::Clean;
        self.notify_write();
        Ok(head)
    }

    /// Commits any pending state, then moves the head back one revision.
    ///
    /// Returns the new head, or `None` at the initial revision. The session
    /// state reloads from the new head; the undone revision stays reachable.
    pub fn undo(&mut self) -> Result<Option<RevisionId>> {
        self.commit()?;
        let version = self.version;
        let moved = self.catalog.with(|c| c.undo_version(version))?;
        self.reload_head(moved)?;
        if moved.is_some() {
            self.notify_write();
        }
        Ok(moved)
    }

    /// Commits any pending state, then moves the head forward one revision.
    ///
    /// Returns the new head, or `None` when there is nothing to redo.
    pub fn redo(&mut self) -> Result<Option<RevisionId>> {
        self.commit()?;
        let version = self.version;
        let moved = self.catalog.with(|c| c.redo_version(version))?;
        self.reload_head(moved)?;
        if moved.is_some() {
            self.notify_write();
        }
        Ok(moved)
    }

    /// The revision chain of the version, head first.
    ///
    /// `&mut self` since ADR 0120: reading the history is an operation like
    /// any other, and an operation is where the catalog's lock is taken.
    pub fn history(&mut self) -> Result<Vec<RevisionRow>> {
        let version = self.version;
        self.catalog.with(|c| c.version_history(version))
    }

    /// Commits any pending state, then jumps the head directly to `revision`
    /// — a browsable history panel's "jump to this point", beyond
    /// [`EditSession::undo`]/[`EditSession::redo`]'s one-link-at-a-time
    /// movement. Like those two, no revision is created or deleted, and
    /// jumping away from a revision keeps it reachable.
    pub fn checkout(&mut self, revision: RevisionId) -> Result<RevisionId> {
        self.commit()?;
        let version = self.version;
        self.catalog
            .with(|c| c.checkout_revision(version, revision))?;
        self.reload_head(Some(revision))?;
        self.notify_write();
        Ok(revision)
    }

    /// Migrates the version's head to the engine's current process version
    /// (`docs/pipeline.md` §4.5): a new revision with the exact same
    /// parameter values, re-rendered under a newer process contract — e.g.
    /// a photo imported before lens correction existed picking it up
    /// without the user touching a single slider.
    ///
    /// Always its own revision, never an amendment (§4.5: "conserve les
    /// anciennes" — reprocessing keeps prior results reachable, it doesn't
    /// extend the last edit's history entry). A no-op when every stage the
    /// revision uses is already at its current version: returns the current
    /// head unchanged, without writing a new revision.
    pub fn reprocess(&mut self) -> Result<RevisionId> {
        self.commit()?;
        let before = self.settings.stages.clone();
        // Dropping the recorded versions and pinning again is exactly the
        // migration: every active stage takes this engine's current version
        // (ADR 0043 §3), which is what the old `process = CURRENT_PROCESS`
        // did for the whole pipeline at once.
        self.settings.stages.clear();
        crate::stages::pin(&mut self.settings);
        let version = self.version;
        if self.settings.stages == before {
            return self.catalog.with(|c| c.version_head(version));
        }
        let settings = &self.settings;
        let head = self
            .catalog
            .with(|c| c.commit_revision(version, settings))?;
        self.last_commit = None;
        self.notify_write();
        Ok(head)
    }

    /// Reports a history write to the registered notifier, if any.
    fn notify_write(&mut self) {
        let version = self.version;
        if let Some(notify) = self.notify.as_mut() {
            notify(version);
        }
    }

    /// Reloads the in-memory state after the head moved, and breaks the
    /// amendment chain: the next commit always creates a revision.
    fn reload_head(&mut self, moved: Option<RevisionId>) -> Result<()> {
        if let Some(head) = moved {
            let json = self.catalog.with(|c| c.revision(head))?.settings_json;
            self.settings = Settings::parse(&json)?;
            self.pending = Pending::Clean;
            self.last_commit = None;
        }
        Ok(())
    }
}

impl<C: CatalogAccess> Drop for EditSession<C> {
    /// Closing the session commits the pending state: nothing is ever lost
    /// (`docs/engine-api.md` §10.1). A failing drop-commit is unreportable
    /// and ignored; call [`EditSession::commit`] explicitly to observe errors.
    fn drop(&mut self) {
        let _ = self.commit();
    }
}

/// `base` with `changes` applied, computed in memory and written nowhere:
/// what a client renders to *show* settings it has not committed — a slider
/// mid-drag, a group looked at without its values (ADR 0163). Each change
/// goes through the mapping [`EditSession::set`] uses, and the result is
/// validated as a session validates it, so the view cannot show something a
/// commit would not produce.
///
/// Not a session on purpose: dropping an [`EditSession`] *commits* its
/// pending state (§10.1), so a session opened only to compute a view writes
/// a revision.
pub fn settings_with(
    base: &Settings,
    changes: impl IntoIterator<Item = (Param, Value)>,
) -> Result<Settings> {
    let mut settings = base.clone();
    for (param, value) in changes {
        apply(&mut settings, param, value)?;
    }
    settings.validate()?;
    Ok(settings)
}

/// Applies one typed value to the matching settings field.
///
/// `pub(crate)` so a preset can be laid over a [`Settings`] **without** a
/// session and therefore without a revision (ADR 0058 §4, `presets::overlay`):
/// showing a preset before applying it must go through exactly this mapping,
/// or the trial would render something the application would not produce.
pub(crate) fn apply(settings: &mut Settings, param: Param, value: Value) -> Result<()> {
    match (param, value) {
        (Param::Exposure, Value::Float(v)) => settings.exposure = v,
        (Param::Rotation, Value::Float(v)) => settings.rotation = v,
        (Param::Perspective, Value::Perspective(v)) => settings.perspective = v,
        (Param::Lut, Value::Lut(v)) => settings.lut = v,
        (Param::Contrast, Value::Int(v)) => settings.contrast = v,
        (Param::Highlights, Value::Int(v)) => settings.highlights = v,
        (Param::Shadows, Value::Int(v)) => settings.shadows = v,
        (Param::Whites, Value::Int(v)) => settings.whites = v,
        (Param::Blacks, Value::Int(v)) => settings.blacks = v,
        (Param::Clarity, Value::Int(v)) => settings.clarity = v,
        (Param::Texture, Value::Int(v)) => settings.texture = v,
        (Param::Dehaze, Value::Int(v)) => settings.dehaze = v,
        (Param::HighlightRolloff, Value::Int(v)) => {
            settings.output_rendering.highlight_rolloff = v;
        }
        (Param::HighlightReconstruction, Value::HighlightReconstruction(v)) => {
            settings.highlight_reconstruction = v;
        }
        (Param::Demosaic, Value::Demosaic(v)) => settings.demosaic = v,
        (Param::Vibrance, Value::Int(v)) => settings.vibrance = v,
        (Param::Saturation, Value::Int(v)) => settings.saturation = v,
        (Param::Monochrome, Value::Bool(v)) => settings.monochrome = v,
        (Param::ToneCurve, Value::ToneCurve(v)) => settings.tone_curve = v,
        (Param::ParametricCurve, Value::ParametricCurve(v)) => settings.parametric_curve = v,
        (Param::Levels, Value::Levels(v)) => settings.levels = v,
        (Param::Moire, Value::Int(v)) => settings.moire = v,
        (Param::SpotRemoval, Value::SpotRemoval(v)) => settings.spot_removal = v,
        (Param::RedEye, Value::RedEye(v)) => settings.red_eye = v,
        (Param::Backdrop, Value::Backdrop(v)) => settings.backdrop = v,
        (Param::LocalAdjustment(index), Value::LocalAdjustment(v)) => match v {
            Some(adjustment) if index < settings.local_adjustments.len() => {
                settings.local_adjustments[index] = adjustment;
            }
            Some(adjustment) if index == settings.local_adjustments.len() => {
                settings.local_adjustments.push(adjustment);
            }
            None if index < settings.local_adjustments.len() => {
                settings.local_adjustments.remove(index);
            }
            _ => {
                return Err(LeylineError::InvalidSettings(format!(
                    "local_adjustments index {index} out of bounds"
                )));
            }
        },
        (Param::WhiteBalance, Value::WhiteBalance(v)) => settings.white_balance = v,
        (Param::LocalAdjustments, Value::LocalAdjustments(v)) => settings.local_adjustments = v,
        (Param::LensCorrection, Value::LensCorrection(v)) => settings.lens_correction = v,
        (Param::Defringe, Value::Defringe(v)) => settings.defringe = v,
        (Param::Reshape, Value::Reshape(v)) => settings.reshape = v,
        (Param::HslBand(index), Value::HslBand(band)) => {
            if index >= settings.hsl.len() {
                return Err(LeylineError::InvalidSettings(format!(
                    "hsl band index {index} out of bounds"
                )));
            }
            settings.hsl[index] = band;
        }
        (Param::ColorGrading, Value::ColorGrading(v)) => settings.color_grading = v,
        (Param::NoiseReduction, Value::NoiseReduction(v)) => settings.noise_reduction = v,
        (Param::Sharpening, Value::Sharpening(v)) => settings.sharpening = v,
        (Param::Crop, Value::Crop(v)) => settings.crop = v,
        (Param::Vignette, Value::Vignette(v)) => settings.vignette = v,
        (Param::Grain, Value::Grain(v)) => settings.grain = v,
        (Param::CameraProfile, Value::CameraProfile(v)) => settings.camera_profile = v,
        (param, value) => {
            return Err(LeylineError::InvalidSettings(format!(
                "value {value:?} does not fit parameter {param:?}"
            )));
        }
    }
    Ok(())
}
