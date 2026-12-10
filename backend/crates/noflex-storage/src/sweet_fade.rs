// SPDX-License-Identifier: AGPL-3.0-only

//! Sweet fades: how one track hands over to the next, worked out from how
//! the first ends and the second begins rather than a fixed crossfade. A
//! song that fades out overlaps the next for as long as its fade; one that
//! ends cold plays to its last note; a quiet intro slips in under the end of
//! the track before; silence at either edge is skipped. Tracks that follow
//! each other on an album play gapless and untouched, as the album runs
//! them together. Clients play the plan; the judgement is made here, once.

use async_graphql::{Enum, SimpleObject};

use crate::loudness::MusicLoudness;

/// How a handover is played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Enum)]
pub enum TransitionMode {
    /// Next on the same album: back to back, nothing trimmed or faded.
    Gapless,
    /// Planned from both tracks' loudness.
    Sweet,
    /// One after the other, as nothing is known of either's edges.
    Plain,
}

/// When and how the outgoing track gives way. Times are in each track's own
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, SimpleObject)]
pub struct TransitionPlan {
    pub mode: TransitionMode,
    /// Where the outgoing track stops: its end, less trailing silence.
    pub outgoing_end_ms: u64,
    /// Where it starts fading to silence at `outgoingEndMs`; equal to it
    /// for no fade.
    pub fade_out_start_ms: u64,
    /// Where the incoming track starts: past its leading silence.
    pub incoming_start_ms: u64,
    /// How long the incoming track fades in from `incomingStartMs`; 0
    /// plays it at full level at once.
    pub fade_in_ms: u32,
    /// How long both play: the incoming track starts at `outgoingEndMs -
    /// overlapMs` of the outgoing one.
    pub overlap_ms: u32,
}

/// How far under a track's body its level must fall by the end for that end
/// to be a fade-out rather than a cold stop.
const FADE_DEPTH_LU: f32 = 8.0;
/// Where a fade-out is taken to start, and a soft intro to have arrived:
/// this far under the body.
const FADE_ONSET_LU: f32 = 3.0;
/// An intro taking longer than this to reach its body is a soft start, which
/// can play under the end of the track before.
const SOFT_INTRO_MS: u64 = 1500;
/// The most a soft intro overlaps a cold ending: past this, two songs play
/// over each other.
const MAX_INTRO_OVERLAP_MS: u64 = 4000;
/// Quieter than this, an envelope value is silence and says nothing of the
/// track's level.
const SILENT_LUFS: f32 = -60.0;
/// How much audio each envelope value measures: EBU R128 momentary
/// loudness, the window ending at the value's time (or the audio so far,
/// in a track's first 400 ms). A value is placed at its window's middle, so
/// an edge lands where the audio's is.
const MOMENTARY_MS: u64 = 400;
/// Envelope values an edge is judged over: the median of the 1.5 s around
/// each. A drum hit or a breath between phrases doesn't move an edge, and a
/// fade, which only falls or rises, passes through on time.
const SMOOTHING: usize = 15;

/// The level most of `values` sit at: their median, silence left out.
fn body(values: &[f32]) -> Option<f32> {
    let mut heard: Vec<f32> = values
        .iter()
        .copied()
        .filter(|v| *v > SILENT_LUFS)
        .collect();
    if heard.is_empty() {
        return None;
    }
    heard.sort_by(f32::total_cmp);
    Some(heard[heard.len() / 2])
}

/// An envelope value at the middle of the audio it measured, in ms.
#[derive(Debug, Clone, Copy)]
struct Point {
    at: f64,
    level: f32,
}

/// Each of `points` levelled to the median of the [`SMOOTHING`] around it,
/// fewer near either end so the window stays centred.
fn smoothed(mut points: Vec<Point>) -> Vec<Point> {
    let levels: Vec<f32> = points.iter().map(|p| p.level).collect();
    for (i, point) in points.iter_mut().enumerate() {
        let half = (SMOOTHING / 2).min(i).min(levels.len() - 1 - i);
        let mut window = levels[i - half..=i + half].to_vec();
        window.sort_by(f32::total_cmp);
        point.level = window[half];
    }
    points
}

/// Where the level passes `level` between `from` and `to`, which it does.
fn crossing(from: Point, to: Point, level: f32) -> u64 {
    let share = f64::from((from.level - level) / (from.level - to.level));
    (from.at + (to.at - from.at) * share).round() as u64
}

/// The outro's values for audio before `end`, smoothed.
fn outro_before(t: &MusicLoudness, end: u64) -> Vec<Point> {
    let step = u64::from(t.envelope_step_ms.max(1));
    let last_end = (t.duration_ms / step) * step;
    let Some(first_end) = (t.outro.len() as u64)
        .checked_sub(1)
        .and_then(|back| last_end.checked_sub(back * step))
    else {
        return Vec::new();
    };
    smoothed(
        t.outro
            .iter()
            .enumerate()
            .map(|(i, &level)| (first_end + i as u64 * step, level))
            .take_while(|(window_end, _)| *window_end <= end)
            .map(|(window_end, level)| Point {
                at: window_end as f64 - window_end.min(MOMENTARY_MS) as f64 / 2.0,
                level,
            })
            .collect(),
    )
}

/// Where a natural fade-out starts, if the track ends in one: where its
/// level last falls through [`FADE_ONSET_LU`] under the body, provided it's
/// at least [`FADE_DEPTH_LU`] under by `end`.
fn fade_out_start(t: &MusicLoudness, end: u64) -> Option<u64> {
    // The outro's first half is the song before its ending.
    let body = body(&t.outro[..t.outro.len() / 2])?;
    let points = outro_before(t, end);
    if points.last()?.level > body - FADE_DEPTH_LU {
        return None;
    }
    let onset = body - FADE_ONSET_LU;
    let last_up = points.iter().rposition(|p| p.level >= onset)?;
    Some(crossing(points[last_up], points[last_up + 1], onset))
}

/// How long `t` takes from `start` to reach its body: long for a soft
/// intro, near nothing for a cold open.
fn intro_rise(t: &MusicLoudness, start: u64) -> u64 {
    let step = u64::from(t.envelope_step_ms.max(1));
    let Some(body) = body(&t.intro) else {
        return 0;
    };
    // Value i is the window ending (i + 1) steps in. A window reaching back
    // past `start` averages in the leading silence the handover skips, which
    // would make a cold open after a pause rise as slowly as a soft intro;
    // only the part from `start` on is heard, and the value is placed there.
    let first = (start / step) as usize;
    let points = smoothed(
        t.intro
            .iter()
            .enumerate()
            .skip(first)
            .map(|(i, &level)| {
                let end = (i as u64 + 1) * step;
                let window = end.min(MOMENTARY_MS);
                let heard = end.saturating_sub(start).clamp(1, window);
                Point {
                    at: end as f64 - heard as f64 / 2.0,
                    level: level + 10.0 * (window as f32 / heard as f32).log10(),
                }
            })
            .collect(),
    );
    let arrival = body - FADE_ONSET_LU;
    match points.iter().position(|p| p.level >= arrival) {
        None => 0,
        Some(0) => (points[0].at as u64).saturating_sub(start),
        Some(i) => crossing(points[i - 1], points[i], arrival).saturating_sub(start),
    }
}

/// The handover from a track measured `outgoing` to one measured
/// `incoming`, overlapping at most `max_overlap_ms`. `adjacent` is for the
/// next track on the same album, which plays gapless; missing measurements
/// play plain.
#[must_use]
pub fn plan(
    outgoing: Option<&MusicLoudness>,
    outgoing_duration_ms: u64,
    incoming: Option<&MusicLoudness>,
    adjacent: bool,
    max_overlap_ms: u32,
) -> TransitionPlan {
    let untouched = |mode| TransitionPlan {
        mode,
        outgoing_end_ms: outgoing_duration_ms,
        fade_out_start_ms: outgoing_duration_ms,
        incoming_start_ms: 0,
        fade_in_ms: 0,
        overlap_ms: 0,
    };
    if adjacent {
        return untouched(TransitionMode::Gapless);
    }
    let (Some(out), Some(inc)) = (outgoing, incoming) else {
        return untouched(TransitionMode::Plain);
    };
    let max = u64::from(max_overlap_ms);
    let end = out
        .duration_ms
        .saturating_sub(u64::from(out.trail_silence_ms))
        .max(1);
    let start = u64::from(inc.lead_silence_ms).min(inc.duration_ms);
    let rise = intro_rise(inc, start);
    let soft_intro = rise >= SOFT_INTRO_MS;

    let (fade_start, overlap, fade_in) = match fade_out_start(out, end) {
        // The song fades out: the next comes in as it does, all the way
        // under a soft intro, halfway under a cold open, which fades in.
        Some(fade_start) => {
            let fade = (end - fade_start).min(max);
            let overlap = if soft_intro { fade } else { fade / 2 };
            let fade_in = if soft_intro { 0 } else { overlap };
            (end - fade, overlap, fade_in)
        }
        // It ends cold: it plays to the end, and only a soft intro starts
        // under its last moments.
        None => {
            let overlap = if soft_intro {
                rise.min(MAX_INTRO_OVERLAP_MS).min(max)
            } else {
                0
            };
            (end, overlap, 0)
        }
    };
    TransitionPlan {
        mode: TransitionMode::Sweet,
        outgoing_end_ms: end,
        fade_out_start_ms: fade_start,
        incoming_start_ms: start,
        fade_in_ms: u32::try_from(fade_in).unwrap_or(u32::MAX),
        overlap_ms: u32::try_from(overlap.min(end)).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track at `body` LUFS for `duration_ms`, its edges shaped by `intro`
    /// and `outro` (100 ms steps).
    fn track(duration_ms: u64, intro: Vec<f32>, outro: Vec<f32>) -> MusicLoudness {
        MusicLoudness {
            integrated_lufs: -14.0,
            true_peak_db: -1.0,
            true_peak: 0.9,
            range_lu: 6.0,
            track_gain_db: -4.0,
            album_gain_db: None,
            album_true_peak_db: None,
            duration_ms,
            lead_silence_ms: 0,
            trail_silence_ms: 0,
            intro,
            outro,
            envelope_step_ms: 100,
        }
    }

    fn steady(n: usize) -> Vec<f32> {
        vec![-14.0; n]
    }

    /// 30 s of outro whose last `fade_ms` fall linearly by 30 LU.
    fn fading(fade_ms: usize) -> Vec<f32> {
        let steps = fade_ms / 100;
        let mut values = steady(300 - steps);
        values.extend((1..=steps).map(|i| -14.0 - 30.0 * i as f32 / steps as f32));
        values
    }

    /// 30 s of intro rising linearly from silence over `rise_ms`.
    fn rising(rise_ms: usize) -> Vec<f32> {
        let steps = rise_ms / 100;
        let mut values: Vec<f32> = (1..=steps)
            .map(|i| -50.0 + 36.0 * i as f32 / steps as f32)
            .collect();
        values.extend(steady(300 - steps));
        values
    }

    #[test]
    fn album_neighbours_play_gapless_and_untouched() {
        let t = track(200_000, steady(300), fading(8000));
        let p = plan(Some(&t), 200_000, Some(&t), true, 10_000);
        assert_eq!(p.mode, TransitionMode::Gapless);
        assert_eq!((p.outgoing_end_ms, p.overlap_ms), (200_000, 0));
    }

    #[test]
    fn unmeasured_tracks_play_plain() {
        let t = track(200_000, steady(300), steady(300));
        let p = plan(None, 180_000, Some(&t), false, 10_000);
        assert_eq!(p.mode, TransitionMode::Plain);
        assert_eq!(p.outgoing_end_ms, 180_000);
    }

    #[test]
    fn a_fade_out_overlaps_a_soft_intro_for_its_length() {
        let out = track(200_000, steady(300), fading(8000));
        let inc = track(180_000, rising(4000), steady(300));
        let p = plan(Some(&out), 200_000, Some(&inc), false, 12_000);
        assert_eq!(p.mode, TransitionMode::Sweet);
        // The fade is taken from where it fell 3 LU, a tenth of the way in:
        // the value for the 400 ms ending 800 ms into it, which is the
        // audio 600 ms in.
        let fade = p.outgoing_end_ms - p.fade_out_start_ms;
        assert_eq!(fade, 7400);
        assert_eq!(u64::from(p.overlap_ms), fade);
        assert_eq!(p.fade_in_ms, 0, "a soft intro needs no fade");
    }

    #[test]
    fn hits_through_a_fade_dont_hold_its_start_back() {
        let even = track(200_000, steady(300), fading(8000));
        let mut hits = fading(8000);
        // Each hit is as loud as the song for the 400 ms windows holding it.
        for start in [240, 255, 270] {
            hits[start..start + 4].fill(-14.0);
        }
        let hit = track(200_000, steady(300), hits);
        let p = plan(Some(&hit), 200_000, Some(&even), false, 12_000);
        assert_eq!(p, plan(Some(&even), 200_000, Some(&even), false, 12_000));
    }

    #[test]
    fn a_fade_out_overlaps_a_cold_open_by_half_and_fades_it_in() {
        let out = track(200_000, steady(300), fading(8000));
        let inc = track(180_000, steady(300), steady(300));
        let p = plan(Some(&out), 200_000, Some(&inc), false, 12_000);
        let fade = p.outgoing_end_ms - p.fade_out_start_ms;
        assert_eq!(u64::from(p.overlap_ms), fade / 2);
        assert_eq!(p.fade_in_ms, p.overlap_ms);
    }

    #[test]
    fn a_cold_ending_plays_to_its_last_note() {
        let out = track(200_000, steady(300), steady(300));
        let cold = track(180_000, steady(300), steady(300));
        let p = plan(Some(&out), 200_000, Some(&cold), false, 12_000);
        assert_eq!((p.fade_out_start_ms, p.overlap_ms), (p.outgoing_end_ms, 0));

        // Within 3 LU of its body between the values for the windows ending
        // 2.7 and 2.8 s in, so 2.5 and 2.6 s into its audio.
        let soft = track(180_000, rising(3000), steady(300));
        let p = plan(Some(&out), 200_000, Some(&soft), false, 12_000);
        assert_eq!(p.fade_out_start_ms, p.outgoing_end_ms, "no fade");
        assert_eq!(p.overlap_ms, 2550);
    }

    /// 30 s of intro as the meter writes it: `lead_ms` of silence, then a
    /// cold start at -14 LUFS, each value the mean of the 400 ms up to it
    /// (of what there is, in the first 400 ms).
    fn cold_after(lead_ms: usize) -> Vec<f32> {
        let power: Vec<f32> = (0..300)
            .map(|i| {
                if i < lead_ms / 100 {
                    0.0
                } else {
                    10f32.powf(-1.4)
                }
            })
            .collect();
        (0..300_usize)
            .map(|i| {
                let window = &power[(i + 1).saturating_sub(4)..=i];
                let mean = window.iter().sum::<f32>() / window.len() as f32;
                if mean > 0.0 {
                    10.0 * mean.log10()
                } else {
                    -120.0
                }
            })
            .collect()
    }

    #[test]
    fn a_cold_open_after_silence_is_no_soft_intro() {
        let ends_cold = track(200_000, steady(300), steady(300));
        let fades = track(200_000, steady(300), fading(8000));
        for lead in [0, 1000, 2500, 5000] {
            let mut late = track(180_000, cold_after(lead), steady(300));
            late.lead_silence_ms = lead as u32;
            let p = plan(Some(&ends_cold), 200_000, Some(&late), false, 12_000);
            assert_eq!(p.overlap_ms, 0, "{lead} ms in, it starts under a cold end");
            assert!(intro_rise(&late, u64::from(late.lead_silence_ms)) <= 100);
            let p = plan(Some(&fades), 200_000, Some(&late), false, 12_000);
            assert_eq!(
                p.fade_in_ms, p.overlap_ms,
                "{lead} ms in, it isn't faded in"
            );
            assert!(p.overlap_ms > 0);
        }
    }

    #[test]
    fn silence_at_the_edges_is_skipped_and_overlap_capped() {
        let mut out = track(200_000, steady(300), fading(10_000));
        out.trail_silence_ms = 4000;
        let mut inc = track(180_000, rising(6000), steady(300));
        inc.lead_silence_ms = 1200;
        let p = plan(Some(&out), 200_000, Some(&inc), false, 5000);
        assert_eq!(p.outgoing_end_ms, 196_000);
        assert_eq!(p.incoming_start_ms, 1200);
        assert_eq!(p.overlap_ms, 5000);
        assert_eq!(p.outgoing_end_ms - p.fade_out_start_ms, 5000);
    }
}
