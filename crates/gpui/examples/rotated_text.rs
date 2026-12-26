#![cfg_attr(target_family = "wasm", no_main)]

#[path = "example_support/fonts.rs"]
mod example_support;

use gpui::{
    App, Bounds, Context, Pixels, Point, Radians, ShapedLine, TextRun, TransformationMatrix,
    Window, WindowBounds, WindowOptions, canvas, degrees, div, fill, point, prelude::*, px, size,
    turns,
};
use gpui_platform::application;

const BARS: [(&str, f32); 5] = [
    ("January", 0.35),
    ("February", 0.6),
    ("March", 0.5),
    ("April", 0.95),
    ("May", 0.75),
];
const TITLE_SIZE: Pixels = px(16.);
const LABEL_SIZE: Pixels = px(13.);
const LABEL_GAP: Pixels = px(8.);
/// The space left of and below the bars for the rotated text.
const AXIS_SIZE: Pixels = px(72.);

fn shape(text: &'static str, font_size: Pixels, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: gpui::black(),
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(text.into(), font_size, &[run], None)
}

/// Paints `line` with its baseline starting at `origin`, turned clockwise by `angle` around
/// `pivot`. Emoji, underlines and strikethroughs can't be rotated, so they are left out.
fn paint_rotated(
    line: &ShapedLine,
    origin: Point<Pixels>,
    pivot: Point<Pixels>,
    angle: Radians,
    window: &mut Window,
) {
    // Quarter turns stay sharp when the pivot is on a device pixel.
    let pivot = window.pixel_snap_point(pivot);
    let scale_factor = window.scale_factor();
    let transformation = TransformationMatrix::unit()
        .translate(pivot.scale(scale_factor))
        .rotate(angle)
        .translate(pivot.scale(-scale_factor));

    for run in &line.runs {
        for glyph in run.glyphs.iter().filter(|glyph| !glyph.is_emoji) {
            if let Err(error) = window.paint_glyph_transformed(
                origin + glyph.position,
                run.font_id,
                glyph.id,
                line.font_size,
                gpui::black(),
                transformation,
            ) {
                eprintln!("failed to paint a glyph: {error:#}");
            }
        }
    }
}

fn paint_chart(bounds: Bounds<Pixels>, window: &mut Window) {
    let plot = Bounds::from_corners(
        bounds.origin + point(AXIS_SIZE, px(0.)),
        bounds.bottom_right() - point(px(0.), AXIS_SIZE),
    );

    // The axis title reads upwards, centered along the axis.
    let title = shape("Revenue (thousands)", TITLE_SIZE, window);
    let center = point(plot.left() - AXIS_SIZE / 2., plot.center().y);
    let title_origin = center - point(title.width / 2., px(0.));
    paint_rotated(&title, title_origin, center, turns(-0.25), window);

    let column = plot.size.width / BARS.len() as f32;
    for (index, (name, value)) in BARS.into_iter().enumerate() {
        let left = plot.left() + column * index as f32;
        let height = plot.size.height * value;
        window.paint_quad(fill(
            Bounds::new(
                point(left + column * 0.2, plot.bottom() - height),
                size(column * 0.6, height),
            ),
            gpui::blue(),
        ));

        // Each label ends below the middle of its bar.
        let label = shape(name, LABEL_SIZE, window);
        let end = point(left + column / 2., plot.bottom() + LABEL_GAP + label.ascent);
        let label_origin = end - point(label.width, px(0.));
        paint_rotated(&label, label_origin, end, degrees(-35.), window);
    }

    window.paint_quad(fill(
        Bounds::new(plot.bottom_left(), size(plot.size.width, px(1.))),
        gpui::black(),
    ));
}

struct RotatedText;

impl Render for RotatedText {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(gpui::white()).p_6().child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| paint_chart(bounds, window),
            )
            .size_full(),
        )
    }
}

fn run_example() {
    application().run(|cx: &mut App| {
        if !example_support::load_fonts(cx) {
            return;
        }
        let bounds = Bounds::centered(None, size(px(560.), px(400.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| RotatedText),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    run_example();
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    run_example();
}
