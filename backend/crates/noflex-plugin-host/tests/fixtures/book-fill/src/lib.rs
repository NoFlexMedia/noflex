// SPDX-License-Identifier: AGPL-3.0-only
//
// Test-fixture plugin for filling in what a book's match left empty: a
// metadata provider whose manifest says `enrich`, standing in for a series
// catalogue. It never matches by search, and answers only:
//
// - `isbn:9780000000002` (or its own `examplebook:work-1`): "Filled
//   overview" credited to "Fill Encyclopedia" (with a license link no client
//   may follow), year 1999, first published 1999-05-01, genre "Filled genre",
//   series "Example Saga" #2, author "Filler Author", the ids
//   `examplebook:work-1` and `exampleother:linked`, rated 4/5 as
//   `examplebook`, and an edition published by "Fill Press", 321 pages, in
//   English, with two chapters timed for a 60 s recording.
// - `exampleother:linked`: the same, so a test can show ids passed along.
//
// Everything else is `not-found`.

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    world: "metadata-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::{background, metadata};
use noflex::plugin::types::{
    BookDetails, BookSeries, ChapterMark, ExternalId, MetadataPerson, PluginError, Rating,
    TextSource, WorkKind,
};

struct Fixture;

fn id(namespace: &str, value: &str) -> ExternalId {
    ExternalId {
        namespace: namespace.into(),
        value: value.into(),
    }
}

fn known(external: &ExternalId) -> bool {
    matches!(
        (external.namespace.as_str(), external.value.as_str()),
        ("isbn", "9780000000002") | ("examplebook", "work-1") | ("exampleother", "linked")
    )
}

impl metadata::Guest for Fixture {
    fn attribution() -> Option<metadata::ProviderAttribution> {
        Some(metadata::ProviderAttribution {
            text: "Series from the fill fixture.".into(),
            url: None,
            logo: None,
        })
    }

    fn supports(kind: WorkKind) -> bool {
        matches!(kind, WorkKind::Book | WorkKind::AudioBook)
    }

    async fn search(
        _query: metadata::SearchQuery,
    ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
        Ok(Vec::new())
    }

    async fn fetch(external: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
        if !known(&external) {
            return Err(PluginError::NotFound);
        }
        Ok(metadata::MetadataPayload {
            album_type: None,
            overview_source: Some(TextSource {
                name: "Fill Encyclopedia".into(),
                url: Some("https://fill.example/wiki/Filled".into()),
                license: Some("CC BY-SA 4.0".into()),
                license_url: Some("javascript:alert(1)".into()),
            }),
            external_ids: vec![
                id("examplebook", "work-1"),
                id("exampleother", "linked"),
                id("isbn", "9780000000002"),
            ],
            title: "Filled Title".into(),
            sort_title: None,
            original_title: None,
            year: Some(1999),
            release_date: None,
            overview: Some("Filled overview".into()),
            tagline: None,
            runtime_ms: None,
            genres: vec!["Filled genre".into()],
            studios: Vec::new(),
            people: vec![MetadataPerson {
                name: "Filler Author".into(),
                role: Some("Author".into()),
                character: None,
                external_ids: Vec::new(),
                biography: None,
                born: None,
                died: None,
                birthplace: None,
            }],
            images: Vec::new(),
            rating: None,
            ratings: vec![Rating {
                source: "examplebook".into(),
                value: 4.0,
                scale: 5.0,
                votes: Some(10),
            }],
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: None,
                series: vec![BookSeries {
                    name: "Example Saga".into(),
                    position: Some("2".into()),
                    external_ids: Vec::new(),
                }],
                publisher: Some("Fill Press".into()),
                imprint: None,
                language: Some("en".into()),
                original_publication_date: Some("1999-05-01".into()),
                edition_title: None,
                page_count: Some(321),
                abridged: None,
                dramatized: false,
                chapters: vec![
                    ChapterMark {
                        title: "Opening".into(),
                        start_ms: 0,
                        length_ms: 30_000,
                    },
                    ChapterMark {
                        title: "Closing".into(),
                        start_ms: 30_000,
                        length_ms: 30_000,
                    },
                ],
                chapters_runtime_ms: Some(60_000),
                chapters_lead_in_ms: None,
                chapters_lead_out_ms: None,
            }),
        })
    }

    async fn fetch_children(
        _parent: ExternalId,
        _parent_work: metadata::WorkId,
    ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
        Ok(Vec::new())
    }

    async fn fetch_person(_id: ExternalId) -> Result<MetadataPerson, PluginError> {
        Err(PluginError::NotFound)
    }
}

impl background::Guest for Fixture {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Err(background::PluginError::BadInput(format!(
            "unknown task `{task}`"
        )))
    }
}

export!(Fixture);
