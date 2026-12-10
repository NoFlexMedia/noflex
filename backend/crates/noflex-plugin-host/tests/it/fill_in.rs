// SPDX-License-Identifier: AGPL-3.0-only
//
// Filling in what a book's match left empty, against the `book-fill` fixture
// (see its header): a provider whose manifest says `enrich`, asked after the
// match by the ids the work carries. The work is matched by a provider that
// isn't loaded, so only what fills in can change it.

use std::sync::Arc;

use noflex_core::{
    EditionId, ExternalId, LibraryId, MetadataStatus, TagTarget, WorkField, WorkId, WorkKind,
};
use noflex_plugin_host::{
    EngineConfig, FillIn, MetadataService, MetadataWorker, PluginRegistry, build_engine,
};
use noflex_storage::{
    Storage,
    domain::{
        ChaptersSource, Edition, EditionBook, Library, LibraryConfig, LibraryKind,
        PUBLISHER_TAG_NAMESPACE, ProviderTag, SERIES_TAG_NAMESPACE, Work, WorkFill,
    },
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

const FILL: &str = "book-fill-fixture";
const MATCHED_BY: &str = "gone-provider";
const KNOWN_ISBN: &str = "9780000000002";
const UNKNOWN_ISBN: &str = "9780000000019";

struct Harness {
    storage: Arc<dyn Storage>,
    service: MetadataService,
    work: Work,
    edition: EditionId,
}

impl Harness {
    /// A book matched by [`MATCHED_BY`], with its year, a genre and its
    /// edition's publisher from that match, its release date locked, and
    /// one edition carrying `isbn`. `None` when the fixture can't be built.
    async fn new(isbn: &str) -> Option<Self> {
        let store = TursoStore::open_temp().await.expect("store");
        store.migrate().await.expect("migrate");
        let storage: Arc<dyn Storage> = Arc::new(store);
        let engine = build_engine(&EngineConfig::default()).expect("engine");
        let registry = Arc::new(
            PluginRegistry::new(engine)
                .expect("registry")
                .with_storage(storage.clone()),
        );
        registry
            .load_from(&crate::fixtures::wasm("book-fill")?)
            .expect("load fixture");
        let library = Library {
            id: LibraryId::new(),
            name: "Books".into(),
            kind: LibraryKind::Books,
            paths: vec!["/srv/books".into()],
            config: LibraryConfig::default(),
        };
        storage.upsert_library(&library).await.expect("library");
        let now = OffsetDateTime::now_utc();
        let work = Work {
            id: WorkId::new(),
            kind: WorkKind::Book,
            parent_id: None,
            library_id: library.id,
            title: "Matched Title".into(),
            sort_title: "matched title".into(),
            year: Some(2001),
            release_date: None,
            overview: None,
            tagline: None,
            original_title: None,
            community_rating: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Confirmed,
            locked_fields: vec![WorkField::ReleaseDate],
            metadata_provider: Some(MATCHED_BY.into()),
            scan_key: Some("fs:book".into()),
            added_at: now,
            updated_at: now,
        };
        storage.upsert_work(&work).await.expect("work");
        storage
            .replace_provider_tags(
                TagTarget::Work(work.id),
                &format!("provider:{MATCHED_BY}"),
                &[
                    ProviderTag {
                        namespace: "genre".into(),
                        slug: "matched-genre".into(),
                        display: "Matched genre".into(),
                        metadata: serde_json::json!({}),
                        assignment: serde_json::json!({}),
                    },
                    ProviderTag {
                        namespace: PUBLISHER_TAG_NAMESPACE.into(),
                        slug: "matched-press".into(),
                        display: "Matched Press".into(),
                        metadata: serde_json::json!({}),
                        assignment: serde_json::json!({}),
                    },
                ],
                noflex_metadata::merge_tag_metadata,
            )
            .await
            .expect("matched tags");
        let edition = Edition {
            id: EditionId::new(),
            work_id: work.id,
            name: "Default".into(),
            runtime_ms: None,
            chapters: vec![],
            chapters_source: ChaptersSource::File,
        };
        storage.upsert_edition(&edition).await.expect("edition");
        storage
            .set_edition_book(
                edition.id,
                &EditionBook {
                    publisher: Some("Matched Press".into()),
                    isbn: Some(isbn.into()),
                    ..Default::default()
                },
            )
            .await
            .expect("edition book");
        Some(Self {
            service: MetadataService::new(registry, storage.clone()),
            storage,
            work,
            edition: edition.id,
        })
    }

    async fn work(&self) -> Work {
        self.storage
            .get_work(self.work.id)
            .await
            .expect("work")
            .expect("present")
    }

    /// Every tag on the work as `(namespace, display, source)`, sorted.
    async fn tags(&self) -> Vec<(String, String, String)> {
        let mut tags: Vec<_> = self
            .storage
            .tag_assignments_for_target(TagTarget::Work(self.work.id))
            .await
            .expect("tags")
            .into_iter()
            .map(|a| (a.tag.namespace, a.tag.display, a.source))
            .collect();
        tags.sort();
        tags
    }

    async fn book(&self) -> EditionBook {
        self.storage
            .edition_book(self.edition)
            .await
            .expect("edition book")
            .expect("present")
    }

    async fn fills(&self) -> Vec<(String, String)> {
        self.storage
            .work_fills(self.work.id)
            .await
            .expect("fills")
            .into_iter()
            .map(|f| (f.field, f.provider))
            .collect()
    }

    fn page_count(&self) -> String {
        format!("edition/{}/page_count", self.edition)
    }

    fn language(&self) -> String {
        format!("edition/{}/language", self.edition)
    }
}

macro_rules! harness {
    ($isbn:expr) => {
        match Harness::new($isbn).await {
            Some(h) => h,
            None => {
                eprintln!("skipping: could not build the fixture plugins");
                return;
            }
        }
    };
}

fn tag(namespace: &str, display: &str, source: &str) -> (String, String, String) {
    (namespace.into(), display.into(), source.into())
}

fn fill(field: &str, provider: &str) -> (String, String) {
    (field.into(), provider.into())
}

#[tokio::test]
async fn a_fill_writes_only_what_the_match_left_empty_and_unlocked() {
    let h = harness!(KNOWN_ISBN);
    assert_eq!(
        h.service.fill_in(h.work.id).await.expect("fill in"),
        FillIn::Filled(1)
    );

    let work = h.work().await;
    assert_eq!(work.overview.as_deref(), Some("Filled overview"));
    assert_eq!(
        h.storage
            .work_overview_source(work.id)
            .await
            .expect("source"),
        Some(noflex_core::providers::TextSource {
            name: "Fill Encyclopedia".into(),
            url: Some("https://fill.example/wiki/Filled".into()),
            license: Some("CC BY-SA 4.0".into()),
            license_url: None,
        }),
        "the overview is credited, and only a web link is kept"
    );
    assert_eq!(work.title, "Matched Title", "the match's own fields stay");
    assert_eq!(work.year, Some(2001));
    assert_eq!(work.release_date, None, "a locked field is never filled");
    assert_eq!(work.metadata_provider.as_deref(), Some(MATCHED_BY));
    for id in [("examplebook", "work-1"), ("exampleother", "linked")] {
        assert!(
            work.external_ids.contains(&ExternalId::new(id.0, id.1)),
            "{id:?} in {:?}",
            work.external_ids
        );
    }

    let source = format!("provider:{FILL}");
    assert_eq!(
        h.tags().await,
        [
            tag("genre", "Matched genre", &format!("provider:{MATCHED_BY}")),
            tag("person", "Filler Author", &source),
            tag(
                PUBLISHER_TAG_NAMESPACE,
                "Matched Press",
                &format!("provider:{MATCHED_BY}")
            ),
            tag(SERIES_TAG_NAMESPACE, "Example Saga", &source),
        ],
        "the match's genres stay whole; empty namespaces are filled"
    );

    let book = h.book().await;
    assert_eq!(book.publisher.as_deref(), Some("Matched Press"));
    assert_eq!(book.page_count, Some(321));
    assert_eq!(book.language.as_deref(), Some("en"));

    let mut fills = h.fills().await;
    fills.sort();
    let mut expected = vec![
        fill(&h.language(), FILL),
        fill(&h.page_count(), FILL),
        fill("overview", FILL),
    ];
    expected.sort();
    assert_eq!(fills, expected);
    let ratings = h.storage.work_ratings(h.work.id).await.expect("ratings");
    assert_eq!(ratings[0].provider, FILL);
}

#[tokio::test]
async fn a_rerun_replaces_only_the_providers_own_contributions() {
    let h = harness!(KNOWN_ISBN);
    h.service.fill_in(h.work.id).await.expect("first fill");

    // What it filled before has since gone stale, and another provider
    // filled the original title.
    let mut work = h.work().await;
    work.overview = Some("Stale overview".into());
    work.original_title = Some("Someone else's".into());
    h.storage.upsert_work(&work).await.expect("work");
    let mut fills = h.storage.work_fills(work.id).await.expect("fills");
    fills.push(WorkFill {
        field: "original_title".into(),
        provider: "other-filler".into(),
    });
    h.storage
        .replace_work_fills(work.id, &fills)
        .await
        .expect("fills");
    h.storage
        .replace_provider_tags(
            TagTarget::Work(work.id),
            &format!("provider:{FILL}"),
            &[ProviderTag {
                namespace: "keyword".into(),
                slug: "stale".into(),
                display: "Stale".into(),
                metadata: serde_json::json!({}),
                assignment: serde_json::json!({}),
            }],
            noflex_metadata::merge_tag_metadata,
        )
        .await
        .expect("stale tag");

    h.service.fill_in(work.id).await.expect("second fill");
    let work = h.work().await;
    assert_eq!(work.overview.as_deref(), Some("Filled overview"));
    assert_eq!(work.original_title.as_deref(), Some("Someone else's"));
    assert!(
        !h.tags().await.iter().any(|(ns, _, _)| ns == "keyword"),
        "its own tag the answer no longer names goes"
    );
    assert!(
        h.fills()
            .await
            .contains(&fill("original_title", "other-filler"))
    );

    // The book's id changes to one the provider doesn't know: it takes back
    // everything it filled, and leaves the rest.
    let mut book = h.book().await;
    book.isbn = Some(UNKNOWN_ISBN.into());
    h.storage
        .set_edition_book(h.edition, &book)
        .await
        .expect("book");
    let mut work = h.work().await;
    work.external_ids.clear();
    h.storage.upsert_work(&work).await.expect("work");
    assert_eq!(
        h.service.fill_in(work.id).await.expect("third fill"),
        FillIn::Filled(0)
    );
    let work = h.work().await;
    assert_eq!(work.overview, None);
    assert_eq!(
        h.storage
            .work_overview_source(work.id)
            .await
            .expect("source"),
        None,
        "its credit goes with the overview"
    );
    assert_eq!(work.original_title.as_deref(), Some("Someone else's"));
    assert_eq!(work.year, Some(2001));
    assert_eq!(
        h.tags().await,
        [
            tag("genre", "Matched genre", &format!("provider:{MATCHED_BY}")),
            tag(
                PUBLISHER_TAG_NAMESPACE,
                "Matched Press",
                &format!("provider:{MATCHED_BY}")
            ),
        ]
    );
    let book = h.book().await;
    assert_eq!((book.page_count, book.language), (None, None));
    assert_eq!(book.publisher.as_deref(), Some("Matched Press"));
    assert_eq!(h.fills().await, [fill("original_title", "other-filler")]);
    assert!(
        h.storage
            .work_ratings(work.id)
            .await
            .expect("ratings")
            .is_empty()
    );
}

#[tokio::test]
async fn the_worker_fills_in_queued_works_and_empties_the_queue() {
    let h = harness!(KNOWN_ISBN);
    h.storage.queue_work_fill(h.work.id).await.expect("queue");
    let service = Arc::new(h.service);
    let report = MetadataWorker::new(service.clone()).run_sweep().await;
    assert_eq!(report.filled, 1);
    assert!(
        h.storage
            .queued_work_fills(10)
            .await
            .expect("queue")
            .is_empty()
    );
    let work = h.storage.get_work(h.work.id).await.expect("work");
    assert_eq!(
        work.and_then(|w| w.overview).as_deref(),
        Some("Filled overview")
    );
}

#[tokio::test]
async fn a_series_the_match_left_unnumbered_takes_the_fillers_position() {
    let h = harness!(KNOWN_ISBN);
    let matched = format!("provider:{MATCHED_BY}");
    h.storage
        .replace_provider_tags(
            TagTarget::Work(h.work.id),
            &matched,
            &[ProviderTag {
                namespace: SERIES_TAG_NAMESPACE.into(),
                slug: "example-saga".into(),
                display: "The Example Saga".into(),
                metadata: serde_json::json!({}),
                assignment: serde_json::json!({}),
            }],
            noflex_metadata::merge_tag_metadata,
        )
        .await
        .expect("unnumbered series");

    h.service.fill_in(h.work.id).await.expect("fill in");
    let series: Vec<_> = h
        .storage
        .tag_assignments_for_target(TagTarget::Work(h.work.id))
        .await
        .expect("tags")
        .into_iter()
        .filter(|a| a.tag.namespace == SERIES_TAG_NAMESPACE)
        .collect();
    assert_eq!(series.len(), 1, "the match's series stays the only one");
    assert_eq!(series[0].source, matched, "and stays the match's");
    assert_eq!(series[0].metadata.0["position"], "2");
    assert!(h.fills().await.contains(&fill(
        &format!("series/{}/position", series[0].tag.id),
        FILL
    )));
}
