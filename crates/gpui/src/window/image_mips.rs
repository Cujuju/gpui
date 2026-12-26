//! Reduced copies of raster images, so that an image drawn much smaller than its pixel size
//! averages its pixels instead of skipping most of them.

use crate::{AtlasTile, Bounds, DevicePixels, ScaledPixels, Size, point, size};

/// Two neighboring mip levels of an image. Each level halves the previous one's size, and level
/// 0 is the image itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MipSelection {
    /// The finer of the two levels.
    pub(super) level: u32,
    /// How much the next level contributes, from 0 to 1.
    pub(super) coarser_weight: f32,
}

impl MipSelection {
    /// Selects the levels for drawing an image of `image` pixels at `painted` pixels. Returns
    /// `None` when neither axis shrinks to half or less: bilinear filtering of the image itself
    /// then still reads nearly every pixel and stays sharper.
    pub(super) fn new(image: Size<DevicePixels>, painted: Size<ScaledPixels>) -> Option<Self> {
        let texels_per_pixel =
            (image.width.0 as f32 / painted.width.0).max(image.height.0 as f32 / painted.height.0);
        let coarsest = image.width.0.max(image.height.0).checked_ilog2()?;
        let lod = texels_per_pixel.log2();
        if !lod.is_finite() || lod < 1. || coarsest < 2 {
            return None;
        }
        let level = (lod as u32).min(coarsest - 1);
        Some(Self {
            level,
            coarser_weight: (lod - level as f32).min(1.),
        })
    }
}

fn level_size(image: Size<DevicePixels>, level: u32) -> Size<DevicePixels> {
    image.map(|length| DevicePixels((length.0 >> level).max(1)))
}

/// Where two neighboring mip levels are stored in one atlas tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MipTileLayout {
    finer: Size<DevicePixels>,
    coarser: Bounds<DevicePixels>,
}

impl MipTileLayout {
    /// The layout of `level` and the next level of an image.
    pub(super) fn new(image: Size<DevicePixels>, level: u32) -> Self {
        let finer = level_size(image, level);
        // Along the shorter side, which keeps the tile within the atlas's size limit longest.
        let origin = if finer.width >= finer.height {
            point(DevicePixels(0), finer.height)
        } else {
            point(finer.width, DevicePixels(0))
        };
        Self {
            finer,
            coarser: Bounds::new(origin, level_size(image, level + 1)),
        }
    }

    fn tile_size(&self) -> Size<DevicePixels> {
        let end = self.coarser.bottom_right();
        size(self.finer.width.max(end.x), self.finer.height.max(end.y))
    }

    /// Reduces `image`, straight-alpha pixels of 4 bytes with alpha last, to both levels.
    pub(super) fn build(
        &self,
        image_size: Size<DevicePixels>,
        image: &[u8],
    ) -> (Size<DevicePixels>, Vec<u8>) {
        let tile_size = self.tile_size();
        let stride = tile_size.width.0 as usize;
        let mut tile = vec![[0; 4]; stride * tile_size.height.0 as usize];
        let finer = downscale(image.as_chunks().0, image_size, self.finer);
        let coarser = downscale(&finer, self.finer, self.coarser.size);
        for (pixels, bounds) in [
            (
                &finer,
                Bounds::new(point(DevicePixels(0), DevicePixels(0)), self.finer),
            ),
            (&coarser, self.coarser),
        ] {
            let width = bounds.size.width.0 as usize;
            let left = bounds.origin.x.0 as usize;
            let top = bounds.origin.y.0 as usize;
            for (row, pixels) in pixels.chunks_exact(width).enumerate() {
                let start = (top + row) * stride + left;
                tile[start..start + width].copy_from_slice(pixels);
            }
        }
        (tile_size, tile.into_flattened())
    }

    /// Splits a tile filled by [`Self::build`] into its two levels.
    pub(super) fn split(&self, tile: AtlasTile, coarser_weight: f32) -> ImageTile {
        ImageTile {
            finer: AtlasTile {
                bounds: Bounds::new(tile.bounds.origin, self.finer),
                ..tile
            },
            coarser: Some(CoarserLevel {
                bounds: Bounds::new(tile.bounds.origin + self.coarser.origin, self.coarser.size),
                weight: coarser_weight,
            }),
        }
    }
}

/// The part of the atlas an image is drawn from.
#[derive(Clone, Copy, Debug)]
pub(super) struct ImageTile {
    pub(super) finer: AtlasTile,
    pub(super) coarser: Option<CoarserLevel>,
}

/// The next smaller mip level, in the same atlas texture.
#[derive(Clone, Copy, Debug)]
pub(super) struct CoarserLevel {
    bounds: Bounds<DevicePixels>,
    pub(super) weight: f32,
}

impl CoarserLevel {
    /// The part of this level that shows what `crop` shows of the finer level in `finer`.
    pub(super) fn crop(
        &self,
        finer: Bounds<DevicePixels>,
        crop: Bounds<DevicePixels>,
    ) -> Bounds<ScaledPixels> {
        // The level's, the finer level's and the crop's origin and length along an axis.
        let axis = |level: [DevicePixels; 2], finer: [DevicePixels; 2], crop: [DevicePixels; 2]| {
            let [level_origin, level_length] = level.map(|value| value.0 as f32);
            let [finer_origin, finer_length] = finer.map(|value| value.0 as f32);
            let [crop_origin, crop_length] = crop.map(|value| value.0 as f32);
            let scale = level_length / finer_length;
            // At least a texel, all of it in the level, so filtering stays inside.
            let length = (crop_length * scale).max(1.);
            let start = ((crop_origin - finer_origin) * scale).min(level_length - length);
            (ScaledPixels(level_origin + start), ScaledPixels(length))
        };
        let x_axis = |bounds: Bounds<DevicePixels>| [bounds.origin.x, bounds.size.width];
        let y_axis = |bounds: Bounds<DevicePixels>| [bounds.origin.y, bounds.size.height];
        let (x, width) = axis(x_axis(self.bounds), x_axis(finer), x_axis(crop));
        let (y, height) = axis(y_axis(self.bounds), y_axis(finer), y_axis(crop));
        Bounds::new(point(x, y), size(width, height))
    }
}

/// The source pixels that one target pixel covers along an axis.
struct Coverage {
    first: usize,
    /// How much of each source pixel is covered, in units of `1 / target length` pixels.
    weights: Vec<f32>,
}

fn coverages(source: usize, target: usize) -> impl Iterator<Item = Coverage> {
    (0..target).map(move |index| {
        let (start, end) = (index * source, (index + 1) * source);
        let first = start / target;
        let weights = (first..end.div_ceil(target))
            .map(|pixel| (end.min((pixel + 1) * target) - start.max(pixel * target)) as f32)
            .collect();
        Coverage { first, weights }
    })
}

/// Averages the source area that each target pixel covers. Colors are weighted by alpha, so
/// transparent pixels don't tint their neighbors.
fn downscale(
    pixels: &[[u8; 4]],
    source: Size<DevicePixels>,
    target: Size<DevicePixels>,
) -> Vec<[u8; 4]> {
    let [source_width, source_height, target_width, target_height] =
        [source.width, source.height, target.width, target.height].map(|length| length.0 as usize);
    let columns: Vec<_> = coverages(source_width, target_width).collect();
    let mut output = Vec::with_capacity(target_width * target_height);
    // For each source column, the covered rows' alpha-weighted colors, then their alpha.
    let mut column_sums = vec![[0f32; 4]; source_width];
    // The weights of a target pixel add up to its area in the units of `Coverage`.
    let area = source_width as f32 * source_height as f32;
    for row in coverages(source_height, target_height) {
        column_sums.fill([0.; 4]);
        for (y, weight) in (row.first..).zip(&row.weights) {
            let source_row = &pixels[y * source_width..][..source_width];
            for (sum, &[blue, green, red, alpha]) in column_sums.iter_mut().zip(source_row) {
                let alpha = f32::from(alpha) * weight;
                sum[0] += f32::from(blue) * alpha;
                sum[1] += f32::from(green) * alpha;
                sum[2] += f32::from(red) * alpha;
                sum[3] += alpha;
            }
        }
        output.extend(columns.iter().map(|column| {
            let covered = &column_sums[column.first..][..column.weights.len()];
            let mut sum = [0f32; 4];
            for (column_sum, weight) in covered.iter().zip(&column.weights) {
                for (total, value) in sum.iter_mut().zip(column_sum) {
                    *total += value * weight;
                }
            }
            let [blue, green, red, alpha] = sum;
            if alpha == 0. {
                return [0; 4];
            }
            // `f32::round` is a slow function call on x86-64 without SSE4.1.
            let round = |value: f32| (value + 0.5) as u8;
            [
                round(blue / alpha),
                round(green / alpha),
                round(red / alpha),
                round(alpha / area),
            ]
        }));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(width: i32, height: i32) -> Size<DevicePixels> {
        size(DevicePixels(width), DevicePixels(height))
    }

    fn select(image: Size<DevicePixels>, painted: (f32, f32)) -> Option<(u32, f32)> {
        MipSelection::new(
            image,
            size(ScaledPixels(painted.0), ScaledPixels(painted.1)),
        )
        .map(|selection| (selection.level, selection.coarser_weight))
    }

    #[test]
    fn levels_follow_the_axis_that_shrinks_most() {
        let image = pixels(64, 32);
        assert_eq!(select(image, (64., 32.)), None);
        assert_eq!(select(image, (33., 17.)), None);
        assert_eq!(select(image, (32., 16.)), Some((1, 0.)));
        assert_eq!(select(image, (64., 8.)), Some((2, 0.)));
        let (level, weight) = select(image, (24., 12.)).unwrap();
        assert_eq!(level, 1);
        assert!((weight - (4f32 / 3.).log2()).abs() < 1e-6);
        // Past the last level, which is one pixel.
        assert_eq!(select(image, (0.01, 0.01)), Some((5, 1.)));
        assert_eq!(select(pixels(2, 2), (0.1, 0.1)), None);
        assert_eq!(select(pixels(0, 0), (1., 1.)), None);
    }

    #[test]
    fn downscaling_averages_the_covered_area() {
        let gray = |value| [value, value, value, 255];
        // Each target pixel covers one and a half source pixels.
        let output = downscale(&[gray(0), gray(90), gray(210)], pixels(3, 1), pixels(2, 1));
        assert_eq!(output, [gray(30), gray(170)]);

        let output = downscale(
            &[gray(0), gray(100), gray(40), gray(60)],
            pixels(2, 2),
            pixels(1, 1),
        );
        assert_eq!(output, [gray(50)]);
    }

    #[test]
    fn transparent_pixels_do_not_tint_the_average() {
        let output = downscale(
            &[[200, 100, 50, 255], [0, 255, 0, 0]],
            pixels(2, 1),
            pixels(1, 1),
        );
        assert_eq!(output, [[200, 100, 50, 128]]);
    }

    #[test]
    fn levels_are_stored_side_by_side_along_the_shorter_side() {
        for (image, tile_size, coarser) in [
            (
                pixels(16, 8),
                pixels(8, 6),
                Bounds::new(point(DevicePixels(0), DevicePixels(4)), pixels(4, 2)),
            ),
            (
                pixels(8, 16),
                pixels(6, 8),
                Bounds::new(point(DevicePixels(4), DevicePixels(0)), pixels(2, 4)),
            ),
        ] {
            let layout = MipTileLayout::new(image, 1);
            assert_eq!(layout.coarser, coarser);
            let bytes = [10, 20, 30, 255].repeat((image.width.0 * image.height.0) as usize);
            let (size, bytes) = layout.build(image, &bytes);
            assert_eq!(size, tile_size);
            for (index, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
                let position = point(
                    DevicePixels(index as i32 % size.width.0),
                    DevicePixels(index as i32 / size.width.0),
                );
                let filled = position.x < layout.finer.width && position.y < layout.finer.height
                    || position.x >= coarser.origin.x
                        && position.x < coarser.right()
                        && position.y >= coarser.origin.y
                        && position.y < coarser.bottom();
                assert_eq!(*pixel == [10, 20, 30, 255], filled, "{position:?}");
            }
        }
    }

    #[test]
    fn crops_of_the_coarser_level_match_and_stay_inside_it() {
        let finer = Bounds::new(point(DevicePixels(100), DevicePixels(50)), pixels(8, 8));
        let level = CoarserLevel {
            bounds: Bounds::new(point(DevicePixels(100), DevicePixels(58)), pixels(4, 4)),
            weight: 0.5,
        };
        let expected = |x, y, width, height| {
            Bounds::new(
                point(ScaledPixels(x), ScaledPixels(y)),
                size(ScaledPixels(width), ScaledPixels(height)),
            )
        };
        assert_eq!(level.crop(finer, finer), expected(100., 58., 4., 4.));
        let crop = Bounds::new(point(DevicePixels(103), DevicePixels(52)), pixels(4, 3));
        assert_eq!(level.crop(finer, crop), expected(101.5, 59., 2., 1.5));
        let corner = Bounds::new(point(DevicePixels(107), DevicePixels(57)), pixels(1, 1));
        assert_eq!(level.crop(finer, corner), expected(103., 61., 1., 1.));
    }
}
