// SPDX-License-Identifier: AGPL-3.0-only
//
// NoFlex with none of the usual providers: no TMDB, TheTVDB or IMDb plugin,
// only a catalogue in a namespace no core code knows (`examplecat`) and the
// acquisition fixture. Requests, joining, availability, kept posters, the
// season picker's data, watchlists, matching, people and markers must all
// work through it, and a request whose service is gone must find another.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use noflex_core::{
    ExternalId, ExternalIdView, IdScope, IdSubject, LibraryId, MetadataStatus, UserId, UserRole,
    Vocabulary, WorkId, WorkKind,
};
use noflex_plugin_host::{
    EngineConfig, MetadataService, PluginId, PluginRegistry, build_engine,
    catalog::{Catalog, CatalogDetails, ImageRef},
    metadata_service::AutoIdentify,
    requests::{
        NewRequest, NewWatchlistItem, RequestService,
        lifecycle::{
            Availability, season_availability, season_target, season_targets, series_availability,
        },
    },
    segment_providers::{SegmentFetchError, SegmentProviders, SegmentSettings},
};
use noflex_storage::{
    Storage,
    domain::{Edition, Library, LibraryKind, User, Work},
    query::ListWorksQuery,
    requests::{RequestOrigin, RequestStatus},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

const CATALOGUE: &str = "examplecat-fixture";
const ACQUISITION: &str = "fixture-acquisition";

fn cat(value: &str) -> ExternalId {
    ExternalId::new("examplecat", value)
}

struct World {
    storage: Arc<dyn Storage>,
    registry: Arc<PluginRegistry>,
    metadata: Arc<MetadataService>,
    requests: RequestService,
    library: LibraryId,
    images: tempfile::TempDir,
    _dir: tempfile::TempDir,
}

/// `None` when the fixtures can't be built here.
async fn world() -> Option<World> {
    let catalogue = crate::fixtures::wasm("examplecat")?;
    let acquisition = crate::fixtures::wasm("acquisition")?;
    let dir = tempfile::tempdir().expect("dir");
    let images = tempfile::tempdir().expect("images");
    let store = TursoStore::open(dir.path().join("independence.db"))
        .await
        .expect("store");
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = Arc::new(store);
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = Arc::new(
        PluginRegistry::new(engine)
            .expect("registry")
            .with_storage(storage.clone()),
    );
    registry.load_from(&catalogue).expect("load the catalogue");
    registry
        .load_from(&acquisition)
        .expect("load the acquisition fixture");
    registry
        .save_connection(
            &PluginId(ACQUISITION.into()),
            None,
            "Main",
            vec![("url".into(), Some("http://radarr.lan:7878".into()))],
            "test",
        )
        .await
        .expect("connection");
    // The provider an administrator once preferred is gone; the default
    // ranking takes over.
    let mut library = Library {
        id: LibraryId::new(),
        name: "Everything".into(),
        kind: LibraryKind::Mixed,
        paths: vec![dir.path().to_string_lossy().into_owned()],
        ..Default::default()
    };
    library.config.preferred_providers = vec!["tmdb".into()];
    storage.upsert_library(&library).await.expect("library");
    let metadata = Arc::new(
        MetadataService::new(registry.clone(), storage.clone())
            .with_image_dir(images.path().to_path_buf()),
    );
    let catalog = Arc::new(Catalog::new(metadata.clone()));
    let requests = RequestService::new(storage.clone(), metadata.clone(), catalog)
        .with_image_dir(Some(images.path().to_path_buf()));
    Some(World {
        storage,
        registry,
        metadata,
        requests,
        library: library.id,
        images,
        _dir: dir,
    })
}

impl World {
    async fn user(&self, name: &str, admin: bool) -> User {
        let user = User {
            id: UserId::new(),
            username: name.into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: admin,
            role: if admin {
                UserRole::Admin
            } else {
                UserRole::User
            },
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        self.storage.upsert_user(&user).await.expect("user");
        user
    }

    async fn work(
        &self,
        kind: WorkKind,
        title: &str,
        parent: Option<WorkId>,
        ids: Vec<ExternalId>,
        numbers: (Option<i32>, Option<i32>),
    ) -> Work {
        let now = OffsetDateTime::now_utc();
        let work = Work {
            id: WorkId::new(),
            kind,
            parent_id: parent,
            library_id: self.library,
            title: title.into(),
            sort_title: title.to_lowercase(),
            year: None,
            release_date: None,
            overview: None,
            tagline: None,
            original_title: None,
            community_rating: None,
            external_ids: ids,
            parent_index: numbers.0,
            index_number: numbers.1,
            index_end: None,
            metadata_status: MetadataStatus::Unconfirmed,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: Some(format!("fs:{title}:{}", WorkId::new())),
            added_at: now,
            updated_at: now,
        };
        self.storage.upsert_work(&work).await.expect("work");
        work
    }

    /// A series carrying `ids`, with season `s`'s episodes `episodes[s - 1]`,
    /// filed as the scanner files them: each under its season, not the
    /// series.
    async fn series(&self, ids: Vec<ExternalId>, episodes: &[&[i32]]) -> Work {
        let series = self
            .work(WorkKind::Series, "Rings", None, ids, (None, None))
            .await;
        for (index, numbers) in episodes.iter().enumerate() {
            let season_number = i32::try_from(index).expect("few seasons") + 1;
            self.episodes(&series, season_number, numbers).await;
        }
        series
    }

    /// `episodes` of `series`' season `season`, under that season's work,
    /// which is made when it isn't there yet.
    async fn episodes(&self, series: &Work, season: i32, episodes: &[i32]) {
        let seasons = self
            .storage
            .list_works(&ListWorksQuery {
                parent: Some(series.id),
                kinds: vec![WorkKind::Season],
                limit: 100,
                ..Default::default()
            })
            .await
            .expect("seasons");
        let parent = match seasons
            .items
            .into_iter()
            .find(|s| s.index_number == Some(season))
        {
            Some(existing) => existing,
            None => {
                self.work(
                    WorkKind::Season,
                    &format!("Season {season}"),
                    Some(series.id),
                    vec![],
                    (None, Some(season)),
                )
                .await
            }
        };
        for episode in episodes {
            self.work(
                WorkKind::Episode,
                &format!("Episode {episode}"),
                Some(parent.id),
                vec![],
                (Some(season), Some(*episode)),
            )
            .await;
        }
    }

    /// A series carrying `ids` with a season 1 holding episode 1, as the
    /// scanner nests them; returns the series and the episode.
    async fn nested(&self, ids: Vec<ExternalId>) -> (Work, Work) {
        let series = self
            .work(WorkKind::Series, "Rings", None, ids, (None, None))
            .await;
        let season = self
            .work(
                WorkKind::Season,
                "Season 1",
                Some(series.id),
                vec![],
                (None, Some(1)),
            )
            .await;
        let episode = self
            .work(
                WorkKind::Episode,
                "Episode 1",
                Some(season.id),
                vec![],
                (Some(1), Some(1)),
            )
            .await;
        (series, episode)
    }

    fn poster(value: &str) -> ImageRef {
        ImageRef {
            provider: CATALOGUE.into(),
            handle: format!("poster:{value}"),
        }
    }
}

fn request(kind: WorkKind, ids: Vec<ExternalId>, title: &str) -> NewRequest {
    NewRequest {
        kind: Some(kind),
        external_ids: ids,
        title: title.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_title_named_only_by_an_unknown_provider_is_requested_joined_and_kept() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let viewer = w.user("viewer", false).await;
    let friend = w.user("friend", false).await;
    let admin = w.user("admin", true).await;

    // No title given: the catalogue names it, and its poster is kept.
    let (made, joined) = w
        .requests
        .create(
            &viewer,
            NewRequest {
                poster: Some(World::poster("film/orbit")),
                ..request(WorkKind::Movie, vec![cat("film/orbit")], "")
            },
        )
        .await
        .expect("requestable by its own namespace alone");
    assert!(!joined);
    assert_eq!(made.title, "Film orbit");
    let poster = made.poster.clone().expect("the poster is kept");
    let kept = w.requests.poster_path(&poster).expect("a kept poster");
    assert!(kept.starts_with(w.images.path()));
    assert!(
        std::fs::read(&kept)
            .expect("on disk")
            .starts_with(b"\x89PNG")
    );

    // Anyone naming it by any id it carries joins, whatever else they carry.
    let (also, joined) = w
        .requests
        .create(
            &friend,
            request(
                WorkKind::Movie,
                vec![ExternalId::new("othercat", "77"), cat("film/orbit")],
                "Orbit",
            ),
        )
        .await
        .expect("join");
    assert!(joined);
    assert_eq!(also.id, made.id);
    let (series, joined) = w
        .requests
        .create(
            &friend,
            request(WorkKind::Series, vec![cat("film/orbit")], "Orbit"),
        )
        .await
        .expect("a series of the same id is another title");
    assert!(!joined);
    assert_ne!(series.id, made.id);

    // Approved, it reaches the only service there is.
    w.requests
        .approve(&admin, made.id, None, None)
        .await
        .expect("approve");
    w.requests.reconcile_due().await;
    let handed = w.storage.get_media_request(made.id).await.unwrap().unwrap();
    assert_eq!(handed.plugin_id.as_deref(), Some(ACQUISITION));
    assert!(handed.upstream_ref.is_some(), "{handed:?}");

    // The library makes it available by the id it carries there.
    w.work(
        WorkKind::Movie,
        "Orbit",
        None,
        vec![cat("film/orbit")],
        (None, None),
    )
    .await;
    w.requests.reconcile_library().await;
    assert_eq!(
        w.storage
            .get_media_request(made.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        RequestStatus::Available
    );

    // Nothing to know it by is the only refusal.
    assert!(
        w.requests
            .create(&viewer, request(WorkKind::Movie, vec![], "Nameless"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_series_is_available_only_once_every_aired_episode_is_here() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let viewer = w.user("viewer", false).await;
    let series = w.series(vec![cat("show/rings")], &[&[1, 2, 3]]).await;

    let (r, _) = w
        .requests
        .create(
            &viewer,
            request(WorkKind::Series, vec![cat("show/rings")], "Rings"),
        )
        .await
        .expect("a series missing a season is requestable");
    assert_eq!(
        r.aired,
        [(1, 3), (2, 2)].into(),
        "kept with the request: season 2's last episode hasn't aired"
    );
    assert!(r.aired_checked_at.is_some());
    assert_eq!(
        w.requests.library_availability(&r).await.0,
        noflex_plugin_host::requests::lifecycle::Availability::Partial
    );

    // What the season picker lists, without TMDB.
    let (_, details) = w
        .requests
        .catalog()
        .details_by_any(WorkKind::Series, &r.external_ids, None)
        .await
        .expect("the catalogue knows it");
    assert_eq!(
        details.seasons.iter().map(|s| s.number).collect::<Vec<_>>(),
        [1, 2]
    );
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(local.get(&1).map(|e| e.len()), Some(3));

    w.episodes(&series, 2, &[1, 2]).await;
    assert_eq!(
        w.requests.library_availability(&r).await.0,
        noflex_plugin_host::requests::lifecycle::Availability::Full,
        "every aired episode is here"
    );

    // A series no provider can count is never whole, whatever's here.
    w.series(vec![cat("show/unlisted")], &[&[1, 2, 3, 4]]).await;
    let (unlisted, _) = w
        .requests
        .create(
            &viewer,
            request(WorkKind::Series, vec![cat("show/unlisted")], "Unlisted"),
        )
        .await
        .expect("requestable");
    assert!(unlisted.aired.is_empty());
    assert_eq!(
        w.requests.library_availability(&unlisted).await.0,
        noflex_plugin_host::requests::lifecycle::Availability::Partial
    );
}

/// Discover's marks, as `discoverTitle` and `discoverSeason` make them:
/// each listed season's, then the whole title's, against the aired counts
/// the provider gives or an open request for `ids` stored.
async fn marks(
    w: &World,
    details: &CatalogDetails,
    ids: &[ExternalId],
    local: &BTreeMap<u32, BTreeSet<u32>>,
) -> (Vec<(u32, Availability)>, Availability) {
    let stored = w.requests.stored_aired(ids).await;
    let seasons = details
        .seasons
        .iter()
        .map(|s| {
            let have = local.get(&s.number).map_or(0, BTreeSet::len);
            let target = season_target(s.aired, stored.get(&s.number).copied(), s.episode_count);
            (s.number, season_availability(have, target))
        })
        .collect();
    let targets = season_targets(&details.seasons, &stored);
    (seasons, series_availability(&[], local, &targets))
}

#[tokio::test]
async fn discover_marks_seasons_by_the_episodes_filed_under_them() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    use Availability::{Full, Partial};
    let viewer = w.user("viewer", false).await;
    // The library knows the series only by an id in a namespace the
    // catalogue doesn't report; the client names it by both.
    let other = ExternalId::new("othercat", "7");
    let series = w.series(vec![other.clone()], &[&[1, 2]]).await;
    let ids = vec![other.clone(), cat("show/long")];

    let (_, details) = w
        .requests
        .catalog()
        .details_by_any(WorkKind::Series, &ids, None)
        .await
        .expect("the catalogue knows it");
    assert_eq!(
        w.requests
            .library_work(WorkKind::Series, &details.item.external_ids)
            .await,
        None,
        "not by the catalogue's own id"
    );
    assert_eq!(
        w.requests.library_work(WorkKind::Series, &ids).await,
        Some(series.id),
        "by any id the client names it by"
    );
    let season = w
        .requests
        .catalog()
        .season(&cat("show/long"), 1, None)
        .await
        .expect("season 1");
    assert_eq!((season.episode_count, season.episodes.len()), (7, 7));

    // Two of season 1's seven: part of it, and part of the title.
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(local, BTreeMap::from([(1, BTreeSet::from([1, 2]))]));
    assert_eq!(
        marks(&w, &details, &ids, &local).await,
        (
            vec![
                (0, Availability::None),
                (1, Partial),
                (2, Availability::None)
            ],
            Partial
        )
    );
    let (r, _) = w
        .requests
        .create(&viewer, request(WorkKind::Series, ids.clone(), "Long"))
        .await
        .expect("requestable while partly here");
    assert_eq!(r.aired, [(1, 7)].into(), "nothing counts season 2");
    assert_eq!(w.requests.library_availability(&r).await.0, Partial);

    // Specials are marked but never hold the title back; season 2 has
    // nothing counted and nothing here, so nothing is missing from it.
    w.episodes(&series, 0, &[1]).await;
    w.episodes(&series, 1, &[3, 4, 5, 6, 7]).await;
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(
        marks(&w, &details, &ids, &local).await,
        (vec![(0, Full), (1, Full), (2, Availability::None)], Full)
    );
    assert_eq!(w.requests.library_availability(&r).await.0, Full);

    // A season nothing counts is never whole, whatever's here.
    w.episodes(&series, 2, &[1]).await;
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(
        marks(&w, &details, &ids, &local).await,
        (vec![(0, Full), (1, Full), (2, Partial)], Partial)
    );
    assert_eq!(w.requests.library_availability(&r).await.0, Partial);
}

#[tokio::test]
async fn a_season_part_aired_is_whole_once_its_aired_episodes_are_here() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    use Availability::{Full, Partial};
    let viewer = w.user("viewer", false).await;
    // Season 2's third episode hasn't aired. A client knows the series only
    // by an id the catalogue can't answer; the library knows it by the
    // catalogue's too.
    let other = ExternalId::new("othercat", "9");
    let series = w
        .series(vec![other.clone(), cat("show/rings")], &[&[1, 2, 3], &[1]])
        .await;
    let given = vec![other.clone()];
    assert!(
        w.requests
            .catalog()
            .details_by_any(WorkKind::Series, &given, None)
            .await
            .is_err()
    );
    let ids = w.requests.with_library_ids(WorkKind::Series, &given).await;
    assert_eq!(
        ids,
        [other.clone(), cat("show/rings")],
        "the library's ids join"
    );

    // Details count each season's aired episodes.
    let (_, details) = w
        .requests
        .catalog()
        .details_by_any(WorkKind::Series, &ids, None)
        .await
        .expect("found through the library's id");
    assert_eq!(
        details
            .seasons
            .iter()
            .map(|s| (s.episode_count, s.aired))
            .collect::<Vec<_>>(),
        [(3, Some(3)), (3, Some(2))]
    );
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(
        marks(&w, &details, &ids, &local).await,
        (vec![(1, Full), (2, Partial)], Partial)
    );
    assert!(w.requests.stored_aired(&given).await.is_empty());
    let (r, _) = w
        .requests
        .create(&viewer, request(WorkKind::Series, ids.clone(), "Rings"))
        .await
        .expect("requestable while an aired episode is missing");
    assert_eq!(r.aired, [(1, 3), (2, 2)].into());

    // The second of season 2's two aired episodes arrives: whole, though
    // a third is listed.
    w.episodes(&series, 2, &[2]).await;
    let local = w.requests.local_episodes(series.id).await;
    assert_eq!(
        marks(&w, &details, &ids, &local).await,
        (vec![(1, Full), (2, Full)], Full),
        "every aired episode is here"
    );
    assert_eq!(w.requests.library_availability(&r).await.0, Full);

    // A season by itself counts its episodes' air dates.
    let season = w
        .requests
        .catalog()
        .season(&cat("show/rings"), 2, None)
        .await
        .expect("season 2");
    assert_eq!((season.episode_count, season.aired), (3, Some(2)));
    assert_eq!(
        season_availability(2, season_target(season.aired, None, season.episode_count)),
        Full
    );

    // With no aired count from the provider, a request's stored one stands
    // in, found by any id it carries; with neither, every listed episode
    // is needed.
    let stored = w.requests.stored_aired(&given).await;
    assert_eq!(stored, r.aired);
    assert_eq!(
        season_availability(2, season_target(None, stored.get(&2).copied(), 3)),
        Full
    );
    assert_eq!(
        season_availability(2, season_target(None, None, 3)),
        Partial
    );
}

#[tokio::test]
async fn a_watchlist_keeps_a_title_under_one_key_whatever_names_it() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let viewer = w.user("viewer", false).await;
    let added = |ids: Vec<ExternalId>| NewWatchlistItem {
        kind: WorkKind::Movie,
        external_ids: ids,
        title: "Orbit".into(),
        year: Some(2020),
        poster: Some(World::poster("film/orbit")),
    };
    let first = w
        .requests
        .add_to_watchlist(viewer.id, added(vec![cat("film/orbit")]))
        .await
        .expect("add");
    assert!(first.poster.is_some(), "its poster is kept");
    let again = w
        .requests
        .add_to_watchlist(
            viewer.id,
            added(vec![ExternalId::new("othercat", "77"), cat("film/orbit")]),
        )
        .await
        .expect("add again");
    assert_eq!(again.key, first.key, "the same title, the same item");
    assert_eq!(w.storage.watchlist(viewer.id).await.unwrap().len(), 1);
    assert!(
        w.storage
            .watchlist_item_matching(
                viewer.id,
                WorkKind::Movie,
                &[ExternalId::new("othercat", "77")]
            )
            .await
            .unwrap()
            .is_some(),
        "it learnt the other id"
    );
}

#[tokio::test]
async fn library_works_match_rematch_and_describe_people_through_any_provider() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let film = w
        .work(WorkKind::Movie, "Orbit", None, vec![], (None, None))
        .await;
    let AutoIdentify::Matched { provider, work } =
        w.metadata.auto_identify(film.id).await.expect("identify")
    else {
        panic!("Orbit should match");
    };
    assert_eq!(provider.0, CATALOGUE);
    assert_eq!(work.external_ids, [cat("film/orbit")]);
    assert_eq!(work.community_rating, None, "no source ranked yet");

    // Episodes match through their series' ids, whoever issued them.
    let (series, episode) = w.nested(vec![]).await;
    assert!(matches!(
        w.metadata.auto_identify(series.id).await.expect("series"),
        AutoIdentify::Matched { .. }
    ));
    let AutoIdentify::Matched { work: matched, .. } =
        w.metadata.auto_identify(episode.id).await.expect("episode")
    else {
        panic!("the episode should match through its series");
    };
    assert_eq!(matched.external_ids, [cat("show/rings/s/1/e/1")]);

    // Confirmed by a provider that's gone: taken over by the ids it has.
    let mut orphan = w
        .work(
            WorkKind::Movie,
            "Lost",
            None,
            vec![cat("film/lost")],
            (None, None),
        )
        .await;
    orphan.metadata_status = MetadataStatus::Confirmed;
    orphan.metadata_provider = Some("tmdb".into());
    w.storage.upsert_work(&orphan).await.unwrap();
    assert!(w.metadata.needs_match(&orphan));
    let AutoIdentify::Matched { provider, work } =
        w.metadata.auto_identify(orphan.id).await.expect("rematch")
    else {
        panic!("a work whose provider is gone is matched again");
    };
    assert_eq!(provider.0, CATALOGUE);
    assert_eq!(work.title, "Film lost");
    assert!(!w.metadata.needs_match(&work));

    // What the catalogue said of the person it credited is kept with them.
    let ada = w
        .storage
        .tag_by_slug("person", "ada-example")
        .await
        .unwrap()
        .expect("credited");
    let described = crate::dispatcher::poll_until("Ada's details", || {
        let storage = w.storage.clone();
        async move {
            let tag = storage.get_tag(ada.id).await.ok()??;
            tag.metadata
                .0
                .get("biography")
                .is_some()
                .then_some(tag.metadata.0)
        }
    })
    .await;
    assert_eq!(described["born"], "1970-01-02");
    assert_eq!(described["birthplace"], "Exampleton");

    // Its namespace is shown as its manifest describes it.
    let vocabulary: &dyn Vocabulary = w.registry.as_ref();
    let shown = ExternalIdView::new(
        &cat("film/orbit"),
        IdSubject::Work(WorkKind::Movie),
        Some(vocabulary),
    );
    assert_eq!(shown.label, "Example Catalogue");
    assert_eq!(
        shown.url.as_deref(),
        Some("https://catalogue.example/film/orbit")
    );
    assert_eq!(
        noflex_core::external_id::scope_of(Some(vocabulary), "examplecat-print"),
        IdScope::Edition
    );
    assert_eq!(w.registry.ranked_rating_sources(), ["examplecat"]);
}

#[tokio::test]
async fn markers_come_from_whichever_provider_knows_the_ids() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let (_, episode) = w.nested(vec![cat("show/rings")]).await;
    let edition = w
        .storage
        .upsert_edition(&Edition {
            id: noflex_core::EditionId::new(),
            work_id: episode.id,
            name: "Default".into(),
            runtime_ms: Some(1_500_000),
            chapters: vec![],
            chapters_source: Default::default(),
        })
        .await
        .expect("edition");
    let fetched = SegmentProviders::new(w.storage.clone(), w.metadata.clone())
        .fetch(edition, &SegmentSettings::default())
        .await
        .expect("fetch");
    assert_eq!(fetched.provider.as_deref(), Some(CATALOGUE));
    assert_eq!(fetched.provider_name.as_deref(), Some("Example Catalogue"));
}

#[tokio::test]
async fn markers_wait_for_a_new_title_to_be_matched() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let indexing = w.metadata.indexing().clone();
    indexing.scan_started(w.library, OffsetDateTime::now_utc());
    let (_, episode) = w.nested(vec![cat("show/rings")]).await;
    let edition = w
        .storage
        .upsert_edition(&Edition {
            id: noflex_core::EditionId::new(),
            work_id: episode.id,
            name: "Default".into(),
            runtime_ms: Some(1_500_000),
            chapters: vec![],
            chapters_source: Default::default(),
        })
        .await
        .expect("edition");
    let providers = SegmentProviders::new(w.storage.clone(), w.metadata.clone());

    // Still being added, it isn't asked about, and stays due.
    let waiting = providers.fetch(edition, &SegmentSettings::default()).await;
    assert!(
        matches!(waiting, Err(SegmentFetchError::Matching)),
        "{waiting:?}"
    );
    assert_eq!(w.storage.segment_fetch(edition).await.expect("fetch"), None);
    let due = w
        .storage
        .editions_due_for_segment_fetch(OffsetDateTime::now_utc(), 100)
        .await
        .expect("due");
    assert!(due.contains(&edition));

    indexing.scan_finished(w.library);
    let fetched = providers
        .fetch(edition, &SegmentSettings::default())
        .await
        .expect("fetch");
    assert_eq!(fetched.provider.as_deref(), Some(CATALOGUE));
}

#[tokio::test]
async fn a_request_whose_service_is_gone_finds_another_and_stays_decidable() {
    let Some(w) = world().await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let viewer = w.user("viewer", false).await;
    let admin = w.user("admin", true).await;

    // Handed to a service that's since been removed: routed afresh.
    let (r, _) = w
        .requests
        .create(&viewer, request(WorkKind::Movie, vec![cat("film/a")], "A"))
        .await
        .unwrap();
    let mut gone = w.storage.get_media_request(r.id).await.unwrap().unwrap();
    gone.status = RequestStatus::Approved;
    gone.plugin_id = Some("removed-service".into());
    gone.connection_id = Some("main".into());
    gone.next_sync_at = Some(OffsetDateTime::now_utc());
    w.storage.upsert_media_request(&gone).await.unwrap();
    w.requests.reconcile_due().await;
    let rerouted = w.storage.get_media_request(r.id).await.unwrap().unwrap();
    assert_eq!(rerouted.plugin_id.as_deref(), Some(ACQUISITION));
    assert!(rerouted.upstream_ref.is_some(), "{rerouted:?}");

    // Asked for in a service that's gone: approved and rejected here.
    let mut mirrored = Vec::new();
    for value in ["film/b", "film/c"] {
        let (r, _) = w
            .requests
            .create(&viewer, request(WorkKind::Movie, vec![cat(value)], value))
            .await
            .unwrap();
        let mut r = w.storage.get_media_request(r.id).await.unwrap().unwrap();
        r.origin = RequestOrigin::Upstream;
        r.plugin_id = Some("removed-service".into());
        r.connection_id = Some("main".into());
        r.upstream_ref = Some(format!("req/{value}"));
        w.storage.upsert_media_request(&r).await.unwrap();
        mirrored.push(r.id);
    }
    let approved = w
        .requests
        .approve(&admin, mirrored[0], None, None)
        .await
        .expect("approved without its service");
    assert_eq!(approved.status, RequestStatus::Approved);
    assert_eq!(approved.origin, RequestOrigin::Noflex);
    w.requests.reconcile_due().await;
    assert_eq!(
        w.storage
            .get_media_request(mirrored[0])
            .await
            .unwrap()
            .unwrap()
            .plugin_id
            .as_deref(),
        Some(ACQUISITION)
    );
    let rejected = w
        .requests
        .reject(&admin, mirrored[1], Some("No".into()))
        .await
        .expect("rejected without its service");
    assert_eq!(rejected.status, RequestStatus::Rejected);
}
