//! The buffers that renderers upload a scene's paths from.

use super::{PaintedPath, PathPaint};
use crate::{PathCurve, PathTile};

/// A frame's paths as the three arrays that the path shaders read.
///
/// A renderer keeps one instance, so that a frame writes into memory it already has. New memory
/// costs more than the writing, since the system clears every page of it.
#[derive(Debug, Default)]
pub struct PathBuffers {
    // Never shrinks: after a frame with many curves, memory for that many stays until the
    // renderer is dropped.
    paints: Vec<PathPaint>,
    curves: Vec<PathCurve>,
    tiles: Vec<PathTile>,
}

impl PathBuffers {
    /// Replaces the contents with these paths.
    pub fn fill(&mut self, paths: &[PaintedPath]) {
        self.paints.clear();
        self.curves.clear();
        self.tiles.clear();
        for path in paths {
            path.append_to(&mut self.paints, &mut self.curves, &mut self.tiles);
        }
    }

    /// One entry per path.
    pub fn paints(&self) -> &[PathPaint] {
        &self.paints
    }

    /// The curves that the tiles refer to.
    pub fn curves(&self) -> &[PathCurve] {
        &self.curves
    }

    /// One entry per quad to draw.
    pub fn tiles(&self) -> &[PathTile] {
        &self.tiles
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, ContentMask, PathBuilder, black, point, px, size};

    fn zigzag(points: usize, scale: f32) -> PaintedPath {
        let mut line = PathBuilder::stroke(px(3.));
        line.move_to(point(px(0.), px(0.)));
        for at in 1..points {
            line.line_to(point(px(at as f32 * 7.), px((at % 2) as f32 * 90.)));
        }
        let mask = ContentMask {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(900.), px(100.))),
        };
        PaintedPath::new(line.build().unwrap(), scale, mask, black().into())
    }

    /// Nothing of an earlier frame may reach the next one, whichever of them is larger.
    #[test]
    fn a_kept_instance_matches_a_fresh_one() {
        let large = [zigzag(100, 1.5), zigzag(40, 1.), zigzag(60, 2.)];
        let small = [zigzag(5, 1.), zigzag(12, 1.5)];
        let mut kept = PathBuffers::default();
        for paths in [&large[..], &small, &[], &small, &large] {
            kept.fill(paths);
            let mut fresh = PathBuffers::default();
            fresh.fill(paths);
            assert_eq!(kept.paints(), fresh.paints());
            assert_eq!(kept.curves(), fresh.curves());
            assert_eq!(kept.tiles(), fresh.tiles());
            assert_eq!(kept.paints().len(), paths.len());
            assert_eq!(kept.tiles().is_empty(), paths.is_empty());
        }
    }
}
