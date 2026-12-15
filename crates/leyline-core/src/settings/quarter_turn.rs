//! A quarter turn of the photograph: Lightroom's Rotate Left and Rotate
//! Right, on the same `rotation` angle the straighten slider writes.
//!
//! Turning the frame is not enough on its own. The crop, the masks, the
//! spots and every other placed shape live in the canvas *after* rotation
//! (ADR 0026), so a turn that left them where they were would move each of
//! them onto another part of the picture. They are turned with it.
//!
//! The canvas of `rotation + 90°` is the canvas of `rotation` turned by a
//! quarter, whatever the straighten angle: the bounding box of a rotated
//! rectangle turns with it. So in normalised coordinates a clockwise quarter
//! turn is exactly `(x, y) → (1 − y, x)`, and radii measured against the
//! larger side do not change, because the larger side does not.

use super::{BackdropZone, Crop, LocalAdjustment, Mask, Point, Settings};
use crate::error::{LeylineError, Result};

/// Which way the photograph turns, as Lightroom names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuarterTurn {
    /// Rotate Left: a quarter turn counter-clockwise.
    Left,
    /// Rotate Right: a quarter turn clockwise.
    Right,
}

impl QuarterTurn {
    fn point(self, x: f64, y: f64) -> (f64, f64) {
        match self {
            QuarterTurn::Right => (1.0 - y, x),
            QuarterTurn::Left => (y, 1.0 - x),
        }
    }

    fn degrees(self) -> f64 {
        match self {
            QuarterTurn::Right => 90.0,
            QuarterTurn::Left => -90.0,
        }
    }
}

impl Settings {
    /// These settings with the photograph turned a quarter, and everything
    /// placed on it turned along.
    ///
    /// Refused when a mask is stored as an image (a subject, a sky): its
    /// pixels cannot be turned without writing a new file, and a mask left
    /// unturned would land on the wrong part of the picture.
    pub fn quarter_turned(&self, turn: QuarterTurn) -> Result<Settings> {
        let mut turned = self.clone();
        turned.rotation = normalised_angle(self.rotation + turn.degrees());
        turned.crop = self.crop.as_ref().map(|crop| turned_crop(crop, turn));
        for spot in &mut turned.spot_removal {
            turn_point(&mut spot.target, turn);
            turn_point(&mut spot.source, turn);
        }
        for handle in &mut turned.reshape {
            turn_point(&mut handle.from, turn);
            turn_point(&mut handle.to, turn);
        }
        for eye in &mut turned.red_eye {
            turn_point(&mut eye.center, turn);
        }
        for LocalAdjustment { mask, .. } in &mut turned.local_adjustments {
            turn_mask(mask, turn)?;
        }
        let backdrop = &mut turned.backdrop;
        for region in &mut backdrop.regions {
            region.source.iter_mut().for_each(|p| turn_point(p, turn));
            for hole in &mut region.holes {
                hole.iter_mut().for_each(|p| turn_point(p, turn));
            }
            if let BackdropZone::Polygons(polygons) = &mut region.zone {
                for polygon in polygons {
                    polygon.iter_mut().for_each(|p| turn_point(p, turn));
                }
            }
        }
        for protect in &mut backdrop.protect {
            turn_mask(&mut protect.mask, turn)?;
        }
        for mask in &mut backdrop.release {
            turn_mask(mask, turn)?;
        }
        Ok(turned)
    }
}

/// The part of an angle made of whole quarter turns, and what is left of it
/// to straighten, within `[-45, 45]`: the straighten slider shows and edits
/// the second, and must not lose the first.
pub fn split_rotation(rotation: f64) -> (f64, f64) {
    let quarters = (rotation / 90.0).round() * 90.0;
    (quarters, rotation - quarters)
}

/// An angle in `(-180, 180]`: four turns the same way come back to the
/// angle they started from, not to 360.
fn normalised_angle(degrees: f64) -> f64 {
    let wrapped = degrees.rem_euclid(360.0);
    if wrapped > 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

fn turn_point(point: &mut Point, turn: QuarterTurn) {
    (point.x, point.y) = turn.point(point.x, point.y);
}

fn turned_crop(crop: &Crop, turn: QuarterTurn) -> Crop {
    // The corner that becomes the top-left one after the turn.
    let (x, y) = match turn {
        QuarterTurn::Right => (1.0 - (crop.y + crop.height), crop.x),
        QuarterTurn::Left => (crop.y, 1.0 - (crop.x + crop.width)),
    };
    Crop {
        x,
        y,
        width: crop.height,
        height: crop.width,
    }
}

fn turn_mask(mask: &mut Mask, turn: QuarterTurn) -> Result<()> {
    match mask {
        Mask::Radial { cx, cy, rx, ry, .. } => {
            (*cx, *cy) = turn.point(*cx, *cy);
            // Each radius is a fraction of the side it lies along, and the
            // sides trade places: the horizontal semi-axis becomes the
            // vertical one, same length in pixels, same angle.
            std::mem::swap(rx, ry);
        }
        Mask::Gradient { x0, y0, x1, y1 } => {
            (*x0, *y0) = turn.point(*x0, *y0);
            (*x1, *y1) = turn.point(*x1, *y1);
        }
        Mask::Brush { strokes } => {
            for dab in strokes {
                (dab.x, dab.y) = turn.point(dab.x, dab.y);
            }
        }
        Mask::Everything => {}
        Mask::Coverage { .. } => {
            return Err(LeylineError::InvalidSettings(
                "a mask stored as an image (a subject, a sky) cannot follow a quarter turn; \
                 remove it, turn the photograph, then detect it again"
                    .to_owned(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(x: f64, y: f64, width: f64, height: f64) -> Crop {
        Crop {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn four_turns_the_same_way_give_back_the_same_settings() {
        let mut settings = Settings {
            rotation: 2.5,
            crop: Some(crop(0.1, 0.2, 0.5, 0.25)),
            ..Settings::default()
        };
        settings.local_adjustments.push(LocalAdjustment {
            mask: Mask::Radial {
                cx: 0.3,
                cy: 0.6,
                rx: 0.2,
                ry: 0.1,
                angle: 15.0,
                feather: 0.5,
                inverted: false,
            },
            range: None,
            opacity: 1.0,
            adjustments: Default::default(),
        });
        for turn in [QuarterTurn::Right, QuarterTurn::Left] {
            let mut turned = settings.clone();
            for _ in 0..4 {
                turned = turned.quarter_turned(turn).unwrap();
            }
            assert!((turned.rotation - settings.rotation).abs() < 1e-9);
            let (a, b) = (turned.crop.unwrap(), settings.crop.clone().unwrap());
            for (u, v) in [
                (a.x, b.x),
                (a.y, b.y),
                (a.width, b.width),
                (a.height, b.height),
            ] {
                assert!((u - v).abs() < 1e-12, "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn left_undoes_right() {
        let settings = Settings {
            crop: Some(crop(0.1, 0.2, 0.5, 0.25)),
            ..Settings::default()
        };
        let back = settings
            .quarter_turned(QuarterTurn::Right)
            .and_then(|s| s.quarter_turned(QuarterTurn::Left))
            .unwrap();
        assert_eq!(back.rotation, 0.0);
        let (a, b) = (back.crop.unwrap(), settings.crop.unwrap());
        for (u, v) in [
            (a.x, b.x),
            (a.y, b.y),
            (a.width, b.width),
            (a.height, b.height),
        ] {
            assert!((u - v).abs() < 1e-12, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn a_crop_in_the_top_left_corner_ends_in_the_top_right_one_turned_right() {
        let turned = Settings {
            crop: Some(crop(0.0, 0.0, 0.5, 0.25)),
            ..Settings::default()
        }
        .quarter_turned(QuarterTurn::Right)
        .unwrap();
        assert_eq!(turned.rotation, 90.0);
        assert_eq!(turned.crop, Some(crop(0.75, 0.0, 0.25, 0.5)));
        assert!(turned.validate().is_ok());
    }

    #[test]
    fn an_angle_splits_into_quarter_turns_and_a_straighten() {
        assert_eq!(split_rotation(92.5), (90.0, 2.5));
        assert_eq!(split_rotation(-93.0), (-90.0, -3.0));
        assert_eq!(split_rotation(180.0), (180.0, 0.0));
        assert_eq!(split_rotation(-4.0), (0.0, -4.0));
    }

    #[test]
    fn the_angle_stays_within_half_a_turn() {
        let settings = Settings {
            rotation: 170.0,
            ..Settings::default()
        };
        let turned = settings.quarter_turned(QuarterTurn::Right).unwrap();
        assert!((turned.rotation - -100.0).abs() < 1e-9);
    }

    #[test]
    fn a_mask_stored_as_an_image_refuses_the_turn() {
        let mut settings = Settings::default();
        settings.local_adjustments.push(LocalAdjustment {
            mask: Mask::Coverage {
                path: "Masks/x.png".to_owned(),
                checksum: "blake3:00".to_owned(),
            },
            range: None,
            opacity: 1.0,
            adjustments: Default::default(),
        });
        assert!(settings.quarter_turned(QuarterTurn::Left).is_err());
    }
}
