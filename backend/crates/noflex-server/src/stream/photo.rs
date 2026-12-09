// SPDX-License-Identifier: AGPL-3.0-only
//
// A photo's video through the same start as a title's file: its probe is
// the one kept with its file, the decision and the ladder are a title's,
// direct play is the photos' own range route, and a transcode reads the
// file lent on the loopback listener for as long as the session lasts.
// Photo sessions announce nothing and keep no progress, and a public
// link's viewers always get a stream the server writes, so the video's
// metadata stays behind and its owner's trim holds.

use std::{sync::Arc, time::Duration};

use noflex_core::{MediaFileId, WorkId};
use noflex_graphql::{PhotoPlaybackStart, PhotoViewer, PlaybackError, PlaybackSession};
use noflex_transcoder::{
    Encoder, JobHandle, JobStatus, PlaybackDecisionInfo, PlaybackRoute, Transcoder,
    probe::ProbeReport,
};
use time::OffsetDateTime;

use super::{
    ActiveSession, ServerPlaybackSessions, lock,
    start::{PreparedStart, Settled},
};
use crate::photos::{Candidate, PhotoSource};

/// Transcodes a public link's viewers may run at once, of its owner's.
const LINK_TRANSCODES: u32 = 2;

/// How often a locked video's transcode asks whether its folder is open.
const LOCK_CHECK: Duration = Duration::from_secs(2);

/// What a photo's start carries past its decision.
pub(super) struct PhotoStart {
    pub viewer: PhotoViewer,
    pub work: WorkId,
    pub source: Arc<PhotoSource>,
    /// The span a link's viewer is held to, in seconds of the file: its
    /// owner's trim.
    pub window: Option<(f64, Option<f64>)>,
}

/// The first audio stream ffmpeg can name, when it isn't the first: an
/// iPhone's spatial APAC track leads its AAC one.
fn playable_audio(probe: &ProbeReport) -> Option<usize> {
    probe
        .audio
        .iter()
        .position(|a| !matches!(a.codec.as_str(), "" | "none" | "unknown"))
        .filter(|index| *index > 0)
}

impl ServerPlaybackSessions {
    /// [`noflex_graphql::PlaybackSessionService::start_photo`].
    pub(super) async fn start_photo_session(
        &self,
        viewer: PhotoViewer,
        request: PhotoPlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        let start = self.prepare_photo(viewer, request).await?;
        match &start.decision.route {
            PlaybackRoute::Direct => self.start_direct(&start).await,
            PlaybackRoute::Transcoding { plan, reasons } => {
                self.start_transcode(&start, plan, *reasons).await
            }
        }
    }

    /// Settle a photo's start: who it plays for, under whose policy, and of
    /// its files the first this client plays as it is, or else the best
    /// source to transcode.
    async fn prepare_photo(
        &self,
        viewer: PhotoViewer,
        request: PhotoPlaybackStart,
    ) -> Result<PreparedStart, PlaybackError> {
        let photos = self.photos.as_ref().ok_or(PlaybackError::MediaNotFound)?;
        let PhotoPlaybackStart {
            work,
            motion,
            mut capabilities,
            start_position_ms,
            adaptive,
        } = request;
        let source = Arc::new(photos.open(viewer, work, motion).await?);
        // A link's viewers stream under its owner's policy and slots.
        let (user, login) = match viewer {
            PhotoViewer::User { user, login } => (user, login),
            PhotoViewer::Link(_) => (source.asset.owner_id, None),
        };
        let mut policy = self.policy_for(user).await?;
        let mut window = None;
        if let PhotoViewer::Link(_) = viewer {
            policy.max_concurrent_transcodes = Some(
                policy
                    .max_concurrent_transcodes
                    .map_or(LINK_TRANSCODES, |most| most.min(LINK_TRANSCODES)),
            );
            // Never the file's own bytes, which say where it was taken.
            capabilities.direct_play.clear();
            window = source.trim().map(|trim| {
                (
                    trim.start_ms as f64 / 1000.0,
                    trim.end_ms.map(|end| end as f64 / 1000.0),
                )
            });
        }
        if let Some(max) = policy.max_stream_bitrate_bps {
            capabilities.max_bitrate_bps = Some(
                capabilities
                    .max_bitrate_bps
                    .map_or(max, |client| client.min(max)),
            );
        }
        // A window is cut exactly only by encoding the picture: a copy would
        // start at the keyframe before it, showing what the owner cut away.
        // Deciding as for a burn-in is what rules a copy out.
        let encode = window.is_some();
        // The first file this client plays as it is; else the best source.
        let mut chosen: Option<(&Candidate, Settled)> = None;
        for candidate in &source.candidates {
            let settled = self.settle(
                &candidate.probe,
                &capabilities,
                playable_audio(&candidate.probe),
                encode,
                false,
                &policy,
            );
            let direct = matches!(settled.decision.route, PlaybackRoute::Direct);
            if direct || chosen.is_none() {
                chosen = Some((candidate, settled));
            }
            if direct {
                break;
            }
        }
        let (candidate, settled) = chosen.ok_or(PlaybackError::MediaNotFound)?;
        let media = self
            .storage
            .media_file_by_id(candidate.file.media_file_id)
            .await?
            .ok_or(PlaybackError::MediaNotFound)?;
        let probe = candidate.probe.clone();
        let Settled {
            decision,
            ladder,
            steps,
        } = settled;
        let now = OffsetDateTime::now_utc();
        let active = ActiveSession {
            user,
            login,
            work: None,
            edition: None,
            media_file: media.id,
            device: None,
            started_at: now,
            last_active_at: now,
            position_ms: None,
            paused: false,
            stopped: false,
            decision: PlaybackDecisionInfo::new(&probe, &decision, Encoder::Software264, None),
            job: None,
            photo: Some((viewer, work)),
            hold: None,
            queued: false,
        };
        Ok(PreparedStart {
            user,
            login,
            work,
            event_scope: None,
            media,
            probe,
            capabilities,
            policy,
            burn_source: None,
            burn_offset_ms: 0,
            dialogue_boost: false,
            version: None,
            decision,
            ladder,
            steps,
            subtitles: Vec::new(),
            start_offset_ms: start_position_ms.filter(|ms| *ms > 0),
            adaptive,
            audio: None,
            active,
            photo: Some(PhotoStart {
                viewer,
                work,
                source,
                window,
            }),
        })
    }

    /// Lend `file` of `photo` to ffmpeg for its session.
    pub(super) async fn lend_photo(
        &self,
        photo: &PhotoStart,
        file: MediaFileId,
    ) -> Result<crate::photos::Lease, PlaybackError> {
        let photos = self.photos.as_ref().ok_or(PlaybackError::MediaNotFound)?;
        photos.lend(&photo.source, file, photo.viewer).await
    }

    /// End a locked video's transcode the moment its folder locks, even
    /// while nobody asks it for a segment: its lease already refuses to
    /// read, and this stops what's running.
    pub(super) fn watch_photo(&self, photo: &PhotoStart, job: &JobHandle) {
        let (Some(photos), true) = (self.photos.clone(), photo.source.asset.locked) else {
            return;
        };
        let (transcoder, viewer, work, job) = (
            self.transcoder.clone(),
            photo.viewer,
            photo.work,
            job.clone(),
        );
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOCK_CHECK).await;
                let running = transcoder
                    .registry()
                    .get(&job.id)
                    .await
                    .is_some_and(|j| j.status == JobStatus::Running);
                if !running {
                    return;
                }
                if !photos.allowed(viewer, work).await {
                    if let Err(error) = transcoder.stop_job(&job).await {
                        tracing::warn!(job = %job.id, %error, "stopping a locked video's transcode failed");
                    }
                    return;
                }
            }
        });
    }

    /// Stop a photo's transcode its viewer may no longer play, and forget
    /// it, which lets its lease go.
    pub(super) async fn end_photo_job(&self, job_id: &str) {
        if let Some(job) = self.transcoder.registry().get(job_id).await {
            let handle = JobHandle {
                id: job.id,
                output_dir: job.output_dir,
            };
            if let Err(error) = self.transcoder.stop_job(&handle).await {
                tracing::warn!(job = job_id, %error, "stopping a photo's transcode failed");
            }
        }
        lock(&self.transcode_accounting).jobs.remove(job_id);
        lock(&self.active).remove(job_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iphone_s_aac_is_chosen_over_its_spatial_track() {
        let track = |index: u32, codec: &str| noflex_transcoder::AudioStreamProbe {
            index,
            codec: codec.to_string(),
            profile: None,
            bit_depth: None,
            sample_rate: Some(48_000),
            channels: 2,
            channel_layout: None,
            language: None,
            default: true,
            forced: false,
            title: None,
            audio_object_type: None,
            bit_rate: None,
            timing: Default::default(),
        };
        let iphone = ProbeReport {
            audio: vec![track(1, "none"), track(2, "aac")],
            ..ProbeReport::default()
        };
        assert_eq!(playable_audio(&iphone), Some(1));
        let plain = ProbeReport {
            audio: vec![track(1, "aac")],
            ..ProbeReport::default()
        };
        assert_eq!(playable_audio(&plain), None);
    }
}
