// SPDX-License-Identifier: AGPL-3.0-only

use crate::{loudness::HISTOGRAM_BINS, plugin_analysis::Loudness};

/// A ten-second track whose every gating block measured `lufs`.
pub(super) fn measured(lufs: f32) -> Loudness {
    let mut histogram = vec![0; HISTOGRAM_BINS];
    histogram[((lufs + 70.0) * 10.0) as usize] = 97;
    Loudness {
        integrated_lufs: lufs,
        true_peak_dbtp: -1.0,
        sample_peak_dbfs: -1.2,
        range_lu: 2.5,
        duration_ms: 10_000,
        blocks: 97,
        histogram,
        lead_silence_ms: 120,
        trail_silence_ms: 900,
        intro: vec![-1_400; 100],
        outro: vec![-1_400; 100],
    }
}
