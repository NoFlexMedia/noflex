// SPDX-License-Identifier: AGPL-3.0-only

use exports::noflex::plugin::analysis_provider::{
    AnalysisError, Checkpoint, Guest, Outcome, Payload, Request, Source, Span,
};
use noflex::plugin::{
    analysis_types::Loudness,
    media_types::{AudioFormat, ChannelLayout, SampleFormat},
};

use crate::levels::Levels;

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "analysis-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

/// What the `pcm8k-rms-peak-v1` model measures: levels need no more than
/// 8 kHz mono, and 16-bit samples are what `Levels` sums exactly.
const PCM: AudioFormat = AudioFormat {
    sample_rate: 8000,
    layout: ChannelLayout::Mono,
    sample: SampleFormat::S16Le,
};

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
        let mut levels = Levels::resume(&job.checkpoint).ok_or(AnalysisError::Invalid)?;
        let end = start.saturating_add(10_000).min(job.interval.end_ms);
        let bytes = input
            .audio(
                Span {
                    start_ms: start,
                    end_ms: end,
                },
                PCM,
            )
            .await?;
        let samples: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(i16::from_le_bytes)
            .collect();
        if samples.is_empty() {
            return Err(AnalysisError::Unavailable);
        }
        levels.add(&samples).ok_or(AnalysisError::Limit)?;
        if end < job.interval.end_ms {
            return Ok(Outcome::More(Checkpoint {
                through_ms: end,
                state: levels.checkpoint(),
            }));
        }
        let (rms_dbfs, peak_dbfs) = levels.finish().ok_or(AnalysisError::Unavailable)?;
        Ok(Outcome::Complete(Payload::Loudness(Loudness {
            rms_dbfs,
            peak_dbfs,
        })))
    }
}

export!(AudioLevels);
