// SPDX-License-Identifier: AGPL-3.0-only
//
// Audio sessions end to end with the real ffmpeg: a FLAC made here is
// played as stored, remuxed and encoded, and what the cache serves is
// probed back against the gapless numbers the session promised.

use std::sync::Arc;

use axum::http::StatusCode;
use noflex_auth::JwtConfig;
use noflex_core::{AudioCodec, MediaFileId, PlayTarget, UserId, WorkId, WorkKind};
use noflex_graphql::{
    AudioDelivery, PlaybackRouteKind, PlaybackSessionService, PlaybackStart, PlaybackState,
};
use noflex_server::stream::{AudioCache, ServerPlaybackSessions};
use noflex_storage::{
    domain::{Edition, Library, LibraryKind, MediaFile, User, Work},
    store::Storage,
};
use noflex_storage_turso::TursoStore;
use noflex_transcoder::{
    AudioContainer, AudioFormatSupport, AudioPlaybackOptions, AudioQuality, AudioRoute,
    ClientCapabilities, FfmpegJobManager, probe::ProbeReport,
};
use time::OffsetDateTime;

/// 3 s and one sample of a 44.1 kHz stereo tone: an odd length, so a
/// resampled count that's off by one shows.
const SOURCE_SAMPLES: u64 = 3 * 44_100 + 1;

struct Fixture {
    dir: std::path::PathBuf,
    user: UserId,
    work: WorkId,
    media: MediaFileId,
    cache: Arc<AudioCache>,
    sessions: ServerPlaybackSessions,
}

/// Run ffmpeg as the tests' own tool, failing the test if it fails.
fn ffmpeg(args: &[&str]) {
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?} failed");
}

/// A music library holding one track, a FLAC made from a sine tone and
/// probed as the scanner probes, and a session service with an audio cache.
async fn fixture(tag: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("noflex-audio-{tag}-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let source = dir.join("track.flac");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=4",
        "-af",
        &format!("atrim=end_sample={SOURCE_SAMPLES}"),
        "-ac",
        "2",
        "-c:a",
        "flac",
        source.to_str().expect("utf-8 path"),
    ]);
    let probe = noflex_scanner::ffprobe::probe_media_file(&source, None)
        .await
        .expect("probe the source");

    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let now = OffsetDateTime::now_utc();
    let library = Library {
        id: noflex_core::LibraryId::new(),
        name: "Music".to_string(),
        kind: LibraryKind::Music,
        paths: vec![dir.to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let user = User {
        id: UserId::new(),
        username: "listener".to_string(),
        display_name: None,
        password_hash: "argon2id$placeholder".to_string(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: now,
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");
    store
        .grant_library_access(user.id, library.id)
        .await
        .expect("library access");
    let work = Work {
        id: WorkId::new(),
        kind: WorkKind::Track,
        parent_id: None,
        library_id: library.id,
        title: "Tone".to_string(),
        sort_title: "tone".to_string(),
        year: None,
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: Some(1),
        index_end: None,
        parent_index: None,
        metadata_status: noflex_core::MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    };
    store.upsert_work(&work).await.expect("work");
    let edition = Edition {
        chapters_source: Default::default(),
        id: noflex_core::EditionId::new(),
        work_id: work.id,
        name: "Default".to_string(),
        runtime_ms: None,
        chapters: vec![],
    };
    store.upsert_edition(&edition).await.expect("edition");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path: source.to_string_lossy().into_owned(),
        part_index: 0,
        size_bytes: std::fs::metadata(&source).expect("source").len(),
        mtime: now,
        container: probe.container.clone(),
        probe: serde_json::to_value(&probe).expect("probe json").into(),
        subtitle_tracks: Vec::new(),
    };
    store.upsert_media_file(&media).await.expect("media file");
    let store: Arc<dyn Storage> = Arc::new(store);

    let cache = AudioCache::new(dir.join("audio"), 1 << 30, "ffmpeg".into());
    let transcoder = Arc::new(FfmpegJobManager::new(
        std::path::PathBuf::from("ffmpeg"),
        dir.join("jobs"),
    ));
    let sessions = ServerPlaybackSessions::new(
        store.clone(),
        transcoder,
        Arc::new(noflex_server::config::TranscoderConfig {
            hwaccel: noflex_server::config::HwAccel::None,
            fallback: noflex_server::config::TranscodeFallback::Auto,
            ladder: Vec::new(),
            optimize: Default::default(),
            tonemap_curve: Default::default(),
        }),
        noflex_transcoder::HwBackend::Software,
        None,
        Arc::new(JwtConfig::dev(b"audio-delivery-test-secret-32-bytes").expect("jwt")),
    )
    .with_audio(cache.clone());
    Fixture {
        dir,
        user: user.id,
        work: work.id,
        media: media.id,
        cache,
        sessions,
    }
}

fn options(
    quality: AudioQuality,
    container: AudioContainer,
    codecs: &[AudioCodec],
) -> AudioPlaybackOptions {
    AudioPlaybackOptions {
        quality,
        formats: vec![AudioFormatSupport {
            container,
            codecs: codecs.to_vec(),
        }],
        max_sample_rate: None,
        max_bit_depth: None,
        max_channels: None,
    }
}

impl Fixture {
    async fn start(&self, audio: AudioPlaybackOptions) -> (String, AudioDelivery) {
        let session = self
            .sessions
            .start(
                self.user,
                None,
                PlaybackStart {
                    audio: Some(audio),
                    ..PlaybackStart::new(self.media, ClientCapabilities::web())
                },
            )
            .await
            .expect("start an audio session");
        let delivery = session
            .audio
            .expect("an audio session says what it delivers");
        assert_eq!(delivery.url, session.url);
        assert_eq!(session.decision.target.bitrate_bps, delivery.bitrate_bps);
        (session.session_id.to_string(), delivery)
    }

    /// The cached file's name in a delivery's URL.
    fn name(&self, delivery: &AudioDelivery) -> String {
        let path = delivery.url.split('?').next().expect("path");
        let prefix = format!("/stream/{}/audio/", self.media);
        path.strip_prefix(&prefix)
            .expect("an audio cache URL")
            .to_string()
    }

    /// Everything the route serves for `name`, after `range`.
    async fn fetch(
        &self,
        name: &str,
        range: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = self.cache.serve(name, range).await;
        let status = response.status();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, headers, body.to_vec())
    }

    /// `bytes` written out and probed as the scanner would.
    async fn probe(&self, bytes: &[u8], extension: &str) -> ProbeReport {
        let path = self
            .dir
            .join(format!("served-{}.{extension}", uuid::Uuid::now_v7()));
        std::fs::write(&path, bytes).expect("write served file");
        noflex_scanner::ffprobe::probe_media_file(&path, None)
            .await
            .expect("probe served file")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn an_opus_encode_streams_while_written_and_keeps_its_promises() {
    let fx = fixture("opus").await;
    let (_, delivery) = fx
        .start(options(
            AudioQuality::Medium,
            AudioContainer::Ogg,
            &[AudioCodec::Opus],
        ))
        .await;
    assert_eq!(delivery.route, AudioRoute::Transcode);
    assert_eq!(
        (delivery.codec, delivery.container, delivery.sample_rate),
        (AudioCodec::Opus, AudioContainer::Ogg, 48_000)
    );
    assert_eq!(delivery.bitrate_bps, Some(128_000));
    assert_eq!(delivery.encoder_delay_samples, 312);
    // 132,301 samples at 44.1 kHz are 144,001.09 at 48, which the resampler
    // rounds up.
    assert_eq!(delivery.duration_samples, Some(144_002));
    assert_eq!(delivery.source.codec, "flac");
    assert_eq!(delivery.source.bit_depth, Some(16));

    // Asked for at once, the file is followed as ffmpeg writes it.
    let name = fx.name(&delivery);
    let (status, _, streamed) = fx.fetch(&name, None).await;
    assert_eq!(status, StatusCode::OK);
    let probe = fx.probe(&streamed, "ogg").await;
    let stream = &probe.audio[0];
    assert_eq!(stream.codec, "opus");
    assert_eq!(stream.timing.initial_padding, Some(312));
    assert_eq!(
        stream.timing.duration_samples,
        delivery.duration_samples.map(|samples| samples + 312),
        "ffprobe counts pre-skip in the length, which is otherwise exactly the source's"
    );

    // Once whole it's the same bytes, served with ranges.
    let (status, headers, whole) = fx.fetch(&name, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(whole, streamed);
    assert_eq!(
        headers.get("content-length").and_then(|v| v.to_str().ok()),
        Some(whole.len().to_string().as_str())
    );
    let (status, headers, slice) = fx.fetch(&name, Some("bytes=100-199")).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(slice, whole[100..200]);
    assert_eq!(
        headers.get("content-range").and_then(|v| v.to_str().ok()),
        Some(format!("bytes 100-199/{}", whole.len()).as_str())
    );
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("audio/ogg")
    );
}

#[tokio::test]
async fn a_fragmented_mp4_encode_carries_pre_skip_in_its_edit_list() {
    let fx = fixture("fmp4").await;
    let (_, delivery) = fx
        .start(options(
            AudioQuality::Low,
            AudioContainer::Fmp4,
            &[AudioCodec::Opus, AudioCodec::Aac],
        ))
        .await;
    assert_eq!(
        (delivery.codec, delivery.bitrate_bps),
        (AudioCodec::Opus, Some(96_000))
    );
    // A range asked for mid-encode waits for the whole file.
    let (status, _, head) = fx.fetch(&fx.name(&delivery), Some("bytes=0-99")).await;
    assert_eq!((status, head.len()), (StatusCode::PARTIAL_CONTENT, 100));
    let (status, _, whole) = fx.fetch(&fx.name(&delivery), None).await;
    assert_eq!(status, StatusCode::OK);
    let probe = fx.probe(&whole, "mp4").await;
    let stream = &probe.audio[0];
    assert_eq!(stream.codec, "opus");
    assert_eq!(stream.timing.initial_padding, Some(312));
    assert_eq!(
        stream.timing.start_samples,
        Some(-312),
        "the edit list starts the timeline after the pre-skip"
    );
    assert_eq!(
        stream.timing.duration_samples,
        delivery.duration_samples.map(|samples| samples + 312)
    );
}

#[tokio::test]
async fn a_client_playing_only_mp3_gets_mp3_with_its_lame_header() {
    let fx = fixture("mp3").await;
    let (_, delivery) = fx
        .start(options(
            AudioQuality::Medium,
            AudioContainer::Mp3,
            &[AudioCodec::Mp3],
        ))
        .await;
    assert_eq!(delivery.route, AudioRoute::Transcode);
    assert_eq!(
        (delivery.codec, delivery.container, delivery.sample_rate),
        (AudioCodec::Mp3, AudioContainer::Mp3, 44_100)
    );
    assert_eq!(delivery.bitrate_bps, Some(192_000));
    assert_eq!(delivery.encoder_delay_samples, 576 + 529);
    let name = fx.name(&delivery);
    assert!(name.ends_with(".mp3"), "{name}");
    // Followed while written, then whole once the header is filled in.
    let (status, headers, streamed) = fx.fetch(&name, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("audio/mpeg")
    );
    let (status, _, whole) = fx.fetch(&name, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        whole.len(),
        streamed.len(),
        "the header is rewritten in place"
    );
    let probe = fx.probe(&whole, "mp3").await;
    let stream = &probe.audio[0];
    assert_eq!(stream.codec, "mp3");
    assert_eq!(stream.bit_rate, delivery.bitrate_bps);
    assert_eq!(
        stream.timing.start_samples,
        Some(i64::from(delivery.encoder_delay_samples)),
        "the LAME header's delay, as ffmpeg skips it"
    );
    assert_eq!(
        stream.timing.duration_samples, delivery.duration_samples,
        "and its padding trims the length to the source's"
    );
}

#[tokio::test]
async fn the_cache_distinguishes_the_bitrate_and_the_downmix() {
    let fx = fixture("presets").await;
    let mut names = Vec::new();
    for (quality, channels, bps) in [
        (AudioQuality::Overkill, 2, 320_000),
        (AudioQuality::Low, 2, 160_000),
        (AudioQuality::Minimum, 2, 128_000),
        (AudioQuality::High, 1, 128_000),
    ] {
        let mut audio = options(quality, AudioContainer::Mp3, &[AudioCodec::Mp3]);
        audio.max_channels = Some(channels);
        let (_, delivery) = fx.start(audio).await;
        assert_eq!(
            (delivery.channels, delivery.bitrate_bps),
            (channels, Some(bps))
        );
        let name = fx.name(&delivery);
        assert!(!names.contains(&name));
        let (status, _, bytes) = fx.fetch(&name, None).await;
        assert_eq!(status, StatusCode::OK);
        let probe = fx.probe(&bytes, "mp3").await;
        let stream = &probe.audio[0];
        assert_eq!((stream.channels, stream.bit_rate), (channels, Some(bps)));
        names.push(name);
    }
}

#[tokio::test]
async fn flac_plays_as_stored_or_remuxed_losslessly() {
    let fx = fixture("flac").await;
    let (_, direct) = fx
        .start(options(
            AudioQuality::Original,
            AudioContainer::Flac,
            &[AudioCodec::Flac],
        ))
        .await;
    assert_eq!(direct.route, AudioRoute::Direct);
    assert!(
        direct
            .url
            .starts_with(&format!("/stream/{}/file?token=", fx.media))
    );
    assert_eq!(direct.duration_samples, Some(SOURCE_SAMPLES));
    assert_eq!(
        (direct.encoder_delay_samples, direct.padding_samples),
        (0, Some(0))
    );
    assert!(direct.lossless);

    let (_, remux) = fx
        .start(options(
            AudioQuality::Original,
            AudioContainer::Fmp4,
            &[AudioCodec::Flac],
        ))
        .await;
    assert_eq!(remux.route, AudioRoute::Remux);
    assert_eq!(remux.bit_depth, Some(16));
    let (status, _, bytes) = fx.fetch(&fx.name(&remux), None).await;
    assert_eq!(status, StatusCode::OK);
    let probe = fx.probe(&bytes, "mp4").await;
    assert_eq!(probe.audio[0].codec, "flac");
    assert_eq!(probe.audio[0].timing.duration_samples, Some(SOURCE_SAMPLES));
}

#[tokio::test]
async fn a_queue_holds_sessions_side_by_side_until_they_play() {
    let fx = fixture("queue").await;
    let opus = || {
        options(
            AudioQuality::Medium,
            AudioContainer::Ogg,
            &[AudioCodec::Opus],
        )
    };
    let (playing, first) = fx.start(opus()).await;
    let (queued, second) = fx.start(opus()).await;
    assert_eq!(
        fx.name(&first),
        fx.name(&second),
        "the same track at the same quality is made once"
    );
    assert!(
        fx.sessions
            .active_streams()
            .await
            .expect("streams")
            .is_empty(),
        "a prepared track isn't a stream until it plays"
    );
    fx.sessions
        .heartbeat(
            fx.user,
            PlayTarget::Work(fx.work),
            1_000,
            PlaybackState::Playing,
        )
        .await;
    let streams = fx.sessions.active_streams().await.expect("streams");
    assert_eq!(streams.len(), 2, "both sessions of the work playing report");
    assert!(
        streams
            .iter()
            .all(|s| s.decision.route == PlaybackRouteKind::Transcode)
    );
    // Stopping one leaves the other.
    fx.sessions.stop(fx.user, &playing).await.expect("stop");
    let streams = fx.sessions.active_streams().await.expect("streams");
    assert_eq!(
        streams.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        [queued.as_str()]
    );
    let (status, _, kept) = fx.fetch(&fx.name(&first), None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a stopped session's file stays cached"
    );
    // Evicted, it's made again for the session still holding its URL.
    std::fs::remove_file(fx.dir.join("audio").join(fx.name(&first))).expect("evict");
    let (status, _, again) = fx.fetch(&fx.name(&first), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again.len(), kept.len());
    let (status, _, _) = fx.fetch(&format!("{}-00.ogg", fx.media), None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a name nothing made is nothing"
    );
}
