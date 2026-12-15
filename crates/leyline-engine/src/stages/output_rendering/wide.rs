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

use leyline_color::{OutputSpace, REC2020_TO_LINEAR_ADOBE_RGB, apply_matrix};

use super::v1::{knee, rolloff};
use crate::pixels::Pixels;
use crate::stages::kernel::v1::par_rows;

/// [`super::v1::render_output`], written in Adobe RGB (1998).
pub(crate) fn render_adobe_rgb(px: &mut Pixels, highlight_rolloff: i32) {
    let knee = knee(highlight_rolloff);
    par_rows(px, |row| {
        for rgb in row.chunks_exact_mut(3) {
            for sample in rgb.iter_mut() {
                *sample = rolloff(*sample, knee);
            }
            let adobe = apply_matrix(
                REC2020_TO_LINEAR_ADOBE_RGB,
                [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2])],
            );
            for (sample, value) in rgb.iter_mut().zip(adobe) {
                *sample = OutputSpace::encode_adobe_rgb((value as f32).clamp(0.0, 1.0));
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
        render_adobe_rgb(&mut white, 0);
        assert!(
            white.data.iter().all(|v| (v - 1.0).abs() < 1e-4),
            "{:?}",
            white.data
        );
        let mut grey = one_pixel([0.18, 0.18, 0.18]);
        render_adobe_rgb(&mut grey, 0);
        let expected = OutputSpace::encode_adobe_rgb(0.18);
        assert!(
            grey.data.iter().all(|v| (v - expected).abs() < 1e-4),
            "{:?}",
            grey.data
        );
    }

    #[test]
    fn a_green_srgb_clips_keeps_its_shade_in_adobe_rgb() {
        // A green between sRGB's and Adobe RGB's primaries: sRGB has to clip
        // its red below zero, Adobe RGB still holds it.
        let green = [0.10, 0.60, 0.10];
        let mut srgb = one_pixel(green);
        crate::stages::output_rendering::v1::render_output(&mut srgb, 0);
        let mut adobe = one_pixel(green);
        render_adobe_rgb(&mut adobe, 0);
        assert_eq!(srgb.data[0], 0.0, "{:?}", srgb.data);
        assert!(adobe.data[0] > 0.0, "{:?}", adobe.data);
    }
}
