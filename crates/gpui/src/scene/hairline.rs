//! Straight lines at most one device pixel wide.

use super::{ContentMask, DrawOrder, PaddedBool32, Primitive};
use crate::{Bounds, Hsla, Point, ScaledPixels, point};

/// Steps per device pixel that the ends of a hairline are cut to.
const SUBPIXELS: f64 = 64.;

/// A straight line at most one device pixel wide.
///
/// It is sampled once per column, or once per row when it is closer to vertical. Each sample
/// puts one pixel of ink into the two pixels nearest to the line.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct Hairline {
    /// The place in the drawing order.
    pub order: DrawOrder,
    /// Whether the line is sampled by rows instead of columns.
    pub steep: PaddedBool32,
    /// The whole pixels the line can touch, cut to the content mask along the sampled axis.
    pub bounds: Bounds<ScaledPixels>,
    /// The area outside of which nothing is drawn.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The color, including the opacity of lines narrower than a pixel.
    pub color: Hsla,
    /// Where the line starts along the sampled axis.
    pub start: ScaledPixels,
    /// Where the line ends along the sampled axis.
    pub end: ScaledPixels,
    /// Where the line crosses the center of the first sample in `bounds`.
    pub middle: ScaledPixels,
    /// How far the line moves across the sampled axis per sample.
    pub slope: f32,
}

impl Hairline {
    /// Returns `None` when no sample of the line is inside `content_mask`.
    pub fn new(
        [from, to]: [Point<ScaledPixels>; 2],
        content_mask: ContentMask<ScaledPixels>,
        color: Hsla,
    ) -> Option<Self> {
        let snap = |value: ScaledPixels| (f64::from(value.0) * SUBPIXELS).trunc() / SUBPIXELS;
        let from = (snap(from.x), snap(from.y));
        let to = (snap(to.x), snap(to.y));
        let steep = (to.0 - from.0).abs() <= (to.1 - from.1).abs();
        let along = |(x, y): (f64, f64)| if steep { (y, x) } else { (x, y) };
        let (mut start, mut end) = (along(from), along(to));
        if start.0 > end.0 {
            std::mem::swap(&mut start, &mut end);
        }
        let length = end.0 - start.0;
        if !(length > 0. && length.is_finite()) {
            return None;
        }

        let mask = content_mask.bounds;
        let (mask_start, mask_end) = if steep {
            (mask.top(), mask.bottom())
        } else {
            (mask.left(), mask.right())
        };
        let first = start.0.max(f64::from(mask_start.0)).floor();
        let last = end.0.min(f64::from(mask_end.0)).ceil();
        if first >= last {
            return None;
        }

        // In f64, so a far end does not move the part inside the mask.
        let slope = (end.1 - start.1) / length;
        let middle = |sample: f64| start.1 + (sample + 0.5 - start.0) * slope;
        let (a, b) = (middle(first), middle(last - 1.));
        let corner = |along: f64, across: f64| {
            let (x, y) = if steep {
                (across, along)
            } else {
                (along, across)
            };
            point(ScaledPixels(x as f32), ScaledPixels(y as f32))
        };
        Some(Self {
            order: 0,
            steep: steep.into(),
            bounds: Bounds::from_corners(
                corner(first, (a.min(b) - 0.5).floor()),
                corner(last, (a.max(b) + 0.5).floor() + 1.),
            ),
            content_mask,
            color,
            start: ScaledPixels(start.0 as f32),
            end: ScaledPixels(end.0 as f32),
            middle: ScaledPixels(a as f32),
            slope: slope as f32,
        })
    }
}

impl From<Hairline> for Primitive {
    fn from(hairline: Hairline) -> Self {
        Primitive::Hairline(hairline)
    }
}
