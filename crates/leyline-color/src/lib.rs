//! Color management (ICC) for the Leyline engine.
//!
//! V1's scope was fixed, not general (ADR 0015): the render pipeline
//! (`leyline-engine` `process1`/`process2`) works entirely in sRGB, and this
//! crate's only job was to make that assumption explicit and
//! machine-checkable by handing exporters the canonical sRGB ICC profile to
//! embed, generated through LittleCMS rather than a profile shipped as a
//! binary blob.
//!
//! ADR 0027 widens this crate's surface, at the **output** boundary only —
//! the render pipeline's internal working space is unchanged (still sRGB,
//! still no new process version): loading an arbitrary destination ICC
//! profile and transforming rendered sRGB pixels into it, for non-sRGB
//! export, screen soft-proofing, and the print module (ADR 0036), which all
//! share this one primitive instead of each inventing their own.

// ADR 0152: no panic on a production path.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
#![forbid(unsafe_code)]

mod cube;
mod dcp;
mod display;
mod icc;
mod working_space;

pub use cube::{CubeLut, LutError};
pub use dcp::{
    DcpError, DcpProfile, FALLBACK_TEMPERATURE_K, HsvTable, Matrix3, PreparedProfile,
    xyz_d50_to_linear_rec2020,
};
pub use display::DisplayTransform;
pub use icc::{TaggedSource, Transfer, from_chromaticities, read_rgb_profile};
pub use working_space::{
    LINEAR_SRGB_TO_REC2020, REC2020_TO_LINEAR_ADOBE_RGB, REC2020_TO_LINEAR_DISPLAY_P3,
    REC2020_TO_LINEAR_SRGB, apply_matrix, camera_to_rec2020,
};

use std::path::Path;
use std::sync::OnceLock;

use lcms2::{Intent as LcmsIntent, PixelFormat, Profile, Transform};
use serde::{Deserialize, Serialize};

/// Byte range of the creation date/time field in an ICC profile header
/// (ICC.1:2010 §7.2.1): year, month, day, hour, minute, second, each a
/// big-endian `u16`.
const ICC_CREATION_DATE: std::ops::Range<usize> = 24..36;

/// Returns the canonical sRGB ICC profile, encoded as ICC bytes.
///
/// Generated once via LittleCMS's built-in sRGB primaries/transfer curve
/// and cached: every export shares the same profile bytes — *every* export,
/// not just those of one run. LittleCMS stamps the wall clock into the
/// header's creation date, which put the time of day inside every exported
/// file and made two identical exports differ by a byte, against the
/// bit-for-bit promise of `docs/pipeline.md` §5.1. The field is optional in
/// the spec and carries no colorimetry, so it is zeroed.
pub fn srgb_icc_profile() -> &'static [u8] {
    static PROFILE: OnceLock<Vec<u8>> = OnceLock::new();
    PROFILE
        .get_or_init(|| {
            #[allow(
                clippy::expect_used,
                reason = "the profile is LittleCMS's own built-in sRGB, serialized by a test"
            )]
            let mut icc = lcms2::Profile::new_srgb()
                .icc()
                .expect("LittleCMS's built-in sRGB profile always serializes");
            icc[ICC_CREATION_DATE].fill(0);
            icc
        })
        .as_slice()
}

/// The colour space an export is written in — chosen per export, never a
/// develop setting: the photograph's revision stays the same whatever file
/// is made of it (ADR 0027 §1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputSpace {
    /// sRGB: screens, the web, and most print labs. What every export was
    /// before the choice existed.
    #[default]
    Srgb,
    /// Adobe RGB (1998): a wider gamut, mostly in greens and cyans, for a
    /// colour-managed print chain.
    AdobeRgb,
    /// Display P3: about as wide as Adobe RGB but towards reds and greens,
    /// with sRGB's tone curve — what recent screens and phones show.
    DisplayP3,
}

impl OutputSpace {
    /// The profile an exported file embeds, so viewers read its numbers in
    /// the space they were written in.
    pub fn icc_profile(self) -> &'static [u8] {
        match self {
            OutputSpace::Srgb => srgb_icc_profile(),
            OutputSpace::AdobeRgb => adobe_rgb_icc_profile(),
            OutputSpace::DisplayP3 => display_p3_icc_profile(),
        }
    }

    /// The gamma-2.2 exponent Adobe RGB (1998) encodes with, 563/256.
    pub const ADOBE_RGB_GAMMA: f64 = 563.0 / 256.0;

    /// Encodes one linear Adobe RGB sample, already in [0, 1].
    pub fn encode_adobe_rgb(linear: f32) -> f32 {
        linear.powf((1.0 / Self::ADOBE_RGB_GAMMA) as f32)
    }
}

/// Returns an Adobe RGB (1998) ICC profile — its primaries, D65 white and
/// 563/256 gamma.
pub fn adobe_rgb_icc_profile() -> &'static [u8] {
    static PROFILE: OnceLock<Vec<u8>> = OnceLock::new();
    PROFILE.get_or_init(|| {
        matrix_profile(
            [(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)],
            &lcms2::ToneCurve::new(OutputSpace::ADOBE_RGB_GAMMA),
            "Adobe RGB (1998) compatible",
        )
    })
}

/// Returns a Display P3 ICC profile — DCI-P3 primaries, D65 white and the
/// sRGB tone curve.
pub fn display_p3_icc_profile() -> &'static [u8] {
    static PROFILE: OnceLock<Vec<u8>> = OnceLock::new();
    PROFILE.get_or_init(|| {
        // IEC 61966-2-1's curve, as LittleCMS's parametric type 4.
        #[allow(
            clippy::expect_used,
            reason = "fixed parameters, built and serialized by a test"
        )]
        let curve = lcms2::ToneCurve::new_parametric(
            4,
            &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045],
        )
        .expect("the sRGB curve's parameters are valid");
        matrix_profile(
            [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)],
            &curve,
            "Display P3",
        )
    })
}

/// A D65 matrix/curve RGB profile, built by LittleCMS like
/// [`srgb_icc_profile`] and with its creation date zeroed for the same
/// reason: the same bytes in every export.
fn matrix_profile(primaries: [(f64, f64); 3], curve: &lcms2::ToneCurve, name: &str) -> Vec<u8> {
    let xy = |(x, y): (f64, f64)| lcms2::CIExyY { x, y, Y: 1.0 };
    #[allow(
        clippy::expect_used,
        reason = "fixed primaries and curves, every one built and serialized by a test"
    )]
    let mut profile = Profile::new_rgb(
        &xy((0.3127, 0.3290)),
        &lcms2::CIExyYTRIPLE {
            Red: xy(primaries[0]),
            Green: xy(primaries[1]),
            Blue: xy(primaries[2]),
        },
        &[curve, curve, curve],
    )
    .expect("D65 primaries always make a profile");
    let mut description = lcms2::MLU::new(1);
    description.set_text_ascii(name, lcms2::Locale::none());
    profile.write_tag(
        lcms2::TagSignature::ProfileDescriptionTag,
        lcms2::Tag::MLU(&description),
    );
    #[allow(
        clippy::expect_used,
        reason = "fixed primaries and curves, every one built and serialized by a test"
    )]
    let mut icc = profile
        .icc()
        .expect("an RGB matrix profile always serializes");
    icc[ICC_CREATION_DATE].fill(0);
    icc
}

/// The rendering intent an [`OutputTransform`] is built with — the same
/// four ICC intents every profile-aware tool exposes (a print preset stores
/// one by name, ADR 0036).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderingIntent {
    /// Preserves the visual relationship between colors, compressing the
    /// source gamut into the destination's — the usual choice for
    /// photographic output.
    Perceptual,
    /// Preserves in-gamut colors exactly, clips out-of-gamut ones.
    RelativeColorimetric,
    /// Maximizes saturation, at the expense of hue/lightness accuracy.
    Saturation,
    /// Like relative colorimetric, but also preserves the absolute white
    /// point (no adaptation) — mainly useful for proofing.
    AbsoluteColorimetric,
}

impl Default for RenderingIntent {
    /// Relative colorimetric: the conventional default for photographic
    /// output, preserving in-gamut colors exactly.
    fn default() -> Self {
        RenderingIntent::RelativeColorimetric
    }
}

impl RenderingIntent {
    fn to_lcms(self) -> LcmsIntent {
        match self {
            RenderingIntent::Perceptual => LcmsIntent::Perceptual,
            RenderingIntent::RelativeColorimetric => LcmsIntent::RelativeColorimetric,
            RenderingIntent::Saturation => LcmsIntent::Saturation,
            RenderingIntent::AbsoluteColorimetric => LcmsIntent::AbsoluteColorimetric,
        }
    }
}

/// An error loading a destination profile or building a transform out of
/// it — always a problem with the profile itself, never with the pixels
/// being converted.
#[derive(Debug, thiserror::Error)]
pub enum ColorError {
    /// The profile file could not be read from disk.
    #[error("failed to read ICC profile at {path}: {source}")]
    Read {
        /// The path that could not be read.
        path: std::path::PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// LittleCMS rejected the profile bytes, or refused to build a
    /// transform between the two profiles (e.g. mismatched color spaces).
    #[error("invalid ICC profile or transform: {0}")]
    InvalidProfile(String),
}

/// A destination ICC profile loaded and ready to transform sRGB pixels
/// into, for export/proofing/print (ADR 0027).
pub struct OutputTransform {
    transform: Transform<[u8; 3], [u8; 3]>,
}

impl OutputTransform {
    /// Loads a destination ICC profile from disk and builds a transform
    /// from the render pipeline's working space (sRGB, gamma-encoded) into
    /// it, under the given rendering intent.
    pub fn load(profile_path: &Path, intent: RenderingIntent) -> Result<Self, ColorError> {
        let bytes = std::fs::read(profile_path).map_err(|source| ColorError::Read {
            path: profile_path.to_path_buf(),
            source,
        })?;
        Self::from_icc_bytes(&bytes, intent)
    }

    /// Builds a transform from the render pipeline's working space (sRGB,
    /// gamma-encoded) into the given destination profile's ICC bytes.
    pub fn from_icc_bytes(icc_bytes: &[u8], intent: RenderingIntent) -> Result<Self, ColorError> {
        let source = Profile::new_srgb();
        let destination =
            Profile::new_icc(icc_bytes).map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        let transform = Transform::new(
            &source,
            PixelFormat::RGB_8,
            &destination,
            PixelFormat::RGB_8,
            intent.to_lcms(),
        )
        .map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        Ok(Self { transform })
    }

    /// Transforms `rgb8` (tightly packed `[r, g, b, r, g, b, ...]`) in
    /// place, from sRGB into this transform's destination profile.
    ///
    /// Panics if `rgb8.len()` is not a multiple of 3 — every caller in this
    /// codebase builds `rgb8` from a validated `Rgb8`/image buffer, so this
    /// can never happen in practice.
    pub fn apply(&self, rgb8: &mut [u8]) {
        assert!(
            rgb8.len().is_multiple_of(3),
            "an RGB8 buffer's length is always a multiple of 3"
        );
        let pixels: &mut [[u8; 3]] = bytemuck::cast_slice_mut(rgb8);
        self.transform.transform_in_place(pixels);
    }
}

/// A screen soft-proof transform (ADR 0034, ADR 0051 §4): what the image
/// would look like once it has been through `destination`, drawn back on an
/// sRGB display.
///
/// Distinct from [`OutputTransform`], which *converts* into a destination
/// profile for a file that will be read as that profile. A soft proof goes
/// there and back — sRGB → destination → sRGB — so the result can be shown on
/// the screen the user is actually looking at, gamut clipping and all.
///
/// With `gamut_warning`, LittleCMS itself flags what the destination cannot
/// reproduce, in its alarm color. Deciding "out of gamut" ourselves by
/// comparing a round-trip against the original would give the project a second
/// definition of the term; there is one, and it is this library's.
pub struct SoftProofTransform {
    // Its own LittleCMS context, not the global one: the out-of-gamut alarm
    // color is set on a context, and setting it globally would reach into
    // every other transform the process holds.
    transform: Transform<[u8; 3], [u8; 3], lcms2::ThreadContext>,
}

impl SoftProofTransform {
    /// Loads a destination profile from disk and builds the proof transform.
    pub fn load(
        profile_path: &Path,
        intent: RenderingIntent,
        gamut_warning: bool,
    ) -> Result<Self, ColorError> {
        let bytes = std::fs::read(profile_path).map_err(|source| ColorError::Read {
            path: profile_path.to_path_buf(),
            source,
        })?;
        Self::from_icc_bytes(&bytes, intent, gamut_warning)
    }

    /// Builds the proof transform from a destination profile's ICC bytes.
    pub fn from_icc_bytes(
        icc_bytes: &[u8],
        intent: RenderingIntent,
        gamut_warning: bool,
    ) -> Result<Self, ColorError> {
        // One context per transform, because the alarm color is a property of
        // the context rather than of the transform.
        let mut context = lcms2::ThreadContext::new();
        if gamut_warning {
            // A saturated magenta, the convention every profile-aware
            // application uses for "this cannot be reproduced there".
            let mut codes = [0u16; 16];
            codes[0] = 0xFFFF;
            codes[2] = 0xFFFF;
            context.set_alarm_codes(codes);
        }
        let display = Profile::new_srgb_context(&context);
        let source = Profile::new_srgb_context(&context);
        let proofing = Profile::new_icc_context(&context, icc_bytes)
            .map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        let flags = if gamut_warning {
            lcms2::Flags::SOFT_PROOFING | lcms2::Flags::GAMUT_CHECK
        } else {
            lcms2::Flags::SOFT_PROOFING
        };
        let transform = Transform::new_proofing_context(
            &context,
            &source,
            PixelFormat::RGB_8,
            &display,
            PixelFormat::RGB_8,
            &proofing,
            intent.to_lcms(),
            // The proofing leg stays relative colorimetric whatever the
            // display intent: it answers "does this color exist there", which
            // is not a question of appearance.
            LcmsIntent::RelativeColorimetric,
            flags,
        )
        .map_err(|e| ColorError::InvalidProfile(e.to_string()))?;
        Ok(Self { transform })
    }

    /// Transforms `rgb8` in place into its soft-proofed appearance.
    ///
    /// Panics for a length that is not a multiple of 3, exactly like
    /// [`OutputTransform::apply`] and for the same reason.
    pub fn apply(&self, rgb8: &mut [u8]) {
        assert!(
            rgb8.len().is_multiple_of(3),
            "an RGB8 buffer's length is always a multiple of 3"
        );
        let pixels: &mut [[u8; 3]] = bytemuck::cast_slice_mut(rgb8);
        self.transform.transform_in_place(pixels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_has_a_valid_icc_header() {
        let icc = srgb_icc_profile();
        assert!(icc.len() > 128, "an ICC profile has at least a header");
        assert_eq!(&icc[36..40], b"acsp", "ICC magic number at offset 36");
    }

    #[test]
    fn repeated_calls_return_the_same_bytes() {
        assert_eq!(srgb_icc_profile(), srgb_icc_profile());
    }

    /// The profile carries no wall clock: it is embedded in every exported
    /// file, so a date there would make two identical exports differ by a
    /// byte — which is exactly what `docs/pipeline.md` §5.1 promises they
    /// won't. A `OnceLock` only makes the bytes stable *within* a run; the
    /// promise is across runs, and only a zeroed field gives that.
    #[test]
    fn the_profile_carries_no_creation_date() {
        assert_eq!(
            &srgb_icc_profile()[ICC_CREATION_DATE],
            &[0u8; 12],
            "LittleCMS stamps the current time here unless it is cleared"
        );
    }

    #[test]
    fn srgb_to_srgb_transform_is_near_identity() {
        let transform = OutputTransform::from_icc_bytes(
            srgb_icc_profile(),
            RenderingIntent::RelativeColorimetric,
        )
        .expect("sRGB ICC bytes are a valid profile");
        let original = [10u8, 128, 250, 0, 0, 0, 255, 255, 255];
        let mut pixels = original;
        transform.apply(&mut pixels);
        for (actual, expected) in pixels.iter().zip(original.iter()) {
            assert!(
                actual.abs_diff(*expected) <= 2,
                "sRGB->sRGB should be near-identity, got {actual} vs {expected}"
            );
        }
    }

    #[test]
    fn rejects_garbage_profile_bytes() {
        let result =
            OutputTransform::from_icc_bytes(b"not an icc profile", RenderingIntent::Perceptual);
        assert!(result.is_err());
    }
}

#[cfg(test)]
mod output_space_tests {
    use super::*;

    #[test]
    fn the_adobe_rgb_matrix_keeps_white_and_holds_a_green_srgb_cannot() {
        for row in REC2020_TO_LINEAR_ADOBE_RGB {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-5);
        }
        // Rec. 2020's own green: out of both, but far less out of Adobe RGB.
        let green = [0.0, 1.0, 0.0];
        let adobe = apply_matrix(REC2020_TO_LINEAR_ADOBE_RGB, green);
        let srgb = apply_matrix(REC2020_TO_LINEAR_SRGB, green);
        assert!(adobe[0] > srgb[0], "{adobe:?} vs {srgb:?}");
    }

    #[test]
    fn the_adobe_rgb_profile_reads_back_and_carries_no_clock() {
        let icc = adobe_rgb_icc_profile();
        assert!(icc[ICC_CREATION_DATE].iter().all(|&b| b == 0));
        let profile = Profile::new_icc(icc).unwrap();
        assert_eq!(profile.color_space(), lcms2::ColorSpaceSignature::RgbData);
        // Its white is sRGB's white: a neutral goes through as a neutral.
        let transform =
            OutputTransform::from_icc_bytes(icc, RenderingIntent::RelativeColorimetric).unwrap();
        let mut grey = [128u8, 128, 128];
        transform.apply(&mut grey);
        assert!(
            grey[0].abs_diff(grey[1]) <= 1 && grey[1].abs_diff(grey[2]) <= 1,
            "{grey:?}"
        );
        assert_eq!(OutputSpace::default().icc_profile(), srgb_icc_profile());
    }

    #[test]
    fn the_display_p3_profile_reads_back_neutral_and_carries_no_clock() {
        let icc = display_p3_icc_profile();
        assert!(icc[ICC_CREATION_DATE].iter().all(|&b| b == 0));
        for row in REC2020_TO_LINEAR_DISPLAY_P3 {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-5);
        }
        let transform =
            OutputTransform::from_icc_bytes(icc, RenderingIntent::RelativeColorimetric).unwrap();
        // Same curve and white as sRGB: a grey keeps its very numbers.
        let mut grey = [128u8, 128, 128];
        transform.apply(&mut grey);
        assert!(grey.iter().all(|&v| v.abs_diff(128) <= 1), "{grey:?}");
    }
}
