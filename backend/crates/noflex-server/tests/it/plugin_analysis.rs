// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_graphql::Request;
use futures::StreamExt;
use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, UserRole, WorkId, WorkKind,
};
use noflex_graphql::{SchemaContext, build_schema};
use noflex_plugin_host::{
    BackgroundTaskHandle, BackgroundTaskKind, BackgroundTasks, EngineConfig, PluginRegistry,
    PressureHandle, PressureLevel,
    analysis::AnalysisError,
    build_engine,
    pressure::{PressureMonitor, PressureSettings, Readings},
};
use noflex_server::{music_loudness::MusicLoudnessWorker, plugin_media::ServerPluginMedia};
use noflex_storage::{
    RequestUser, Storage,
    domain::{Edition, Library, LibraryKind, MediaFile, User, Work},
    loudness::MusicLoudness,
    plugin_analysis::{AnalysisJobId, AnalysisState, AnalysisTarget, AnalysisValue},
    sweet_fade::plan,
};
use noflex_storage_turso::TursoStore;
use noflex_transcoder::ProbeReport;
use time::OffsetDateTime;

const PROVIDER: &str = "audio-levels";
const CONTRACT: &str = "noflex/loudness";
const SAMPLE_RATE: u32 = 8_000;
/// How far under a track's body its level falls where the planner takes a
/// fade to be under way.
const FADE_ONSET_LU: f64 = 3.0;

/// 12 s of 8 kHz mono: 10 s of a 1 kHz sine peaking at `amplitude`, then
/// 2 s of silence.
fn pcm_fixture(path: &Path, amplitude: f64) {
    let bytes = 12 * SAMPLE_RATE * 2;
    let mut wave = Vec::with_capacity(44 + bytes as usize);
    wave.extend_from_slice(b"RIFF");
    wave.extend_from_slice(&(36 + bytes).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&[1, 0, 1, 0]);
    wave.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wave.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wave.extend_from_slice(&[2, 0, 16, 0]);
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&bytes.to_le_bytes());
    for n in 0..10 * SAMPLE_RATE {
        let phase = std::f64::consts::TAU * 1000.0 * f64::from(n) / f64::from(SAMPLE_RATE);
        let sample = (amplitude * 32767.0 * phase.sin()).round() as i16;
        wave.extend_from_slice(&sample.to_le_bytes());
    }
    wave.resize(44 + bytes as usize, 0);
    std::fs::write(path, wave).unwrap();
}

async fn music_library(store: &dyn Storage, root: &Path) -> LibraryId {
    let library = Library {
        id: LibraryId::new(),
        name: "Audio".into(),
        kind: LibraryKind::Music,
        paths: vec![root.to_str().unwrap().into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.unwrap();
    library.id
}

fn work(library: LibraryId, kind: WorkKind, title: &str, parent: Option<WorkId>) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: None,
        release_date: None,
        overview: None,
        tagline: None,
        original_title: None,
        community_rating: None,
        external_ids: Vec::new(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

/// A track of `pcm_fixture`'s audio at `amplitude`, on `album` if any.
async fn add_track(
    store: &dyn Storage,
    library: LibraryId,
    root: &Path,
    album: Option<WorkId>,
    amplitude: f64,
) -> AnalysisTarget {
    let work = work(library, WorkKind::Track, "Test audio", album);
    let path = root.join(format!("{}.wav", work.id));
    pcm_fixture(&path, amplitude);
    // The container claims 8 s more than the 12 s of audio it holds, so the
    // second step's read ends short, 2 s in, at the track's end.
    add_file(store, work, &path, 20.0).await
}

/// Mono of a 1 kHz tone at -12 dBFS for `seconds`, shaped by the
/// ffmpeg audio filters `shape`, as a track in `library`.
async fn add_tone(
    store: &dyn Storage,
    library: LibraryId,
    root: &Path,
    seconds: u32,
    shape: &str,
) -> AnalysisTarget {
    let work = work(library, WorkKind::Track, "Tone", None);
    let path = root.join(format!("{}.wav", work.id));
    let made = std::process::Command::new(noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN"))
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=1000:sample_rate={SAMPLE_RATE}:duration={seconds}"
        ))
        .args(["-af", &format!("volume=0.25,{shape}"), "-c:a", "pcm_s16le"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    add_file(store, work, &path, f64::from(seconds)).await
}

/// `work`'s file at `path`, 8 kHz mono that the scan probed as `seconds` long.
async fn add_file(store: &dyn Storage, work: Work, path: &Path, seconds: f64) -> AnalysisTarget {
    store.upsert_work(&work).await.unwrap();
    let edition = store
        .upsert_edition(&Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: work.id,
            name: "Original".into(),
            runtime_ms: Some((seconds * 1000.0) as i64),
            chapters: Vec::new(),
        })
        .await
        .unwrap();
    let stat = std::fs::metadata(path).unwrap();
    let probe = ProbeReport::from_ffprobe_json(serde_json::json!({
        "format": {"format_name": "wav", "duration": seconds.to_string()},
        "streams": [{"index": 0, "codec_type": "audio", "codec_name": "pcm_s16le",
            "sample_rate": SAMPLE_RATE.to_string(), "channels": 1}]
    }))
    .unwrap();
    let file = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition,
        path: path.to_str().unwrap().into(),
        part_index: 0,
        size_bytes: stat.len(),
        mtime: stat.modified().unwrap().into(),
        container: Some("wav".into()),
        probe: serde_json::to_value(probe).unwrap().into(),
        subtitle_tracks: Vec::new(),
    };
    store.upsert_media_file(&file).await.unwrap();
    AnalysisTarget {
        work: work.id,
        edition,
        file: file.id,
        track: Some(0),
        interval: None,
    }
}

fn loudness_plugin() -> Option<PathBuf> {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../plugins/noflex-analysis-loudness/target/wasm32-wasip3/release/noflex_analysis_loudness.wasm",
    );
    if wasm.is_file() {
        Some(wasm)
    } else {
        eprintln!(
            "skipping: build audio-levels with cargo xtask plugin-build noflex-analysis-loudness"
        );
        None
    }
}

/// A registry with the real analyzer loaded and granted `library`, its
/// decodes under `pressure`.
async fn registry_for(
    store: &Arc<TursoStore>,
    wasm: &Path,
    library: LibraryId,
    pressure: PressureHandle,
) -> PluginRegistry {
    let grants = Arc::new(noflex_plugin_host::PluginGrants::default());
    grants
        .set(
            PROVIDER,
            noflex_plugin_host::PluginGrant::Analysis {
                libraries: vec![library],
            },
        )
        .await
        .unwrap();
    let media = Arc::new(ServerPluginMedia::new(
        store.clone(),
        grants.clone(),
        noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN"),
        pressure,
    ));
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_grants(grants)
        .with_analysis(store.clone(), media);
    registry
        .load_from(wasm)
        .expect("load the real analyzer component");
    registry
}

#[tokio::test]
async fn audio_levels_publishes_one_attributed_result_across_checkpoints() {
    let Some(wasm) = loudness_plugin() else {
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let library = music_library(store.as_ref(), &root).await;
    let target = add_track(store.as_ref(), library, &root, None, 0.5).await;
    let pressure = PressureHandle::default();
    let registry = registry_for(&store, &wasm, library, pressure.clone()).await;

    let user = UserId::new();
    store
        .upsert_user(&User {
            id: user,
            username: "listener".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        })
        .await
        .unwrap();
    store.grant_library_access(user, library).await.unwrap();
    let analysis = registry.analysis().unwrap().clone();
    let mut context = SchemaContext::new(store.clone());
    context.plugins = Some(Arc::new(registry));
    let schema = build_schema(context);
    let caller = RequestUser {
        user_id: user,
        is_admin: false,
    };
    let submit = format!(
        r#"mutation {{ requestMediaAnalysis(target: {{ work: "{}", edition: "{}", file: "{}", track: 0 }}, provider: "{PROVIDER}", contract: "{CONTRACT}") }}"#,
        target.work, target.edition, target.file
    );
    let data = schema
        .execute(Request::new(submit).data(caller))
        .await
        .into_result()
        .expect("queue audio")
        .data
        .into_json()
        .unwrap();
    let id = data["requestMediaAnalysis"].as_str().unwrap();
    let job_id = AnalysisJobId(id.parse().unwrap());
    let watch = format!(r#"subscription {{ mediaAnalysisJob(id: "{id}") {{ phase throughMs }} }}"#);
    let mut updates = Box::pin(schema.execute_stream(Request::new(watch).data(caller)));
    let initial = updates
        .next()
        .await
        .unwrap()
        .into_result()
        .unwrap()
        .data
        .into_json()
        .unwrap();
    assert_eq!(initial["mediaAnalysisJob"]["phase"], "QUEUED");

    let tasks = BackgroundTasks::default();
    let worker = analysis.clone().spawn(
        pressure,
        Default::default(),
        tasks.register(BackgroundTaskKind::MediaAnalysis),
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(update) = updates.next().await {
            let data = update.into_result().unwrap().data.into_json().unwrap();
            match data["mediaAnalysisJob"]["phase"].as_str() {
                Some("COMPLETE") => return,
                Some("QUEUED") => {}
                state => panic!("analysis ended as {state:?}"),
            }
        }
        panic!("analysis subscription ended before completion");
    })
    .await
    .expect("audio analysis finishes");
    drop(worker);
    let result = store
        .analysis_job(job_id)
        .await
        .unwrap()
        .expect("job exists");
    let read = format!(r#"{{ mediaAnalysisJob(id: "{id}") {{ phase }} }}"#);
    let denied = schema
        .execute(Request::new(read).data(RequestUser {
            user_id: UserId::new(),
            is_admin: true,
        }))
        .await;
    assert_eq!(denied.errors[0].message, "analysis job or source not found");
    let AnalysisState::Complete(AnalysisValue::Loudness(measured)) = result.state else {
        panic!("unexpected result: {:?}", result.state);
    };
    // Mono reaches the analyzer in both channels at full level, as it plays:
    // a -6.02 dBFS sine peaks there, and is -6.02 LUFS as dual mono, 3 dB over
    // the -9.03 of one channel.
    assert!(
        (measured.integrated_lufs + 6.02).abs() < 0.2,
        "{} LUFS",
        measured.integrated_lufs
    );
    assert!((measured.true_peak_dbtp + 6.02).abs() < 0.3, "{measured:?}");
    assert!(
        (measured.sample_peak_dbfs + 6.02).abs() < 0.3,
        "{measured:?}"
    );
    assert!(measured.lead_silence_ms <= 100, "{measured:?}");
    assert!(
        (1_900..=2_100).contains(&measured.trail_silence_ms),
        "{measured:?}"
    );
    assert!((11_900..=12_000).contains(&measured.duration_ms));
    let read = format!(
        r#"{{ mediaAnalysisJob(id: "{id}") {{ result {{ value {{ ... on MediaAnalysisLoudness {{ integratedLufs }} }} }} }} }}"#
    );
    let shown = schema
        .execute(Request::new(read).data(caller))
        .await
        .into_result()
        .expect("read the result")
        .data
        .into_json()
        .unwrap();
    assert_eq!(
        shown["mediaAnalysisJob"]["result"]["value"]["integratedLufs"].as_f64(),
        Some(f64::from(measured.integrated_lufs))
    );
    assert_eq!(result.target, target);
    assert_eq!(result.provider, PROVIDER);
    assert_eq!(result.contract, CONTRACT);
    assert_eq!(result.input.model, "bs1770-r128-edges-v2");
    assert_eq!(
        analysis
            .submit_user(user, target.clone(), PROVIDER, CONTRACT, 0)
            .await
            .unwrap(),
        job_id
    );
    assert_eq!(
        analysis
            .submit_user(user, target, PROVIDER, CONTRACT, 1)
            .await,
        Err(AnalysisError::Invalid),
        "a core contract carries no version of its own"
    );
}

#[tokio::test]
async fn the_loudness_sweep_measures_every_track_and_levels_the_album() {
    let Some(wasm) = loudness_plugin() else {
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let library = music_library(store.as_ref(), &root).await;
    let album = work(library, WorkKind::Album, "Album", None);
    store.upsert_work(&album).await.unwrap();
    let loud = add_track(store.as_ref(), library, &root, Some(album.id), 0.5).await;
    let quiet = add_track(store.as_ref(), library, &root, Some(album.id), 0.125).await;
    let registry = Arc::new(registry_for(&store, &wasm, library, PressureHandle::default()).await);
    let tasks = BackgroundTasks::default();
    let _worker = registry.analysis().unwrap().clone().spawn(
        PressureHandle::default(),
        Default::default(),
        tasks.register(BackgroundTaskKind::MediaAnalysis),
    );
    let sweep = MusicLoudnessWorker::new(store.clone(), registry.clone())
        .with_task(tasks.register(BackgroundTaskKind::MusicLoudness));
    tokio::time::timeout(Duration::from_secs(60), sweep.sweep())
        .await
        .expect("the sweep measures both tracks");
    let last = |tasks: &BackgroundTasks| {
        tasks
            .snapshot()
            .into_iter()
            .find(|task| task.kind == BackgroundTaskKind::MusicLoudness)
            .and_then(|task| task.last_run)
    };
    let first = last(&tasks).expect("a run that measured");
    assert_eq!((first.done, first.failed), (2, 0));
    for target in [&loud, &quiet] {
        let kept = store.media_loudness(target.file).await.unwrap().unwrap();
        assert_eq!(kept.provider, PROVIDER);
        assert!(kept.value.is_some());
    }
    sweep.sweep().await;
    assert_eq!(last(&tasks), Some(first), "nothing left to measure");

    let user = UserId::new();
    store
        .upsert_user(&User {
            id: user,
            username: "listener".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        })
        .await
        .unwrap();
    store.grant_library_access(user, library).await.unwrap();
    let schema = build_schema(SchemaContext::new(store.clone()));
    let read = |target: &AnalysisTarget| {
        format!(
            r#"{{ mediaFiles(editionId: "{}") {{ loudness {{ integratedLufs trackGainDb
                albumGainDb leadSilenceMs trailSilenceMs envelopeStepMs intro outro }} }} }}"#,
            target.edition
        )
    };
    let caller = RequestUser {
        user_id: user,
        is_admin: false,
    };
    let mut gains = Vec::new();
    for target in [&loud, &quiet] {
        let data = schema
            .execute(Request::new(read(target)).data(caller))
            .await
            .into_result()
            .expect("read loudness")
            .data
            .into_json()
            .unwrap();
        let loudness = &data["mediaFiles"][0]["loudness"];
        assert_eq!(loudness["envelopeStepMs"], 100);
        assert_eq!(loudness["intro"].as_array().unwrap().len(), 120);
        assert!(loudness["trailSilenceMs"].as_u64().unwrap() >= 1_900);
        gains.push((
            loudness["trackGainDb"].as_f64().unwrap(),
            loudness["albumGainDb"]
                .as_f64()
                .expect("every track measured"),
        ));
    }
    // -6.02 and -18.06 LUFS as dual mono: 12 LU apart, so both pass the
    // album's gate, which sits between them and gives both one gain.
    assert!((gains[0].0 + 11.98).abs() < 0.2, "{gains:?}");
    assert!((gains[1].0 - 0.06).abs() < 0.2, "{gains:?}");
    assert_eq!(gains[0].1, gains[1].1);
    assert!(gains[0].0 < gains[0].1 && gains[0].1 < gains[1].0);
}

/// The planner's fade edges land where the audio's are. It takes a fade-out
/// to be under way, and a fade-in to have arrived, [`FADE_ONSET_LU`] under
/// the track's body; `afade` fades linearly in amplitude, so that's 29.3% of
/// the way through a fade-out and 70.8% through a fade-in.
#[tokio::test]
async fn sweet_fades_line_up_with_the_audio() {
    let Some(wasm) = loudness_plugin() else {
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let library = music_library(store.as_ref(), &root).await;
    // Fades out over 8 s from 30 s in, then 2 s of silence.
    let fades = add_tone(store.as_ref(), library, &root, 40, "afade=t=out:st=30:d=8").await;
    // 1 s of silence, then in over 3 s, and it stops dead at 20 s.
    let rises = add_tone(store.as_ref(), library, &root, 20, "afade=t=in:st=1:d=3").await;
    let registry = Arc::new(registry_for(&store, &wasm, library, PressureHandle::default()).await);
    let _worker = registry.analysis().unwrap().clone().spawn(
        PressureHandle::default(),
        Default::default(),
        BackgroundTaskHandle::unlisted(BackgroundTaskKind::MediaAnalysis),
    );
    let sweep = MusicLoudnessWorker::new(store.clone(), registry.clone());
    tokio::time::timeout(Duration::from_secs(60), sweep.sweep())
        .await
        .expect("the sweep measures both tones");
    let measured = async |target: &AnalysisTarget| {
        let kept = store.media_loudness(target.file).await.unwrap().unwrap();
        MusicLoudness::new(&kept.value.unwrap(), None)
    };
    let (fades, rises) = (measured(&fades).await, measured(&rises).await);
    let onset = 10f64.powf(-FADE_ONSET_LU / 20.0);

    let out = plan(Some(&fades), fades.duration_ms, Some(&rises), false, 12_000);
    // Ending cold, a track lets a soft intro in under its end for as long
    // as the intro takes to arrive.
    let cold = plan(Some(&rises), rises.duration_ms, Some(&rises), false, 12_000);
    let fade_out = 30_000.0 + 8_000.0 * (1.0 - onset);
    let arrival = 1_000.0 + 3_000.0 * onset - cold.incoming_start_ms as f64;
    eprintln!(
        "fade-out planned at {} ms, the audio's at {fade_out:.0}; \
         intro planned to arrive {} ms in, the audio's {arrival:.0}",
        out.fade_out_start_ms, cold.overlap_ms
    );
    assert!(
        (out.fade_out_start_ms as f64 - fade_out).abs() <= 150.0,
        "{out:?}"
    );
    assert!(
        (f64::from(cold.overlap_ms) - arrival).abs() <= 150.0,
        "{cold:?}"
    );
    // Silence is 30 LU under: 97% through the fade.
    assert!((37_600..=37_900).contains(&out.outgoing_end_ms), "{out:?}");
    assert_eq!(out.incoming_start_ms, 1_100, "{out:?}");
}

/// A server that never quiets, as one transcoding all day doesn't: its CPU
/// stays elevated throughout. Each analysis step waits out the configured
/// defer and then runs, decodes and all, so the sweep finishes, slowly.
#[tokio::test]
async fn the_loudness_sweep_finishes_on_a_host_that_never_quiets() {
    let Some(wasm) = loudness_plugin() else {
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let library = music_library(store.as_ref(), &root).await;
    let tracks = [
        add_track(store.as_ref(), library, &root, None, 0.5).await,
        add_track(store.as_ref(), library, &root, None, 0.25).await,
    ];
    let max_defer = Duration::from_millis(500);
    let mut monitor = PressureMonitor::new(PressureSettings { max_defer });
    let transcoding = Readings {
        cpu_others_percent: Some(80.0),
        ..Default::default()
    };
    let now = tokio::time::Instant::now();
    monitor.observe(transcoding.clone(), now);
    monitor.observe(transcoding, now + Duration::from_secs(2));
    let pressure = monitor.handle();
    assert_eq!(pressure.overall(), PressureLevel::Elevated);

    let registry = Arc::new(registry_for(&store, &wasm, library, pressure.clone()).await);
    let tasks = BackgroundTasks::default();
    let _worker = registry.analysis().unwrap().clone().spawn(
        pressure.clone(),
        Default::default(),
        tasks.register(BackgroundTaskKind::MediaAnalysis),
    );
    let sweep = MusicLoudnessWorker::new(store.clone(), registry.clone())
        .with_pressure(pressure.clone())
        .with_task(tasks.register(BackgroundTaskKind::MusicLoudness));
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(60), sweep.sweep())
        .await
        .expect("the sweep measures both tracks under pressure");
    for target in &tracks {
        let kept = store.media_loudness(target.file).await.unwrap().unwrap();
        assert!(kept.value.is_some(), "{kept:?}");
    }
    // Two tracks of two steps each, every step held back the whole defer.
    assert!(
        started.elapsed() >= max_defer * 4,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        pressure.overall(),
        PressureLevel::Elevated,
        "busy throughout"
    );
    drop(monitor);
}

#[tokio::test]
async fn audio_levels_measures_music_libraries_until_an_administrator_says_not() {
    let Some(wasm) = loudness_plugin() else {
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let music = music_library(store.as_ref(), &root).await;
    let films = Library {
        id: LibraryId::new(),
        name: "Films".into(),
        kind: LibraryKind::Movies,
        paths: vec![root.to_str().unwrap().into()],
        ..Default::default()
    };
    store.upsert_library(&films).await.unwrap();
    let grants = Arc::new(noflex_plugin_host::PluginGrants::default());
    let registry = Arc::new(
        PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
            .unwrap()
            .with_grants(grants.clone()),
    );
    registry.load_from(&wasm).expect("load the analyzer");
    let granted = || grants.current().analysis().get(PROVIDER).cloned();
    let sweep = MusicLoudnessWorker::new(store.clone(), registry.clone());

    sweep.grant_by_default().await;
    assert_eq!(granted(), Some(vec![music]), "music only, without asking");

    // Taken back, it stays back; a new music library is still offered.
    registry
        .set_grant(
            &noflex_plugin_host::PluginId(PROVIDER.into()),
            noflex_plugin_host::PluginGrant::Analysis { libraries: vec![] },
        )
        .await
        .unwrap();
    let more = music_library(store.as_ref(), &root).await;
    sweep.grant_by_default().await;
    assert_eq!(granted(), Some(vec![more]));
}
