//! Strokes a solid straight line with round joins and butt ends directly into an [`Outline`].
//!
//! Gives exactly the curves that `PathBuilder::stroke_outline` gives by way of two
//! `tiny_skia_path` paths. Every other stroke still takes that way.
//!
//! Ported from tiny-skia-path 0.12.0, `stroker.rs` and `path_geometry.rs`, and changed: reduced to
//! this one style, and writes the outline in one pass. Under the following license:
//!
//! ```text
//! Copyright (c) 2011 Google Inc. All rights reserved.
//! Copyright (c) 2020 Yevhenii Reizner All rights reserved.
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are
//! met:
//!
//!   * Redistributions of source code must retain the above copyright
//!     notice, this list of conditions and the following disclaimer.
//!
//!   * Redistributions in binary form must reproduce the above copyright
//!     notice, this list of conditions and the following disclaimer in
//!     the documentation and/or other materials provided with the
//!     distribution.
//!
//!   * Neither the name of the copyright holder nor the names of its
//!     contributors may be used to endorse or promote products derived
//!     from this software without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
//! "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
//! LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
//! A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
//! OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
//! SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
//! LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
//! DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
//! THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
//! (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//! ```

#[cfg(test)]
mod tests;

use super::{Outline, STROKE_RESOLUTION_SCALE};
use crate::{PathCurve, Point, point};

/// tiny-skia's `SCALAR_NEARLY_ZERO`.
const NEARLY_ZERO: f32 = 1.0 / 4096.0;

/// The weight of a conic that is exactly a quarter of a circle.
const QUADRANT_WEIGHT: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Below this, the squares and products in here stay far from overflowing, so tiny-skia's handling
/// of overflow is left out. Lines beyond it aren't accepted.
const MAX_COORDINATE: f32 = 1e9;

/// The room that a line's curves need, unless it is very wide: two per segment and up to six per
/// corner.
pub(super) const CURVES_PER_POINT: usize = 8;

/// Whether the points and the width are ones that [`stroke`] can take.
pub(super) fn accepts(points: &[Point<f32>], width: f32) -> bool {
    width > 0.0
        && width <= MAX_COORDINATE
        && points
            .iter()
            .all(|p| p.x.abs() <= MAX_COORDINATE && p.y.abs() <= MAX_COORDINATE)
}

/// Strokes the line through `points` into the empty `room`. Points too close to the one before them are skipped.
pub(super) fn stroke(points: &[Point<f32>], width: f32, room: Vec<PathCurve>) -> Vec<PathCurve> {
    let resolution_scale = STROKE_RESOLUTION_SCALE;
    let radius = width * 0.5;
    let tolerance = NEARLY_ZERO * (1.0 / (resolution_scale * 4.0));
    let mut outer = Outline {
        curves: room,
        ..Default::default()
    };
    let mut inner = Inner::default();
    let Some((&first, rest)) = points.split_first() else {
        return outer.curves;
    };
    let mut from = first;
    let mut last_unit_normal = None;
    for &to in rest {
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        if dx.abs() <= tolerance && dy.abs() <= tolerance {
            continue;
        }
        let Some(direction) = with_length(dx * resolution_scale, dy * resolution_scale, 1.0) else {
            continue;
        };
        let unit_normal = point(direction.y, -direction.x);
        let normal = point(unit_normal.x * radius, unit_normal.y * radius);
        match last_unit_normal {
            None => {
                outer.move_to(point(from.x + normal.x, from.y + normal.y));
                inner.move_to(point(from.x - normal.x, from.y - normal.y));
            }
            Some(before) => join(before, from, unit_normal, radius, &mut outer, &mut inner),
        }
        outer.line_to(point(to.x + normal.x, to.y + normal.y));
        inner.line_to(point(to.x - normal.x, to.y - normal.y));
        from = to;
        last_unit_normal = Some(unit_normal);
    }
    inner.append_reversed(&mut outer);
    outer.close();
    debug_assert!(!outer.non_finite, "accepted points give finite curves");
    outer.curves
}

/// Rounds the side of a corner that opens, and takes the other side through the corner.
fn join(
    before: Point<f32>,
    pivot: Point<f32>,
    after: Point<f32>,
    radius: f32,
    outer: &mut Outline,
    inner: &mut Inner,
) {
    let dot = before.x * after.x + before.y * after.y;
    if dot >= 0.0 && (1.0 - dot).abs() <= NEARLY_ZERO {
        return;
    }
    let clockwise = before.x * after.y > before.y * after.x;
    let side = if clockwise { 1.0 } else { -1.0 };
    let before = point(before.x * side, before.y * side);
    let after = point(after.x * side, after.y * side);
    let mut conics = [Conic::default(); 3];
    let count = arc(before, after, clockwise, pivot, radius, &mut conics);
    if count == 0 {
        return;
    }
    let end = point(pivot.x - after.x * radius, pivot.y - after.y * radius);
    if clockwise {
        let mut from = outer.current;
        for conic in &conics[..count] {
            conic.to_quads(from, &mut |ctrl, to| outer.curve_to(to, ctrl));
            from = conic.to;
        }
        inner.line_to(pivot);
        inner.line_to(end);
    } else {
        let mut from = inner.current();
        for conic in &conics[..count] {
            conic.to_quads(from, &mut |ctrl, to| inner.curve_to(to, ctrl));
            from = conic.to;
        }
        outer.line_to(pivot);
        outer.line_to(end);
    }
}

/// The side of the stroke that the outline returns along, kept until the line ends.
#[derive(Default)]
struct Inner {
    points: Vec<Point<f32>>,
    /// Per segment, whether it is a quadratic, whose control point comes before its end.
    quadratics: Vec<bool>,
}

impl Inner {
    fn current(&self) -> Point<f32> {
        self.points.last().copied().unwrap_or_default()
    }

    fn move_to(&mut self, to: Point<f32>) {
        self.points.push(to);
    }

    fn line_to(&mut self, to: Point<f32>) {
        self.points.push(to);
        self.quadratics.push(false);
    }

    fn curve_to(&mut self, to: Point<f32>, ctrl: Point<f32>) {
        self.points.extend_from_slice(&[ctrl, to]);
        self.quadratics.push(true);
    }

    fn append_reversed(&self, outer: &mut Outline) {
        let mut points = self.points.iter().rev().copied();
        let Some(end) = points.next() else {
            return;
        };
        outer.line_to(end);
        for &quadratic in self.quadratics.iter().rev() {
            let ctrl = if quadratic { points.next() } else { None };
            let Some(to) = points.next() else {
                return;
            };
            match ctrl {
                Some(ctrl) => outer.curve_to(to, ctrl),
                None => outer.line_to(to),
            }
        }
    }
}

/// The vector scaled to a length, unless it is zero.
#[inline]
fn with_length(x: f32, y: f32, length: f32) -> Option<Point<f32>> {
    let (wide_x, wide_y) = (x as f64, y as f64);
    let scale = (length as f64 / (wide_x * wide_x + wide_y * wide_y).sqrt()) as f32;
    let (x, y) = (x * scale, y * scale);
    (x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)).then(|| point(x, y))
}

/// A piece of a circle, from wherever the outline is.
#[derive(Clone, Copy, Default)]
struct Conic {
    ctrl: Point<f32>,
    to: Point<f32>,
    weight: f32,
}

/// Writes the arc between two unit vectors, at most half a turn apart, and returns its length.
#[inline]
fn arc(
    from: Point<f32>,
    to: Point<f32>,
    clockwise: bool,
    pivot: Point<f32>,
    radius: f32,
    conics: &mut [Conic; 3],
) -> usize {
    // The end, turned so that the arc starts at (1, 0) and goes towards (0, 1).
    let x = from.x * to.x + from.y * to.y;
    let y = from.x * to.y - from.y * to.x;
    if y.abs() <= NEARLY_ZERO && x > 0.0 {
        return 0;
    }
    let y = if clockwise { y } else { -y };
    let quadrants = if y == 0.0 {
        2
    } else if x > 0.0 {
        0
    } else {
        1
    };
    const AXES: [Point<f32>; 3] = [point(1.0, 0.0), point(0.0, 1.0), point(-1.0, 0.0)];
    const CORNERS: [Point<f32>; 2] = [point(1.0, 1.0), point(-1.0, 1.0)];
    for quadrant in 0..quadrants {
        conics[quadrant] = Conic {
            ctrl: CORNERS[quadrant],
            to: AXES[quadrant + 1],
            weight: QUADRANT_WEIGHT,
        };
    }
    let mut count = quadrants;
    let axis = AXES[quadrants];
    let dot = axis.x * x + axis.y * y;
    if dot < 1.0 {
        let half_cos = ((1.0 + dot) / 2.0).sqrt();
        let ctrl = with_length(axis.x + x, axis.y + y, 1.0 / half_cos).unwrap_or_default();
        if axis != ctrl {
            conics[count] = Conic {
                ctrl,
                to: point(x, y),
                weight: half_cos,
            };
            count += 1;
        }
    }
    let flip = if clockwise { 1.0 } else { -1.0 };
    let (x_to_x, x_to_y) = (radius * from.x, radius * from.y);
    let (y_to_x, y_to_y) = (radius * (-from.y * flip), radius * (from.x * flip));
    let place = |p: Point<f32>| {
        point(
            p.x * x_to_x + p.y * y_to_x + pivot.x,
            p.x * x_to_y + p.y * y_to_y + pivot.y,
        )
    };
    for conic in &mut conics[..count] {
        conic.ctrl = place(conic.ctrl);
        conic.to = place(conic.to);
    }
    count
}

impl Conic {
    /// Passes on the control point and the end of each quadratic.
    #[inline]
    fn to_quads(self, from: Point<f32>, quad: &mut impl FnMut(Point<f32>, Point<f32>)) {
        /// Maximum error, in logical pixels.
        const TOLERANCE: f32 = 0.25;
        const MAX_LEVELS: u32 = 4;
        // So short an arc that its weight rounds to that of a parabola.
        if self.weight == 1.0 {
            return quad(self.ctrl, self.to);
        }
        let a = self.weight - 1.0;
        let k = a / (4.0 * (2.0 + a));
        let x = k * (from.x - 2.0 * self.ctrl.x + self.to.x);
        let y = k * (from.y - 2.0 * self.ctrl.y + self.to.y);
        let mut error = (x * x + y * y).sqrt();
        let mut levels = 0;
        while levels < MAX_LEVELS && error > TOLERANCE {
            error *= 0.25;
            levels += 1;
        }
        // A single quadratic would be visibly off, so there are always two.
        self.subdivide(from, levels.max(1), quad);
    }

    #[inline]
    fn subdivide(
        self,
        from: Point<f32>,
        levels: u32,
        quad: &mut impl FnMut(Point<f32>, Point<f32>),
    ) {
        let Self { ctrl, to, weight } = self;
        let scale = 1.0 / (1.0 + weight);
        let weighted = point(weight * ctrl.x, weight * ctrl.y);
        let mut middle = point(
            (from.x + (weighted.x + weighted.x) + to.x) * scale * 0.5,
            (from.y + (weighted.y + weighted.y) + to.y) * scale * 0.5,
        );
        let mut first = point((from.x + weighted.x) * scale, (from.y + weighted.y) * scale);
        let mut second = point((weighted.x + to.x) * scale, (weighted.y + to.y) * scale);
        // Rounding must not make a piece turn back where the whole doesn't.
        let between = |a: f32, b: f32, c: f32| (a - b) * (c - b) <= 0.0;
        if between(from.y, ctrl.y, to.y) {
            if !between(from.y, middle.y, to.y) {
                let nearer_start = (middle.y - from.y).abs() < (middle.y - to.y).abs();
                middle.y = if nearer_start { from.y } else { to.y };
            }
            if !between(from.y, first.y, middle.y) {
                first.y = from.y;
            }
            if !between(middle.y, second.y, to.y) {
                second.y = to.y;
            }
        }
        if levels <= 1 {
            quad(first, middle);
            quad(second, to);
            return;
        }
        let half = |ctrl, to| Self {
            ctrl,
            to,
            weight: (0.5 + weight * 0.5).sqrt(),
        };
        half(first, middle).subdivide_deeper(from, levels - 1, quad);
        half(second, to).subdivide_deeper(middle, levels - 1, quad);
    }

    /// Only wide strokes get here, so it stays out of the way of inlining.
    #[inline(never)]
    fn subdivide_deeper(
        self,
        from: Point<f32>,
        levels: u32,
        quad: &mut dyn FnMut(Point<f32>, Point<f32>),
    ) {
        self.subdivide(from, levels, &mut |ctrl, to| quad(ctrl, to));
    }
}
