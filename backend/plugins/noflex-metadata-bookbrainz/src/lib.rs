// SPDX-License-Identifier: AGPL-3.0-only
//
// BookBrainz works and editions — first-party WASM plugin.
//
// BookBrainz's catalogue is small, and its web service finds nothing by
// ISBN or title well enough to match on, so it answers by its own ids: those
// a book carries already, usually from Wikidata's cross-links. It's there
// for ids: it resolves them through the web service and passes on the work
// and edition ids and the other catalogues' ids BookBrainz links, with what
// else the service says (title, credits, unnumbered series, an edition's
// details). Request building and parsing live in `api` and `book`, testable
// off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` unused.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;
mod book;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `metadata-plugin` world plus WASI 0.3's monotonic clock,
    // whose async `wait-until` lets the pacer sleep without blocking the
    // instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:bookbrainz;

            world bookbrainz {
                include noflex:plugin/metadata-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:bookbrainz/bookbrainz",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, metadata};
    use noflex::plugin::{
        host_net,
        types::{BookDetails, BookSeries, ExternalId, MetadataPerson, PluginError, WorkKind},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Edition, Series, Work},
        book::Hints,
    };

    const TIMEOUT_MS: u32 = 15_000;
    /// A work in more series than this is in a universe's and its
    /// sub-series'.
    const MAX_SERIES: usize = 3;

    /// BookBrainz publishes no rate for its web service; MetaBrainz asks
    /// for one request a second at most on MusicBrainz's, so keep to that.
    /// Queue at most 30 s so a waiting fetch stays inside its deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 30_000_000_000));
    /// Answers by id: a search, the fetch after it and the enrichment of a
    /// book's other format ask the same.
    static PAYLOADS: Shared<TtlCache<(String, String), api::Payload>> =
        Shared::new(|| TtlCache::new(128, Duration::from_secs(3_600)));

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    async fn paced() -> Result<(), PluginError> {
        let now = now();
        let slot = PACER
            .with(|p| p.reserve(now))
            .map_err(PluginError::RateLimited)?;
        if slot > now {
            wasi::clocks::monotonic_clock::wait_until(slot).await;
        }
        Ok(())
    }

    async fn get(url: String) -> Result<Vec<u8>, PluginError> {
        paced().await?;
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: api::headers(),
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("bookbrainz request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            // The service answers an unknown BBID, or one of another entity
            // type, with 404 or 400.
            400 | 404 => Err(PluginError::NotFound),
            429 | 503 => {
                let secs = response
                    .headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case("retry-after"))
                    .and_then(|(_, v)| v.trim().parse().ok())
                    .unwrap_or(5);
                PACER.with(|p| p.back_off(now(), secs));
                Err(PluginError::RateLimited(secs))
            }
            status => Err(PluginError::Unavailable(format!(
                "bookbrainz answered {status}"
            ))),
        }
    }

    /// `get` for what only enriches an answer: anything but a rate limit is
    /// none of it.
    async fn optional(url: String) -> Result<Option<Vec<u8>>, PluginError> {
        match get(url).await {
            Ok(body) => Ok(Some(body)),
            Err(PluginError::RateLimited(secs)) => Err(PluginError::RateLimited(secs)),
            Err(_) => Ok(None),
        }
    }

    fn internal(e: String) -> PluginError {
        PluginError::Internal(e)
    }

    /// Everything but the work itself is optional: a sub-request that fails
    /// leaves that part out.
    async fn about(
        work: &Work,
    ) -> Result<(Vec<api::Person>, Vec<Series>, Vec<(&'static str, String)>), PluginError> {
        let people = optional(api::authors_of_work_url(&work.bbid))
            .await?
            .and_then(|b| api::parse_authors(&b).ok())
            .unwrap_or_default();
        let mut series = optional(api::series_of_work_url(&work.bbid))
            .await?
            .and_then(|b| api::parse_series_of_work(&b).ok())
            .unwrap_or_default();
        series.truncate(MAX_SERIES);
        let ids = optional(api::work_identifiers_url(&work.bbid))
            .await?
            .and_then(|b| api::parse_work_identifiers(&b).ok())
            .unwrap_or_default();
        Ok((people, series, ids))
    }

    async fn work(bbid: &str) -> Result<Work, PluginError> {
        api::parse_work(&get(api::work_url(bbid)).await?)
            .map_err(internal)?
            .ok_or(PluginError::NotFound)
    }

    async fn edition(
        bbid: &str,
    ) -> Result<(Work, Edition, Vec<(&'static str, String)>), PluginError> {
        let edition = api::parse_edition(&get(api::edition_url(bbid)).await?)
            .map_err(internal)?
            .ok_or(PluginError::NotFound)?;
        let ids = optional(api::edition_identifiers_url(bbid))
            .await?
            .and_then(|b| api::parse_edition_identifiers(&b).ok())
            .unwrap_or_default();
        let work = api::parse_works_of_edition(&get(api::works_of_edition_url(bbid)).await?)
            .map_err(internal)?
            .ok_or(PluginError::NotFound)?;
        Ok((work, edition, ids))
    }

    /// The book `id` names: a work, or an edition and the work it contains.
    /// Another namespace is `not-found` without a request.
    async fn payload(id: &ExternalId) -> Result<api::Payload, PluginError> {
        let bbid = api::bbid(&id.value).ok_or(PluginError::NotFound)?;
        let key = (id.namespace.clone(), bbid.clone());
        if let Some(found) = PAYLOADS.with(|c| c.get(&key)) {
            return Ok(found);
        }
        let (work, edition) = match id.namespace.as_str() {
            api::WORK => (work(&bbid).await?, None),
            api::EDITION => {
                let (work, edition, ids) = edition(&bbid).await?;
                (work, Some((edition, ids)))
            }
            _ => return Err(PluginError::NotFound),
        };
        let (people, series, ids) = about(&work).await?;
        let found = api::payload(work, people, series, ids, edition);
        PAYLOADS.with(|c| c.put(key, found.clone()));
        Ok(found)
    }

    fn wit_id(namespace: &str, value: String) -> ExternalId {
        ExternalId {
            namespace: namespace.into(),
            value,
        }
    }

    fn to_wit(p: api::Payload) -> metadata::MetadataPayload {
        let edition = p.edition;
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: p.ids.into_iter().map(|(ns, v)| wit_id(ns, v)).collect(),
            title: p.title,
            sort_title: None,
            original_title: None,
            year: None,
            release_date: edition.as_ref().and_then(|e| e.release_date.clone()),
            overview: None,
            tagline: None,
            runtime_ms: None,
            genres: Vec::new(),
            studios: Vec::new(),
            people: p
                .people
                .into_iter()
                .map(|person| MetadataPerson {
                    name: person.name,
                    role: Some(person.role.into()),
                    character: None,
                    external_ids: api::bbid(&person.bbid)
                        .map(|bbid| wit_id(api::AUTHOR, bbid))
                        .into_iter()
                        .collect(),
                    // `fetch_person` reads their record.
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images: Vec::new(),
            rating: None,
            ratings: Vec::new(),
            original_language: p.original_language,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: None,
                series: p
                    .series
                    .into_iter()
                    .map(|s| BookSeries {
                        name: s.name,
                        position: None,
                        external_ids: vec![wit_id(api::SERIES, s.bbid)],
                    })
                    .collect(),
                publisher: edition.as_ref().and_then(|e| e.publisher.clone()),
                imprint: None,
                language: edition.as_ref().and_then(|e| e.language.clone()),
                // BookBrainz dates editions, not works.
                original_publication_date: None,
                edition_title: None,
                page_count: edition.as_ref().and_then(|e| e.page_count),
                abridged: None,
                dramatized: false,
                chapters: Vec::new(),
                chapters_runtime_ms: None,
                chapters_lead_in_ms: None,
                chapters_lead_out_ms: None,
            }),
        }
    }

    struct BookBrainz;

    impl metadata::Guest for BookBrainz {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // BookBrainz's data is CC0; this is a courtesy credit.
                text: "Book and series data from BookBrainz".into(),
                url: Some("https://bookbrainz.org".into()),
                logo: None,
            })
        }

        fn supports(kind: WorkKind) -> bool {
            matches!(kind, WorkKind::Book | WorkKind::AudioBook)
        }

        async fn search(
            query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
            if !matches!(query.kind, WorkKind::Book | WorkKind::AudioBook) {
                return Err(PluginError::BadInput(
                    "bookbrainz: unsupported work kind".into(),
                ));
            }
            let hints = Hints::parse(&query.hints);
            let ids: Vec<ExternalId> = hints
                .ids_in(api::EDITION)
                .map(|v| wit_id(api::EDITION, v.to_string()))
                .chain(
                    hints
                        .ids_in(api::WORK)
                        .map(|v| wit_id(api::WORK, v.to_string())),
                )
                .collect();
            for id in ids {
                let found = match payload(&id).await {
                    Ok(found) => found,
                    Err(PluginError::NotFound) => continue,
                    Err(e) => return Err(e),
                };
                return Ok(vec![metadata::MetadataMatch {
                    external_id: id,
                    title: found.title,
                    year: None,
                    // Another catalogue linked the book to this id, by hand.
                    confidence: 0.95,
                }]);
            }
            Ok(Vec::new())
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            Ok(to_wit(payload(&id).await?))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(id: ExternalId) -> Result<MetadataPerson, PluginError> {
            if id.namespace != api::AUTHOR {
                return Err(PluginError::NotFound);
            }
            let bbid = api::bbid(&id.value).ok_or(PluginError::NotFound)?;
            let author = api::parse_author(&get(api::author_url(&bbid)).await?)
                .map_err(internal)?
                .ok_or(PluginError::NotFound)?;
            Ok(MetadataPerson {
                name: author.name,
                role: None,
                character: None,
                external_ids: vec![wit_id(api::AUTHOR, bbid)],
                // Author records keep no biography.
                biography: None,
                born: author.born,
                died: author.died,
                birthplace: author.birthplace,
            })
        }
    }

    impl background::Guest for BookBrainz {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "bookbrainz: unknown background task `{task}`"
            )))
        }
    }

    export!(BookBrainz);
}
