//! Direct strokes must give exactly the curves that the general way gives.

use crate::{
    PathBuilder, PathCurve, PathStyle, Pixels, Point, StrokeOptions, path::solid_round_line, point,
    px,
};
use lyon_path::{LineCap, LineJoin};
use rand::{Rng, SeedableRng, rngs::StdRng};

const SEED: u64 = 338;
const ROUNDS: usize = 2000;

struct Line {
    points: Vec<Point<Pixels>>,
    options: StrokeOptions,
    dash: Option<[Pixels; 2]>,
    closed: bool,
}

impl Line {
    fn round(points: &[(f32, f32)], width: f32) -> Self {
        Self {
            points: points.iter().map(|&(x, y)| point(px(x), px(y))).collect(),
            options: StrokeOptions {
                line_width: width,
                line_join: LineJoin::Round,
                ..Default::default()
            },
            dash: None,
            closed: false,
        }
    }

    fn builder(&self) -> PathBuilder {
        let mut builder = PathBuilder::stroke(px(1.)).with_style(PathStyle::Stroke(self.options));
        if let Some(dash) = self.dash {
            builder = builder.dash_array(&dash);
        }
        if let Some((&first, rest)) = self.points.split_first() {
            builder.move_to(first);
            rest.iter().for_each(|&to| builder.line_to(to));
            if self.closed {
                builder.close();
            }
        }
        builder
    }

    /// Compares both ways bit for bit, and returns whether the line is stroked directly.
    fn compare(&self) -> bool {
        let dash = self.dash.as_ref().map(|dash| &dash[..]);
        let raw = self.builder().raw.build();
        let expected = PathBuilder::stroke_outline(&raw, &self.options, dash);
        let case = format!("{:?} {dash:?} {:?}", self.options, self.points);
        match (self.builder().build(), expected) {
            (Ok(path), Ok(expected)) => {
                assert_eq!(bits(&path.curves()), bits(&expected), "{case}")
            }
            (path, expected) => assert_eq!(path.is_err(), expected.is_err(), "{case}"),
        }
        solid_round_line(&raw, &self.options, dash).is_some()
    }
}

fn bits(curves: &[PathCurve]) -> Vec<[u32; 9]> {
    let bits = |c: &PathCurve| {
        [
            c.p0.x, c.p0.y, c.p1.x, c.p1.y, c.a.x, c.a.y, c.b.x, c.b.y, c.sign,
        ]
        .map(f32::to_bits)
    };
    curves.iter().map(bits).collect()
}

fn random_line(rng: &mut StdRng) -> Line {
    let count = [0, 1, 2, 3, 12, 60][rng.random_range(0..6)];
    // From steps too short to have a direction to ones far longer than the line is wide.
    let reach = [1e-6, 3e-5, 1e-3, 0.3, 8.0, 900.0][rng.random_range(0..6)];
    // Whole steps give level lines, right angles, repeated points and lines that turn back.
    let snapped = rng.random_bool(0.4);
    let forward = rng.random_bool(0.5);
    let origin = [0.0, 400.0][rng.random_range(0..2)];
    let (mut x, mut y) = (origin, origin);
    let mut step = || {
        let step: f32 = rng.random_range(-1.0..1.0);
        (if snapped { (step * 1.5).round() } else { step }) * reach
    };
    let mut line = Line::round(&[], 1.);
    for _ in 0..count {
        line.points.push(point(px(x), px(y)));
        let across = step();
        x += if forward { across.abs() } else { across };
        y += step();
    }
    let widths = [0.01, 0.3, 1.0, 1.5, 3.0, 4.5, 30.0, 700.0, 20000.0];
    line.options.line_width = widths[rng.random_range(0..widths.len())];
    if rng.random_bool(0.3) {
        let joins = [
            LineJoin::Round,
            LineJoin::Miter,
            LineJoin::MiterClip,
            LineJoin::Bevel,
        ];
        let caps = [LineCap::Butt, LineCap::Round, LineCap::Square];
        line.options.line_join = joins[rng.random_range(0..joins.len())];
        line.options.line_cap = caps[rng.random_range(0..caps.len())];
        // Dashes shorter than this fraction of a long line would take seconds.
        let dash = [0.02, 0.1].map(|part| px(reach * part));
        line.dash = rng.random_bool(0.4).then_some(dash);
        line.closed = rng.random_bool(0.2);
    }
    line
}

#[test]
fn random_lines_match_the_general_way() {
    let mut rng = StdRng::seed_from_u64(SEED);
    let direct = (0..ROUNDS)
        .filter(|_| random_line(&mut rng).compare())
        .count();
    assert!(
        direct > ROUNDS / 2 && direct < ROUNDS,
        "{direct} direct strokes"
    );
}

#[test]
fn only_solid_open_round_lines_are_stroked_directly() {
    let corner = [(10., 10.), (50., 10.), (50., 60.)];
    assert!(Line::round(&corner, 3.).compare());

    let change = |change: fn(&mut Line)| {
        let mut line = Line::round(&corner, 3.);
        change(&mut line);
        line.compare()
    };
    assert!(!change(|line| line.options.line_join = LineJoin::Miter));
    assert!(!change(|line| line.options.line_cap = LineCap::Square));
    assert!(!change(|line| line.dash = Some([px(4.), px(2.)])));
    assert!(!change(|line| line.closed = true));
    for width in [0., -1., f32::NAN, f32::INFINITY, 2e9] {
        assert!(!Line::round(&corner, width).compare(), "width {width}");
    }
    assert!(!Line::round(&[(0., 0.), (2e9, 5.), (9., 9.)], 3.).compare());

    let mut two = Line::round(&corner, 3.).builder();
    two.move_to(point(px(0.), px(0.)));
    two.line_to(point(px(9.), px(5.)));
    let options = Line::round(&corner, 3.).options;
    assert!(solid_round_line(&two.raw.build(), &options, None).is_none());
}
