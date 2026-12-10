//! The screen's profile (ADR 0174): the one place photo pixels pass through
//! on their way to Slint.
//!
//! Every image of a *photograph* (the grid, the loupe, develop, the
//! comparison, tethering, the import dialog's thumbnails) is built by one of
//! the functions below, so that it is drawn in the screen's profile. Chrome,
//! the map, the histogram and the curve graph are not photographs and do not
//! come here.
//!
//! The transform in effect is process-wide rather than a field of `App`:
//! images are built in places that never see `App` (the event pump, the
//! tethering frame), and a transform is a property of the screen, of which
//! there is one per window and one window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use leyline_sdk::DisplayTransform;

mod system;

static CURRENT: RwLock<Option<Arc<DisplayTransform>>> = RwLock::new(None);

/// Transforms already built, by profile path (ADR 0174 §5): going back to a
/// monitor already visited costs nothing.
static BUILT: Mutex<Option<HashMap<PathBuf, Arc<DisplayTransform>>>> = Mutex::new(None);

/// What the *Screen profile* preference holds (ADR 0174 §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The profile the system gives the window's monitor.
    Automatic,
    /// No conversion: what Studio did before ADR 0174.
    Srgb,
    /// A profile named by hand.
    File(PathBuf),
}

impl Choice {
    /// Reads the two stored fields. A `"file"` without a path is sRGB rather
    /// than an error: a preferences file edited by hand degrades towards
    /// "no conversion", which is what every older version did.
    pub(crate) fn from_stored(kind: Option<&str>, file: Option<&Path>) -> Self {
        match (kind, file) {
            (Some("srgb"), _) => Self::Srgb,
            (Some("file"), Some(path)) => Self::File(path.to_path_buf()),
            (Some("file"), None) => Self::Srgb,
            _ => Self::Automatic,
        }
    }

    /// The word stored for the choice; `None` for the default.
    pub(crate) fn stored_kind(&self) -> Option<String> {
        match self {
            Self::Automatic => None,
            Self::Srgb => Some("srgb".to_owned()),
            Self::File(_) => Some("file".to_owned()),
        }
    }

    /// The chip the preferences dialog highlights.
    pub(crate) fn index(&self) -> i32 {
        match self {
            Self::Automatic => 0,
            Self::Srgb => 1,
            Self::File(_) => 2,
        }
    }
}

/// What the preference line under the choice says (ADR 0174 §6): a closed
/// set of words, the sentences being in the `.slint` behind `@tr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    /// A profile is in use; the name is the file's.
    InUse(String),
    /// sRGB was chosen.
    Srgb,
    /// Automatic, and the system gave no profile.
    NoneFound,
    /// Automatic, on a platform whose profile Leyline does not read yet
    /// (macOS, ADR 0174 §4): saying "the system gives none" would be false.
    NotRead,
    /// The profile could not be used; Studio fell back to sRGB.
    Unusable(String),
}

impl Status {
    /// The word handed to `PreferencesState.screen-profile-status`.
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::InUse(_) => "in-use",
            Self::Srgb => "srgb",
            Self::NoneFound => "none-found",
            Self::NotRead => "not-read",
            Self::Unusable(_) => "unusable",
        }
    }

    /// The profile's file name, for the line that names it.
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::InUse(name) | Self::Unusable(name) => name,
            Self::Srgb | Self::NoneFound | Self::NotRead => "",
        }
    }
}

/// Puts `choice` into effect for the window's `monitor` (winit's name, when
/// the window exists) and says how it went. Never fails: a profile that
/// cannot serve leaves sRGB in effect (ADR 0174 §6).
pub(crate) fn apply(choice: &Choice, monitor: Option<&str>) -> Status {
    let path = match choice {
        Choice::Srgb => {
            set(None);
            return Status::Srgb;
        }
        Choice::File(path) => path.clone(),
        Choice::Automatic => match system::profile(monitor) {
            Some(system::Located::File(path)) => path,
            #[cfg(target_os = "linux")]
            Some(system::Located::Bytes { name, icc }) => {
                return match DisplayTransform::from_icc_bytes(&icc) {
                    Ok(transform) => {
                        let shown = transform.description().map_or(name, str::to_owned);
                        set(Some(Arc::new(transform)));
                        Status::InUse(shown)
                    }
                    Err(reason) => {
                        eprintln!("warning: screen profile {name}: {reason}");
                        set(None);
                        Status::Unusable(name)
                    }
                };
            }
            None => {
                set(None);
                return if system::READS_PROFILES {
                    Status::NoneFound
                } else {
                    Status::NotRead
                };
            }
        },
    };
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    match transform_for(&path) {
        Ok(transform) => {
            set(Some(transform));
            Status::InUse(name)
        }
        Err(reason) => {
            eprintln!("warning: screen profile {}: {reason}", path.display());
            set(None);
            Status::Unusable(name)
        }
    }
}

fn transform_for(path: &Path) -> Result<Arc<DisplayTransform>, String> {
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    let built = built.get_or_insert_with(HashMap::new);
    if let Some(transform) = built.get(path) {
        return Ok(Arc::clone(transform));
    }
    let transform = Arc::new(DisplayTransform::load(path).map_err(|e| e.to_string())?);
    built.insert(path.to_path_buf(), Arc::clone(&transform));
    Ok(transform)
}

fn set(transform: Option<Arc<DisplayTransform>>) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = transform;
}

fn current() -> Option<Arc<DisplayTransform>> {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Converts packed RGB8 photo pixels in place for the screen.
pub(crate) fn convert_rgb8(rgb8: &mut [u8]) {
    if let Some(transform) = current() {
        transform.apply(rgb8);
    }
}

/// A photograph's pixels, as a Slint image drawn in the screen's profile.
pub(crate) fn rgb8_image(data: &[u8], width: u32, height: u32) -> slint::Image {
    let mut buffer =
        slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(data, width, height);
    convert_rgb8(buffer.make_mut_bytes());
    slint::Image::from_rgb8(buffer)
}

/// A photograph's cache file, as a Slint image drawn in the screen's
/// profile.
///
/// Without a profile in effect this is exactly `Image::load_from_path`, so
/// an sRGB screen pays nothing for ADR 0174. With one, the file is decoded
/// here rather than by Slint, so its pixels can be converted first.
pub(crate) fn image_from_path(path: &Path) -> Result<slint::Image, String> {
    let cannot = || format!("cannot load preview {}", path.display());
    if current().is_none() {
        return slint::Image::load_from_path(path).map_err(|_| cannot());
    }
    let decoded = image::open(path).map_err(|_| cannot())?.to_rgb8();
    Ok(rgb8_image(
        decoded.as_raw(),
        decoded.width(),
        decoded.height(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_choice_reads_back() {
        for choice in [
            Choice::Automatic,
            Choice::Srgb,
            Choice::File(PathBuf::from("/x/screen.icc")),
        ] {
            let file = match &choice {
                Choice::File(path) => Some(path.as_path()),
                _ => None,
            };
            assert_eq!(
                Choice::from_stored(choice.stored_kind().as_deref(), file),
                choice
            );
        }
    }

    #[test]
    fn a_file_choice_without_a_file_is_srgb() {
        assert_eq!(Choice::from_stored(Some("file"), None), Choice::Srgb);
        assert_eq!(Choice::from_stored(Some("bogus"), None), Choice::Automatic);
    }

    #[test]
    fn an_unusable_profile_falls_back_to_srgb_and_says_so() {
        let dir = std::env::temp_dir().join(format!("leyline-screen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_default();
        let path = dir.join("broken.icc");
        std::fs::write(&path, b"not a profile").unwrap_or_default();
        let status = apply(&Choice::File(path), None);
        assert_eq!(status, Status::Unusable("broken.icc".to_owned()));
        assert!(current().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
