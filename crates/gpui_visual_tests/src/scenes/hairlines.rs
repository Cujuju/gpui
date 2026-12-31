use gpui::{
    AnyElement, ContentMask, IntoElement, ParentElement, PathBuilder, Pixels, Point, Window, point,
    px, rgb, size,
};

use crate::cells::{Grid, painted, scene_root};
use crate::scene::{Palette, SceneSpec, element_view};

/// How far each ray of a fan ends below its start, over the width of the fan.
const RISES: [f32; 7] = [0., 3., 11., 24., 38., 51., 64.];
const FAN_WIDTH: f32 = 72.;

/// Shows hairlines at every angle, alone and among the paths of their layer.
pub(crate) fn hairlines() -> SceneSpec {
    SceneSpec::new(
        "hairlines",
        "Fans of lines one device pixel wide in the accent color, from flat to diagonal and from \
         diagonal to upright. Each line is straight, has the same weight along its length and \
         stays one pixel wide at every scale factor. The half-width lines keep this shape at \
         half the opacity. The cut fan ends sharply at an upright and a level edge. In the last \
         column the lines are drawn over the orange triangle, although it is painted after them.",
        size(px(640.), px(184.)),
        |palette, _, cx| {
            let palette = *palette;
            element_view(cx, move |_, _| {
                let columns = ["full width", "half width", "cut", "over a path"];
                let grid = Grid::new(&palette, size(px(104.), px(88.)), columns)
                    .row("fan", columns.map(|column| cell(&palette, column)));
                scene_root(&palette, "hairlines").child(grid)
            })
        },
    )
}

fn cell(palette: &Palette, column: &'static str) -> AnyElement {
    let palette = *palette;
    painted(move |bounds, window, _| {
        let origin = bounds.origin + point(px(16.), px(8.));
        let mut mask = bounds;
        if column == "cut" {
            mask.size = size(px(64.), px(52.));
        }
        let width = if column == "half width" { 0.5 } else { 1. };
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            window.paint_layer(|window| {
                paint_fan(origin, width, &palette, window);
                if column == "over a path" {
                    let mut triangle = PathBuilder::fill();
                    triangle.move_to(origin + point(px(8.), px(72.)));
                    triangle.line_to(origin + point(px(40.), px(4.)));
                    triangle.line_to(origin + point(px(72.), px(72.)));
                    triangle.close();
                    let path = triangle.build().expect("scene path should be valid");
                    window.paint_path(path, rgb(0xfbbf60));
                }
            });
        });
    })
    .into_any_element()
}

fn paint_fan(origin: Point<Pixels>, width: f32, palette: &Palette, window: &mut Window) {
    let scale_factor = window.scale_factor();
    let far = px(FAN_WIDTH);
    let ends = RISES
        .iter()
        .flat_map(|&rise| [point(far, px(rise)), point(px(rise), far)])
        .chain([point(far, far)]);
    let lines = ends.map(|end| [origin, origin + end].map(|end| end.scale(scale_factor)));
    window.paint_hairlines(lines, width.into(), palette.accent);
}
