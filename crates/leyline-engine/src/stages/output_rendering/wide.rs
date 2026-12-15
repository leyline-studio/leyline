//! Output rendering into a wider space than sRGB, for an export that asks
//! for one (ADR 0027 §1).
//!
//! Not a new version of the stage: a revision does not choose its output
//! space, the export does, and a revision rendered for the screen still
//! goes through [`super::v1`] untouched. This is v1's second exit — the
//! same highlight roll-off, then Rec. 2020 → Adobe RGB (1998) instead of
//! sRGB, encoded with that space's 563/256 gamma. Greens and cyans sRGB
//! would clip on the way survive here; what Adobe RGB cannot hold either is
//! clipped, once, at the end, as in v1.

use leyline_color::{
    OutputSpace, REC2020_TO_LINEAR_ADOBE_RGB, REC2020_TO_LINEAR_DISPLAY_P3, REC2020_TO_LINEAR_SRGB,
    apply_matrix,
};

use super::v1::{knee, rolloff};
use crate::pixels::Pixels;
use crate::stages::kernel::v1::{display, par_rows};

/// [`super::v1::render_output`], written in `space` instead of sRGB: the
/// same roll-off, then the space's own matrix and transfer curve. One loop
/// for every wide space, so a new one is a matrix and a curve, not a copy.
///
/// sRGB is not routed here — v1 is frozen and stays the only sRGB path.
pub(crate) fn render_wide(px: &mut Pixels, highlight_rolloff: i32, space: OutputSpace) {
    let (matrix, encode): (_, fn(f32) -> f32) = match space {
        OutputSpace::AdobeRgb => (REC2020_TO_LINEAR_ADOBE_RGB, OutputSpace::encode_adobe_rgb),
        // Display P3 shares sRGB's curve.
        OutputSpace::DisplayP3 => (REC2020_TO_LINEAR_DISPLAY_P3, display),
        // Never sent here (v1 is), but the same arithmetic if it were.
        OutputSpace::Srgb => (REC2020_TO_LINEAR_SRGB, display),
    };
    let knee = knee(highlight_rolloff);
    par_rows(px, |row| {
        for rgb in row.chunks_exact_mut(3) {
            for sample in rgb.iter_mut() {
                *sample = rolloff(*sample, knee);
            }
            let out = apply_matrix(
                matrix,
                [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2])],
            );
            for (sample, value) in rgb.iter_mut().zip(out) {
                *sample = encode((value as f32).clamp(0.0, 1.0));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_pixel(rgb: [f32; 3]) -> Pixels {
        Pixels {
            width: 1,
            height: 1,
            data: rgb.to_vec(),
        }
    }

    #[test]
    fn white_stays_white_and_a_grey_stays_neutral() {
        let mut white = one_pixel([1.0, 1.0, 1.0]);
        render_wide(&mut white, 0, OutputSpace::AdobeRgb);
        assert!(
            white.data.iter().all(|v| (v - 1.0).abs() < 1e-4),
            "{:?}",
            white.data
        );
        let mut grey = one_pixel([0.18, 0.18, 0.18]);
        render_wide(&mut grey, 0, OutputSpace::AdobeRgb);
        let expected = OutputSpace::encode_adobe_rgb(0.18);
        assert!(
            grey.data.iter().all(|v| (v - expected).abs() < 1e-4),
            "{:?}",
            grey.data
        );
    }

    #[test]
    fn a_green_srgb_clips_keeps_its_shade_in_both_wide_spaces() {
        // A green just outside sRGB and inside both wide spaces: sRGB has to
        // clip its red below zero (-0.03), P3 (+0.09) and Adobe RGB (+0.17)
        // still hold it. A greener one, [0.1, 0.6, 0.1], would fall outside
        // P3 as well — P3 reaches less far towards green-cyan.
        let green = [0.20, 0.60, 0.10];
        let mut srgb = one_pixel(green);
        crate::stages::output_rendering::v1::render_output(&mut srgb, 0);
        let mut adobe = one_pixel(green);
        render_wide(&mut adobe, 0, OutputSpace::AdobeRgb);
        assert_eq!(srgb.data[0], 0.0, "{:?}", srgb.data);
        assert!(adobe.data[0] > 0.0, "{:?}", adobe.data);
        let mut p3 = one_pixel(green);
        render_wide(&mut p3, 0, OutputSpace::DisplayP3);
        assert!(p3.data[0] > 0.0, "{:?}", p3.data);
    }
}
