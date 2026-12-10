// SPDX-License-Identifier: AGPL-3.0-only

//! Places and people over a library large enough that a plan reading the
//! library once per photo takes minutes, where one reading it once takes
//! milliseconds. Rows go in by SQL, as the store's own writes would take
//! longer than the reads under test.

use std::time::{Duration, Instant};

use noflex_core::{LibraryId, PhotoClusterId, TagId, WorkId};
use noflex_storage::{
    Storage,
    domain::{Library, LibraryKind, User},
    photo_intelligence::DetectionKind,
    photos::{PhotoFidelity, PhotoLibrary},
};
use time::OffsetDateTime;
use turso::Value;

use crate::{
    TursoStore,
    convert::{dt_to_text, uuid_to_blob},
};

/// Photos in the library under test, every one at the same town and with
/// the same face, and in a second library at that town too.
const PHOTOS: usize = 1000;
const OTHERS: usize = 200;

/// Far above what a linear plan takes on a loaded machine, far below what
/// a quadratic one does.
const BOUND: Duration = Duration::from_secs(3);

fn blob(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

async fn library(store: &TursoStore, name: &str) -> LibraryId {
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let owner = User {
        id: noflex_core::UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: now,
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&owner).await.unwrap();
    let library = Library {
        id: LibraryId::new(),
        name: name.into(),
        kind: LibraryKind::Photos,
        paths: Vec::new(),
        ..Default::default()
    };
    store
        .create_photo_library(
            &library,
            &PhotoLibrary {
                library_id: library.id,
                owner_id: owner.id,
                default_fidelity: PhotoFidelity::Optimized,
                original_grace_days: None,
                pregenerate_previews: false,
                encrypted: false,
                created_at: now,
                saver_format: noflex_storage::PhotoImageFormat::Avif,
                saver_max_megapixels: Some(noflex_storage::DEFAULT_SAVER_MEGAPIXELS),
                video_encoding: None,
                video_effort: Default::default(),
            },
        )
        .await
        .unwrap();
    library.id
}

/// `count` photos in `library`, two to each second, tagged with `places`
/// and with a face in `cluster`.
async fn photos(
    conn: &turso::Connection,
    library: LibraryId,
    count: usize,
    places: &[uuid::Uuid],
    cluster: uuid::Uuid,
) {
    let start = OffsetDateTime::from_unix_timestamp(1_600_000_000).unwrap();
    for i in 0..count {
        let work = WorkId::new().into_uuid();
        let at = Value::Text(dt_to_text(start + Duration::from_secs(i as u64 / 2)).unwrap());
        conn.execute(
            "INSERT INTO works (id, kind, library_id, title, sort_title, added_at, updated_at) \
             VALUES (?1, 'photo', ?2, 'p', 'p', ?3, ?3)",
            vec![blob(work), blob(library.into_uuid()), at.clone()],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO photo_assets (work_id, library_id, media, taken_at, fidelity, checksum, \
             taken_month, latitude, longitude) \
             VALUES (?1, ?2, 'still', ?3, 'original', ?1, '2020-09', 48.85, 2.35)",
            vec![blob(work), blob(library.into_uuid()), at],
        )
        .await
        .unwrap();
        for place in places {
            conn.execute(
                "INSERT INTO tag_assignments (tag_id, target_kind, target_id, source) \
                 VALUES (?1, 'work', ?2, 'photos:places')",
                vec![blob(*place), blob(work)],
            )
            .await
            .unwrap();
        }
        conn.execute(
            "INSERT INTO photo_detections (id, work_id, library_id, kind, x, y, w, h, score, \
             quality, cluster_id) VALUES (?1, ?2, ?3, 'face', 0.1, 0.1, 0.2, 0.2, 0.9, ?4, ?5)",
            vec![
                blob(uuid::Uuid::now_v7()),
                blob(work),
                blob(library.into_uuid()),
                Value::Real((i % 97) as f64 / 100.0),
                blob(cluster),
            ],
        )
        .await
        .unwrap();
    }
}

async fn timed<T>(what: &str, read: impl std::future::Future<Output = T>) -> T {
    let started = Instant::now();
    let out = read.await;
    let took = started.elapsed();
    assert!(took < BOUND, "{what} took {took:?}");
    out
}

#[tokio::test]
async fn places_and_people_read_a_library_in_one_pass() {
    let store = TursoStore::open_temp().await.unwrap();
    store.migrate().await.unwrap();
    let mine = library(&store, "mine").await;
    let other = library(&store, "other").await;
    let places = [
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
    ];
    let clusters = [uuid::Uuid::now_v7(), uuid::Uuid::now_v7()];
    {
        let conn = store.writers.acquire().await.unwrap();
        conn.execute("BEGIN", ()).await.unwrap();
        for (place, (slug, parent)) in places.iter().zip([
            ("FR", None),
            ("FR.11", Some(places[0])),
            ("geonames:2988507", Some(places[1])),
        ]) {
            conn.execute(
                "INSERT INTO tags (id, namespace, slug, display, parent_id) \
                 VALUES (?1, 'place', ?2, ?2, ?3)",
                vec![
                    blob(*place),
                    Value::Text(slug.into()),
                    parent.map_or(Value::Null, blob),
                ],
            )
            .await
            .unwrap();
        }
        for (cluster, library) in clusters.iter().zip([mine, other]) {
            conn.execute(
                "INSERT INTO photo_clusters (id, library_id, kind, created_at) \
                 VALUES (?1, ?2, 'face', '2020-09-01T00:00:00Z')",
                vec![blob(*cluster), blob(library.into_uuid())],
            )
            .await
            .unwrap();
        }
        photos(&conn, mine, PHOTOS, &places, clusters[0]).await;
        photos(&conn, other, OTHERS, &places, clusters[1]).await;
        conn.execute("COMMIT", ()).await.unwrap();
    }

    let found = timed("places", store.photo_places(mine)).await.unwrap();
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|place| place.asset_count == PHOTOS as u32));
    let town = TagId::from_uuid(places[2]);

    // A page of a set this large is read down the timeline; a page early
    // enough among as many photos is looked up from the set. Both order
    // ties in time alike, and leave the other library out.
    let walked = timed(
        "a place's page down the timeline",
        store.photo_place_assets(mine, town, 20, 20),
    )
    .await
    .unwrap();
    let looked_up = timed(
        "a place's page from its photos",
        store.photo_place_assets(mine, town, 300, 0),
    )
    .await
    .unwrap();
    let ids = |assets: &[noflex_storage::photos::PhotoAsset]| {
        assets.iter().map(|a| a.work_id).collect::<Vec<_>>()
    };
    assert_eq!(walked.len(), 20);
    assert_eq!(ids(&walked), ids(&looked_up[20..40]));
    assert!(looked_up.iter().all(|asset| asset.library_id == mine));
    assert!(looked_up.windows(2).all(|pair| {
        (pair[0].taken_at, pair[0].work_id.into_uuid())
            > (pair[1].taken_at, pair[1].work_id.into_uuid())
    }));
    assert_eq!(found[2].cover_id, looked_up[0].work_id);

    let people = timed(
        "people",
        store.photo_clusters(mine, DetectionKind::Face, false),
    )
    .await
    .unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].asset_count, PHOTOS as u32);
    let person = PhotoClusterId::from_uuid(clusters[0]);
    let walked = timed(
        "a person's page down the timeline",
        store.photo_cluster_assets(mine, person, 20, 20),
    )
    .await
    .unwrap();
    let looked_up = timed(
        "a person's page from their photos",
        store.photo_cluster_assets(mine, person, 300, 0),
    )
    .await
    .unwrap();
    assert_eq!(ids(&walked), ids(&looked_up[20..40]));

    let points = timed("map points", store.photo_map_points(mine, 20_000))
        .await
        .unwrap();
    assert_eq!(points.len(), PHOTOS);
}
