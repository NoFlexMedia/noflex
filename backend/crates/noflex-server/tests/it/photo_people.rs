// SPDX-License-Identifier: AGPL-3.0-only

//! Grouping faces as photos arrive and from scratch: an owner's names,
//! merges, splits and "not this person" survive every pass.

use axum::{body::to_bytes, http::StatusCode};
use noflex_core::{MediaFileId, PhotoClusterId, PhotoDetectionId, WorkId};
use noflex_server::photos::People;
use noflex_storage::{
    PhotoUpload, UploadStart,
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, DetectionKind, NewDetection, NormalizedBox, SlotOutcome,
    },
};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;

use super::photos::{Fixture, fixture, noise_png, send};

const FACES: &str = "test-faces";

/// Land a photo, as distinct from every other as `seed` makes it.
async fn land(f: &Fixture, seed: u8) -> WorkId {
    let mut bytes = noise_png();
    bytes.extend_from_slice(&[seed; 8]);
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: format!("face-{seed}.png"),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(&bytes)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: Some(time::macros::datetime!(2026-08-01 12:00 UTC)),
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    let UploadStart::New(upload) = f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    else {
        panic!("a new upload");
    };
    let landed = send(
        f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        bytes,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(landed.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    WorkId::from_uuid(uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"))
}

/// A face looking mostly along `axis`, a little along `seed`'s own.
fn face(axis: usize, seed: u8) -> Vec<f32> {
    let mut vector = vec![0.0f32; 16];
    vector[axis] = 1.0;
    vector[8 + usize::from(seed) % 8] += 0.15;
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    vector.into_iter().map(|v| v / norm).collect()
}

/// A photo with one face along `axis`, analysed; its detection.
async fn photo_of(f: &Fixture, seed: u8, axis: usize) -> PhotoDetectionId {
    let work = land(f, seed).await;
    let slot = AnalysisSlot {
        slot: "faces".into(),
        model: FACES.into(),
    };
    let id = PhotoDetectionId::new();
    f.store
        .record_photo_analysis(&AnalysisRecord {
            work_id: work,
            slots: vec![(slot.clone(), SlotOutcome::Analysed)],
            faces: Some((
                slot,
                vec![NewDetection {
                    id,
                    kind: DetectionKind::Face,
                    bbox: NormalizedBox {
                        x: 0.1,
                        y: 0.1,
                        width: 0.3,
                        height: 0.3,
                    },
                    landmarks: vec![[0.2, 0.2]; 5],
                    score: 0.9,
                    quality: 0.9,
                    label: None,
                    vector: face(axis, seed),
                }],
            )),
            ..AnalysisRecord::default()
        })
        .await
        .expect("record");
    id
}

async fn cluster_of(f: &Fixture, detection: PhotoDetectionId) -> Option<PhotoClusterId> {
    f.store
        .photo_detection_vectors(f.library, DetectionKind::Face, FACES)
        .await
        .expect("vectors")
        .into_iter()
        .find(|d| d.id == detection)
        .expect("detection")
        .cluster_id
}

async fn place_new(f: &Fixture, people: &People) {
    while people
        .incremental(f.library, DetectionKind::Face)
        .await
        .expect("incremental")
    {}
}

#[tokio::test]
async fn corrections_survive_incremental_and_full_passes() {
    let f = fixture().await;
    let people = People::new(f.store.clone(), FACES.into(), "test-pets".into());
    let mut alice = Vec::new();
    for seed in 0..4 {
        alice.push(photo_of(&f, seed, 0).await);
    }
    let bob = [photo_of(&f, 10, 1).await, photo_of(&f, 11, 1).await];
    let stranger = photo_of(&f, 20, 2).await;
    place_new(&f, &people).await;

    let a = cluster_of(&f, alice[0]).await.expect("alice grouped");
    let b = cluster_of(&f, bob[0]).await.expect("bob grouped");
    assert_ne!(a, b);
    for face in &alice {
        assert_eq!(cluster_of(&f, *face).await, Some(a));
    }
    assert_eq!(cluster_of(&f, stranger).await, None);
    assert!(
        f.store
            .photo_libraries_unclustered(DetectionKind::Face)
            .await
            .expect("unclustered")
            .is_empty(),
        "a stray once considered doesn't bring a pass back"
    );

    // The owner names Alice, says one of her faces isn't her, merges a
    // third person into Bob, and splits one of Bob's off.
    f.store
        .rename_photo_cluster(f.library, a, Some("Alice"))
        .await
        .expect("rename");
    f.store
        .reject_photo_detection(f.library, alice[3])
        .await
        .expect("reject");
    let carol = [photo_of(&f, 30, 3).await, photo_of(&f, 31, 3).await];
    place_new(&f, &people).await;
    let c = cluster_of(&f, carol[0]).await.expect("carol grouped");
    assert!(c != a && c != b);
    f.store
        .merge_photo_clusters(f.library, b, &[c])
        .await
        .expect("merge");
    let split = f
        .store
        .split_photo_cluster(f.library, &[bob[1]])
        .await
        .expect("split")
        .id;

    let check = |label: &'static str| {
        let f = &f;
        let alice = alice.clone();
        async move {
            let named = f
                .store
                .photo_cluster(f.library, a)
                .await
                .expect("cluster")
                .expect("alice is still there");
            assert_eq!(named.name.as_deref(), Some("Alice"), "{label}");
            assert_eq!(cluster_of(f, alice[0]).await, Some(a), "{label}");
            assert_eq!(cluster_of(f, alice[3]).await, None, "{label}: not her");
            assert_eq!(cluster_of(f, bob[0]).await, Some(b), "{label}");
            assert_eq!(cluster_of(f, carol[0]).await, Some(b), "{label}: merged");
            assert_eq!(cluster_of(f, carol[1]).await, Some(b), "{label}: merged");
            assert_eq!(cluster_of(f, bob[1]).await, Some(split), "{label}: split");
        }
    };
    check("after the corrections").await;

    // New faces join who they look like, by the centroids the corrections
    // changed: one like Carol joins Bob now.
    let new_alice = photo_of(&f, 4, 0).await;
    let new_carol = photo_of(&f, 32, 3).await;
    place_new(&f, &people).await;
    check("after placing new faces").await;
    assert_eq!(cluster_of(&f, new_alice).await, Some(a));
    assert_eq!(cluster_of(&f, new_carol).await, Some(b));

    people
        .full(f.library, DetectionKind::Face, 1)
        .await
        .expect("full");
    check("after a full pass").await;
    assert_eq!(cluster_of(&f, stranger).await, None);
    let state = f
        .store
        .photo_clustering_states(DetectionKind::Face)
        .await
        .expect("states")
        .into_iter()
        .find(|s| s.library == f.library)
        .expect("state");
    assert!(state.full_at.is_some());

    // After a full pass every centroid is worked out again.
    let another = photo_of(&f, 5, 0).await;
    place_new(&f, &people).await;
    assert_eq!(cluster_of(&f, another).await, Some(a));
    check("after the centroids are worked out again").await;
}
