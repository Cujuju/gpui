use super::{LineLayout, ShapedGlyphs, ShapedRun};
use crate::Pixels;
use smallvec::SmallVec;

/// Extra space after each cluster whose text starts before `end` and after the previous run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct LetterSpacingRun {
    end: usize,
    spacing: Pixels,
}

/// The letter spacing of one line, with adjacent equal runs merged.
#[derive(Default)]
pub(super) struct LetterSpacingRuns(SmallVec<[LetterSpacingRun; 1]>);

impl LetterSpacingRuns {
    pub(super) fn push(&mut self, len: usize, spacing: Pixels) {
        if len == 0 {
            return;
        }
        match self.0.last_mut() {
            Some(last) if last.spacing == spacing => last.end += len,
            last => {
                let end = last.map_or(0, |last| last.end) + len;
                self.0.push(LetterSpacingRun { end, spacing });
            }
        }
    }

    /// Returns no runs when nothing is spaced, so that unspaced text has one cache key.
    pub(super) fn as_slice(&self) -> &[LetterSpacingRun] {
        match self.0.as_slice() {
            [run] if run.spacing == Pixels::ZERO => &[],
            runs => runs,
        }
    }
}

/// Moves shaped clusters apart, keeping the kerning and ligatures chosen by the shaper.
///
/// The spacing goes between clusters in paint order, so none is added after the last one.
/// Glyph runs are split where the spacing changes, since each run records a single spacing.
pub(super) fn apply_letter_spacing(
    layout: &mut LineLayout,
    text: &str,
    spacing_runs: &[LetterSpacingRun],
    cluster_starts: &mut Vec<usize>,
) {
    if spacing_runs.is_empty() {
        return;
    }
    layout.map_cluster_starts(text, cluster_starts);

    let shaped_runs = std::mem::take(&mut layout.runs);
    let mut previous: Option<(usize, Pixels)> = None;
    // Summed in f64: in f32 the error grows to whole pixels over thousands of glyphs.
    let mut offset = 0f64;
    for ShapedRun { font_id, glyphs } in shaped_runs {
        let mut spaced = ShapedGlyphs::with_capacity(glyphs.len());
        for mut glyph in glyphs {
            let cluster = cluster_starts[glyph.index];
            let spacing = match previous {
                Some((previous_cluster, spacing)) if previous_cluster == cluster => spacing,
                Some((_, spacing)) => {
                    offset += f64::from(spacing.0);
                    spacing_at(spacing_runs, cluster)
                }
                None => spacing_at(spacing_runs, cluster),
            };
            previous = Some((cluster, spacing));
            glyph.position.x += Pixels(offset as f32);

            if spaced.letter_spacing != spacing {
                if !spaced.is_empty() {
                    layout.runs.push(ShapedRun {
                        font_id,
                        glyphs: std::mem::take(&mut spaced),
                    });
                }
                spaced.letter_spacing = spacing;
            }
            spaced.push(glyph);
        }
        if !spaced.is_empty() {
            layout.runs.push(ShapedRun {
                font_id,
                glyphs: spaced,
            });
        }
    }
    // Tight enough negative spacing would otherwise give the line a negative width.
    layout.width = (layout.width + Pixels(offset as f32)).max(Pixels::ZERO);
}

fn spacing_at(runs: &[LetterSpacingRun], index: usize) -> Pixels {
    runs.get(runs.partition_point(|run| run.end <= index))
        .map_or(Pixels::ZERO, |run| run.spacing)
}
