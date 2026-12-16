//! Output sharpening: the last correction before the watermark, for the
//! medium the file is going to.
//!
//! Downsizing softens, and so do ink spreading on paper and a screen's own
//! resampling; the develop module's Sharpening cannot know which of them a
//! given export will meet. This is an unsharp mask on the final pixels —
//! `value + amount × (value − blur(value))` — whose strength and radius come
//! from the medium, not from sliders, so it stays a one-word choice.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// What the exported file is for, and therefore how it is sharpened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputSharpening {
    /// No output sharpening: the pixels the develop module made.
    #[default]
    None,
    /// A screen: a fine, light mask for the softening of a downsize.
    Screen,
    /// Matte paper: ink spreads the most, so the strongest and widest mask.
    Matte,
    /// Glossy paper: ink holds its edge better than on matte, so less.
    Glossy,
}

impl OutputSharpening {
    /// `(sigma in pixels, amount)` of the unsharp mask, or `None`.
    ///
    /// Chosen by eye on downsized and printed photographs, in the range the
    /// usual output-sharpening tools use: a screen wants about half a pixel
    /// of radius, paper about one, matte more than gloss.
    fn mask(self) -> Option<(f32, f32)> {
        match self {
            OutputSharpening::None => None,
            OutputSharpening::Screen => Some((0.6, 0.8)),
            OutputSharpening::Matte => Some((1.0, 1.0)),
            OutputSharpening::Glossy => Some((0.8, 0.8)),
        }
    }

    pub(crate) fn is_none(&self) -> bool {
        *self == OutputSharpening::None
    }
}

/// A sample type the mask can run on: 8 or 16 bits.
pub(crate) trait Sample: Copy + Send + Sync {
    fn to_f32(self) -> f32;
    fn from_f32(value: f32) -> Self;
}

impl Sample for u8 {
    fn to_f32(self) -> f32 {
        f32::from(self)
    }
    fn from_f32(value: f32) -> Self {
        value.clamp(0.0, 255.0).round() as u8
    }
}

impl Sample for u16 {
    fn to_f32(self) -> f32 {
        f32::from(self)
    }
    fn from_f32(value: f32) -> Self {
        value.clamp(0.0, 65535.0).round() as u16
    }
}

/// Sharpens interleaved RGB `data` (`width * height * 3` samples) in place
/// for `medium`. A no-op for [`OutputSharpening::None`] and for an image too
/// small to have an edge.
pub(crate) fn sharpen<T: Sample>(
    data: &mut [T],
    width: usize,
    height: usize,
    medium: OutputSharpening,
) {
    let Some((sigma, amount)) = medium.mask() else {
        return;
    };
    if width < 2 || height < 2 {
        return;
    }
    let kernel = gaussian(sigma);
    let row_len = width * 3;
    let source: Vec<f32> = data.par_iter().map(|v| v.to_f32()).collect();

    // Separable blur: along each row, then down each column; edges clamp.
    let reach = kernel.len() / 2;
    let mut across = vec![0.0f32; source.len()];
    across
        .par_chunks_mut(row_len)
        .zip(source.par_chunks(row_len))
        .for_each(|(out, row)| {
            for x in 0..width {
                for channel in 0..3 {
                    let mut sum = 0.0;
                    for (k, weight) in kernel.iter().enumerate() {
                        let sx = (x + k).saturating_sub(reach).min(width - 1);
                        sum += weight * row[sx * 3 + channel];
                    }
                    out[x * 3 + channel] = sum;
                }
            }
        });
    // Down the columns a whole row at a time, tap by tap, so every read is
    // sequential and the inner loop vectorizes.
    data.par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(y, out)| {
            let mut blurred = vec![0.0f32; row_len];
            for (k, weight) in kernel.iter().enumerate() {
                let sy = (y + k).saturating_sub(reach).min(height - 1);
                let tap = &across[sy * row_len..(sy + 1) * row_len];
                for (sum, value) in blurred.iter_mut().zip(tap) {
                    *sum += weight * value;
                }
            }
            let row = &source[y * row_len..(y + 1) * row_len];
            for ((out, value), blur) in out.iter_mut().zip(row).zip(&blurred) {
                *out = T::from_f32(value + amount * (value - blur));
            }
        });
}

/// A normalized Gaussian kernel of `sigma`, three sigmas each side.
fn gaussian(sigma: f32) -> Vec<f32> {
    let reach = (3.0 * sigma).ceil().max(1.0) as i32;
    let weights: Vec<f32> = (-reach..=reach)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|w| w / total).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vertical edge, dark left half and light right half, 8x4 pixels.
    fn edge<T: Sample>(dark: f32, light: f32) -> Vec<T> {
        (0..4)
            .flat_map(|_| (0..8).flat_map(move |x| [if x < 4 { dark } else { light }; 3]))
            .map(T::from_f32)
            .collect()
    }

    #[test]
    fn none_leaves_every_sample_alone() {
        let mut data: Vec<u8> = edge(60.0, 180.0);
        let before = data.clone();
        sharpen(&mut data, 8, 4, OutputSharpening::None);
        assert_eq!(data, before);
    }

    #[test]
    fn an_edge_gains_contrast_and_flat_ground_stays_flat() {
        for medium in [
            OutputSharpening::Screen,
            OutputSharpening::Matte,
            OutputSharpening::Glossy,
        ] {
            let mut data: Vec<u8> = edge(60.0, 180.0);
            sharpen(&mut data, 8, 4, medium);
            let at = |x: usize| data[(8 + x) * 3];
            // Either side of the edge pulls away from the other.
            assert!(at(3) < 60 && at(4) > 180, "{medium:?}: {} {}", at(3), at(4));
            // Far from it, nothing moves.
            assert_eq!((at(0), at(7)), (60, 180), "{medium:?}");
        }
    }

    #[test]
    fn matte_sharpens_harder_than_glossy_and_glossy_than_screen() {
        let lift = |medium| {
            let mut data: Vec<u16> = edge(20_000.0, 40_000.0);
            sharpen(&mut data, 8, 4, medium);
            data[(8 + 4) * 3] - 40_000
        };
        let (screen, glossy, matte) = (
            lift(OutputSharpening::Screen),
            lift(OutputSharpening::Glossy),
            lift(OutputSharpening::Matte),
        );
        assert!(
            screen < glossy && glossy < matte,
            "{screen} {glossy} {matte}"
        );
    }
}
