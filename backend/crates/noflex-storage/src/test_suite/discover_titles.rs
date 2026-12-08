// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{ExternalId, LibraryId, WorkKind};
use time::OffsetDateTime;

use crate::{
    RequestUser, Storage,
    domain::{Library, LibraryKind},
    requests::{RequestStatus, TitleMatch, WatchlistItem},
};

/// Batch title reads match any id, but never select a row the caller can't see.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let viewer = super::make_user("discover-batch-viewer", false);
    let other = super::make_user("discover-batch-other", false);
    let outsider = super::make_user("discover-batch-outsider", false);
    for user in [&viewer, &other, &outsider] {
        store.upsert_user(user).await.unwrap();
    }
    let admin = super::admin_principal(store).await;
    let viewer = RequestUser {
        user_id: viewer.id,
        is_admin: false,
    };
    let outsider = RequestUser {
        user_id: outsider.id,
        is_admin: false,
    };
    let first = ExternalId::new("discover-batch", "primary");
    let alias = ExternalId::new("discover-batch-other", "alternate");
    let title = |kind, ids| TitleMatch { kind, ids };
    let movie = |ids| title(WorkKind::Movie, ids);
    let series = |ids| title(WorkKind::Series, ids);
    let across_chunks = || {
        (0..200)
            .map(|i| ExternalId::new("discover-batch", format!("miss-{i}")))
            .collect::<Vec<_>>()
    };

    let mut requests = [
        super::make_request_for(other.id, vec![first.clone()]),
        super::make_request_for(other.id, vec![alias.clone()]),
        super::make_request_for(other.id, vec![alias.clone()]),
        super::make_request_for(viewer.user_id, vec![first.clone()]),
    ];
    let mut ids = requests.each_ref().map(|r| r.id);
    ids.sort_unstable_by_key(|id| id.into_uuid());
    for (request, id) in requests.iter_mut().zip(ids) {
        request.kind = WorkKind::Movie;
        request.id = id;
    }
    requests[0].status = RequestStatus::Available;
    requests[1].made_by = Some(outsider.user_id);
    requests[2].status = RequestStatus::Failed;
    for request in &requests {
        store.upsert_media_request(request).await.unwrap();
    }
    store
        .add_request_watcher(requests[2].id, viewer.user_id)
        .await
        .unwrap();

    let mut spanning = vec![first.clone()];
    spanning.extend(across_chunks());
    spanning.push(alias.clone());
    let probes = [
        movie(spanning),
        series(vec![first.clone(), alias.clone()]),
        movie(vec![]),
        movie(vec![first.clone()]),
        movie(vec![alias.clone()]),
    ];
    for (user, expected) in [
        (
            viewer,
            [Some(ids[2]), None, None, Some(ids[3]), Some(ids[2])],
        ),
        (
            admin,
            [Some(ids[1]), None, None, Some(ids[3]), Some(ids[1])],
        ),
        (outsider, [None; 5]),
    ] {
        let matches = store
            .first_visible_open_requests_for_titles(user, &probes)
            .await
            .unwrap();
        assert_eq!(
            matches
                .into_iter()
                .map(|r| r.map(|r| r.id))
                .collect::<Vec<_>>(),
            expected
        );
    }

    let now = OffsetDateTime::now_utc();
    store
        .upsert_watchlist_item(&WatchlistItem {
            user_id: viewer.user_id,
            key: "discover-batch-movie".into(),
            kind: WorkKind::Movie,
            title: "Watch this".into(),
            year: None,
            external_ids: vec![alias.clone()],
            poster: None,
            added_at: now,
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .watchlisted_titles(viewer.user_id, &probes)
            .await
            .unwrap(),
        [true, false, false, false, true]
    );
    assert_eq!(
        store
            .watchlisted_titles(admin.user_id, &probes)
            .await
            .unwrap(),
        [false; 5]
    );

    let hidden_library = Library {
        id: LibraryId::new(),
        name: "Discover hidden".into(),
        kind: LibraryKind::Movies,
        paths: vec!["/discover-batch-hidden".into()],
        ..Default::default()
    };
    let allowed_library = Library {
        id: LibraryId::new(),
        name: "Discover allowed".into(),
        paths: vec!["/discover-batch-allowed".into()],
        ..hidden_library.clone()
    };
    for library in [&hidden_library, &allowed_library] {
        store.upsert_library(library).await.unwrap();
    }
    store
        .grant_library_access(viewer.user_id, allowed_library.id)
        .await
        .unwrap();
    let mut hidden = super::make_work(hidden_library.id, "Hidden first match", now);
    let mut visible = super::make_work(allowed_library.id, "Visible alias", now);
    if hidden.id.into_uuid() > visible.id.into_uuid() {
        std::mem::swap(&mut hidden.id, &mut visible.id);
    }
    hidden.external_ids = vec![first.clone()];
    visible.external_ids = vec![first.clone(), alias.clone()];
    store.upsert_work(&hidden).await.unwrap();
    store.upsert_work(&visible).await.unwrap();

    let mut alias_first = vec![alias];
    alias_first.extend(across_chunks());
    alias_first.push(first);
    let mut work_probes = probes.to_vec();
    work_probes.push(movie(alias_first));
    for (user, expected) in [
        (
            viewer,
            [None, None, None, None, Some(visible.id), Some(visible.id)],
        ),
        (
            admin,
            [
                Some(hidden.id),
                None,
                None,
                Some(hidden.id),
                Some(visible.id),
                Some(visible.id),
            ],
        ),
    ] {
        let matches = store
            .visible_library_works_for_titles(user.user_id, &work_probes)
            .await
            .unwrap();
        assert_eq!(
            matches
                .into_iter()
                .map(|w| w.map(|w| w.id))
                .collect::<Vec<_>>(),
            expected
        );
    }

    for library in [hidden_library, allowed_library] {
        store.delete_library(library.id).await.unwrap();
    }
    for user in [viewer.user_id, other.id, outsider.user_id, admin.user_id] {
        store.delete_user(user).await.unwrap();
    }
}
