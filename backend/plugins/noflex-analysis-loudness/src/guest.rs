// SPDX-License-Identifier: AGPL-3.0-only

use exports::noflex::plugin::analysis_provider::{
    AnalysisError, Checkpoint, Guest, Outcome, Payload, Request, Source, Span,
};
use noflex::plugin::{
    analysis_types::Loudness,
    media_types::{AudioFormat, ChannelLayout, SampleFormat},
};

use crate::r128::{Meter, RATE};

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "analysis-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

/// What the `bs1770-r128-edges-v2` model measures. The host offers mono or
/// stereo alone, so anything wider arrives downmixed and is measured as
/// stereo rather than with BS.1770's surround weights, and mono arrives in
/// both channels at full level: its true peak is the file's, and its
/// loudness dual mono's, as it plays on two speakers. Floats keep the
/// resampler's overs that 16-bit samples would clip; ten seconds of this is
/// 3.84 MB, inside a step's 4 MiB.
const PCM: AudioFormat = AudioFormat {
    sample_rate: RATE,
    layout: ChannelLayout::Stereo,
    sample: SampleFormat::F32Le,
};
/// A step's whole audio allowance, read at once.
const STEP_MS: u64 = 10_000;

/// Frames from the timeline's start to `ms`, as the host counts them.
fn frames_at(ms: u64) -> u64 {
    ms * u64::from(RATE) / 1000
}

struct AudioLevels;

impl Guest for AudioLevels {
    async fn analyze(input: &Source, job: Request) -> Result<Outcome, AnalysisError> {
        let start = job.through_ms;
        if job.contract != "noflex/loudness"
            || job.version != 0
            || start < job.interval.start_ms
            || start >= job.interval.end_ms
            || (start == job.interval.start_ms) != job.checkpoint.is_empty()
        {
            return Err(AnalysisError::Invalid);
        }
        let mut meter = Meter::resume(&job.checkpoint).ok_or(AnalysisError::Invalid)?;
        if meter.frames() != frames_at(start) - frames_at(job.interval.start_ms) {
            return Err(AnalysisError::Invalid);
        }
        let end = start.saturating_add(STEP_MS).min(job.interval.end_ms);
        let pcm = input
            .audio(
                Span {
                    start_ms: start,
                    end_ms: end,
                },
                PCM,
            )
            .await?;
        meter.add(&pcm);
        // A short read is the end of the track, which can come before the
        // container's duration.
        let ended = (pcm.len() as u64) < (frames_at(end) - frames_at(start)) * 8;
        if end < job.interval.end_ms && !ended {
            return Ok(Outcome::More(Checkpoint {
                through_ms: end,
                state: meter.checkpoint(),
            }));
        }
        // No samples at all: the track has nothing to measure.
        let measured = meter.finish().ok_or(AnalysisError::Invalid)?;
        Ok(Outcome::Complete(Payload::Loudness(Loudness {
            integrated_lufs: measured.integrated_lufs,
            true_peak_dbtp: measured.true_peak_dbtp,
            sample_peak_dbfs: measured.sample_peak_dbfs,
            range_lu: measured.range_lu,
            duration_ms: measured.duration_ms,
            blocks: measured.blocks,
            histogram: measured.histogram,
            lead_silence_ms: measured.lead_silence_ms,
            trail_silence_ms: measured.trail_silence_ms,
            intro: measured.intro,
            outro: measured.outro,
        })))
    }
}

export!(AudioLevels);
