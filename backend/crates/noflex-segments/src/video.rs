// SPDX-License-Identifier: AGPL-3.0-only
//
// Credits from the picture: text on black. A crawl or an end card is thin,
// sharp strokes on an otherwise black frame, which no scene is: light in a
// night scene falls on surfaces with soft edges, so few of its lit pixels sit
// on a sharp step, where most of a glyph's do. README.md has the measurements.
//
// Keyframes cost a fraction of a full decode, so a file's tail is measured on
// those, and frames between keyframes are decoded only where an edge of a run
// of credits falls between two of them.

/// What a frame holds that tells credits apart, in pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Pixels brighter than black.
    pub lit: u32,
    /// Pixels on a sharp horizontal step in brightness, as a stroke's sides
    /// are.
    pub edges: u32,
}

/// What a frame shows, as far as credits go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Picture,
    /// Black, as between cards.
    Black,
    /// Text on black.
    Text,
}

impl Look {
    fn is_card(self) -> bool {
        self != Self::Picture
    }
}

/// At or above this is lit. Limited range puts black at 16, and grain and
/// compression lift it.
const LIT: u8 = 40;
/// A step this sharp between pixels two apart is an edge.
const STEP: i16 = 48;
/// A frame lit no more than this is black.
const BLACK: f64 = 0.003;
/// The most text on black is lit: a dense crawl reaches 0.17.
const MAX_TEXT_LIT: f64 = 0.2;
/// The fewest edges per lit pixel text has: crawls measure 0.3 to 0.6,
/// cards up to 1.3, scenes as dark as credits 0.2 at most.
const MIN_TEXT_EDGES: f64 = 0.25;
/// A row or column of the picture is lit at least this much in some frame;
/// one never lit is a letterbox or pillarbox bar.
const BAR_LIT: f64 = 0.02;

/// Frames of one file at one size, measured, and the letterbox or pillarbox
/// they show, so a frame's share of light is a share of the picture.
#[derive(Debug, Clone)]
pub struct Raster {
    width: usize,
    height: usize,
    /// The most pixels lit in each row, and in each column, of any frame.
    rows: Vec<u32>,
    cols: Vec<u32>,
}

impl Raster {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            rows: vec![0; height],
            cols: vec![0; width],
        }
    }

    /// Bytes in a frame of this size.
    pub fn frame_len(&self) -> usize {
        self.width * self.height
    }

    /// Measures `pixels`, a frame of this size, and counts it toward the
    /// bars. Anything shorter measures as an empty frame.
    pub fn measure(&mut self, pixels: &[u8]) -> FrameStats {
        let width = self.width;
        if width < 3 || pixels.len() < self.frame_len() {
            return FrameStats::default();
        }
        let mut stats = FrameStats::default();
        let mut cols = vec![0_u32; width];
        for (y, row) in pixels.chunks_exact(width).take(self.height).enumerate() {
            let mut lit = 0;
            for (x, &p) in row.iter().enumerate() {
                if p >= LIT {
                    lit += 1;
                    cols[x] += 1;
                }
            }
            self.rows[y] = self.rows[y].max(lit);
            stats.lit += lit;
            stats.edges += row
                .windows(3)
                .filter(|w| (i16::from(w[2]) - i16::from(w[0])).abs() >= STEP)
                .count() as u32;
        }
        for (most, lit) in self.cols.iter_mut().zip(cols) {
            *most = (*most).max(lit);
        }
        stats
    }

    /// Pixels inside the bars found so far: the whole frame until a frame
    /// lights something.
    pub fn picture_area(&self) -> u64 {
        let inside = |most: &[u32], len: usize| {
            let lit = most
                .iter()
                .filter(|&&m| f64::from(m) >= BAR_LIT * len as f64)
                .count();
            if lit == 0 { most.len() } else { lit }
        };
        (inside(&self.rows, self.width) * inside(&self.cols, self.height)) as u64
    }

    /// What a frame with `stats` shows, within the bars found so far.
    pub fn look(&self, stats: FrameStats) -> Look {
        let lit = f64::from(stats.lit) / self.picture_area().max(1) as f64;
        if lit <= BLACK {
            Look::Black
        } else if lit <= MAX_TEXT_LIT
            && f64::from(stats.edges) >= MIN_TEXT_EDGES * f64::from(stats.lit)
        {
            Look::Text
        } else {
            Look::Picture
        }
    }
}

/// Where frames decoded densely could move an edge of a run of credits, in
/// milliseconds into the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start_ms: i64,
    pub end_ms: i64,
}

/// The longest stretch decoded densely to place one edge.
const REFINE_MS: i64 = 30_000;

/// The most of a file's end searched for credits: a film's crawl can start
/// fifteen minutes out after a designed sequence.
const WINDOW_MS: i64 = 30 * 60_000;
/// The window never passes this share of the runtime.
const WINDOW_SHARE: f64 = 0.25;

/// A search for the credits closing a file, from its keyframes: each run of
/// keyframes that looks like credits, whose edges frames decoded densely
/// over its [`Span`]s then place.
#[derive(Debug, Clone)]
pub struct CreditSearch {
    runs: Vec<Run>,
    runtime_ms: i64,
}

impl CreditSearch {
    /// Frames a second decoded over a [`Span`].
    pub const DENSE_FPS: u32 = 4;

    /// Where the search for the credits of a file `runtime_ms` long starts.
    pub fn window_start_ms(runtime_ms: i64) -> i64 {
        runtime_ms - WINDOW_MS.min((runtime_ms as f64 * WINDOW_SHARE) as i64)
    }

    /// Starts the search for a file `runtime_ms` long from `keyframes`: every
    /// keyframe from [`CreditSearch::window_start_ms`] measured into
    /// `raster`, in order of time. Decoded keyframes can overrun the stored
    /// runtime; only frames in `0..runtime_ms` can place a credits edge.
    pub fn new(raster: &Raster, keyframes: &[(i64, FrameStats)], runtime_ms: i64) -> Self {
        let looks: Vec<(i64, Look)> = keyframes
            .iter()
            .filter(|&&(at_ms, _)| (0..runtime_ms).contains(&at_ms))
            .map(|&(at_ms, stats)| (at_ms, raster.look(stats)))
            .collect();
        Self {
            runs: Run::find(&looks, runtime_ms),
            runtime_ms,
        }
    }

    /// Every stretch to decode at [`CreditSearch::DENSE_FPS`] and pass to
    /// [`CreditSearch::credits`].
    pub fn spans(&self) -> Vec<Span> {
        self.runs
            .iter()
            .flat_map(|r| [r.start_span, r.end_span])
            .flatten()
            .collect()
    }

    /// The credits closing the file, as `(start_ms, end_ms)` in order, with
    /// each run's edges placed on `dense`: frames of a [`Span`] measured
    /// into `raster`, in order of time. A span missing from `dense` leaves
    /// its edge on the keyframes.
    ///
    /// Runs count if they close the file: the last run with text ends
    /// within 20 s of the end and runs to it, and each before it is at least
    /// 15 s, holds text, and ends within 5 minutes of the next. Empty when
    /// the file doesn't end on credits.
    pub fn credits(
        mut self,
        raster: &Raster,
        dense: &[(Span, Vec<(i64, FrameStats)>)],
    ) -> Vec<(i64, i64)> {
        let looks = |span: Option<Span>| {
            let (_, frames) = dense.iter().find(|(s, _)| Some(*s) == span)?;
            Some(
                frames
                    .iter()
                    .map(|&(at_ms, stats)| (at_ms, raster.look(stats)))
                    .collect::<Vec<_>>(),
            )
        };
        for run in &mut self.runs {
            if let Some(frames) = looks(run.start_span) {
                run.refine_start(&frames);
            }
            if let Some(frames) = looks(run.end_span) {
                run.refine_end(&frames);
            }
        }
        credits(&self.runs, self.runtime_ms)
    }
}

/// Keyframes in a row that look like credits, in milliseconds into the file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    /// Its first keyframe, or wherever [`Run::refine_start`] placed it.
    start_ms: i64,
    /// Exclusive: the picture keyframe after it, the file's end if none
    /// follows, or wherever [`Run::refine_end`] placed it.
    end_ms: i64,
    /// Whether any frame of it holds text, not only black.
    text: bool,
    /// Where its start may really be: from the picture keyframe before it
    /// to its second keyframe, within [`REFINE_MS`]. A run that starts the
    /// keyframes or has no time between the span's endpoints has none.
    start_span: Option<Span>,
    /// Where its end may really be: from its last keyframe to the picture
    /// keyframe after it, within [`REFINE_MS`]. A run that ends the keyframes
    /// or has no time between the span's endpoints has none.
    end_span: Option<Span>,
}

impl Run {
    /// Every run of keyframes that look like credits, from `keyframes` in
    /// order of time, in a file `runtime_ms` long.
    fn find(keyframes: &[(i64, Look)], runtime_ms: i64) -> Vec<Run> {
        let mut runs = Vec::new();
        let mut i = 0;
        while i < keyframes.len() {
            if !keyframes[i].1.is_card() {
                i += 1;
                continue;
            }
            let first = i;
            while i < keyframes.len() && keyframes[i].1.is_card() {
                i += 1;
            }
            let cards = &keyframes[first..i];
            let before = first.checked_sub(1).map(|b| keyframes[b].0);
            let after = keyframes.get(i).map(|k| k.0);
            let start_ms = cards[0].0;
            let second_ms = cards.get(1).map_or(after.unwrap_or(runtime_ms), |k| k.0);
            let last_ms = cards[cards.len() - 1].0;
            runs.push(Run {
                start_ms,
                end_ms: after.unwrap_or(runtime_ms),
                text: cards.iter().any(|k| k.1 == Look::Text),
                start_span: before
                    .map(|before| Span {
                        start_ms: before,
                        end_ms: second_ms.min(before + REFINE_MS),
                    })
                    .filter(|span| span.start_ms < span.end_ms),
                end_span: after
                    .map(|after| Span {
                        start_ms: last_ms.max(after - REFINE_MS),
                        end_ms: after,
                    })
                    .filter(|span| span.start_ms < span.end_ms),
            });
        }
        runs
    }

    /// Moves the start to where `frames`, decoded densely over
    /// [`Run::start_span`] in order, last turn from picture to credits.
    /// Unchanged unless they turn.
    fn refine_start(&mut self, frames: &[(i64, Look)]) {
        let Some(last_picture) = frames.iter().rposition(|f| !f.1.is_card()) else {
            return;
        };
        if let Some(&(at_ms, _)) = frames.get(last_picture + 1) {
            self.start_ms = at_ms;
            self.text |= frames[last_picture + 1..].iter().any(|f| f.1 == Look::Text);
        }
    }

    /// Moves the end to where `frames`, decoded densely over
    /// [`Run::end_span`] in order, last turn from credits to picture, so a
    /// logo animating among the cards doesn't end them. Unchanged unless
    /// they turn.
    fn refine_end(&mut self, frames: &[(i64, Look)]) {
        let Some(last_card) = frames.iter().rposition(|f| f.1.is_card()) else {
            return;
        };
        if let Some(&(at_ms, _)) = frames.get(last_card + 1) {
            self.end_ms = at_ms;
        }
    }
}

/// Runs this close together are one: a logo or a still between cards.
const MERGE_MS: i64 = 4_000;
/// Credits ending this close to the file's end run to it: what follows is
/// vanity cards and black.
const END_SLACK_MS: i64 = 20_000;
/// Shortest run of credits before the last: shorter ones are title cards
/// and captions.
const MIN_CREDITS_MS: i64 = 15_000;
/// Longest scene between two runs of credits, such as a mid-credits scene.
/// A run further from the next isn't credits but text in the film.
const MAX_SCENE_MS: i64 = 5 * 60_000;

/// The credits closing a file `runtime_ms` long, from its runs after
/// refinement, as [`CreditSearch::credits`] describes, with
/// [`END_SLACK_MS`], [`MIN_CREDITS_MS`] and [`MAX_SCENE_MS`].
fn credits(runs: &[Run], runtime_ms: i64) -> Vec<(i64, i64)> {
    let mut merged: Vec<(i64, i64, bool)> = Vec::new();
    let mut sorted: Vec<&Run> = runs.iter().collect();
    sorted.sort_by_key(|r| r.start_ms);
    for run in sorted {
        match merged.last_mut() {
            Some(last) if run.start_ms - last.1 <= MERGE_MS => {
                last.1 = last.1.max(run.end_ms);
                last.2 |= run.text;
            }
            _ => merged.push((run.start_ms, run.end_ms, run.text)),
        }
    }
    let mut text = merged.into_iter().filter(|r| r.2).rev();
    let Some((start_ms, end_ms, _)) = text.next() else {
        return Vec::new();
    };
    if runtime_ms - end_ms > END_SLACK_MS {
        return Vec::new();
    }
    let mut found = vec![(start_ms, runtime_ms)];
    for (start_ms, end_ms, _) in text {
        if end_ms - start_ms < MIN_CREDITS_MS {
            continue;
        }
        if found
            .last()
            .is_some_and(|next| next.0 - end_ms > MAX_SCENE_MS)
        {
            break;
        }
        found.push((start_ms, end_ms));
    }
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 160;
    const H: usize = 90;

    /// Lines of glyph-like strokes on black: each line three rows of
    /// alternating two-pixel white and black.
    fn card(lines: usize) -> Vec<u8> {
        let mut px = vec![16; W * H];
        for line in 0..lines {
            for y in 20 + 10 * line..23 + 10 * line {
                for x in 40..120 {
                    px[y * W + x] = if (x / 2).is_multiple_of(2) { 235 } else { 16 };
                }
            }
        }
        px
    }

    /// A dark scene: a soft pool of light, brightest in the middle.
    fn night() -> Vec<u8> {
        (0..W * H)
            .map(|i| {
                let (x, y) = ((i % W) as f64 - 80.0, (i / W) as f64 - 45.0);
                (90.0 - (x * x + y * y).sqrt() * 4.0).max(16.0) as u8
            })
            .collect()
    }

    /// Picture in the middle 60 rows, black bars above and below.
    fn letterboxed(fill: u8) -> Vec<u8> {
        (0..W * H)
            .map(|i| {
                if (15..75).contains(&(i / W)) {
                    fill
                } else {
                    16
                }
            })
            .collect()
    }

    #[test]
    fn text_on_black_is_credits_and_a_night_scene_or_black_isnt_text() {
        let mut raster = Raster::new(W, H);
        raster.measure(&[120; W * H]);
        let text = raster.measure(&card(4));
        let night = raster.measure(&night());
        let black = raster.measure(&[16; W * H]);
        assert_eq!(raster.look(text), Look::Text);
        assert_eq!(raster.look(night), Look::Picture);
        assert_eq!(raster.look(black), Look::Black);
    }

    /// Rows of two-pixel stripes across the frame, from row 20.
    fn stripes(rows: usize) -> Vec<u8> {
        (0..W * H)
            .map(|i| {
                let lit = (20..20 + rows).contains(&(i / W)) && (i % W / 2).is_multiple_of(2);
                if lit { 235 } else { 16 }
            })
            .collect()
    }

    #[test]
    fn light_is_a_share_of_the_picture_inside_its_bars() {
        let mut open = Raster::new(W, H);
        open.measure(&[120; W * H]);
        let mut boxed = Raster::new(W, H);
        boxed.measure(&letterboxed(120));
        assert_eq!(boxed.picture_area(), (W * 60) as u64);
        // 15% of the frame, but 22.5% of the letterboxed picture.
        let frame = stripes(27);
        assert_eq!(open.look(open.clone().measure(&frame)), Look::Text);
        assert_eq!(boxed.look(boxed.clone().measure(&frame)), Look::Picture);
    }

    fn keyframes(looks: &[(i64, Look)]) -> Vec<(i64, Look)> {
        looks.iter().map(|&(s, l)| (s * 1_000, l)).collect()
    }

    #[test]
    fn runs_span_from_the_picture_before_to_the_picture_after() {
        use Look::*;
        let frames = keyframes(&[
            (100, Picture),
            (110, Black),
            (120, Text),
            (130, Text),
            (140, Picture),
            (150, Text),
        ]);
        let runs = Run::find(&frames, 155_000);
        assert_eq!(runs.len(), 2);
        let first = &runs[0];
        assert_eq!(
            (first.start_ms, first.end_ms, first.text),
            (110_000, 140_000, true)
        );
        let span = |s, e| {
            Some(Span {
                start_ms: s,
                end_ms: e,
            })
        };
        assert_eq!(first.start_span, span(100_000, 120_000));
        assert_eq!(first.end_span, span(130_000, 140_000));
        // The last keyframe's run reaches the end, with nothing to refine.
        assert_eq!((runs[1].end_ms, runs[1].end_span), (155_000, None));
    }

    #[test]
    fn keyframes_at_or_after_runtime_do_not_displace_credits() {
        let mut raster = Raster::new(W, H);
        let picture = raster.measure(&[120; W * H]);
        let text = raster.measure(&card(4));
        let runtime_ms = 160_000;
        let search = CreditSearch::new(
            &raster,
            &[
                (120_000, picture),
                (125_000, text),
                (140_000, text),
                (150_000, picture),
                (runtime_ms, text),
                (166_548, picture),
                (170_000, text),
            ],
            runtime_ms,
        );
        assert_eq!(
            search.spans(),
            [
                Span {
                    start_ms: 120_000,
                    end_ms: 140_000,
                },
                Span {
                    start_ms: 140_000,
                    end_ms: 150_000,
                },
            ]
        );
        assert_eq!(search.credits(&raster, &[]), [(125_000, runtime_ms)]);
    }

    #[test]
    fn duplicate_keyframe_times_leave_no_refinement_spans() {
        use Look::*;
        let frames = [(100_000, Picture), (100_000, Text), (100_000, Picture)];
        let runs = Run::find(&frames, 120_000);
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].start_span, runs[0].end_span), (None, None));
    }

    #[test]
    fn refining_finds_where_frames_last_turn_into_and_out_of_credits() {
        use Look::*;
        let mut run = Run {
            start_ms: 110_000,
            end_ms: 140_000,
            text: false,
            start_span: None,
            end_span: None,
        };
        // A dark screen in the scene looks like a card, but the scene
        // returns before the credits start.
        run.refine_start(&keyframes(&[
            (100, Picture),
            (104, Text),
            (106, Picture),
            (108, Black),
            (109, Text),
        ]));
        assert_eq!((run.start_ms, run.text), (108_000, true));
        // A logo animating in reads as picture for a moment.
        run.refine_end(&keyframes(&[
            (130, Text),
            (131, Picture),
            (132, Text),
            (134, Picture),
            (136, Picture),
        ]));
        assert_eq!(run.end_ms, 134_000);
        // Frames that never turn leave the edges where they were.
        run.refine_start(&keyframes(&[(100, Picture), (101, Picture)]));
        run.refine_end(&keyframes(&[(130, Text), (131, Black)]));
        assert_eq!((run.start_ms, run.end_ms), (108_000, 134_000));
    }

    fn run(start: i64, end: i64, text: bool) -> Run {
        Run {
            start_ms: start * 1_000,
            end_ms: end * 1_000,
            text,
            start_span: None,
            end_span: None,
        }
    }

    #[test]
    fn credits_chain_back_from_the_end_across_scenes_between_them() {
        let runtime = 7_763_000;
        let found = credits(
            &[
                // A caption on black, minutes earlier.
                run(6_500, 6_520, true),
                // The crawl, a logo splitting it, then a post-credits scene.
                run(7_162, 7_400, true),
                run(7_402, 7_636, true),
                // A fade through black and a caption too short to count.
                run(7_680, 7_684, false),
                run(7_700, 7_705, true),
                // A dedication and vanity cards, then black.
                run(7_735, 7_750, true),
                run(7_755, 7_763, false),
            ],
            runtime,
        );
        assert_eq!(found, [(7_162_000, 7_636_000), (7_735_000, runtime)]);
    }

    #[test]
    fn a_file_that_doesnt_end_on_credits_has_none() {
        // Text on black long before the end: a screen in the film.
        assert!(credits(&[run(2_000, 2_030, true)], 2_628_000).is_empty());
        // Black at the end without text: a fade out.
        assert!(credits(&[run(2_600, 2_628, false)], 2_628_000).is_empty());
    }
}
