use super::{PERIOD_FRAMES, PathMemory};
use crate::{
    AppContext as _, ContentMask, Context, Entity, IntoElement, PaintedPath, Path, PathBuffers,
    PathBuilder, PathStyle, Pixels, Point, Render, StrokeOptions, StyleRefinement, Styled as _,
    TestAppContext, Window, black, canvas, point, px, size,
};
use lyon_path::LineJoin;
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::{cell::Cell, rc::Rc, sync::Arc};

const SEED: u64 = 338;
const FRAMES: usize = 400;

fn build(mut builder: PathBuilder, points: impl IntoIterator<Item = Point<Pixels>>) -> Path {
    let mut points = points.into_iter();
    builder.move_to(points.next().unwrap());
    points.for_each(|to| builder.line_to(to));
    builder.build().unwrap()
}

fn round_stroke(width: f32) -> PathBuilder {
    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_join: LineJoin::Round,
        ..Default::default()
    }))
}

fn random_path(rng: &mut StdRng) -> Path {
    let count = [2, 3, 20, 150, 600][rng.random_range(0..5)];
    let style = match rng.random_range(0..4) {
        0 => PathBuilder::fill(),
        1 => round_stroke(2.).dash_array(&[px(9.), px(5.)]),
        _ => round_stroke(rng.random_range(0.5..6.0)),
    };
    let points: Vec<_> = (0..count)
        .map(|at| point(px(at as f32 * 1.5), px(rng.random_range(0.0..300.0))))
        .collect();
    build(style, points)
}

fn paint(path: &Path, scale: f32, memory: &Arc<PathMemory>) -> PaintedPath {
    let mask = ContentMask {
        bounds: crate::Bounds::new(Point::default(), size(px(900.), px(300.))),
    };
    PaintedPath::in_memory(path.clone(), scale, mask, black().into(), memory)
}

/// Everything that is uploaded, with each number's exact bits.
fn upload(painted: &[PaintedPath]) -> String {
    let mut buffers = PathBuffers::default();
    buffers.fill(painted);
    format!("{buffers:?}")
}

/// Paths of an earlier frame must leave nothing behind, whichever kind and size they had.
#[test]
fn recycled_memory_gives_the_same_paths_as_new_memory() {
    let mut rng = StdRng::seed_from_u64(SEED);
    let memory = Arc::<PathMemory>::default();
    let mut shown: Vec<PaintedPath> = Vec::new();
    let mut recycled = 0;
    for _ in 0..FRAMES {
        // Some paths outlive their frame, as cached ones do.
        shown.retain(|_| rng.random_bool(0.3));
        for _ in 0..rng.random_range(0..4) {
            // The same path would answer with the tiles it already has.
            let twin = random_path(&mut rng.clone());
            let path = random_path(&mut rng);
            let scale = [1., 1.25, 1.5, 2.][rng.random_range(0..4)];
            let before = memory.0.lock().buffers.len();
            let painted = paint(&path, scale, &memory);
            recycled += usize::from(memory.0.lock().buffers.len() < before);
            assert_eq!(
                upload(std::slice::from_ref(&painted)),
                upload(&[paint(&twin, scale, &Arc::default())])
            );
            shown.push(painted);
        }
        memory.finish_frame();
    }
    assert!(recycled > FRAMES / 2, "{recycled} paths in recycled memory");
}

/// A line as a chart with 2,000 bars draws it.
fn chart_line(chart: usize, frame: usize) -> Path {
    let bars = 0..2000;
    let y = |bar: usize| ((bar * 37 + chart * 11 + frame) % 90) as f32;
    build(
        round_stroke(3.),
        bars.map(|bar| point(px(bar as f32 * 0.4), px(y(bar)))),
    )
}

#[gpui::test]
fn closing_charts_releases_their_memory(cx: &mut TestAppContext) {
    let mut cx = cx.add_empty_window();
    let mut charts: Vec<Path> = Vec::new();
    let mut frame = 0;
    // Returns the bytes kept after drawing, and the most that a frame took.
    let mut draw = |open: usize, changing: bool| {
        charts.truncate(open);
        if changing {
            charts = (0..open).map(|chart| chart_line(chart, frame)).collect();
        }
        frame += 1;
        let painted = charts.clone();
        cx.draw(Point::default(), size(px(900.), px(300.)), |_, _| {
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    for path in painted {
                        window.paint_path(path, black());
                    }
                },
            )
        });
        cx.update(|window, _| {
            let spare = window.path_memory.0.lock();
            assert!(spare.bytes <= spare.limit());
            (spare.bytes, spare.limit())
        })
    };
    let (_, one) = draw(1, true);
    for _ in 0..3 {
        draw(16, true);
    }
    let (kept, limit) = draw(1, true);
    assert!(
        kept > 10 * one && limit > 10 * one,
        "{kept} of {limit}, one takes {one}"
    );

    for _ in 0..2 * PERIOD_FRAMES {
        draw(1, true);
    }
    let (kept, _) = draw(1, true);
    assert!(
        kept > 0 && kept <= one + one / 4,
        "{kept} kept, one takes {one}"
    );

    for _ in 0..2 * PERIOD_FRAMES {
        draw(1, false);
    }
    assert_eq!(draw(1, false), (0, 0));
}

/// Paints another line each time, and notes whether its curves went into a spare buffer.
struct Line {
    frame: usize,
    recycled: Rc<Cell<bool>>,
}

impl Render for Line {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.frame += 1;
        let (path, recycled) = (chart_line(0, self.frame), self.recycled.clone());
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let buffers = |window: &Window| window.path_memory.0.lock().buffers.len();
                let before = buffers(window);
                window.paint_path(path, black());
                recycled.set(buffers(window) < before);
            },
        )
        .size_full()
    }
}

struct Cached(Entity<Line>);

impl Render for Cached {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let style = StyleRefinement::default().size_full();
        self.0.clone().cached(style)
    }
}

#[gpui::test]
fn a_cached_view_paints_into_the_memory_of_its_last_recording(cx: &mut TestAppContext) {
    let recycled = Rc::new(Cell::new(false));
    let (root, ref mut cx) = cx.add_window_view(|_, cx| {
        let recycled = recycled.clone();
        Cached(cx.new(|_| Line { frame: 0, recycled }))
    });
    let line = root.read_with(cx, |root, _| root.0.clone());
    let before = line.read_with(cx, |line, _| line.frame);
    for replayed in [false, true] {
        if replayed {
            root.update(cx, |_, cx| cx.notify());
            cx.run_frame();
        }
        recycled.set(false);
        line.update(cx, |_, cx| cx.notify());
        cx.run_frame();
        assert!(recycled.get(), "replayed before: {replayed}");
    }
    assert_eq!(line.read_with(cx, |line, _| line.frame), before + 2);
}
