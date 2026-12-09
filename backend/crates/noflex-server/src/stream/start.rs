// SPDX-License-Identifier: AGPL-3.0-only
//
// Starting a playback session: settle what plays and how
// (`prepare_start`), then deliver it by one route: a ready optimized
// version, the file itself, or a transcode.

use std::path::{Path, PathBuf};

use async_graphql::ID;
use noflex_core::{
    DomainEvent, LibraryId, SessionId, SubtitleCodec, UserId, VideoCodec, WorkId, WorkKind,
};
use noflex_graphql::{
    AudioDelivery, AudioSource, PlaybackError, PlaybackRouteKind, PlaybackSession, PlaybackStart,
    SubtitleDelivery,
};
use noflex_storage::domain::{MediaFile, OptimizedVersion, SubtitleTrack, UserRestrictions};
use noflex_transcoder::{
    AudioDecisionError, AudioPlan, AudioPlaybackOptions, AudioRoute, ClientCapabilities,
    DecideOptions, EncodedVideo, Encoder, JobHandle, LadderEntry, PlaybackDecision,
    PlaybackDecisionInfo, PlaybackReason, PlaybackRoute, SegmentConfig, SegmentGrid,
    SegmentedRequest, SubtitleBurnSource, TonemapOptions, TranscodeInput, TranscodePlan,
    TranscodeReasons, TranscodeRequest, Transcoder, VideoPlan, decide, decide_audio,
    ffmpeg_argv::dialogue_boost_filter,
    hls::HlsVariant,
    hwdecode::HwAccel,
    probe::ProbeReport,
    scaled_bitrate_kbps,
    segmented::{audio_for_runs, variant_playlist},
};
use serde::Deserialize;
use time::OffsetDateTime;

use super::{
    ActiveSession, DetachedStart, Held, LadderStep, PlaybackJobTarget, ServerPlaybackSessions,
    even, photo::PhotoStart, pick_encoder, pick_ladder, sidecar_codec, subtitle_offset,
    subtitle_tracks, within,
};

/// A start settled up to its route: what plays, for whom, and how the
/// decision fell. [`ServerPlaybackSessions::prepare_start`] builds it, and
/// `prepare_photo` for a photo's video.
pub(super) struct PreparedStart {
    pub(super) user: UserId,
    pub(super) login: Option<SessionId>,
    pub(super) work: WorkId,
    /// Photos never enter the plugin event stream.
    pub(super) event_scope: Option<(LibraryId, WorkKind)>,
    pub(super) media: MediaFile,
    pub(super) probe: ProbeReport,
    /// The client's, with the user's bitrate cap applied.
    pub(super) capabilities: ClientCapabilities,
    pub(super) policy: UserRestrictions,
    pub(super) burn_source: Option<SubtitleBurnSource>,
    /// How far the user shifts the burned-in track, in ms.
    pub(super) burn_offset_ms: i64,
    /// Whether the audio is filtered for dialogue boost.
    pub(super) dialogue_boost: bool,
    /// A ready optimized version transcoded in the file's place, whose
    /// probe `probe` then is.
    pub(super) version: Option<PathBuf>,
    pub(super) decision: PlaybackDecision,
    /// The whole ladder the file is offered at, best first.
    pub(super) ladder: Vec<LadderStep>,
    /// The rungs up to the quality asked for, best first.
    pub(super) steps: Vec<LadderStep>,
    pub(super) subtitles: Vec<SubtitleDelivery>,
    /// Where playback starts, when past the beginning.
    pub(super) start_offset_ms: Option<i64>,
    /// Whether the client asked for every rung at once.
    pub(super) adaptive: bool,
    /// How to deliver a file with no video, when the client said.
    pub(super) audio: Option<AudioPlaybackOptions>,
    /// The session as it registers, before a route fills in how it plays.
    pub(super) active: ActiveSession,
    /// A photo's video, which is lent to ffmpeg rather than read from disk.
    pub(super) photo: Option<PhotoStart>,
}

/// What a start settles from a file's probe and the client: the decision,
/// the whole ladder, and the rungs up to the quality asked for.
pub(super) struct Settled {
    pub decision: PlaybackDecision,
    pub ladder: Vec<LadderStep>,
    pub steps: Vec<LadderStep>,
}

/// A transcode that started, as its session reports it.
struct StartedJob {
    handle: JobHandle,
    encoder: Encoder,
    /// The top rung's frame and bitrate; `None` when video is copied.
    encoded: Option<EncodedVideo>,
    /// Where the stream starts: a copied video snaps back to a keyframe.
    start_position_ms: i64,
    adaptive: bool,
    /// The audio the runs encode, where it differs from the plan's.
    audio: Option<AudioPlan>,
}

/// What every run of one transcode shares; [`Self::request`] adds the rest.
struct RunTemplate {
    input: TranscodeInput,
    reasons: TranscodeReasons,
    vaapi_device: Option<PathBuf>,
    hw_decode: Option<HwAccel>,
    tonemap: TonemapOptions,
    audio_stream: Option<usize>,
    subtitle_burn: Option<SubtitleBurnSource>,
    subtitle_offset_ms: i64,
    audio_filter: Option<String>,
}

impl RunTemplate {
    fn request(
        &self,
        plan: TranscodePlan,
        encoder: Encoder,
        ladder: LadderEntry,
    ) -> TranscodeRequest {
        let mut request =
            TranscodeRequest::new(self.input.clone(), "index.m3u8", plan, encoder, ladder);
        request.reasons = self.reasons;
        request.vaapi_device = self.vaapi_device.clone();
        request.hw_decode = self.hw_decode;
        request.tonemap = self.tonemap;
        request.audio_stream = self.audio_stream;
        request.subtitle_burn = self.subtitle_burn.clone();
        request.subtitle_offset_ms = self.subtitle_offset_ms;
        request.audio_filter = self.audio_filter.clone();
        request
    }
}

impl ServerPlaybackSessions {
    /// [`noflex_graphql::PlaybackSessionService::start`]: settle the start,
    /// deliver it by its route, then mint its progress grant and announce it.
    pub(super) async fn start_session(
        &self,
        user: UserId,
        login: Option<SessionId>,
        request: PlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        let mut start = self.prepare_start(user, login, request).await?;
        let mut session = match &start.audio {
            Some(options) if start.probe.video.is_none() && !start.probe.audio.is_empty() => {
                self.start_audio(&start, options).await?
            }
            _ => self.start_video(&mut start).await?,
        };
        session.progress_token = login
            .map(|_| {
                self.media_token(
                    user,
                    login,
                    &format!("progress:{}", session.session_id.as_str()),
                )
            })
            .transpose()?;
        self.emit_started(user, &start.media).await;
        Ok(session)
    }

    /// Deliver `start` by the playback decision: a ready optimized version,
    /// the file itself, or an HLS transcode.
    async fn start_video(
        &self,
        start: &mut PreparedStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        // Burned-in subtitles are the one thing a prepared version can't
        // offer. Dialogue boost transcodes the audio whatever plays, so a
        // version is worth it only for a picture the file's would encode.
        let mut prepared = match (&start.decision.route, &start.burn_source) {
            (PlaybackRoute::Transcoding { plan, .. }, None)
                if !(start.dialogue_boost && plan.copies_video()) =>
            {
                self.playable_version(&start.media, &start.capabilities)
                    .await?
            }
            _ => None,
        };
        if start.dialogue_boost
            && let Some(version) = prepared.take()
        {
            self.transcode_version(start, &version)?;
        }
        Ok(match (&start.decision.route, prepared) {
            (_, Some(version)) => self.start_optimized(start, &version).await?,
            (PlaybackRoute::Direct, None) => self.start_direct(start).await?,
            (PlaybackRoute::Transcoding { plan, reasons }, None) => {
                let result = self.start_transcode(start, plan, *reasons).await;
                self.tell_transcode_attempted(start, result.is_ok());
                result?
            }
        })
    }

    /// Tell plugins a start tried to transcode, and whether it began.
    fn tell_transcode_attempted(&self, start: &PreparedStart, started: bool) {
        if let (Some(bus), Some((library, kind))) = (&self.events, start.event_scope) {
            bus.emit(DomainEvent::TranscodeAttempted {
                user: start.user,
                library,
                work: start.work,
                media_file: start.media.id,
                kind,
                started,
            });
        }
    }

    /// Deliver a file with no video as one progressive file, by `options`:
    /// the file itself from its ranged route, or a remux or encode the audio
    /// cache starts making now, whether or not anyone fetches it yet. A
    /// remux or encode isn't counted against the user's concurrent
    /// transcodes: it lasts seconds and is kept, and counting it would let a
    /// queue's prefetches refuse the track about to play. A user allowed no
    /// transcodes still gets none.
    async fn start_audio(
        &self,
        start: &PreparedStart,
        options: &AudioPlaybackOptions,
    ) -> Result<PlaybackSession, PlaybackError> {
        if start.dialogue_boost {
            return Err(PlaybackError::ProgressiveDialogueBoost);
        }
        let stream = start.decision.audio_stream.unwrap_or(0);
        let plan = decide_audio(
            &start.probe,
            stream,
            options,
            start.capabilities.max_bitrate_bps,
        )
        .map_err(|error| match error {
            AudioDecisionError::NoStream => PlaybackError::AudioNotFound,
            AudioDecisionError::NoFormat => PlaybackError::NoAudioFormat,
        })?;
        let media = start.media.id;
        let (route, url) = match plan.route {
            AudioRoute::Direct => {
                let token = self.media_token(start.user, start.login, &format!("file:{media}"))?;
                (
                    PlaybackRouteKind::Direct,
                    format!("/stream/{media}/file?token={token}"),
                )
            }
            AudioRoute::Remux | AudioRoute::Transcode => {
                let refused = plan.route == AudioRoute::Transcode
                    && start.policy.max_concurrent_transcodes == Some(0);
                if refused {
                    self.tell_transcode_attempted(start, false);
                    return Err(PlaybackError::TranscodeLimit);
                }
                let cache = self
                    .audio
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("no audio cache to remux or encode into"))?;
                let name = cache.prepare(&start.media, &start.probe, &plan);
                if plan.route == AudioRoute::Transcode {
                    self.tell_transcode_attempted(start, true);
                }
                let token = self.media_token(start.user, start.login, &format!("audio:{media}"))?;
                (
                    PlaybackRouteKind::Transcode,
                    format!("/stream/{media}/audio/{name}?token={token}"),
                )
            }
        };
        let source = &start.probe.audio[stream];
        let delivery = AudioDelivery {
            url: url.clone(),
            route: plan.route,
            transcode_reasons: plan
                .reasons
                .codes()
                .into_iter()
                .map(|code| PlaybackReason {
                    code,
                    description: code.description().to_string(),
                })
                .collect(),
            container: plan.container,
            codec: plan.codec,
            sample_rate: plan.sample_rate,
            channels: plan.channels,
            bit_depth: plan.bit_depth,
            lossless: plan.lossless(),
            bitrate_bps: plan.bitrate_bps,
            encoder_delay_samples: plan.gapless.encoder_delay,
            padding_samples: plan.gapless.padding,
            duration_samples: plan.gapless.duration_samples,
            source: AudioSource {
                codec: source.codec.clone(),
                sample_rate: source.sample_rate,
                channels: source.channels,
                bit_depth: source.bit_depth,
                bitrate_bps: source.bit_rate.or(start.probe.format_bit_rate),
            },
        };
        let mut active = start.active.clone();
        active.decision = PlaybackDecisionInfo::for_audio(&start.probe, &plan);
        active.queued = true;
        let session_id = uuid::Uuid::now_v7().to_string();
        let decision = active.decision.clone();
        self.register(session_id.clone(), active).await;
        Ok(PlaybackSession {
            session_id: ID::from(session_id),
            progress_token: None,
            route,
            url,
            file_url: None,
            job_id: None,
            start_position_ms: 0,
            decision,
            subtitles: Vec::new(),
            qualities: Vec::new(),
            adaptive: false,
            audio: Some(delivery),
        })
    }

    /// Everything a start settles before choosing a route: the file and the
    /// caller's access to it, their policy, the probe, the tracks asked for,
    /// the decision and the ladder.
    async fn prepare_start(
        &self,
        user: UserId,
        login: Option<SessionId>,
        request: PlaybackStart,
    ) -> Result<PreparedStart, PlaybackError> {
        let PlaybackStart {
            media_file_id,
            mut capabilities,
            burn_subtitle,
            device,
            start_position_ms,
            audio_stream,
            adaptive,
            dialogue_boost,
            audio,
        } = request;
        let media = self
            .storage
            .media_file_by_id(media_file_id)
            .await?
            .ok_or(PlaybackError::MediaNotFound)?;
        let work = self
            .storage
            .work_for_media_file(media_file_id)
            .await?
            .ok_or(PlaybackError::MediaNotFound)?;
        if !self.storage.user_can_access_work(user, work.id).await? {
            return Err(PlaybackError::MediaNotFound);
        }
        let policy = self.policy_for(user).await?;
        if let Some(max) = policy.max_stream_bitrate_bps {
            capabilities.max_bitrate_bps = Some(
                capabilities
                    .max_bitrate_bps
                    .map_or(max, |client| client.min(max)),
            );
        }

        let probe = ProbeReport::deserialize(&media.probe.0)
            .map_err(|e| anyhow::anyhow!("media file {} has no readable probe: {e}", media.id))?;

        let tracks = subtitle_tracks(self.storage.as_ref(), &media).await?;
        let offsets = self.storage.subtitle_offsets(user, media.id).await?;
        // A bad index is a client error whatever the route, so it's settled first.
        let (burn_source, burn_offset_ms) = match burn_subtitle {
            Some(index) => {
                let track = usize::try_from(index)
                    .ok()
                    .and_then(|index| tracks.get(index))
                    .ok_or(PlaybackError::SubtitleNotFound)?;
                (
                    Some(self.burn_source(track).await?),
                    subtitle_offset(&offsets, track),
                )
            }
            None => (None, 0),
        };
        let audio_stream = audio_stream
            .map(|stream| {
                usize::try_from(stream)
                    .ok()
                    .filter(|stream| *stream < probe.audio.len())
                    .ok_or(PlaybackError::AudioNotFound)
            })
            .transpose()?;
        let Settled {
            decision,
            ladder,
            steps,
        } = self.settle(
            &probe,
            &capabilities,
            audio_stream,
            burn_source.is_some(),
            dialogue_boost,
            &policy,
        );
        let subtitles = if burn_source.is_some() {
            Vec::new()
        } else {
            self.subtitle_deliveries(user, login, &media, &tracks, &offsets, &capabilities)?
        };
        let now = OffsetDateTime::now_utc();
        let active = ActiveSession {
            user,
            login,
            work: Some(work.id),
            edition: Some(media.edition_id),
            media_file: media.id,
            device,
            started_at: now,
            last_active_at: now,
            position_ms: None,
            paused: false,
            stopped: false,
            decision: PlaybackDecisionInfo::new(&probe, &decision, Encoder::Software264, None),
            job: None,
            photo: None,
            hold: None,
            queued: false,
        };
        Ok(PreparedStart {
            user,
            login,
            work: work.id,
            event_scope: (work.kind != WorkKind::Photo).then_some((work.library_id, work.kind)),
            media,
            probe,
            capabilities,
            policy,
            burn_source,
            burn_offset_ms,
            dialogue_boost,
            version: None,
            decision,
            ladder,
            steps,
            subtitles,
            start_offset_ms: start_position_ms.filter(|ms| *ms > 0),
            adaptive,
            audio,
            active,
            photo: None,
        })
    }

    /// How `probe` plays for `capabilities` (the user's bitrate cap applied)
    /// under `policy`: the decision, with an encode sized to the top rung
    /// asked for, and the ladder.
    pub(super) fn settle(
        &self,
        probe: &ProbeReport,
        capabilities: &ClientCapabilities,
        audio_stream: Option<usize>,
        burn_subtitle: bool,
        dialogue_boost: bool,
        policy: &UserRestrictions,
    ) -> Settled {
        let options = DecideOptions {
            audio_stream,
            dialogue_boost,
            ..self.decide_options(burn_subtitle)
        };
        let mut decision = decide(probe, capabilities, &options);
        let ladder = self.ladder_for(
            probe,
            &decision,
            capabilities,
            &options,
            policy.max_stream_bitrate_bps,
        );
        // Up to the quality asked for: a pinned one is its bitrate as the limit.
        let steps = within(&ladder, capabilities.max_bitrate_bps);
        if let PlaybackRoute::Transcoding { plan, .. } = &mut decision.route
            && let VideoPlan::Encode {
                width,
                height,
                profile,
                ..
            } = &mut plan.video
            && let Some(top) = steps.first()
        {
            (*width, *height) = (top.width, top.height);
            *profile = top.rung.cap_profile(*profile);
        }
        Settled {
            decision,
            ladder,
            steps,
        }
    }

    /// Where burned-in subtitle `track` comes from.
    async fn burn_source(
        &self,
        track: &SubtitleTrack,
    ) -> Result<SubtitleBurnSource, PlaybackError> {
        let not_found = || PlaybackError::SubtitleNotFound;
        match (track.path.as_deref(), track.stream_index, &track.downloaded) {
            (Some(path), _, _) => Ok(SubtitleBurnSource::External(PathBuf::from(path))),
            (None, Some(stream), _) => {
                let stream = usize::try_from(stream).map_err(|_| not_found())?;
                Ok(
                    if sidecar_codec(&track.codec).is_some_and(SubtitleCodec::is_bitmap) {
                        SubtitleBurnSource::EmbeddedImage(stream)
                    } else {
                        SubtitleBurnSource::Embedded(stream)
                    },
                )
            }
            // Burned in from the cache just as a sidecar is from beside the file.
            (None, None, Some(downloaded)) => {
                let downloads = self.subtitles.as_ref().ok_or_else(not_found)?;
                downloads.record_use(downloaded).await;
                Ok(SubtitleBurnSource::External(downloads.path(downloaded)))
            }
            (None, None, None) => Err(not_found()),
        }
    }

    /// Transcode a ready optimized `version` in the file's place, for what
    /// only a transcode adds: its picture is copied where the file's would be
    /// encoded. The ladder offered is the version's.
    fn transcode_version(
        &self,
        start: &mut PreparedStart,
        version: &OptimizedVersion,
    ) -> Result<(), PlaybackError> {
        let (Some(path), Some(probe)) = (&version.path, &version.probe) else {
            return Ok(());
        };
        let probe = ProbeReport::deserialize(probe)
            .map_err(|e| anyhow::anyhow!("version {} has no readable probe: {e}", version.id))?;
        // A version keeps every audio track of its source, in order.
        let audio_stream = start
            .decision
            .audio_stream
            .filter(|stream| *stream < probe.audio.len());
        let Settled {
            decision,
            ladder,
            steps,
        } = self.settle(
            &probe,
            &start.capabilities,
            audio_stream,
            false,
            start.dialogue_boost,
            &start.policy,
        );
        start.probe = probe;
        start.decision = decision;
        start.ladder = ladder;
        start.steps = steps;
        start.version = Some(PathBuf::from(path));
        Ok(())
    }

    /// Play a ready optimized `version` of the file as it is.
    async fn start_optimized(
        &self,
        start: &PreparedStart,
        version: &OptimizedVersion,
    ) -> Result<PlaybackSession, PlaybackError> {
        let token = self.media_token(
            start.user,
            start.login,
            &format!("optimized:{}", version.id),
        )?;
        let mut active = start.active.clone();
        active.decision.route = PlaybackRouteKind::Optimized;
        Ok(self
            .register_untranscoded(
                start,
                active,
                format!("/optimized/{}/master.m3u8?token={token}", version.id),
                Some(format!("/optimized/{}/file?token={token}", version.id)),
            )
            .await)
    }

    /// Play the file itself: a photo's from the photos' own route, which
    /// asks the photo access rules on every range and leaves out where it
    /// was taken for anyone the owner doesn't show it to.
    pub(super) async fn start_direct(
        &self,
        start: &PreparedStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        let media = start.media.id;
        let url = match &start.photo {
            Some(photo) => {
                let work = photo.work.to_string();
                let token =
                    self.media_token(start.user, start.login, &super::photo_token_target(&work))?;
                format!("/photos/assets/{work}/files/{media}?token={token}")
            }
            None => {
                let token = self.media_token(start.user, start.login, &format!("file:{media}"))?;
                format!("/stream/{media}/file?token={token}")
            }
        };
        Ok(self
            .register_untranscoded(start, start.active.clone(), url, None)
            .await)
    }

    /// Register a session that runs no job, under a fresh id.
    async fn register_untranscoded(
        &self,
        start: &PreparedStart,
        active: ActiveSession,
        url: String,
        file_url: Option<String>,
    ) -> PlaybackSession {
        let session_id = uuid::Uuid::now_v7().to_string();
        let decision = active.decision.clone();
        self.register(session_id.clone(), active).await;
        PlaybackSession {
            session_id: ID::from(session_id),
            progress_token: None,
            route: decision.route,
            url,
            file_url,
            job_id: None,
            start_position_ms: 0,
            decision,
            subtitles: start.subtitles.clone(),
            qualities: start.ladder.iter().map(LadderStep::quality).collect(),
            adaptive: false,
            audio: None,
        }
    }

    /// Transcode by `plan` under a slot of the user's concurrent-transcode
    /// limit, which the job keeps once it starts.
    pub(super) async fn start_transcode(
        &self,
        start: &PreparedStart,
        plan: &TranscodePlan,
        reasons: TranscodeReasons,
    ) -> Result<PlaybackSession, PlaybackError> {
        let reservation = self
            .reserve_transcode(start.user, start.policy.max_concurrent_transcodes)
            .await?;
        // A photo's video is lent to ffmpeg for as long as the session lasts.
        let (input, hold, target) = match &start.photo {
            Some(photo) => {
                let lease = self.lend_photo(photo, start.media.id).await?;
                let input = lease.transcode_input();
                (
                    input,
                    Some(Held::new(lease)),
                    PlaybackJobTarget::Photo {
                        work: photo.work,
                        viewer: photo.viewer,
                    },
                )
            }
            None => (
                TranscodeInput::File(
                    start
                        .version
                        .clone()
                        .unwrap_or_else(|| PathBuf::from(&start.media.path)),
                ),
                None,
                PlaybackJobTarget::Work(start.work),
            ),
        };
        let channels = start
            .probe
            .audio
            .get(start.decision.audio_stream.unwrap_or(0))
            .map_or(2, |track| track.channels);
        let template = RunTemplate {
            input,
            reasons,
            vaapi_device: self.vaapi_device.clone(),
            hw_decode: start
                .probe
                .video
                .as_ref()
                .and_then(|video| self.decoder.accel_for(video)),
            tonemap: self.tonemap_for(&start.probe, plan).await?,
            audio_stream: start.decision.audio_stream,
            subtitle_burn: start.burn_source.clone(),
            subtitle_offset_ms: start.burn_offset_ms,
            audio_filter: start
                .dialogue_boost
                .then(|| dialogue_boost_filter(channels)),
        };
        // A video encode with a known length goes on a grid of segments the
        // player can seek anywhere in.
        let grid = start
            .probe
            .duration_ms
            .filter(|ms| *ms > 0)
            .map(|ms| SegmentGrid {
                duration_secs: ms as f64 / 1000.0,
                segment_secs: SegmentConfig::default().duration_secs,
            });
        // A window (a link's trim) is one run from its start.
        let windowed = start.photo.as_ref().is_some_and(|p| p.window.is_some());
        let started = match (plan.video, grid) {
            (VideoPlan::Encode { codec, .. }, Some(grid))
                if !start.steps.is_empty() && !windowed =>
            {
                self.start_on_grid(start, &template, plan, codec, grid)
                    .await
            }
            _ => self.start_one_run(start, &template, plan).await,
        };
        let started = started.map_err(|e| e.context("transcode job start failed"))?;
        let job = started.handle.id.clone();
        reservation.into_job(job.clone(), target);

        let mut decision = start.decision.clone();
        if let Some(audio) = started.audio
            && let PlaybackRoute::Transcoding { plan, .. } = &mut decision.route
        {
            plan.audio = audio;
        }
        let mut active = start.active.clone();
        active.decision =
            PlaybackDecisionInfo::new(&start.probe, &decision, started.encoder, started.encoded);
        active.job = Some(job.clone());
        active.hold = hold;
        let decision = active.decision.clone();
        self.register(job.clone(), active).await;
        if let Some(photo) = &start.photo {
            self.watch_photo(photo, &started.handle);
        }
        let token = self.media_token(start.user, start.login, &format!("job:{job}"))?;
        Ok(PlaybackSession {
            session_id: ID::from(job.clone()),
            progress_token: None,
            route: PlaybackRouteKind::Transcode,
            url: format!("/stream/job/{job}/master.m3u8?token={token}"),
            file_url: None,
            job_id: Some(ID::from(job)),
            start_position_ms: started.start_position_ms,
            decision,
            subtitles: start.subtitles.clone(),
            qualities: start.ladder.iter().map(LadderStep::quality).collect(),
            adaptive: started.adaptive,
            audio: None,
        })
    }

    /// How a run tone-maps: only an encode that asks to, with the curve the
    /// administrator chose.
    async fn tonemap_for(
        &self,
        probe: &ProbeReport,
        plan: &TranscodePlan,
    ) -> Result<TonemapOptions, PlaybackError> {
        let VideoPlan::Encode { tonemap: true, .. } = plan.video else {
            return Ok(TonemapOptions::default());
        };
        Ok(TonemapOptions {
            gpu: self.gpu_tonemap,
            vaapi: self.vaapi_tonemap.filter(|_| {
                probe
                    .video
                    .as_ref()
                    .is_some_and(TonemapOptions::vaapi_takes)
            }),
            curve: self
                .storage
                .tonemap_curve()
                .await?
                .unwrap_or(self.cfg.tonemap_curve),
        })
    }

    /// An on-demand session encoding the rungs asked for on `grid`, from the
    /// segment holding the start offset: the top rung alone, or every rung
    /// when the client asked to adapt.
    async fn start_on_grid(
        &self,
        start: &PreparedStart,
        template: &RunTemplate,
        plan: &TranscodePlan,
        codec: VideoCodec,
        grid: SegmentGrid,
    ) -> anyhow::Result<StartedJob> {
        let encoder = pick_encoder(self.backend, codec);
        let channels = start
            .probe
            .audio
            .get(start.decision.audio_stream.unwrap_or(0))
            .map_or(2, |track| track.channels);
        let audio = audio_for_runs(plan, channels, &start.capabilities, &self.encode_audio);
        let taken = if start.adaptive { start.steps.len() } else { 1 };
        let variants: Vec<(TranscodeRequest, EncodedVideo)> = start.steps[..taken]
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let mut plan = *plan;
                plan.audio = audio;
                if let VideoPlan::Encode {
                    width,
                    height,
                    profile,
                    ..
                } = &mut plan.video
                {
                    (*width, *height) = (step.width, step.height);
                    *profile = step.rung.cap_profile(*profile);
                }
                let encoded = step.encoded();
                let mut request = template.request(plan, encoder, step.rung.clone());
                request.variant = HlsVariant::for_plan(
                    &start.probe,
                    &plan,
                    start.decision.audio_stream,
                    Some(encoded),
                    variant_playlist(index),
                );
                (request, encoded)
            })
            .collect();
        let encoded = variants.first().map(|(_, encoded)| *encoded);
        let adaptive = variants.len() > 1;
        let first = grid.index_at(start.start_offset_ms.unwrap_or(0) as f64 / 1000.0);
        let media = start.media.id;
        let request = SegmentedRequest {
            grid,
            variants: variants.into_iter().map(|(request, _)| request).collect(),
        };
        let handle = DetachedStart::on(&self.transcoder, move |transcoder| {
            Box::pin(async move { transcoder.start_segmented(media, request, first).await })
        })
        .finish()
        .await?;
        Ok(StartedJob {
            handle,
            encoder,
            encoded,
            start_position_ms: 0,
            adaptive,
            audio: Some(audio),
        })
    }

    /// One ffmpeg run of the whole file from the start offset: a copied
    /// video, or an encode the grid can't take.
    async fn start_one_run(
        &self,
        start: &PreparedStart,
        template: &RunTemplate,
        plan: &TranscodePlan,
    ) -> anyhow::Result<StartedJob> {
        let max_bitrate_bps = start.capabilities.max_bitrate_bps;
        let (encoder, encoded, ladder) = match plan.video {
            VideoPlan::Encode {
                codec,
                width,
                height,
                ..
            } => {
                let pixels = u64::from(width) * u64::from(height);
                let ladder = pick_ladder(&self.cfg.ladder, codec, pixels, max_bitrate_bps);
                let encoded = EncodedVideo {
                    width: even(width),
                    height,
                    bitrate_bps: u64::from(scaled_bitrate_kbps(&ladder, pixels)) * 1000,
                };
                (pick_encoder(self.backend, codec), Some(encoded), ladder)
            }
            _ => {
                let pixels = start
                    .probe
                    .video
                    .as_ref()
                    .map_or(0, |v| u64::from(v.width) * u64::from(v.height));
                let ladder =
                    pick_ladder(&self.cfg.ladder, VideoCodec::H264, pixels, max_bitrate_bps);
                (pick_encoder(self.backend, ladder.video_codec), None, ladder)
            }
        };
        let mut request = template.request(*plan, encoder, ladder);
        let start_offset_ms = match (start.start_offset_ms, &plan.video, &start.photo) {
            (Some(ms), VideoPlan::Copy { .. }, None) => {
                let path = start
                    .version
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(&start.media.path));
                Some(snap_to_keyframe(&path, ms).await)
            }
            (offset, ..) => offset,
        };
        request.start_secs = start_offset_ms.map(|ms| ms as f64 / 1000.0);
        // A link's viewer sees the trimmed span alone, its start as zero.
        if let Some((from, to)) = start.photo.as_ref().and_then(|p| p.window) {
            let at = from + request.start_secs.unwrap_or(0.0);
            request.start_secs = Some(at);
            request.duration_secs = to.map(|to| (to - at).max(0.0));
        }
        request.variant = HlsVariant::for_plan(
            &start.probe,
            plan,
            start.decision.audio_stream,
            encoded,
            "index.m3u8",
        );
        let media = start.media.id;
        let handle = DetachedStart::on(&self.transcoder, move |transcoder| {
            Box::pin(async move { transcoder.start_job(media, request).await })
        })
        .finish()
        .await?;
        Ok(StartedJob {
            handle,
            encoder,
            encoded,
            start_position_ms: start_offset_ms.unwrap_or(0),
            adaptive: false,
            audio: None,
        })
    }

    /// The user's playback policy: none for an administrator.
    pub(super) async fn policy_for(
        &self,
        user: UserId,
    ) -> noflex_storage::StorageResult<UserRestrictions> {
        let is_admin = self
            .storage
            .get_user(user)
            .await?
            .is_some_and(|user| user.is_admin);
        if is_admin {
            return Ok(UserRestrictions::unrestricted(user));
        }
        Ok(self
            .storage
            .get_user_restrictions(user)
            .await?
            .unwrap_or_else(|| UserRestrictions::unrestricted(user)))
    }
}

/// The keyframe at or before `offset_ms` in `path`, where a copied video
/// stream shows a picture from its first moment: from anywhere else, it has
/// none until the next keyframe. `offset_ms` itself when the lookup finds
/// none or fails.
async fn snap_to_keyframe(path: &Path, offset_ms: i64) -> i64 {
    let target = offset_ms as f64 / 1000.0;
    match noflex_scanner::ffprobe::keyframe_at_or_before(path, target, None).await {
        Ok(Some(keyframe)) => (keyframe * 1000.0).round() as i64,
        Ok(None) => offset_ms,
        Err(error) => {
            tracing::debug!(%error, "keyframe lookup failed; seeking unsnapped");
            offset_ms
        }
    }
}
