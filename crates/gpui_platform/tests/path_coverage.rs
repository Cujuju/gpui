//! Compares the pixels of drawn paths with areas computed on the CPU, on every platform's renderer.

use anyhow::{Context as _, Result};
use gpui::{
    BgraImage, Bounds, ContentMask, DevicePixels, FillOptions, FillRule, PaintedPath, Path,
    PathBuilder, PathStyle, Pixels, Point, Scene, point, px, size,
};

const SIDE: usize = 24;
/// Eight-bit targets round each pixel, and the shader works in 32-bit floats.
const TOLERANCE: f64 = 1.;

type Corner = (f64, f64);
type Coverage = Vec<[f64; SIDE]>;

#[test]
fn edges_cover_their_exact_area() -> Result<()> {
    let shapes: &[(&str, &[Corner])] = &[
        ("flat edge", &[(2., 3.3), (21., 7.9), (21., 20.), (2., 20.)]),
        (
            "steep edge",
            &[(3.2, 2.), (9.7, 21.), (20.5, 21.), (20.5, 2.)],
        ),
        ("diagonal edge", &[(2.25, 2.), (20.25, 20.), (2.25, 20.)]),
        (
            "edges between pixels",
            &[(2.3, 3.6), (19.8, 3.6), (19.8, 20.1), (2.3, 20.1)],
        ),
        ("thin wedge", &[(1.5, 4.2), (22.3, 9.1), (22.3, 10.3)]),
        ("steep thin wedge", &[(4.2, 1.5), (9.1, 22.3), (10.3, 22.3)]),
        ("inside one pixel", &[(6.2, 6.1), (6.9, 6.4), (6.4, 6.8)]),
        (
            "narrow strip",
            &[(1., 5.), (22., 11.), (22., 11.4), (1., 5.4)],
        ),
    ];
    for (name, corners) in shapes {
        let expected = signed_area(corners).map_pixels(f64::abs);
        assert_drawn(name, polygon(&[corners], FillRule::NonZero)?, &expected)?;
    }
    Ok(())
}

#[test]
fn curves_cover_their_exact_area() -> Result<()> {
    let curves: &[(&str, [Corner; 3])] = &[
        ("wide bulge", [(2., 18.3), (11.7, -9.4), (21.6, 18.9)]),
        ("sideways bulge", [(5.4, 2.1), (33.2, 12.6), (6.1, 21.7)]),
        ("bulge inside a pixel", [(8.1, 8.8), (8.5, 7.5), (8.9, 8.8)]),
        ("tight bend", [(4.3, 19.2), (12.4, -12.1), (13.1, 19.6)]),
    ];
    for (name, [from, control, to]) in curves {
        let mut path = PathBuilder::fill();
        path.move_to(logical(*from));
        path.curve_to(logical(*to), logical(*control));
        path.close();

        const PIECES: usize = 4096;
        let outline: Vec<Corner> = (0..=PIECES)
            .map(|piece| {
                let t = piece as f64 / PIECES as f64;
                let mix = |a: f64, b: f64, c: f64| {
                    (1. - t) * (1. - t) * a + 2. * (1. - t) * t * b + t * t * c
                };
                (mix(from.0, control.0, to.0), mix(from.1, control.1, to.1))
            })
            .collect();
        let expected = signed_area(&outline).map_pixels(f64::abs);
        assert_drawn(name, path.build()?, &expected)?;
    }
    Ok(())
}

#[test]
fn fill_rules_apply_to_the_mean_winding() -> Result<()> {
    let outer: &[Corner] = &[(2.4, 2.7), (21.3, 3.5), (20.6, 21.2), (3.1, 20.4)];
    let inner: &[Corner] = &[(7.2, 8.1), (16.8, 7.3), (15.9, 15.7), (8.3, 16.6)];
    let reversed: Vec<Corner> = inner.iter().rev().copied().collect();
    for (name, inner) in [("same direction", inner), ("opposite direction", &reversed)] {
        let winding = signed_area(outer).add(&signed_area(inner));
        let nonzero = winding.clone().map_pixels(|w| w.abs().min(1.));
        let even_odd = winding.map_pixels(|w| 1. - (1. - w.rem_euclid(2.)).abs());
        let contours = [outer, inner];
        assert_drawn(name, polygon(&contours, FillRule::NonZero)?, &nonzero)?;
        assert_drawn(name, polygon(&contours, FillRule::EvenOdd)?, &even_odd)?;
    }
    Ok(())
}

/// A partly covered pixel counts the ink of a self-overlap twice, up to full coverage. Skia joins the
/// overlapping parts instead, which takes sorting the curves in each pixel.
#[test]
fn a_stroke_over_itself_counts_ink_twice_in_partly_covered_pixels() -> Result<()> {
    const WIDTH: f64 = 0.5;
    let (from, to): (Corner, Corner) = ((3.2, 5.1), (20.7, 11.6));
    let mut stroke = PathBuilder::stroke(px(WIDTH as f32));
    stroke.move_to(logical(from));
    stroke.line_to(logical(to));
    stroke.line_to(logical(from));

    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let half = WIDTH / 2. / dx.hypot(dy);
    let (across, down) = (-dy * half, dx * half);
    let ribbon = [
        (from.0 - across, from.1 - down),
        (to.0 - across, to.1 - down),
        (to.0 + across, to.1 + down),
        (from.0 + across, from.1 + down),
    ];
    let expected = signed_area(&ribbon).map_pixels(|w| (2. * w.abs()).min(1.));
    assert_drawn("there and back", stroke.build()?, &expected)
}

#[test]
fn turning_strokes_have_no_holes() -> Result<()> {
    const WIDTH: f64 = 3.;
    let strokes: &[(&str, &[Corner])] = &[
        ("sharp V", &[(4., 3.), (11.3, 19.), (12.6, 3.)]),
        ("doubling back", &[(3., 6.2), (20., 13.4), (3.4, 6.9)]),
        (
            "short piece between joins",
            &[(3., 5.), (12., 11.), (12.3, 11.4), (20., 4.)],
        ),
        (
            "short piece turning back",
            &[(3., 5.), (12., 11.), (11.8, 11.5), (12.4, 11.2), (20., 18.)],
        ),
        (
            "zigzag",
            &[
                (2., 20.),
                (6., 3.),
                (7.2, 20.),
                (8.4, 4.),
                (9.6, 19.),
                (20., 5.),
            ],
        ),
    ];
    for (name, corners) in strokes {
        let mut stroke = PathBuilder::stroke(px(WIDTH as f32));
        stroke.add_polygon(
            &corners.iter().copied().map(logical).collect::<Vec<_>>(),
            false,
        );
        let image = draw(stroke.build()?, whole_image())?;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let farthest = corners
                    .windows(2)
                    .map(|ends| farthest_corner(ends[0], ends[1], (x, y)))
                    .fold(f64::INFINITY, f64::min);
                // The square around the pixel lies inside the stroke of one segment.
                if farthest <= WIDTH / 2. {
                    let drawn = value(&image, x, y);
                    assert!(drawn >= 255. - TOLERANCE, "{name}: ({x}, {y}) was {drawn}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn content_masks_cut_shapes_without_changing_what_is_left() -> Result<()> {
    let corners: &[Corner] = &[(-40., 9.3), (12.2, -31.), (61.4, 14.8), (9.9, 44.6)];
    let hole: &[Corner] = &[(3.1, 14.2), (15.7, 20.3), (19.6, 6.4), (10.2, 2.8)];
    let winding = signed_area(corners).add(&signed_area(hole));
    let mut expected = winding.map_pixels(|w| w.abs().min(1.));
    let (left, top, right, bottom) = (5, 4, 17, 13);
    for (y, row) in expected.iter_mut().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
                *pixel = 0.;
            }
        }
    }
    let mask = Bounds::from_corners(
        logical((left as f64, top as f64)),
        logical((right as f64, bottom as f64)),
    );
    let image = draw(polygon(&[corners, hole], FillRule::NonZero)?, mask)?;
    assert_pixels("clipped shape", &image, &expected);
    Ok(())
}

#[track_caller]
fn assert_drawn(name: &str, path: Path, expected: &Coverage) -> Result<()> {
    assert_pixels(name, &draw(path, whole_image())?, expected);
    Ok(())
}

#[track_caller]
fn assert_pixels(name: &str, image: &BgraImage, expected: &Coverage) {
    for (y, row) in expected.iter().enumerate() {
        for (x, coverage) in row.iter().enumerate() {
            let (drawn, wanted) = (value(image, x, y), coverage * 255.);
            assert!(
                (drawn - wanted).abs() <= TOLERANCE,
                "{name}: pixel ({x}, {y}) was {drawn}, expected {wanted}"
            );
        }
    }
}

fn value(image: &BgraImage, x: usize, y: usize) -> f64 {
    f64::from(image.pixels()[y * usize::from(image.size().width) + x][0])
}

/// Draws an opaque white path over black.
fn draw(path: Path, mask: Bounds<Pixels>) -> Result<BgraImage> {
    let mut renderer = gpui_platform::current_headless_renderer()?
        .context("this platform has no headless renderer")?;
    let mask = ContentMask { bounds: mask };
    let mut scene = Scene::default();
    scene.insert_primitive(PaintedPath::new(path, 1., mask, gpui::white().into()));
    scene.finish();
    let side = DevicePixels(SIDE as i32);
    renderer.render_scene_to_image(&scene, size(side, side))
}

fn polygon(contours: &[&[Corner]], fill_rule: FillRule) -> Result<Path> {
    let options = FillOptions { fill_rule };
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(options));
    for corners in contours {
        path.add_polygon(
            &corners.iter().copied().map(logical).collect::<Vec<_>>(),
            true,
        );
    }
    path.build()
}

/// The mean winding of a closed polygon in each pixel.
fn signed_area(corners: &[Corner]) -> Coverage {
    let mut pixels = vec![[0.; SIDE]; SIDE];
    for (y, row) in pixels.iter_mut().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let (x, y) = (x as f64, y as f64);
            // Cutting a polygon at a line keeps its winding on the side that is kept.
            let mut inside = corners.to_vec();
            inside = cut(&inside, |p| p.0 - x);
            inside = cut(&inside, |p| x + 1. - p.0);
            inside = cut(&inside, |p| p.1 - y);
            inside = cut(&inside, |p| y + 1. - p.1);
            *pixel = shoelace(&inside);
        }
    }
    pixels
}

/// Keeps the part of a polygon where `distance` is positive.
fn cut(corners: &[Corner], distance: impl Fn(Corner) -> f64) -> Vec<Corner> {
    let mut kept = Vec::new();
    for (index, &from) in corners.iter().enumerate() {
        let to = corners[(index + 1) % corners.len()];
        let (start, end) = (distance(from), distance(to));
        if start >= 0. {
            kept.push(from);
        }
        if (start >= 0.) != (end >= 0.) {
            let t = start / (start - end);
            kept.push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        }
    }
    kept
}

fn shoelace(corners: &[Corner]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    let doubled: f64 = corners
        .iter()
        .zip(next)
        .map(|(from, to)| from.0 * to.1 - to.0 * from.1)
        .sum();
    doubled / 2.
}

/// How far the farthest corner of a pixel is from a segment, or infinity beside its ends.
fn farthest_corner(from: Corner, to: Corner, (x, y): (usize, usize)) -> f64 {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    [(0, 0), (1, 0), (0, 1), (1, 1)]
        .iter()
        .map(|&(right, down)| {
            let (px, py) = ((x + right) as f64 - from.0, (y + down) as f64 - from.1);
            let along = (px * dx + py * dy) / length;
            if (0. ..=length).contains(&along) {
                ((px * dy - py * dx) / length).abs()
            } else {
                f64::INFINITY
            }
        })
        .fold(0., f64::max)
}

trait Pixelwise {
    fn map_pixels(self, change: impl Fn(f64) -> f64) -> Self;
    fn add(self, other: &Self) -> Self;
}

impl Pixelwise for Coverage {
    fn map_pixels(mut self, change: impl Fn(f64) -> f64) -> Self {
        for pixel in self.iter_mut().flatten() {
            *pixel = change(*pixel);
        }
        self
    }

    fn add(mut self, other: &Self) -> Self {
        for (pixel, other) in self.iter_mut().flatten().zip(other.iter().flatten()) {
            *pixel += other;
        }
        self
    }
}

fn whole_image() -> Bounds<Pixels> {
    Bounds::from_corners(Point::default(), logical((SIDE as f64, SIDE as f64)))
}

fn logical((x, y): Corner) -> Point<Pixels> {
    point(px(x as f32), px(y as f32))
}
