//! The pixel buffer previews are built from, and its downscaling.
//!
//! Previews are always 8-bit RGB: the engine renders or converts to this
//! format before caching. Scaling is a plain box filter — every source pixel
//! contributes exactly once per destination pixel — so it is deterministic
//! and free of sampling artefacts when shrinking, which is the only
//! direction previews ever go.

use std::path::Path;

use rayon::prelude::*;

use crate::PreviewError;

/// An owned, tightly packed, interleaved 8-bit RGB image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb8 {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Rgb8 {
    /// Wraps a pixel buffer; `data` must hold exactly
    /// `width * height * 3` samples and both dimensions must be non-zero.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Rgb8, PreviewError> {
        check_size(width, height, data.len())?;
        Ok(Rgb8 {
            width,
            height,
            data,
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel data, `width * height * 3` samples.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Pixel data, mutable — for a transform that rewrites samples in place
    /// without changing the geometry, which is the only thing the invariant
    /// here protects (a color transform, `leyline_color`).
    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Reads back a PNG this crate previously wrote (always 8-bit RGB, see
    /// `cache::write_png`) — used to compute a histogram from an
    /// already-rendered/cached preview file without re-running the develop
    /// pipeline.
    pub fn load_png(path: &Path) -> Result<Rgb8, PreviewError> {
        let file = std::io::BufReader::new(std::fs::File::open(path)?);
        let mut reader = png::Decoder::new(file).read_info()?;
        let size = reader.output_buffer_size().ok_or_else(|| {
            PreviewError::InvalidImage("cannot size the PNG output buffer".to_owned())
        })?;
        let mut data = vec![0u8; size];
        let info = reader.next_frame(&mut data)?;
        data.truncate(info.buffer_size());
        Rgb8::new(info.width, info.height, data)
    }

    /// Per-channel 8-bit histogram: bin `[c][v]` counts samples of channel
    /// `c` (0=R, 1=G, 2=B) equal to `v`.
    pub fn histogram(&self) -> [[u32; 256]; 3] {
        let mut bins = [[0u32; 256]; 3];
        for pixel in self.data.chunks_exact(3) {
            for (channel, &sample) in pixel.iter().enumerate() {
                bins[channel][sample as usize] += 1;
            }
        }
        bins
    }

    /// Returns the image scaled so its longest edge is at most `max_edge`,
    /// preserving aspect ratio. Never upscales: an image already small
    /// enough is returned unchanged.
    pub fn scaled_to_fit(&self, max_edge: u32) -> Rgb8 {
        match fitted(self.width, self.height, max_edge) {
            Some((width, height)) => self.box_scaled(width, height),
            None => self.clone(),
        }
    }

    /// Returns the image scaled to fit inside a `max_width` x `max_height`
    /// box, preserving aspect ratio (the print module's paper-size
    /// dimensioning, ADR 0036 — a box constraint rather than
    /// [`scaled_to_fit`](Self::scaled_to_fit)'s single longest-edge one).
    /// Never upscales: an image already small enough on both axes is
    /// returned unchanged.
    pub fn scaled_to_fit_box(&self, max_width: u32, max_height: u32) -> Rgb8 {
        if self.width <= max_width && self.height <= max_height {
            return self.clone();
        }
        let scale = (f64::from(max_width) / f64::from(self.width))
            .min(f64::from(max_height) / f64::from(self.height));
        let out_width = ((f64::from(self.width) * scale).round() as u32).max(1);
        let out_height = ((f64::from(self.height) * scale).round() as u32).max(1);
        self.box_scaled(out_width, out_height)
    }

    /// Box-filter downscale to exactly `out_width` x `out_height`: each
    /// destination pixel is the average of its source rectangle. Output
    /// rows are independent integer sums, so they run in parallel with a
    /// result identical to the sequential loop.
    fn box_scaled(&self, out_width: u32, out_height: u32) -> Rgb8 {
        Rgb8 {
            width: out_width,
            height: out_height,
            data: box_scale(
                &self.data,
                (self.width, self.height),
                (out_width, out_height),
                |mean| mean as u8,
            ),
        }
    }
}

/// An owned, tightly packed, interleaved 16-bit RGB image — what a 16-bit
/// TIFF or PNG export is written from. Same invariant and same box filter as
/// [`Rgb8`], at a depth a wide-gamut file needs to keep its gradients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb16 {
    width: u32,
    height: u32,
    data: Vec<u16>,
}

impl Rgb16 {
    /// Wraps a pixel buffer; `data` must hold exactly
    /// `width * height * 3` samples and both dimensions must be non-zero.
    pub fn new(width: u32, height: u32, data: Vec<u16>) -> Result<Rgb16, PreviewError> {
        check_size(width, height, data.len())?;
        Ok(Rgb16 {
            width,
            height,
            data,
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel data, `width * height * 3` samples.
    pub fn data(&self) -> &[u16] {
        &self.data
    }

    /// [`Rgb8::scaled_to_fit`] at 16 bits.
    pub fn scaled_to_fit(&self, max_edge: u32) -> Rgb16 {
        match fitted(self.width, self.height, max_edge) {
            Some((width, height)) => Rgb16 {
                width,
                height,
                data: box_scale(
                    &self.data,
                    (self.width, self.height),
                    (width, height),
                    |mean| mean as u16,
                ),
            },
            None => self.clone(),
        }
    }
}

/// Refuses a buffer that is not `width * height` RGB pixels.
fn check_size(width: u32, height: u32, samples: usize) -> Result<(), PreviewError> {
    if width == 0 || height == 0 {
        return Err(PreviewError::InvalidImage(format!(
            "zero dimension: {width}x{height}"
        )));
    }
    let expected = width as usize * height as usize * 3;
    if samples != expected {
        return Err(PreviewError::InvalidImage(format!(
            "buffer holds {samples} samples, {width}x{height} RGB needs {expected}"
        )));
    }
    Ok(())
}

/// The size a `width` x `height` image takes so its longest edge is
/// `max_edge`, aspect kept; `None` when it already fits — never upscales.
fn fitted(width: u32, height: u32, max_edge: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= max_edge {
        return None;
    }
    let scale = |edge: u32| -> u32 {
        let rounded =
            (u64::from(edge) * u64::from(max_edge) + u64::from(longest) / 2) / u64::from(longest);
        (rounded as u32).max(1)
    };
    Some((scale(width), scale(height)))
}

/// Box-filter downscale of interleaved RGB samples to exactly `to`: each
/// destination pixel is the rounded mean of its source rectangle. Generic
/// over the sample depth; `narrow` turns a mean already in range back into
/// a sample.
fn box_scale<T>(data: &[T], from: (u32, u32), to: (u32, u32), narrow: fn(u64) -> T) -> Vec<T>
where
    T: Copy + Default + Send + Sync + Into<u64>,
{
    let (w, h) = (from.0 as usize, from.1 as usize);
    let (ow, oh) = (to.0 as usize, to.1 as usize);
    let mut out = vec![T::default(); ow * oh * 3];
    out.par_chunks_mut(ow * 3).enumerate().for_each(|(y, row)| {
        let sy0 = y * h / oh;
        let sy1 = ((y + 1) * h).div_ceil(oh).max(sy0 + 1);
        for (x, pixel) in row.chunks_exact_mut(3).enumerate() {
            let sx0 = x * w / ow;
            let sx1 = ((x + 1) * w).div_ceil(ow).max(sx0 + 1);
            let mut sum = [0u64; 3];
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let offset = (sy * w + sx) * 3;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += data[offset + channel].into();
                    }
                }
            }
            let count = ((sy1 - sy0) * (sx1 - sx0)) as u64;
            for (value, total) in pixel.iter_mut().zip(sum) {
                *value = narrow((total + count / 2) / count);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uniform(width: u32, height: u32, rgb: [u8; 3]) -> Rgb8 {
        let data = rgb.repeat(width as usize * height as usize).to_vec();
        Rgb8::new(width, height, data).unwrap()
    }

    #[test]
    fn new_validates_the_buffer() {
        assert!(matches!(
            Rgb8::new(0, 4, vec![]),
            Err(PreviewError::InvalidImage(_))
        ));
        assert!(matches!(
            Rgb8::new(2, 2, vec![0; 11]),
            Err(PreviewError::InvalidImage(_))
        ));
        assert!(Rgb8::new(2, 2, vec![0; 12]).is_ok());
    }

    #[test]
    fn scaling_preserves_aspect_ratio() {
        let scaled = uniform(6000, 4000, [10, 20, 30]).scaled_to_fit(256);
        assert_eq!((scaled.width(), scaled.height()), (256, 171));

        let portrait = uniform(4000, 6000, [0, 0, 0]).scaled_to_fit(256);
        assert_eq!((portrait.width(), portrait.height()), (171, 256));
    }

    #[test]
    fn scaling_never_upscales() {
        let image = uniform(200, 100, [1, 2, 3]);
        assert_eq!(image.scaled_to_fit(256), image);
        assert_eq!(image.scaled_to_fit(200), image);
    }

    #[test]
    fn extreme_ratios_keep_at_least_one_pixel() {
        let scaled = uniform(10_000, 2, [7, 7, 7]).scaled_to_fit(100);
        assert_eq!((scaled.width(), scaled.height()), (100, 1));
    }

    #[test]
    fn a_uniform_image_stays_uniform() {
        let scaled = uniform(999, 501, [10, 200, 45]).scaled_to_fit(64);
        assert!(scaled.data().chunks(3).all(|px| px == [10, 200, 45]));
    }

    #[test]
    fn box_fit_bounds_both_dimensions_and_preserves_aspect_ratio() {
        let scaled = uniform(6000, 4000, [10, 20, 30]).scaled_to_fit_box(1000, 500);
        assert_eq!((scaled.width(), scaled.height()), (750, 500));

        let portrait = uniform(4000, 6000, [0, 0, 0]).scaled_to_fit_box(1000, 500);
        assert_eq!((portrait.width(), portrait.height()), (333, 500));
    }

    #[test]
    fn box_fit_never_upscales() {
        let image = uniform(200, 100, [1, 2, 3]);
        assert_eq!(image.scaled_to_fit_box(1000, 1000), image);
        assert_eq!(image.scaled_to_fit_box(200, 100), image);
    }

    #[test]
    fn histogram_counts_every_sample_once() {
        let image = Rgb8::new(2, 1, vec![0, 128, 255, 0, 128, 255]).unwrap();
        let bins = image.histogram();
        assert_eq!(bins[0][0], 2);
        assert_eq!(bins[1][128], 2);
        assert_eq!(bins[2][255], 2);
        assert_eq!(bins[0].iter().sum::<u32>(), 2);
    }

    #[test]
    fn load_png_round_trips_what_write_png_wrote() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("test.png");
        let image = Rgb8::new(
            3,
            2,
            vec![
                10, 20, 30, 40, 50, 60, 70, 80, 90, 1, 2, 3, 4, 5, 6, 7, 8, 9,
            ],
        )
        .unwrap();
        crate::cache::write_png(&path, &image).unwrap();
        let loaded = Rgb8::load_png(&path).unwrap();
        assert_eq!(loaded, image);
    }

    #[test]
    fn averages_the_source_rectangle() {
        // Two pixels collapse into one: the result is their rounded mean.
        let image = Rgb8::new(2, 1, vec![0, 10, 255, 100, 20, 0]).unwrap();
        let scaled = image.scaled_to_fit(1);
        assert_eq!(scaled.data(), [50, 15, 128]);
    }

    #[test]
    fn a_16_bit_image_averages_at_full_depth_and_keeps_its_aspect() {
        // Two columns, 0 and 65535: their mean is mid-grey at 16 bits, a
        // value 8 bits cannot hold.
        let data: Vec<u16> = [0u16, 0, 0, 65535, 65535, 65535].repeat(2);
        let image = Rgb16::new(2, 2, data).unwrap();
        let half = image.scaled_to_fit(1);
        assert_eq!((half.width(), half.height()), (1, 1));
        assert_eq!(half.data(), &[32768, 32768, 32768]);
        assert_eq!(image.scaled_to_fit(4), image);
        assert!(Rgb16::new(2, 2, vec![0; 3]).is_err());
    }
}
