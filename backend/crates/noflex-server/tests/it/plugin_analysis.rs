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
    BackgroundTaskKind, BackgroundTasks, EngineConfig, PluginRegistry, PressureHandle,
    analysis::AnalysisError, build_engine,
};
use noflex_server::plugin_media::ServerPluginMedia;
use noflex_storage::{
    RequestUser, Storage,
    domain::{Edition, Library, LibraryKind, MediaFile, User, Work},
    plugin_analysis::{AnalysisJobId, AnalysisState, AnalysisTarget, AnalysisValue, Loudness},
};
use noflex_storage_turso::TursoStore;
use noflex_transcoder::ProbeReport;
use time::OffsetDateTime;

const PROVIDER: &str = "audio-levels";
const CONTRACT: &str = "noflex/loudness";
const SAMPLE_RATE: u32 = 8_000;

fn pcm_fixture(path: &Path) {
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
    for _ in 0..10 * SAMPLE_RATE {
        wave.extend_from_slice(&16384i16.to_le_bytes());
    }
    wave.resize(44 + bytes as usize, 0);
    std::fs::write(path, wave).unwrap();
}

async fn add_audio(store: &dyn Storage, root: &Path) -> (LibraryId, AnalysisTarget) {
    let library = Library {
        id: LibraryId::new(),
        name: "Audio".into(),
        kind: LibraryKind::Music,
        paths: vec![root.to_str().unwrap().into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.unwrap();
    let now = OffsetDateTime::now_utc();
    let work = Work {
        id: WorkId::new(),
        kind: WorkKind::Track,
        parent_id: None,
        library_id: library.id,
        title: "Test audio".into(),
        sort_title: "test audio".into(),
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
        added_at: now,
        updated_at: now,
    };
    store.upsert_work(&work).await.unwrap();
    let edition = store
        .upsert_edition(&Edition {
            id: EditionId::new(),
            work_id: work.id,
            name: "Original".into(),
            runtime_ms: Some(12_000),
            chapters: Vec::new(),
        })
        .await
        .unwrap();
    let path = root.join("sample.wav");
    pcm_fixture(&path);
    let stat = std::fs::metadata(&path).unwrap();
    // The container claims 8 s more than the 12 s of audio it holds, so the
    // second step's read ends short, 2 s in, at the track's end.
    let probe = ProbeReport::from_ffprobe_json(serde_json::json!({
        "format": {"format_name": "wav", "duration": "20.0"},
        "streams": [{"index": 0, "codec_type": "audio", "codec_name": "pcm_s16le",
            "sample_rate": "8000", "channels": 1}]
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
    (
        library.id,
        AnalysisTarget {
            work: work.id,
            edition,
            file: file.id,
            track: Some(0),
            interval: None,
        },
    )
}

#[tokio::test]
async fn audio_levels_publishes_one_attributed_result_across_checkpoints() {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../plugins/noflex-analysis-loudness/target/wasm32-wasip3/release/noflex_analysis_loudness.wasm",
    );
    if !wasm.is_file() {
        eprintln!("skipping: build audio-levels with cargo xtask plugin-build audio-levels");
        return;
    }
    if !std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|out| out.status.success())
    {
        eprintln!("skipping: ffmpeg unavailable");
        return;
    }
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (library, target) =
        add_audio(store.as_ref(), dir.path().canonicalize().unwrap().as_path()).await;
    let pressure = PressureHandle::default();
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
        "ffmpeg".into(),
        pressure.clone(),
    ));
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_grants(grants)
        .with_analysis(store.clone(), media);
    registry
        .load_from(&wasm)
        .expect("load the real analyzer component");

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
    let worker = analysis
        .clone()
        .spawn(pressure, tasks.register(BackgroundTaskKind::MediaAnalysis));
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
    let AnalysisState::Complete(AnalysisValue::Loudness(Loudness {
        rms_dbfs,
        peak_dbfs,
    })) = result.state
    else {
        panic!("unexpected result: {:?}", result.state);
    };
    assert!((rms_dbfs + 6.812).abs() < 0.03, "{rms_dbfs} dBFS RMS");
    assert!((peak_dbfs + 6.021).abs() < 0.03, "{peak_dbfs} dBFS peak");
    let read = format!(
        r#"{{ mediaAnalysisJob(id: "{id}") {{ result {{ value {{ ... on MediaAnalysisLoudness {{ rmsDbfs }} }} }} }} }}"#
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
        shown["mediaAnalysisJob"]["result"]["value"]["rmsDbfs"].as_f64(),
        Some(f64::from(rms_dbfs))
    );
    assert_eq!(result.target, target);
    assert_eq!(result.provider, PROVIDER);
    assert_eq!(result.contract, CONTRACT);
    assert_eq!(result.input.model, "pcm8k-rms-peak-v1");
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
