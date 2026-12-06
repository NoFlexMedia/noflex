// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance for what Photos' models make of a library: it stays in that
// library, a model change reanalyses, and an owner's corrections stand.

use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId, WorkId};

use super::{asset_from, make_photo_library, make_upload, make_user};
use crate::{
    StorageError,
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, ClusterPlan, DetectionKind, NewDetection, NormalizedBox,
        PHOTO_TAG_NAMESPACES, PhotoSearchQuery, PlaceTag, SlotOutcome,
    },
    photo_locked::SealedUnder,
    photo_sharing::{PartnerShare, PhotoChange, PhotoScope},
    photos::{Derivation, NewPhotoAsset, PhotoDerivative, PhotoDerivativeKind},
    query::ListTagsQuery,
    store::Storage,
};

const SEMANTIC: &str = "conformance-siglip";
const FACES: &str = "conformance-faces";

fn slot(slot: &str, model: &str) -> AnalysisSlot {
    AnalysisSlot {
        slot: slot.into(),
        model: model.into(),
    }
}

fn unit(direction: usize, dimensions: usize) -> Vec<f32> {
    let mut vector = vec![0.0; dimensions];
    vector[direction] = 1.0;
    vector
}

fn face(x: f32, direction: usize) -> NewDetection {
    NewDetection {
        id: PhotoDetectionId::new(),
        kind: DetectionKind::Face,
        bbox: NormalizedBox {
            x,
            y: 0.1,
            width: 0.2,
            height: 0.3,
        },
        landmarks: vec![[x + 0.05, 0.2]; 5],
        score: 0.95,
        quality: 0.9,
        label: None,
        vector: unit(direction, 8),
    }
}

/// A user, their library, and one analysable photo in it per seed.
async fn library_with_photos<S: Storage + ?Sized>(
    store: &S,
    name: &str,
    seeds: &[u8],
) -> (LibraryId, Vec<WorkId>) {
    library_with(store, name, seeds, |_, _| {}).await
}

/// [`library_with_photos`], with each photo shaped by `shape` before it
/// lands.
pub(super) async fn library_with<S: Storage + ?Sized>(
    store: &S,
    name: &str,
    seeds: &[u8],
    shape: impl Fn(u8, &mut NewPhotoAsset),
) -> (LibraryId, Vec<WorkId>) {
    let owner = make_user(name, false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, photos) = make_photo_library(owner.id, name);
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("library");
    let mut works = Vec::new();
    for seed in seeds {
        let upload = make_upload(library.id, *seed, 100);
        store
            .begin_photo_upload(&upload, None)
            .await
            .expect("begin");
        let mut new = asset_from(owner.id, &upload, 100);
        shape(*seed, &mut new);
        store
            .commit_photo_upload(upload.id, &new)
            .await
            .expect("commit");
        store
            .record_photo_derivation(
                new.work.id,
                SealedUnder::Plain,
                &Derivation::Made {
                    thumbhash: vec![1, 2, 3],
                    derivatives: vec![PhotoDerivative {
                        work_id: new.work.id,
                        kind: PhotoDerivativeKind::Preview,
                        format: crate::photo_saver::PhotoImageFormat::Jpeg,
                        path: format!("/photos/{seed}-preview"),
                        width: 2048,
                        height: 1536,
                        size_bytes: 1000,
                    }],
                    extracted: Vec::new(),
                    size: None,
                },
            )
            .await
            .expect("derived");
        works.push(new.work.id);
    }
    (library.id, works)
}

fn analysed(work: WorkId, direction: usize, text: &str) -> AnalysisRecord {
    AnalysisRecord {
        work_id: work,
        slots: vec![
            (slot("semantic", SEMANTIC), SlotOutcome::Analysed),
            (slot("faces", FACES), SlotOutcome::Analysed),
        ],
        semantic: Some((slot("semantic", SEMANTIC), unit(direction, 8))),
        faces: Some((slot("faces", FACES), vec![face(0.1, direction)])),
        pets: None,
        text: Some(text.into()),
        labels: Some(vec![("dog".into(), "Dog".into())]),
        places: Some(vec![
            PlaceTag {
                slug: "US".into(),
                display: "United States".into(),
            },
            PlaceTag {
                slug: "US.CA".into(),
                display: "California".into(),
            },
            PlaceTag {
                slug: "geonames:5391959".into(),
                display: "San Francisco".into(),
            },
        ]),
        located: None,
        phash: Some(0xDEAD_BEEF),
    }
}

pub(super) async fn photo_analysis_follows_the_model<S: Storage + ?Sized>(store: &S) {
    let (_, works) = library_with_photos(store, "analysis-model", &[101]).await;
    let work = works[0];
    let slots = [slot("semantic", SEMANTIC)];
    let pending = store
        .photo_analysis_pending(&slots, 1000, None)
        .await
        .expect("pending");
    let mine = pending
        .iter()
        .find(|p| p.asset.work_id == work)
        .expect("pending");
    assert_eq!(mine.slots, ["semantic"]);
    store
        .record_photo_analysis(&analysed(work, 0, ""))
        .await
        .expect("record");
    let pending = store
        .photo_analysis_pending(&slots, 1000, None)
        .await
        .expect("pending");
    assert!(pending.iter().all(|p| p.asset.work_id != work), "analysed");
    let pending = store
        .photo_analysis_pending(&[slot("semantic", "a-newer-model")], 1000, None)
        .await
        .expect("pending");
    assert!(
        pending.iter().any(|p| p.asset.work_id == work),
        "a new model reanalyses"
    );
    assert!(matches!(
        store
            .record_photo_analysis(&analysed(WorkId::new(), 0, ""))
            .await,
        Err(StorageError::NotFound)
    ));
}

pub(super) async fn photo_intelligence_stays_in_its_library<S: Storage + ?Sized>(store: &S) {
    let (mine, my_works) = library_with_photos(store, "intel-mine", &[111, 112]).await;
    let (theirs, their_works) = library_with_photos(store, "intel-theirs", &[113]).await;
    let admin = make_user("intel-admin", true);
    store.upsert_user(&admin).await.expect("admin");
    let (admins, photos) = make_photo_library(admin.id, "intel-admin");
    store
        .create_photo_library(&admins, &photos)
        .await
        .expect("admin library");
    store
        .record_photo_analysis(&analysed(my_works[0], 0, "harbour lighthouse"))
        .await
        .expect("mine");
    // Theirs looks exactly like mine and says the same.
    store
        .record_photo_analysis(&analysed(their_works[0], 0, "harbour lighthouse"))
        .await
        .expect("theirs");

    for (library, expected) in [(mine, vec![my_works[0]]), (theirs, vec![their_works[0]])] {
        let nearest = store
            .photo_nearest(library, SEMANTIC, &unit(0, 8), 10)
            .await
            .expect("nearest");
        assert_eq!(
            nearest.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
            expected
        );
        assert!((nearest[0].1 - 1.0).abs() < 1e-4);
        let lists = store
            .photo_search_lists(
                library,
                &PhotoSearchQuery {
                    words: "+\"lighthouse\"".into(),
                    text: "san francisco".into(),
                    limit: 10,
                    ..PhotoSearchQuery::default()
                },
            )
            .await
            .expect("search");
        assert_eq!(lists.text, expected, "text read from pictures");
        assert!(
            lists
                .named
                .iter()
                .all(|hit| expected.contains(&hit.work_id))
        );
        assert!(lists.named.iter().any(|hit| hit.field == "place"));
        let vectors = store
            .photo_detection_vectors(library, DetectionKind::Face, FACES)
            .await
            .expect("vectors");
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].work_id, expected[0]);
        let places = store.photo_places(library).await.expect("places");
        assert_eq!(places.len(), 3);
        assert!(
            places
                .iter()
                .all(|p| p.asset_count == 1 && p.cover_id == expected[0])
        );
        let city = places.iter().find(|p| p.level == 2).expect("city");
        assert_eq!(city.name, "San Francisco");
        assert_eq!(
            store
                .photo_place_assets(library, city.tag_id, 10, 0)
                .await
                .expect("place")
                .iter()
                .map(|a| a.work_id)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            store
                .photo_duplicate_pairs(library)
                .await
                .expect("pairs")
                .is_empty(),
            "alike photos in other libraries aren't duplicates"
        );
    }
    // An administrator's own library sees nothing of anyone else's.
    assert!(
        store
            .photo_nearest(admins.id, SEMANTIC, &unit(0, 8), 10)
            .await
            .expect("admin")
            .is_empty()
    );
    assert!(
        store
            .photo_places(admins.id)
            .await
            .expect("admin")
            .is_empty()
    );
    assert!(
        store
            .photo_assets_in(admins.id, &my_works)
            .await
            .expect("admin")
            .is_empty()
    );

    // People: mine and theirs are clustered apart, and neither library
    // reaches the other's.
    let mine_face = store
        .photo_detection_vectors(mine, DetectionKind::Face, FACES)
        .await
        .expect("vectors")[0]
        .id;
    let their_face = store
        .photo_detection_vectors(theirs, DetectionKind::Face, FACES)
        .await
        .expect("vectors")[0]
        .id;
    let my_person = PhotoClusterId::new();
    store
        .apply_photo_cluster_plan(
            mine,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(my_person, vec![mine_face, their_face])],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    let mine_people = store
        .photo_clusters(mine, DetectionKind::Face, true)
        .await
        .expect("people");
    assert_eq!(mine_people.len(), 1);
    assert_eq!(mine_people[0].asset_count, 1, "their face didn't join");
    assert!(
        store
            .photo_clusters(theirs, DetectionKind::Face, true)
            .await
            .expect("theirs")
            .is_empty()
    );
    assert!(
        store
            .photo_clusters(admins.id, DetectionKind::Face, true)
            .await
            .expect("admin")
            .is_empty()
    );
    for result in [
        store
            .rename_photo_cluster(theirs, my_person, Some("Mallory"))
            .await
            .map(|_| ()),
        store
            .set_photo_cluster_hidden(admins.id, my_person, true)
            .await
            .map(|_| ()),
        store
            .reject_photo_detection(mine, their_face)
            .await
            .map(|_| ()),
        store
            .assign_photo_detection(theirs, their_face, my_person)
            .await
            .map(|_| ()),
        store
            .merge_photo_clusters(theirs, my_person, &[])
            .await
            .map(|_| ()),
        store
            .split_photo_cluster(mine, &[their_face])
            .await
            .map(|_| ()),
    ] {
        assert!(matches!(result, Err(StorageError::NotFound)), "{result:?}");
    }
    assert!(
        store
            .photo_cluster_assets(theirs, my_person, 10, 0)
            .await
            .expect("assets")
            .is_empty()
    );
    assert!(
        store
            .photo_detections_of(theirs, my_works[0])
            .await
            .expect("detections")
            .is_empty()
    );
    assert!(matches!(
        store
            .dismiss_photo_duplicates(mine, &[my_works[0], their_works[0]])
            .await,
        Err(StorageError::NotFound)
    ));

    // Places and labels never show in the server's tag listings, and the text
    // embedder's prune leaves photos' vectors be.
    let tags = store
        .list_tags(&ListTagsQuery {
            namespaces: PHOTO_TAG_NAMESPACES.iter().map(|n| n.to_string()).collect(),
            limit: 100,
            cursor: None,
        })
        .await
        .expect("tags");
    assert!(tags.items.is_empty(), "{:?}", tags.items);
    store
        .prune_embeddings("some-text-model")
        .await
        .expect("prune");
    assert_eq!(
        store
            .photo_nearest(mine, SEMANTIC, &unit(0, 8), 10)
            .await
            .expect("kept")
            .len(),
        1
    );
}

pub(super) async fn photo_corrections_stand<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "intel-corrections", &[121, 122]).await;
    store
        .record_photo_analysis(&analysed(works[0], 1, ""))
        .await
        .expect("first");
    store
        .record_photo_analysis(&analysed(works[1], 1, ""))
        .await
        .expect("second");
    let faces: Vec<PhotoDetectionId> = store
        .photo_detection_vectors(library, DetectionKind::Face, FACES)
        .await
        .expect("vectors")
        .into_iter()
        .map(|v| v.id)
        .collect();
    let person = PhotoClusterId::new();
    store
        .apply_photo_cluster_plan(
            library,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(person, faces.clone())],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    let named = store
        .rename_photo_cluster(library, person, Some("Ada"))
        .await
        .expect("rename");
    assert!(named.confirmed);
    assert_eq!(named.asset_count, 2);

    // "Not this person": the face leaves, and no plan puts it back.
    let rejected = store
        .reject_photo_detection(library, faces[1])
        .await
        .expect("reject");
    assert_eq!(rejected.cluster_id, None);
    store
        .apply_photo_cluster_plan(
            library,
            DetectionKind::Face,
            &ClusterPlan {
                create: Vec::new(),
                assign: vec![(faces[1], person)],
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    let vectors = store
        .photo_detection_vectors(library, DetectionKind::Face, FACES)
        .await
        .expect("vectors");
    let again = vectors.iter().find(|v| v.id == faces[1]).expect("face");
    assert_eq!(again.cluster_id, None);
    assert!(again.by_user);
    assert_eq!(again.rejected, [person]);

    // The photo analysed again finds the same face anew; it keeps whom it
    // was taken for, and what its owner said about it.
    store
        .record_photo_analysis(&analysed(works[0], 1, ""))
        .await
        .expect("again");
    let detections = store
        .photo_detections_of(library, works[0])
        .await
        .expect("detections");
    assert_eq!(detections.len(), 1);
    assert_ne!(detections[0].id, faces[0], "a new detection");
    assert_eq!(detections[0].cluster_id, Some(person), "same person");

    // Splitting makes a confirmed person of its own; merging folds one into
    // another and removes it.
    let split = store
        .split_photo_cluster(library, &[faces[1]])
        .await
        .expect("split");
    assert!(split.confirmed);
    assert_eq!(split.asset_count, 1);
    let merged = store
        .merge_photo_clusters(library, person, &[split.id])
        .await
        .expect("merge");
    assert_eq!(merged.name.as_deref(), Some("Ada"));
    assert_eq!(merged.asset_count, 2);
    assert!(
        store
            .photo_cluster(library, split.id)
            .await
            .expect("gone")
            .is_none()
    );
    let hidden = store
        .set_photo_cluster_hidden(library, person, true)
        .await
        .expect("hide");
    assert!(hidden.hidden);
    assert!(
        store
            .photo_clusters(library, DetectionKind::Face, false)
            .await
            .expect("visible")
            .is_empty()
    );

    // Dismissed duplicates and the trash.
    store
        .dismiss_photo_duplicates(library, &works)
        .await
        .expect("dismiss");
    assert_eq!(
        store
            .photo_duplicate_dismissals(library)
            .await
            .expect("dismissals")
            .len(),
        1
    );
    let trashed = store
        .change_photo_assets(
            super::owner_of(store, library).await,
            &works[1..],
            &PhotoChange::Trash(time::OffsetDateTime::now_utc()),
        )
        .await
        .expect("trash");
    assert_eq!(trashed.len(), 1);
    assert_eq!(
        store
            .photo_nearest(library, SEMANTIC, &unit(1, 8), 10)
            .await
            .expect("nearest")
            .len(),
        1,
        "the trash isn't searched"
    );
}

/// What [`analyse_alike`] made: the model slot names and the person.
pub(super) struct Analysed {
    pub person: PhotoClusterId,
}

/// Analyse `works` as looking alike, saying the same, taken in one place,
/// with one face that's one person, and derive previews for them.
pub(super) async fn analyse_alike<S: Storage + ?Sized>(
    store: &S,
    library: LibraryId,
    works: &[WorkId],
) -> Analysed {
    for work in works {
        store
            .record_photo_analysis(&analysed(*work, 0, "harbour lighthouse"))
            .await
            .expect("analysis");
    }
    let faces: Vec<PhotoDetectionId> = store
        .photo_detection_vectors(library, DetectionKind::Face, FACES)
        .await
        .expect("vectors")
        .into_iter()
        .map(|v| v.id)
        .collect();
    let person = PhotoClusterId::new();
    store
        .apply_photo_cluster_plan(
            library,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(person, faces)],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    Analysed { person }
}

/// A burst's frames are analysed, but what's listed is its cover alone, as
/// on the timeline: a person, a place or the duplicates show a burst once.
pub(super) async fn burst_frames_stand_behind_their_cover<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with(store, "burst-lister", &[141, 142, 143], |seed, new| {
        new.asset.burst_id = Some("BURST20260301101500000".into());
        new.asset.burst_pick = seed == 142;
        new.asset.taken_at += time::Duration::milliseconds(i64::from(seed) * 100);
    })
    .await;
    let analysed = analyse_alike(store, library, &works).await;
    let cover = works[1];
    let person = store
        .photo_cluster(library, analysed.person)
        .await
        .expect("person")
        .expect("there");
    assert_eq!(person.asset_count, 1);
    assert_eq!(person.cover.map(|c| c.work_id), Some(cover));
    let listed = |assets: Vec<crate::photos::PhotoAsset>| {
        assets.iter().map(|a| a.work_id).collect::<Vec<_>>()
    };
    assert_eq!(
        listed(
            store
                .photo_cluster_assets(library, analysed.person, 10, 0)
                .await
                .expect("assets")
        ),
        vec![cover]
    );
    for place in store.photo_places(library).await.expect("places") {
        assert_eq!(place.asset_count, 1);
        assert_eq!(
            listed(
                store
                    .photo_place_assets(library, place.tag_id, 10, 0)
                    .await
                    .expect("place")
            ),
            vec![cover]
        );
    }
    assert!(
        store
            .photo_duplicate_pairs(library)
            .await
            .expect("pairs")
            .is_empty(),
        "frames aren't duplicates of their cover"
    );
    let nearest = store
        .photo_nearest(library, SEMANTIC, &unit(0, 8), 10)
        .await
        .expect("nearest");
    assert_eq!(
        nearest.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        vec![cover]
    );
    let vectors = store
        .photo_detection_vectors(library, DetectionKind::Face, FACES)
        .await
        .expect("vectors");
    assert_eq!(vectors.len(), 3, "every frame is still clustered");
    store
        .delete_user(super::owner_of(store, library).await)
        .await
        .expect("delete");
}

/// Every read of what the models found leaves `hidden` out, now it's locked.
pub(super) async fn locked_is_left_out<S: Storage + ?Sized>(
    store: &S,
    library: LibraryId,
    analysed: &Analysed,
    kept: WorkId,
    hidden: WorkId,
) {
    let only_kept = vec![kept];
    assert!(
        store
            .photo_analysis_pending(&[slot("semantic", "another-model")], 1000, None)
            .await
            .expect("pending")
            .iter()
            .all(|p| p.asset.work_id != hidden),
        "a locked photo isn't analysed"
    );
    let nearest = store
        .photo_nearest(library, SEMANTIC, &unit(0, 8), 10)
        .await
        .expect("nearest");
    assert_eq!(
        nearest.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        only_kept
    );
    let lists = store
        .photo_search_lists(
            library,
            &PhotoSearchQuery {
                words: "+\"lighthouse\"".into(),
                text: "san francisco".into(),
                vector: Some((SEMANTIC.into(), unit(0, 8))),
                limit: 10,
                ..PhotoSearchQuery::default()
            },
        )
        .await
        .expect("search");
    assert_eq!(lists.text, only_kept);
    assert!(lists.named.iter().all(|hit| hit.work_id == kept));
    assert!(lists.semantic.iter().all(|(w, _)| *w == kept));
    let vectors = store
        .photo_detection_vectors(library, DetectionKind::Face, FACES)
        .await
        .expect("vectors");
    assert!(vectors.iter().all(|v| v.work_id == kept));
    let person = store
        .photo_cluster(library, analysed.person)
        .await
        .expect("person")
        .expect("there");
    assert_eq!(person.asset_count, 1);
    assert_eq!(person.cover.map(|c| c.work_id), Some(kept));
    assert_eq!(
        store
            .photo_cluster_assets(library, analysed.person, 10, 0)
            .await
            .expect("assets")
            .iter()
            .map(|a| a.work_id)
            .collect::<Vec<_>>(),
        only_kept
    );
    assert!(
        store
            .photo_detections_of(library, hidden)
            .await
            .expect("detections")
            .is_empty()
    );
    assert!(
        store
            .photo_place_of(library, hidden)
            .await
            .expect("place")
            .is_empty(),
        "a locked photo has no place to show"
    );
    assert_eq!(
        store
            .photo_place_of(library, kept)
            .await
            .expect("place")
            .last()
            .map(|(level, name)| (*level, name.as_str())),
        Some((2, "San Francisco"))
    );
    for place in store.photo_places(library).await.expect("places") {
        assert_eq!(place.asset_count, 1);
        assert_eq!(place.cover_id, kept);
        assert!(
            store
                .photo_place_assets(library, place.tag_id, 10, 0)
                .await
                .expect("place")
                .iter()
                .all(|a| a.work_id == kept)
        );
    }
    assert!(
        store
            .photo_map_points(library, 100)
            .await
            .expect("map")
            .iter()
            .all(|p| p.work_id == kept)
    );
    assert!(
        store
            .photo_duplicate_pairs(library)
            .await
            .expect("pairs")
            .iter()
            .all(|pair| pair.a != hidden && pair.b != hidden)
    );
    assert!(
        store
            .photo_assets_in(library, &[hidden])
            .await
            .expect("assets in")
            .is_empty(),
        "nothing found reaches a locked photo"
    );
}

/// A partner share limited to people grants the owner's photos with one of
/// them in, from its date on, and nothing of anyone else's people.
pub(super) async fn partner_share_limited_to_people<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "people-share-owner", &[131, 132, 133]).await;
    let (theirs, their_works) = library_with_photos(store, "people-share-other", &[134]).await;
    let owner = super::owner_of(store, library).await;
    let partner = make_user("people-share-partner", false);
    store.upsert_user(&partner).await.expect("partner");
    // Ada in the first, Bo in the second, nobody in the third.
    for (work, direction) in [(works[0], 0), (works[1], 4)] {
        store
            .record_photo_analysis(&analysed(work, direction, ""))
            .await
            .expect("analysis");
    }
    store
        .record_photo_analysis(&AnalysisRecord {
            faces: Some((slot("faces", FACES), Vec::new())),
            ..analysed(works[2], 0, "")
        })
        .await
        .expect("nobody");
    store
        .record_photo_analysis(&analysed(their_works[0], 0, ""))
        .await
        .expect("theirs");
    let face_of = |work: WorkId| async move {
        store
            .photo_detections_of(library, work)
            .await
            .expect("detections")[0]
            .id
    };
    let (ada, bo) = (PhotoClusterId::new(), PhotoClusterId::new());
    store
        .apply_photo_cluster_plan(
            library,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![
                    (ada, vec![face_of(works[0]).await]),
                    (bo, vec![face_of(works[1]).await]),
                ],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    let their_person = PhotoClusterId::new();
    let their_face = store
        .photo_detections_of(theirs, their_works[0])
        .await
        .expect("detections")[0]
        .id;
    store
        .apply_photo_cluster_plan(
            theirs,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(their_person, vec![their_face])],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");

    let share = PartnerShare {
        owner_id: owner,
        partner_id: partner.id,
        since: None,
        in_timeline: true,
        created_at: time::OffsetDateTime::now_utc(),
        people: vec![ada],
    };
    assert!(
        matches!(
            store
                .set_partner_share(&PartnerShare {
                    people: vec![ada, their_person],
                    ..share.clone()
                })
                .await,
            Err(StorageError::NotFound)
        ),
        "only the owner's own people"
    );
    let made = store.set_partner_share(&share).await.expect("share");
    assert_eq!(made.people, [ada]);
    store
        .set_partner_share_in_timeline(owner, partner.id, true)
        .await
        .expect("merge");
    let sees = |work: WorkId| async move {
        store
            .user_can_access_work(partner.id, work)
            .await
            .expect("access")
    };
    assert!(sees(works[0]).await, "Ada's photo");
    assert!(!sees(works[1]).await, "Bo's isn't shared");
    assert!(!sees(works[2]).await, "nor one with nobody in");
    assert!(!sees(their_works[0]).await);
    let month = store
        .get_photo_asset(works[0])
        .await
        .expect("asset")
        .expect("there")
        .taken_month;
    for scope in [PhotoScope::Partner(owner), PhotoScope::Timeline] {
        let shown: Vec<WorkId> = store
            .photo_month_assets(partner.id, scope, &month)
            .await
            .expect("scope")
            .into_iter()
            .map(|a| a.work_id)
            .collect();
        assert_eq!(shown, [works[0]], "{scope:?}");
    }

    // Merged into Bo, Ada's photos and Bo's are both the shared person's.
    store
        .merge_photo_clusters(library, bo, &[ada])
        .await
        .expect("merge");
    assert_eq!(
        store
            .partner_share_of(owner)
            .await
            .expect("share")
            .expect("there")
            .people,
        [bo]
    );
    assert!(sees(works[0]).await && sees(works[1]).await);
    assert!(!sees(works[2]).await);

    // From the share's date on: nothing taken before it.
    store
        .set_partner_share(&PartnerShare {
            since: Some(time::OffsetDateTime::now_utc() + time::Duration::days(1)),
            people: vec![bo],
            ..share.clone()
        })
        .await
        .expect("later");
    assert!(!sees(works[0]).await);

    // A whole-library share again shows everything.
    store
        .set_partner_share(&PartnerShare {
            people: Vec::new(),
            ..share
        })
        .await
        .expect("whole");
    assert!(sees(works[2]).await);
}

/// A person's or a place's photos come a page at a time.
pub(super) async fn photo_lists_come_a_page_at_a_time<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with(store, "intel-pages", &[151, 152, 153], |seed, new| {
        new.asset.taken_at += time::Duration::minutes(i64::from(seed));
    })
    .await;
    let analysed = analyse_alike(store, library, &works[..2]).await;

    let listed = |assets: Vec<crate::photos::PhotoAsset>| {
        assets.iter().map(|a| a.work_id).collect::<Vec<_>>()
    };
    let newest_first = vec![works[1], works[0]];
    let mut person = Vec::new();
    for offset in 0..3 {
        person.extend(listed(
            store
                .photo_cluster_assets(library, analysed.person, 1, offset)
                .await
                .expect("person"),
        ));
    }
    assert_eq!(person, newest_first, "pages of one, in order, then none");
    let city = store
        .photo_places(library)
        .await
        .expect("places")
        .into_iter()
        .find(|p| p.level == 2)
        .expect("city");
    assert_eq!(
        listed(
            store
                .photo_place_assets(library, city.tag_id, 1, 1)
                .await
                .expect("place")
        ),
        vec![works[0]]
    );
}

/// A library says how far each model has got through it.
pub(super) async fn photo_analysis_progress_counts<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "intel-progress", &[161, 162, 163]).await;
    analyse_alike(store, library, &works[..2]).await;
    store
        .record_photo_analysis(&AnalysisRecord {
            work_id: works[2],
            slots: vec![(slot("semantic", SEMANTIC), SlotOutcome::Failed)],
            ..AnalysisRecord::default()
        })
        .await
        .expect("failed");
    let progress = store
        .photo_analysis_progress(
            library,
            &[
                slot("semantic", SEMANTIC),
                slot("faces", FACES),
                slot("semantic", "a-newer-model"),
            ],
        )
        .await
        .expect("progress");
    let counts: Vec<_> = progress
        .iter()
        .map(|p| (p.slot.as_str(), p.analysed, p.failed, p.pending))
        .collect();
    assert_eq!(
        counts,
        [
            ("semantic", 2, 1, 0),
            ("faces", 2, 0, 1),
            ("semantic", 0, 0, 3)
        ]
    );
}

/// Where a photo was found to be goes with its location: moved or cleared,
/// its places go and are found again, and places found for where it was
/// before aren't written over the move.
pub(super) async fn places_follow_the_location<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "places-moved", &[161]).await;
    let work = works[0];
    let owner = super::owner_of(store, library).await;
    let places = slot(crate::photo_intelligence::PLACES_SLOT, "conformance-places");
    let was = store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there")
        .location;
    let found = |located| AnalysisRecord {
        work_id: work,
        slots: vec![(places.clone(), SlotOutcome::Analysed)],
        places: Some(vec![PlaceTag {
            slug: "US".into(),
            display: "United States".into(),
        }]),
        located,
        ..AnalysisRecord::default()
    };
    let pending = || async {
        store
            .photo_analysis_pending(std::slice::from_ref(&places), 1000, None)
            .await
            .expect("pending")
            .iter()
            .any(|p| p.asset.work_id == work)
    };
    store
        .record_photo_analysis(&found(was))
        .await
        .expect("placed");
    assert_eq!(store.photo_places(library).await.expect("places").len(), 1);
    assert!(!pending().await);

    let moved = crate::photos::PhotoLocation {
        latitude: 64.1,
        longitude: -21.9,
        altitude: None,
    };
    for location in [Some(moved), None] {
        store
            .change_photo_assets(
                owner,
                &[work],
                &PhotoChange::Edit {
                    taken: None,
                    location: Some(location),
                },
            )
            .await
            .expect("moved");
        assert!(
            store
                .photo_places(library)
                .await
                .expect("places")
                .is_empty(),
            "the old place isn't where it was taken now"
        );
        assert!(
            store
                .photo_place_of(library, work)
                .await
                .expect("place")
                .is_empty()
        );
        assert!(pending().await, "its place is found again");
        // A pass that read it before it moved finishes now.
        store
            .record_photo_analysis(&found(was))
            .await
            .expect("stale");
        assert!(
            store
                .photo_places(library)
                .await
                .expect("places")
                .is_empty()
        );
        assert!(pending().await, "and is found again still");
    }
    store.delete_user(owner).await.expect("delete");
}

/// Faces in trashed photos are out of reach of corrections as of every
/// other read.
pub(super) async fn corrections_skip_hidden_photos<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "corrections-hidden", &[171, 172]).await;
    let owner = super::owner_of(store, library).await;
    for (work, direction) in [(works[0], 0), (works[1], 0)] {
        store
            .record_photo_analysis(&analysed(work, direction, ""))
            .await
            .expect("analysis");
    }
    let face_of = |work: WorkId| async move {
        store
            .photo_detections_of(library, work)
            .await
            .expect("detections")[0]
            .id
    };
    let (kept, trashed) = (face_of(works[0]).await, face_of(works[1]).await);
    let person = PhotoClusterId::new();
    store
        .apply_photo_cluster_plan(
            library,
            DetectionKind::Face,
            &ClusterPlan {
                create: vec![(person, vec![kept])],
                assign: Vec::new(),
                ..ClusterPlan::default()
            },
        )
        .await
        .expect("plan");
    store
        .change_photo_assets(
            owner,
            &[works[1]],
            &PhotoChange::Trash(time::OffsetDateTime::now_utc()),
        )
        .await
        .expect("trash");
    assert!(matches!(
        store.assign_photo_detection(library, trashed, person).await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        store.reject_photo_detection(library, trashed).await,
        Err(StorageError::NotFound)
    ));
    store.delete_user(owner).await.expect("delete");
}

/// The analysis queue reads on from where a pass got to, past photos it's
/// putting off.
pub(super) async fn analysis_queue_reads_on<S: Storage + ?Sized>(store: &S) {
    let (library, works) = library_with_photos(store, "analysis-paged", &[181, 182, 183]).await;
    let slots = [slot("semantic", "paged-model")];
    let mut newest_first = works.clone();
    newest_first.sort_by_key(|work| std::cmp::Reverse(work.into_uuid()));
    let after = store
        .photo_analysis_pending(&slots, 1000, Some(newest_first[0]))
        .await
        .expect("pending");
    assert!(
        after
            .iter()
            .all(|p| p.asset.work_id.into_uuid() < newest_first[0].into_uuid())
    );
    let ids: Vec<WorkId> = after.iter().map(|p| p.asset.work_id).collect();
    assert!(ids.contains(&newest_first[1]) && ids.contains(&newest_first[2]));
    store
        .delete_user(super::owner_of(store, library).await)
        .await
        .expect("delete");
}
