//! Compares the pixels of drawn hairlines with the rule they follow, on every platform's renderer.

use anyhow::{Context as _, Result};
use gpui::{
    BgraImage, Bounds, ContentMask, DevicePixels, Hairline, Hsla, Point, ScaledPixels, Scene,
    point, size,
};

const SIDE: usize = 24;
/// Eight-bit targets and vertex interpolation round each pixel.
const TOLERANCE: f64 = 1.;

type Line = [(f32, f32); 2];
type Coverage = Vec<[f64; SIDE]>;

#[test]
fn hairlines_split_each_sample_between_two_pixels() -> Result<()> {
    let lines: &[(&str, Line)] = &[
        ("level on a pixel center", [(2., 5.5), (20., 5.5)]),
        ("level between two rows", [(2., 5.25), (20., 5.25)]),
        ("flat", [(1., 3.), (22., 9.5)]),
        ("flat, drawn backwards", [(22., 9.5), (1., 3.)]),
        ("upright between two columns", [(7.75, 2.), (7.75, 21.)]),
        ("steep", [(4., 1.), (11.25, 22.)]),
        ("diagonal down", [(2.25, 2.), (20.25, 20.)]),
        ("diagonal up", [(2., 20.25), (20., 2.25)]),
        ("partial ends", [(3.25, 4.5), (17.625, 8.)]),
        ("partial ends, steep", [(4.5, 3.75), (8., 17.125)]),
        ("inside one pixel", [(6.25, 6.5), (6.75, 6.625)]),
        ("ends off the 1/64 grid", [(3.3, 4.7), (17.9, 10.1)]),
    ];
    for (name, line) in lines {
        assert_drawn(name, &[*line], whole_image(), 1.)?;
    }
    Ok(())
}

#[test]
fn clipped_hairlines_keep_the_pixels_inside_the_mask() -> Result<()> {
    let mask = Bounds::from_corners(scaled(5., 4.), scaled(17., 13.));
    let lines: &[(&str, Line)] = &[
        ("flat", [(1., 3.), (22., 9.5)]),
        ("leaving through the bottom", [(1., 9.), (22., 15.)]),
        ("steep", [(4., 1.), (11.25, 22.)]),
        ("along the edge", [(1., 4.), (22., 4.)]),
        ("ends far away", [(-90_000., -30_000.), (90_005., 30_009.)]),
    ];
    for (name, line) in lines {
        assert_drawn(name, &[*line], mask, 1.)?;
    }
    Ok(())
}

#[test]
fn translucent_hairlines_blend_where_they_meet() -> Result<()> {
    let corner = [[(2., 3.5), (9.5, 6.)], [(9.5, 6.), (12., 21.)]];
    assert_drawn("corner", &corner, whole_image(), 1.)?;
    assert_drawn("half opacity", &corner, whole_image(), 0.5)
}

#[test]
fn hairlines_without_a_sample_are_dropped() {
    let mask = ContentMask {
        bounds: whole_image(),
    };
    for line in [
        [(5., 5.), (5., 5.)],
        [(5., 5.), (5.01, 5.)],
        [(-9., 5.), (-1., 5.)],
        [(5., 30.), (5., 40.)],
        [(f32::NAN, 5.), (9., 5.)],
        [(f32::NEG_INFINITY, 5.), (9., 5.)],
    ] {
        let ends = line.map(|(x, y)| scaled(x, y));
        assert!(
            Hairline::new(ends, mask, gpui::white()).is_none(),
            "{line:?}"
        );
    }
}

#[track_caller]
fn assert_drawn(
    name: &str,
    lines: &[Line],
    mask: Bounds<ScaledPixels>,
    opacity: f32,
) -> Result<()> {
    let color = gpui::white().opacity(opacity);
    let image = draw(lines, mask, color)?;
    let expected = expected(lines, mask, f64::from(opacity));
    let width = usize::from(image.size().width);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let drawn = f64::from(image.pixels()[y * width + x][0]);
            let wanted = expected[y][x] * 255.;
            assert!(
                (drawn - wanted).abs() <= TOLERANCE,
                "{name}: pixel ({x}, {y}) was {drawn}, expected {wanted}"
            );
        }
    }
    Ok(())
}

fn draw(lines: &[Line], mask: Bounds<ScaledPixels>, color: Hsla) -> Result<BgraImage> {
    let mut renderer = gpui_platform::current_headless_renderer()?
        .context("this platform has no headless renderer")?;
    let mut scene = Scene::default();
    for line in lines {
        let ends = line.map(|(x, y)| scaled(x, y));
        let hairline = Hairline::new(ends, ContentMask { bounds: mask }, color);
        scene.insert_primitive(hairline.context("the line is outside its mask")?);
    }
    scene.finish();
    let side = DevicePixels(SIDE as i32);
    renderer.render_scene_to_image(&scene, size(side, side))
}

/// Opaque white over black, one line painted after the other.
fn expected(lines: &[Line], mask: Bounds<ScaledPixels>, opacity: f64) -> Coverage {
    let mut pixels = vec![[0.; SIDE]; SIDE];
    for &line in lines {
        cover(line, |x, y, ink| {
            if mask.contains(&scaled(x as f32, y as f32)) {
                let pixel = &mut pixels[y as usize][x as usize];
                *pixel += (1. - *pixel) * ink * opacity;
            }
        });
    }
    pixels
}

/// Gives the two pixels nearest to the line in each sample one pixel of ink.
fn cover([from, to]: Line, mut fill: impl FnMut(f64, f64, f64)) {
    let snap = |value: f32| (f64::from(value) * 64.).trunc() / 64.;
    let [from, to] = [from, to].map(|(x, y)| (snap(x), snap(y)));
    let steep = (to.0 - from.0).abs() <= (to.1 - from.1).abs();
    let along = |(x, y)| if steep { (y, x) } else { (x, y) };
    let (mut start, mut end) = (along(from), along(to));
    if start.0 > end.0 {
        std::mem::swap(&mut start, &mut end);
    }
    let slope = (end.1 - start.1) / (end.0 - start.0);
    for sample in 0..SIDE {
        let sample = sample as f64;
        let span = end.0.min(sample + 1.) - start.0.max(sample);
        if span <= 0. {
            continue;
        }
        let middle = start.1 + (sample + 0.5 - start.0) * slope + 0.5;
        let row = middle.floor();
        for (row, ink) in [(row - 1., 1. - (middle - row)), (row, middle - row)] {
            let (x, y) = if steep { (row, sample) } else { (sample, row) };
            fill(x, y, ink * span);
        }
    }
}

fn whole_image() -> Bounds<ScaledPixels> {
    Bounds::from_corners(Point::default(), scaled(SIDE as f32, SIDE as f32))
}

fn scaled(x: f32, y: f32) -> Point<ScaledPixels> {
    point(ScaledPixels(x), ScaledPixels(y))
}
