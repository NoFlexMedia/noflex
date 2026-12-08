// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use async_graphql::Request;
use noflex_auth::JwtConfig;
use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, Segment, SegmentKind, SegmentSource, UserId,
    WorkId, WorkKind,
};
use noflex_graphql::{NoflexSchema, SchemaContext, SegmentDetection, build_schema};
use noflex_storage::{
    RequestUser, Storage,
    domain::{AudioPrints, Edition, Library, LibraryKind, MediaFile, Work},
};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::Notify;

struct Fixture {
    schema: NoflexSchema,
    store: Arc<TursoStore>,
    wake: Arc<Notify>,
    edition: EditionId,
}

/// A twenty-minute episode with an intro and credits found in
/// its audio, and the prints they came from.
async fn fixture() -> Fixture {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let now = OffsetDateTime::now_utc();
    let library = Library {
        id: LibraryId::new(),
        name: "Shows".to_string(),
        kind: LibraryKind::Shows,
        paths: vec!["/media".to_string()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let work = |kind, parent| Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library.id,
        title: format!("{kind:?}"),
        sort_title: format!("{kind:?}"),
        year: None,
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: Some(1),
        index_end: None,
        parent_index: Some(1),
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    };
    let series = work(WorkKind::Series, None);
    let season = work(WorkKind::Season, Some(series.id));
    let episode = work(WorkKind::Episode, Some(season.id));
    for w in [&series, &season, &episode] {
        store.upsert_work(w).await.expect("work");
    }
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: episode.id,
        name: "Default".to_string(),
        runtime_ms: Some(1_200_000),
        chapters: vec![],
    };
    store.upsert_edition(&edition).await.expect("edition");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path: "/media/segmented.mkv".to_string(),
        part_index: 0,
        size_bytes: 5,
        mtime: now,
        container: Some("matroska".to_string()),
        probe: serde_json::json!({}).into(),
        subtitle_tracks: vec![],
    };
    store.upsert_media_file(&media).await.expect("media");
    let audio = |kind, start_ms, end_ms| Segment {
        kind,
        source: SegmentSource::Audio,
        start_ms,
        end_ms,
    };
    store
        .replace_edition_segments(
            edition.id,
            SegmentSource::Audio,
            &[
                audio(SegmentKind::Intro, 60_000, 110_000),
                audio(SegmentKind::Credits, 1_150_000, 1_200_000),
            ],
        )
        .await
        .expect("audio segments");
    store
        .upsert_audio_prints(&AudioPrints {
            media_file_id: media.id,
            source_fingerprint: noflex_storage::canonical::media_source_fingerprint(
                &media.path,
                media.size_bytes,
                media.mtime,
            ),
            head: vec![0; 8],
            tail: vec![0; 8],
            tail_start_ms: 720_000,
            runtime_ms: 1_200_000,
            printed_at: now,
        })
        .await
        .expect("prints");
    let wake = Arc::new(Notify::new());
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(Arc::new(
            JwtConfig::dev(b"segments-secret-32-bytes-for-test").expect("jwt"),
        )),
        segment_detection: Some(SegmentDetection(wake.clone())),
        ..Default::default()
    });
    Fixture {
        schema,
        store,
        wake,
        edition: edition.id,
    }
}

async fn run(f: &Fixture, admin: bool, query: &str, variables: Value) -> Result<Value, String> {
    let user = RequestUser {
        user_id: UserId::new(),
        is_admin: admin,
    };
    let request = Request::new(query)
        .variables(async_graphql::Variables::from_json(variables))
        .data(user);
    let response = f.schema.execute(request).await;
    match response.errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(response.data.into_json().expect("json")),
    }
}

const SET: &str = "mutation($e: ID!, $s: [SegmentInput!]!) { setEditionSegments(editionId: $e, segments: $s) \
    { segments { kind source startMs endMs } } }";

#[tokio::test]
async fn marks_set_by_hand_outrank_detection_until_cleared() {
    let f = fixture().await;
    let id = f.edition.to_string();
    let intro = json!({ "kind": "INTRO", "startMs": 58_000, "endMs": 112_000 });

    let data = run(&f, true, SET, json!({ "e": id, "s": [intro] }))
        .await
        .expect("set");
    assert_eq!(
        data["setEditionSegments"]["segments"],
        json!([
            { "kind": "INTRO", "source": "MANUAL", "startMs": 58_000, "endMs": 112_000 },
            { "kind": "CREDITS", "source": "AUDIO", "startMs": 1_150_000, "endMs": 1_200_000 },
        ])
    );

    for (segments, error) in [
        (
            json!([intro, { "kind": "INTRO", "startMs": 100_000, "endMs": 130_000 }]),
            "overlap",
        ),
        (
            json!([{ "kind": "CREDITS", "startMs": 1_150_000, "endMs": 1_300_000 }]),
            "past the end",
        ),
    ] {
        let refused = run(&f, true, SET, json!({ "e": id, "s": segments })).await;
        assert!(
            refused.as_ref().is_err_and(|e| e.contains(error)),
            "{refused:?}"
        );
    }
    assert!(
        run(&f, false, SET, json!({ "e": id, "s": [] }))
            .await
            .is_err(),
        "viewers can't"
    );

    let without = "mutation($e: ID!) { setEditionSegments(editionId: $e, segments: [], without: [CREDITS]) \
        { segments { kind } } }";
    let data = run(&f, true, without, json!({ "e": id }))
        .await
        .expect("without");
    assert_eq!(
        data["setEditionSegments"]["segments"],
        json!([{ "kind": "INTRO" }]),
        "the detected intro stays, the credits don't"
    );

    let data = run(&f, true, SET, json!({ "e": id, "s": [] }))
        .await
        .expect("clear");
    assert_eq!(data["setEditionSegments"]["segments"][0]["source"], "AUDIO");
}

#[tokio::test]
async fn detecting_again_forgets_the_prints_and_wakes_detection() {
    let f = fixture().await;
    let woken = f.wake.notified();
    let query =
        "mutation($e: ID!) { detectEditionSegments(editionId: $e) { segments { source } } }";
    let data = run(&f, true, query, json!({ "e": f.edition.to_string() }))
        .await
        .expect("detect");
    // What was found shows until detection replaces it.
    assert_eq!(
        data["detectEditionSegments"]["segments"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), woken)
        .await
        .expect("woken");
    let missing = f
        .store
        .editions_missing_audio_prints(10, None)
        .await
        .expect("missing");
    assert_eq!(
        missing.items.iter().map(|e| e.id).collect::<Vec<_>>(),
        [f.edition]
    );
}
