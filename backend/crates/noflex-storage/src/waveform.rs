// SPDX-License-Identifier: AGPL-3.0-only

//! Music waveforms: what the server keeps of how loud each track's file is
//! along its length, for players' waveform seek bars.

use std::sync::Arc;

use async_graphql::SimpleObject;
use noflex_core::{MediaFileId, WorkId, WorkKind};
use time::OffsetDateTime;

use crate::domain::MediaFile;

/// Bins in every waveform: enough for a seek bar of 200 bars on a wide
/// screen, and few enough that a phone's 60 to 100 bars are a client's
/// merge of two or three.
pub const WAVEFORM_BINS: usize = 200;

/// A file's amplitude along its length, [`WAVEFORM_BINS`] values each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waveform {
    /// Each bin's highest sample, scaled so the file's highest is 255.
    pub peaks: Vec<u8>,
    /// Each bin's RMS, on the same scale.
    pub rms: Vec<u8>,
    /// The audio the bins span.
    pub duration_ms: u64,
}

/// What the waveform sweep keeps of one media file, for the bytes it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaWaveform {
    pub file: MediaFileId,
    /// The file's size and modification time when read; a file that differs
    /// from them now is read again.
    pub size_bytes: u64,
    pub mtime: OffsetDateTime,
    /// `None` when there was nothing to read (no audio track, a file ffmpeg
    /// can't decode), tried again only once the file or a week has passed.
    pub value: Option<Waveform>,
    pub measured_at: OffsetDateTime,
}

/// A music track's file whose waveform is still to be read.
#[derive(Debug, Clone)]
pub struct WaveformCandidate {
    pub work: WorkId,
    pub file: MediaFile,
}

/// Asks the server to read a file's waveform, for `MediaFile.waveform` to
/// answer later. Absent from the schema's data, nothing is read on request
/// and only the sweep fills waveforms in.
pub trait WaveformRequests: Send + Sync {
    /// Read `file`'s waveform in the background unless it's being read
    /// already or too many are waiting; returns at once.
    fn want(&self, file: &MediaFile);
}

/// A music track's amplitude along its length, for a waveform seek bar:
/// 200 bins, bin `i` covering `durationMs * i / 200` up to
/// `durationMs * (i + 1) / 200`. Values are the linear amplitude of the
/// track mixed to mono, scaled so its highest peak is 255: draw them as
/// they are. Small enough to keep with a download.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct MusicWaveform {
    /// Each bin's highest sample, 0 to 255; 255 is the track's highest. A
    /// silent track is all 0.
    pub peaks: Vec<u8>,
    /// Each bin's RMS, 0 to 255 on the scale of `peaks`, never above its
    /// peak: the body of the sound where `peaks` is its outline.
    pub rms: Vec<u8>,
    /// The audio the bins span, which can end a little before or after the
    /// container's duration.
    pub duration_ms: u64,
}

impl From<Waveform> for MusicWaveform {
    fn from(waveform: Waveform) -> Self {
        Self {
            peaks: waveform.peaks,
            rms: waveform.rms,
            duration_ms: waveform.duration_ms,
        }
    }
}

impl MusicWaveform {
    /// `MediaFile.waveform`: `file`'s waveform when it's a music track's the
    /// caller can see and it has been read from these bytes; otherwise
    /// `None`, asking for it to be read when it's due.
    pub(crate) async fn for_file(
        ctx: &async_graphql::Context<'_>,
        file: &MediaFile,
    ) -> async_graphql::Result<Option<Self>> {
        let user = crate::access::request_user(ctx)?;
        let storage = crate::domain::complex_storage(ctx)?;
        let internal = |e: crate::StorageError| {
            tracing::error!(media = %file.id, error = %e, "waveform lookup failed");
            async_graphql::Error::new("storage error")
        };
        let Some(edition) = storage
            .get_edition(file.edition_id)
            .await
            .map_err(internal)?
        else {
            return Ok(None);
        };
        let Some(work) = storage.get_work(edition.work_id).await.map_err(internal)? else {
            return Ok(None);
        };
        if work.kind != WorkKind::Track
            || !crate::access::user_can_access_work(storage.as_ref(), user, work.id)
                .await
                .map_err(internal)?
        {
            return Ok(None);
        }
        match storage.media_waveform(file.id).await.map_err(internal)? {
            Some(kept) => Ok(kept.value.map(Self::from)),
            None => {
                if let Some(requests) = ctx.data_opt::<Arc<dyn WaveformRequests>>() {
                    requests.want(file);
                }
                Ok(None)
            }
        }
    }
}
