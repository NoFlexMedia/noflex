// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::atomic::{AtomicUsize, Ordering};

use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, WorkKind,
    tensor::{Tensor, TensorData},
};
use noflex_plugin_host::BackgroundTasks;
use noflex_storage::{
    domain::{ChaptersSource, Edition, Library, MediaFile, Work},
    music::{MusicTrack, ReplayGainTags},
    store::atomic,
};
use noflex_storage_turso::TursoStore;
use noflex_vision::VisionError;

use super::*;

#[test]
fn windows_spread_over_the_middle_of_a_track() {
    assert_eq!(window_starts(None), [0.0]);
    assert_eq!(window_starts(Some(8_000)), [0.0]);
    assert_eq!(window_starts(Some(10_000)), [0.0]);
    // Too short to leave out its ends: one window in the middle.
    assert_eq!(window_starts(Some(14_000)), [2.0]);
    let starts = window_starts(Some(200_000));
    assert_eq!(starts.len(), WINDOWS);
    assert!((starts[0] - 20.0).abs() < 1e-9);
    assert!((starts[WINDOWS - 1] - 170.0).abs() < 1e-9);
    assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
    // Forty seconds fit three windows apart between its tenths.
    let starts = window_starts(Some(40_000));
    assert_eq!(starts.len(), 3);
    assert!((starts[0] - 4.0).abs() < 1e-9 && (starts[2] - 26.0).abs() < 1e-9);
}

#[test]
fn quiet_or_tiny_windows_are_silence() {
    assert!(silent(&[]));
    assert!(silent(&[0.5; SHORTEST - 1]));
    assert!(silent(&vec![0.0005; SHORTEST * 4]));
    assert!(!silent(&vec![0.01; SHORTEST * 4]));
}

/// Answers each window with a vector of its loudness and counts the runs.
#[derive(Default)]
struct Ears(AtomicUsize);

#[async_trait]
impl Runner for Ears {
    async fn run(
        &self,
        _model: &Path,
        mut inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, VisionError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let (_, input) = inputs.remove(0);
        let rows = input.shape[0];
        let TensorData::F32(features) = input.data else {
            return Err(VisionError::Output("not f32".into()));
        };
        let mut out = Vec::new();
        for window in features.as_chunks::<{ clap::FRAMES * clap::MELS }>().0 {
            let loud = window.iter().sum::<f32>() / window.len() as f32;
            out.extend([1.0, loud.abs() / 100.0, 0.0, 0.0]);
        }
        Ok(HashMap::from([(
            "audio_embeds".to_string(),
            Tensor {
                shape: vec![rows, 4],
                data: TensorData::F32(out),
            },
        )]))
    }
}

/// Every caption on the first axis but calm's last ("chill"), which is on
/// the track's, so the track is heard as calm and nothing else.
struct Captions;

#[async_trait]
impl TextTower for Captions {
    async fn embed(&self, texts: Vec<String>) -> Result<Option<(String, Vec<Vec<f32>>)>, String> {
        let vectors = texts
            .iter()
            .map(|text| {
                if text == "This is a chill song." {
                    vec![0.0, 0.0, 1.0, 0.0]
                } else {
                    vec![0.0, 0.0, 0.0, 1.0]
                }
            })
            .collect();
        Ok(Some((model().to_string(), vectors)))
    }
}

/// A model in place at a path the fake runner never opens.
struct Placed;

impl SonicModels for Placed {
    fn audio(&self) -> Option<PathBuf> {
        Some(PathBuf::from("audio_model.onnx"))
    }

    fn want(&self) {}

    fn changes(&self) -> Option<watch::Receiver<u64>> {
        None
    }
}

/// Leans every track's vector towards calm's caption, so tags show.
struct CalmEars(Ears);

#[async_trait]
impl Runner for CalmEars {
    async fn run(
        &self,
        model: &Path,
        inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, VisionError> {
        let mut out = self.0.run(model, inputs).await?;
        if let Some(Tensor {
            data: TensorData::F32(values),
            ..
        }) = out.get_mut("audio_embeds")
        {
            for row in values.as_chunks_mut::<4>().0 {
                row[2] = 2.0;
            }
        }
        Ok(out)
    }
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
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

/// A 30 s two-tone track and a silent one, stored as an artist's album.
async fn library(store: &TursoStore, dir: &Path, ffmpeg: &Path) -> Vec<WorkId> {
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec![dir.to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.unwrap();
    let artist = work(library.id, WorkKind::Artist, "Artist", None);
    let album = work(library.id, WorkKind::Album, "Album", Some(artist.id));
    store.upsert_work(&artist).await.unwrap();
    store.upsert_work(&album).await.unwrap();
    let mut tracks = Vec::new();
    for (name, source) in [
        ("tones.flac", "sine=frequency=440:duration=30"),
        ("hush.flac", "anullsrc=r=44100:cl=stereo:d=12"),
    ] {
        let path = dir.join(name);
        let made = std::process::Command::new(ffmpeg)
            .args([
                "-v", "error", "-y", "-f", "lavfi", "-i", source, "-c:a", "flac",
            ])
            .arg(&path)
            .status()
            .expect("ffmpeg runs");
        assert!(made.success());
        let track = work(library.id, WorkKind::Track, name, Some(album.id));
        store.upsert_work(&track).await.unwrap();
        let edition = Edition {
            id: EditionId::new(),
            work_id: track.id,
            name: "Default".into(),
            runtime_ms: None,
            chapters: vec![],
            chapters_source: ChaptersSource::File,
        };
        store.upsert_edition(&edition).await.unwrap();
        let seconds = if name == "tones.flac" { "30.0" } else { "12.0" };
        let file = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition.id,
            path: path.to_string_lossy().into_owned(),
            part_index: 0,
            size_bytes: std::fs::metadata(&path).unwrap().len(),
            mtime: OffsetDateTime::now_utc(),
            container: Some("flac".into()),
            probe: serde_json::json!({"format": {"format_name": "flac", "duration": seconds}})
                .into(),
            subtitle_tracks: Vec::new(),
        };
        store.upsert_media_file(&file).await.unwrap();
        let info = MusicTrack {
            work_id: track.id,
            artist_credit: "Artist".into(),
            disc_total: None,
            track_total: None,
            composer: None,
            isrc: None,
            bpm: None,
            musical_key: None,
            replay_gain: ReplayGainTags::default(),
            has_lyrics: false,
        };
        atomic(store, |tx| {
            Box::pin(async move { tx.set_music_track(&info, &[]).await })
        })
        .await
        .unwrap();
        tracks.push(track.id);
    }
    tracks
}

#[tokio::test]
async fn a_sweep_hears_each_track_once() {
    let dir = tempfile::tempdir().unwrap();
    let ffmpeg = noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN");
    let store = Arc::new(TursoStore::open_temp().await.unwrap());
    store.migrate().await.unwrap();
    let tracks = library(&store, dir.path(), &ffmpeg).await;
    let runner = Arc::new(CalmEars(Ears::default()));
    let tasks = BackgroundTasks::default();
    let worker = MusicSonicWorker::new(
        store.clone(),
        Arc::new(Placed),
        Arc::new(Captions),
        runner.clone(),
        ffmpeg,
    )
    .with_task(tasks.register(BackgroundTaskKind::MusicSonic));

    worker.sweep().await;
    // Four windows of the tones, in one batch; the silence runs nothing.
    assert_eq!(runner.0.0.load(Ordering::SeqCst), 1);
    let last = tasks.snapshot()[0].last_run.clone().expect("a run");
    assert_eq!((last.done, last.failed), (2, 0));
    assert!(
        store
            .music_tracks_missing_sonic(model(), OffsetDateTime::now_utc(), None, 10)
            .await
            .unwrap()
            .iter()
            .all(|candidate| candidate.work == tracks[1]),
        "only the silent track, once its week is up"
    );
    let tags = store
        .tag_assignments_for_target(noflex_core::TagTarget::Work(tracks[0]))
        .await
        .unwrap();
    assert_eq!(
        tags.iter()
            .map(|a| (a.tag.namespace.as_str(), a.tag.slug.as_str()))
            .collect::<Vec<_>>(),
        [("mood", "calm")]
    );
    // The album and artist take after their one heard track.
    let album = store
        .get_work(tracks[0])
        .await
        .unwrap()
        .unwrap()
        .parent_id
        .unwrap();
    let album_tags = store
        .tag_assignments_for_target(noflex_core::TagTarget::Work(album))
        .await
        .unwrap();
    assert_eq!(album_tags.len(), 1);

    // Nothing changed: the next sweep hears nothing and runs nothing.
    worker.sweep().await;
    assert_eq!(runner.0.0.load(Ordering::SeqCst), 1);

    // Tags from older captions are worked out again from the kept vector,
    // without hearing the track again.
    let (_, _, vector) = store.sonic_vector(tracks[0]).await.unwrap().unwrap();
    let file = store.editions_for_work(tracks[0]).await.unwrap()[0].id;
    let file = store.media_files_for_edition(file).await.unwrap().remove(0);
    store
        .record_music_sonic(&noflex_storage::music_sonic::SonicRecord {
            work: tracks[0],
            file: file.id,
            size_bytes: file.size_bytes,
            mtime: file.mtime,
            model: model().into(),
            vector: Some(vector),
            tags: vec![],
            tagged_with: "older captions".into(),
            analysed_at: OffsetDateTime::now_utc(),
        })
        .await
        .unwrap();
    worker.sweep().await;
    assert_eq!(runner.0.0.load(Ordering::SeqCst), 1, "not heard again");
    let retagged = store
        .tag_assignments_for_target(noflex_core::TagTarget::Work(tracks[0]))
        .await
        .unwrap();
    assert_eq!(
        retagged
            .iter()
            .map(|a| (a.tag.namespace.as_str(), a.tag.slug.as_str()))
            .collect::<Vec<_>>(),
        [("mood", "calm")]
    );
    assert_eq!(
        tasks.snapshot()[0].last_run.clone().map(|run| run.done),
        Some(2),
        "a run with nothing to do keeps the last"
    );
}
