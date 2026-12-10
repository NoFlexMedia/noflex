// SPDX-License-Identifier: AGPL-3.0-only

//! Photos' people, places and search answer only their owner.

use std::sync::Arc;

use noflex_core::{PhotoClusterId, PhotoDetectionId};
use noflex_graphql::{SchemaContext, build_schema};
use noflex_storage::{
    PhotoLibrary, Storage,
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, ClusterPlan, DetectionKind, NewDetection, NormalizedBox,
        PlaceTag, SlotOutcome,
    },
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

use super::photos::{land, run, user};

#[tokio::test]
async fn people_places_and_search_answer_only_their_owner() {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let owner = user("owner", false);
    store.upsert_user(&admin).await.expect("admin");
    store.upsert_user(&owner).await.expect("owner");
    let schema = build_schema(SchemaContext::new(store.clone() as Arc<dyn Storage>));
    for who in [&admin, &owner] {
        let id = run(
            &schema,
            who,
            r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
        )
        .await;
        if who.id == owner.id {
            assert!(id.is_err(), "needs leave");
            let set = format!(
                r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
                owner.id.into_uuid()
            );
            run(&schema, &admin, &set).await.expect("policy");
            run(
                &schema,
                who,
                r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
            )
            .await
            .expect("library");
        }
    }
    let library: PhotoLibrary = store
        .photo_library_of(owner.id)
        .await
        .expect("read")
        .expect("library");
    let work = land(
        store.as_ref(),
        library.library_id,
        7,
        OffsetDateTime::now_utc(),
    )
    .await;
    let slot = |slot: &str| AnalysisSlot {
        slot: slot.into(),
        model: "test".into(),
    };
    let face = PhotoDetectionId::new();
    store
        .record_photo_analysis(&AnalysisRecord {
            work_id: work,
            slots: vec![(slot("faces"), SlotOutcome::Analysed)],
            faces: Some((
                slot("faces"),
                vec![NewDetection {
                    id: face,
                    kind: DetectionKind::Face,
                    bbox: NormalizedBox {
                        x: 0.1,
                        y: 0.1,
                        width: 0.2,
                        height: 0.2,
                    },
                    landmarks: Vec::new(),
                    score: 0.9,
                    quality: 0.9,
                    label: None,
                    vector: vec![1.0, 0.0],
                }],
            )),
            labels: Some(vec![("dog".into(), "Dog".into())]),
            places: Some(vec![PlaceTag {
                slug: "IS".into(),
                display: "Iceland".into(),
            }]),
            text: Some("glacier lagoon".into()),
            ..AnalysisRecord::default()
        })
        .await
        .expect("analysis");
    let person = PhotoClusterId::new();
    store
        .apply_photo_cluster_plan(
            library.library_id,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(person, vec![face])],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");

    let read = r#"{ photoPeople { id assetCount cover { box { x } } }
        photoPlaces { name assetCount }
        dog: photoSearch(query: "dog") { asset { workId } matchedFields }
        text: photoSearch(query: "glacier") { matchedFields }
        iceland: photoSearch(query: "Iceland") { matchedFields } }"#;
    let mine = run(&schema, &owner, read).await.expect("owner");
    assert_eq!(mine["photoPeople"][0]["assetCount"], 1);
    assert_eq!(mine["photoPeople"][0]["cover"]["box"]["x"], 0.1f32 as f64);
    assert_eq!(mine["photoPlaces"][0]["name"], "Iceland");
    assert_eq!(mine["dog"][0]["matchedFields"][0], "label");
    assert_eq!(mine["text"][0]["matchedFields"][0], "text");
    assert_eq!(mine["iceland"][0]["matchedFields"][0], "place");

    // An administrator has their own library and sees nothing of this one.
    let theirs = run(&schema, &admin, read).await.expect("admin");
    for field in ["photoPeople", "photoPlaces", "dog", "text", "iceland"] {
        assert_eq!(theirs[field], serde_json::json!([]), "{field}");
    }
    let rename = format!(
        r#"mutation {{ renamePhotoCluster(id: "{}", name: "Ada") {{ name }} }}"#,
        person.into_uuid()
    );
    assert!(run(&schema, &admin, &rename).await.is_err());
    assert!(
        run(
            &schema,
            &admin,
            format!(
                r#"{{ photoCluster(id: "{}") {{ id }} }}"#,
                person.into_uuid()
            )
        )
        .await
        .expect("admin")["photoCluster"]
            .is_null()
    );
    assert_eq!(
        run(&schema, &owner, &rename).await.expect("owner")["renamePhotoCluster"]["name"],
        "Ada"
    );
    let named = run(
        &schema,
        &owner,
        r#"{ photoSearch(query: "ada") { matchedFields } }"#,
    )
    .await
    .expect("by name");
    assert_eq!(named["photoSearch"][0]["matchedFields"][0], "person");
}

#[tokio::test]
async fn a_photos_place_reaches_only_its_owner() {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let owner = user("owner", false);
    let friend = user("friend", false);
    for who in [&admin, &owner, &friend] {
        store.upsert_user(who).await.expect("user");
    }
    let schema = build_schema(SchemaContext::new(store.clone() as Arc<dyn Storage>));
    let set = format!(
        r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
        owner.id.into_uuid()
    );
    run(&schema, &admin, &set).await.expect("policy");
    run(
        &schema,
        &owner,
        r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
    )
    .await
    .expect("library");
    let library: PhotoLibrary = store
        .photo_library_of(owner.id)
        .await
        .expect("read")
        .expect("library");
    let work = land(
        store.as_ref(),
        library.library_id,
        9,
        OffsetDateTime::now_utc(),
    )
    .await;
    let id = work.into_uuid();
    run(
        &schema,
        &owner,
        format!(
            r#"mutation {{ editPhotos(workIds: ["{id}"], input: {{ location: {{ latitude: 64.1466, longitude: -21.9426 }} }}) {{ workId }} }}"#
        ),
    )
    .await
    .expect("placed");
    let read =
        format!(r#"{{ photoAsset(workId: "{id}") {{ workId place {{ name region country }} }} }}"#);
    // Not placed by the gazetteer yet: no name, though it has a position.
    let before = run(&schema, &owner, &read).await.expect("owner");
    assert!(before["photoAsset"]["place"].is_null());

    store
        .record_photo_analysis(&AnalysisRecord {
            work_id: work,
            places: Some(vec![
                PlaceTag {
                    slug: "IS".into(),
                    display: "Iceland".into(),
                },
                PlaceTag {
                    slug: "IS.39".into(),
                    display: "Capital Region".into(),
                },
                PlaceTag {
                    slug: "geonames:3413829".into(),
                    display: "Reykjavik".into(),
                },
            ]),
            labels: Some(vec![("church".into(), "Church".into())]),
            ..AnalysisRecord::default()
        })
        .await
        .expect("analysis");
    let mine = run(&schema, &owner, &read).await.expect("owner");
    assert_eq!(
        mine["photoAsset"]["place"],
        serde_json::json!({ "name": "Reykjavik", "region": "Capital Region", "country": "Iceland" })
    );

    // A partner sees the photo, but where it was is its owner's to see.
    run(
        &schema,
        &owner,
        r#"mutation { sharePhotoLibrary(username: "friend", since: "2000-01-01T00:00:00Z") { since } }"#,
    )
    .await
    .expect("share");
    let theirs = run(&schema, &friend, &read).await.expect("friend");
    assert_eq!(theirs["photoAsset"]["workId"], id.to_string());
    assert!(theirs["photoAsset"]["place"].is_null());
    // Nor through the photo's work, which they reach as well.
    let tags = format!(
        r#"{{ work(id: "{id}") {{ id tags(namespaces: ["place", "photo_label"]) {{ slug }} }} }}"#
    );
    let theirs = run(&schema, &friend, &tags).await.expect("friend's tags");
    assert_eq!(theirs["work"]["id"], id.to_string(), "they reach the work");
    assert_eq!(theirs["work"]["tags"], serde_json::json!([]));
}

/// A server with only some of the models in place, and the face model
/// downloading.
#[derive(Default)]
struct SomeModels {
    asked: std::sync::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl noflex_graphql::PhotoAnalysisModels for SomeModels {
    fn models(&self) -> Vec<noflex_graphql::AnalysisModel> {
        use noflex_graphql::PhotoAnalysisKind;
        PhotoAnalysisKind::ALL
            .into_iter()
            .map(|kind| noflex_graphql::AnalysisModel {
                kind,
                model: match kind {
                    PhotoAnalysisKind::Semantic => Some("test-siglip".into()),
                    PhotoAnalysisKind::Duplicates => Some("test-phash".into()),
                    _ => None,
                },
                downloading: kind == PhotoAnalysisKind::Faces,
            })
            .collect()
    }

    fn pinned(&self) -> Vec<noflex_graphql::PhotoAnalysisModel> {
        vec![noflex_graphql::PhotoAnalysisModel {
            name: "kprpe-vitb-dfa".into(),
            kinds: vec![noflex_graphql::PhotoAnalysisKind::Faces],
            license: "research only".into(),
            source: "https://example.com".into(),
            needs_acceptance: true,
            accepted: !self.asked.lock().unwrap().is_empty(),
            state: noflex_graphql::PhotoModelState::Downloading,
            downloaded_bytes: 10,
            total_bytes: Some(40),
            size_bytes: None,
            error: None,
            downloadable: true,
        }]
    }

    async fn download(&self, name: &str) -> Result<(), noflex_graphql::PhotoModelError> {
        if name != "kprpe-vitb-dfa" {
            return Err(noflex_graphql::PhotoModelError::NotFound);
        }
        self.asked.lock().unwrap().push(name.into());
        Ok(())
    }
}

#[tokio::test]
async fn an_owner_sees_how_far_analysis_has_got_and_an_admin_which_models_run() {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    store.upsert_user(&admin).await.expect("admin");
    let mut context = SchemaContext::new(store.clone() as Arc<dyn Storage>);
    context.photo_analysis = Some(Arc::new(SomeModels::default()));
    let schema = build_schema(context);
    let read = "{ photoAnalysis { kind available analysed failed pending downloading } }";
    assert_eq!(
        run(&schema, &admin, read).await.expect("no library")["photoAnalysis"],
        serde_json::json!([])
    );
    run(
        &schema,
        &admin,
        r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
    )
    .await
    .expect("library");
    let library = store
        .photo_library_of(admin.id)
        .await
        .expect("read")
        .expect("library")
        .library_id;
    let first = land(store.as_ref(), library, 1, OffsetDateTime::now_utc()).await;
    land(store.as_ref(), library, 2, OffsetDateTime::now_utc()).await;
    store
        .record_photo_analysis(&AnalysisRecord {
            work_id: first,
            slots: vec![(
                AnalysisSlot {
                    slot: "semantic".into(),
                    model: "test-siglip".into(),
                },
                SlotOutcome::Analysed,
            )],
            ..AnalysisRecord::default()
        })
        .await
        .expect("analysed");

    let progress = run(&schema, &admin, read).await.expect("progress")["photoAnalysis"].clone();
    let kind = |name: &str| {
        progress
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} in {progress}"))
    };
    assert_eq!(
        kind("SEMANTIC"),
        serde_json::json!({ "kind": "SEMANTIC", "available": true, "analysed": 1, "failed": 0, "pending": 1, "downloading": false })
    );
    assert_eq!(
        kind("FACES"),
        serde_json::json!({ "kind": "FACES", "available": false, "analysed": 0, "failed": 0, "pending": 0, "downloading": true }),
        "a model that can't run has nothing waiting for it"
    );
    assert_eq!(kind("DUPLICATES")["pending"], 2);

    let models = run(
        &schema,
        &admin,
        "{ photoAnalysisModels { name kinds state downloadedBytes totalBytes needsAcceptance accepted } }",
    )
    .await
    .expect("models")["photoAnalysisModels"]
        .clone();
    assert_eq!(
        models,
        serde_json::json!([{ "name": "kprpe-vitb-dfa", "kinds": ["FACES"], "state": "DOWNLOADING", "downloadedBytes": 10, "totalBytes": 40, "needsAcceptance": true, "accepted": false }])
    );
    let accepted = run(
        &schema,
        &admin,
        r#"mutation { downloadPhotoAnalysisModel(name: "kprpe-vitb-dfa") { accepted } }"#,
    )
    .await
    .expect("download");
    assert_eq!(accepted["downloadPhotoAnalysisModel"]["accepted"], true);
    assert!(
        run(
            &schema,
            &admin,
            r#"mutation { downloadPhotoAnalysisModel(name: "nope") { name } }"#,
        )
        .await
        .is_err()
    );
    let owner = user("owner", false);
    store.upsert_user(&owner).await.expect("owner");
    assert!(
        run(&schema, &owner, "{ photoAnalysisModels { name } }")
            .await
            .is_err(),
        "administrators only"
    );
    assert!(
        run(
            &schema,
            &owner,
            r#"mutation { downloadPhotoAnalysisModel(name: "kprpe-vitb-dfa") { name } }"#,
        )
        .await
        .is_err(),
        "administrators only"
    );
}
