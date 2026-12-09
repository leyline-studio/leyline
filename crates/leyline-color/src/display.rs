//! The screen's profile (ADR 0174): converting what Studio shows from sRGB
//! into the profile of the monitor it is shown on.
//!
//! A view transform, like the soft proof: nothing it produces is stored, and
//! nothing outside Studio uses it. It lives here rather than in Studio
//! because LittleCMS lives here, and so that a profile that cannot serve has
//! one definition.

use std::path::Path;

use lcms2::{
    ColorSpaceSignature, DisallowCache, Flags, GlobalContext, InfoType, Intent, Locale,
    PixelFormat, Profile, ProfileClassSignature, Transform,
};

use crate::ColorError;

/// Pixels converted per band by [`DisplayTransform::apply`]: large enough
/// that scheduling is noise, small enough that a 1024 px preview still
/// spreads over several cores.
const BAND_PIXELS: usize = 64 * 1024;

/// sRGB → the screen's profile, precomputed once (ADR 0174 §1).
///
/// Relative colorimetric with black-point compensation: the sRGB colors the
/// screen can show stay where they are, and the black of sRGB lands on the
/// screen's black instead of being clipped above it.
///
/// `Sync`, unlike the other transforms of this crate: one transform serves
/// every image Studio shows, whichever thread decodes it, so it is built
/// without LittleCMS's one-pixel cache.
pub struct DisplayTransform {
    transform: Transform<[u8; 3], [u8; 3], GlobalContext, DisallowCache>,
    description: Option<String>,
}

impl DisplayTransform {
    /// Loads a screen profile from disk.
    pub fn load(profile_path: &Path) -> Result<Self, ColorError> {
        let bytes = std::fs::read(profile_path).map_err(|source| ColorError::Read {
            path: profile_path.to_path_buf(),
            source,
        })?;
        Self::from_icc_bytes(&bytes)
    }

    /// Builds the transform from a screen profile's ICC bytes.
    ///
    /// Refused, so the caller can fall back to sRGB and say why (ADR 0174
    /// §6), is a profile that is not RGB, or one whose class is neither a
    /// display nor a color space. An output profile such as a printer's
    /// describes paper, and drawing the screen through it would be a soft
    /// proof nobody asked for.
    pub fn from_icc_bytes(icc_bytes: &[u8]) -> Result<Self, ColorError> {
        let screen =
            Profile::new_icc(icc_bytes).map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        if screen.color_space() != ColorSpaceSignature::RgbData {
            return Err(ColorError::InvalidProfile(
                "a screen profile must describe RGB".to_owned(),
            ));
        }
        if !matches!(
            screen.device_class(),
            ProfileClassSignature::DisplayClass | ProfileClassSignature::ColorSpaceClass
        ) {
            return Err(ColorError::InvalidProfile(
                "not a display profile".to_owned(),
            ));
        }
        let transform = Transform::new_flags_context(
            GlobalContext::new(),
            &Profile::new_srgb(),
            PixelFormat::RGB_8,
            &screen,
            PixelFormat::RGB_8,
            Intent::RelativeColorimetric,
            Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION,
        )
        .map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        let description = screen
            .info(InfoType::Description, Locale::none())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        Ok(Self {
            transform,
            description,
        })
    }

    /// The profile's own description (its `desc` tag), when it has one: what
    /// a person calls the profile, as opposed to where it is stored.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Converts `rgb8` (tightly packed `[r, g, b, ...]`) in place.
    ///
    /// Panics for a length that is not a multiple of 3, like
    /// [`crate::OutputTransform::apply`] and for the same reason.
    ///
    /// In bands across threads: a 2048 px preview, the size a GPU drag
    /// shows, took 23 ms on one core, more than a frame at 60 Hz (ADR 0174
    /// slice 4, `docs/measured-findings.md`). The transform holds no cache,
    /// so the bands share it.
    pub fn apply(&self, rgb8: &mut [u8]) {
        use rayon::prelude::*;
        assert!(
            rgb8.len().is_multiple_of(3),
            "an RGB8 buffer's length is always a multiple of 3"
        );
        let pixels: &mut [[u8; 3]] = bytemuck::cast_slice_mut(rgb8);
        pixels
            .par_chunks_mut(BAND_PIXELS)
            .for_each(|band| self.transform.transform_in_place(band));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use lcms2::{CIExyY, CIExyYTRIPLE, ToneCurve};

    /// A Display P3 screen profile, built rather than shipped: D65, P3
    /// primaries, the sRGB transfer curve.
    fn display_p3() -> Vec<u8> {
        let white = CIExyY {
            x: 0.3127,
            y: 0.3290,
            Y: 1.0,
        };
        let primaries = CIExyYTRIPLE {
            Red: CIExyY {
                x: 0.680,
                y: 0.320,
                Y: 1.0,
            },
            Green: CIExyY {
                x: 0.265,
                y: 0.690,
                Y: 1.0,
            },
            Blue: CIExyY {
                x: 0.150,
                y: 0.060,
                Y: 1.0,
            },
        };
        let curve =
            ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
                .unwrap();
        Profile::new_rgb(&white, &primaries, &[&curve, &curve, &curve])
            .unwrap()
            .icc()
            .unwrap()
    }

    #[test]
    fn an_srgb_screen_changes_nothing_visible() {
        let transform = DisplayTransform::from_icc_bytes(crate::srgb_icc_profile()).unwrap();
        let original: Vec<u8> = (0..=255u8).flat_map(|v| [v, 255 - v, v / 2]).collect();
        let mut converted = original.clone();
        transform.apply(&mut converted);
        let worst = original
            .iter()
            .zip(&converted)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 1, "an sRGB screen moved a value by {worst}");
        assert!(
            transform.description().is_some_and(|d| d.contains("sRGB")),
            "LittleCMS's sRGB carries a description: {:?}",
            transform.description()
        );
    }

    #[test]
    fn a_wide_gamut_screen_draws_srgb_red_inside_its_own_red() {
        let transform = DisplayTransform::from_icc_bytes(&display_p3()).unwrap();
        let mut red = [255u8, 0, 0];
        transform.apply(&mut red);
        // sRGB's red is less saturated than P3's, so in P3 terms it is about
        // (234, 51, 35): drawn as (255, 0, 0) it would be oversaturated.
        assert!(red[1] > 40, "sRGB red stayed P3's full red: {red:?}");
        let mut white = [255u8, 255, 255];
        transform.apply(&mut white);
        assert!(white.iter().all(|&v| v >= 254), "white moved: {white:?}");
    }

    #[test]
    fn bands_convert_exactly_like_one_pixel_at_a_time() {
        let transform = DisplayTransform::from_icc_bytes(&display_p3()).unwrap();
        let pixels = BAND_PIXELS * 2 + 7;
        let original: Vec<u8> = (0..pixels * 3)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let mut banded = original.clone();
        transform.apply(&mut banded);
        for (index, pixel) in original.chunks_exact(3).enumerate().step_by(997) {
            let mut alone = [pixel[0], pixel[1], pixel[2]];
            transform.apply(&mut alone);
            assert_eq!(alone, banded[index * 3..index * 3 + 3], "pixel {index}");
        }
    }

    #[test]
    fn a_profile_that_is_not_rgb_is_refused() {
        let gray = Profile::new_gray(
            &CIExyY {
                x: 0.3127,
                y: 0.3290,
                Y: 1.0,
            },
            &ToneCurve::new(2.2),
        )
        .unwrap()
        .icc()
        .unwrap();
        assert!(DisplayTransform::from_icc_bytes(&gray).is_err());
        assert!(DisplayTransform::from_icc_bytes(b"not a profile").is_err());
    }
}
