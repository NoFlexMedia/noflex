// SPDX-License-Identifier: AGPL-3.0-only
//
// Wikidata book series and cross-ids — first-party WASM plugin.
//
// Wikidata seldom has a fuller record of a book than a book catalogue, but
// it knows which series a book is in and where, and the ids other
// catalogues know it by. It answers by an id a book already carries (an
// ISBN, an Open Library work, its own item), never by title, so the host
// asks it mainly to fill what the matched provider left out. Request
// building and parsing live in `api` and `book`, testable off-target; this
// module is the WIT glue.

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
            package noflex:wikidata;

            world wikidata {
                include noflex:plugin/metadata-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:wikidata/wikidata",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::{collections::HashMap, time::Duration};

    use exports::noflex::plugin::{background, metadata};
    use noflex::plugin::{
        host_net,
        types::{BookDetails, BookSeries, ExternalId, MetadataPerson, PluginError, WorkKind},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, ApiError, Entity},
        book::Hints,
    };

    const TIMEOUT_MS: u32 = 15_000;
    /// What Wikidata asks a client to wait when it says it's lagging
    /// without saying how long.
    const LAG_BACKOFF_SECS: u32 = 5;

    /// Wikimedia asks bots to keep to about one request a second. Queue at
    /// most 20 s so a waiting fetch (up to four requests) stays inside its
    /// deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 20_000_000_000));
    /// Items read lately, statements and all: a search, the fetch after it
    /// and the enrichment of a book's other format read the same ones.
    static ENTITIES: Shared<TtlCache<String, Entity>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(3_600)));
    /// Which item an id led to, or that it led to none.
    static RESOLVED: Shared<TtlCache<(String, String), Option<String>>> =
        Shared::new(|| TtlCache::new(512, Duration::from_secs(3_600)));
    /// Items' labels, which rarely change.
    static LABELS: Shared<TtlCache<String, String>> =
        Shared::new(|| TtlCache::new(1_024, Duration::from_secs(6 * 3_600)));
    /// How long an id that led nowhere is remembered: an editor may add
    /// the statement any day.
    const MISS_TTL: Duration = Duration::from_secs(600);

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

    fn retry_after(headers: &[(String, String)]) -> u32 {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse().ok())
            .unwrap_or(LAG_BACKOFF_SECS)
    }

    /// GET `url` from the Action API, with an API error mapped to the
    /// plugin's: lag is a rate limit, a missing item `not-found`.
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
        .map_err(|e| PluginError::Unavailable(format!("wikidata request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            429 | 503 => {
                let secs = retry_after(&response.headers);
                PACER.with(|p| p.back_off(now(), secs));
                Err(PluginError::RateLimited(secs))
            }
            status => Err(PluginError::Unavailable(format!(
                "wikidata answered {status}"
            ))),
        }
    }

    fn api_error(error: ApiError) -> PluginError {
        match error {
            ApiError::Lagged => {
                PACER.with(|p| p.back_off(now(), LAG_BACKOFF_SECS));
                PluginError::RateLimited(LAG_BACKOFF_SECS)
            }
            ApiError::Missing => PluginError::NotFound,
            ApiError::Other(message) => PluginError::Unavailable(message),
        }
    }

    async fn entity(id: &str) -> Result<Entity, PluginError> {
        if let Some(found) = ENTITIES.with(|c| c.get(&id.to_string())) {
            return Ok(found);
        }
        let body = get(api::entities_url(&[id.to_string()], false)).await?;
        let found = api::parse_entities(&body)
            .map_err(api_error)?
            .remove(id)
            .ok_or(PluginError::NotFound)?;
        ENTITIES.with(|c| c.put(id.to_string(), found.clone()));
        Ok(found)
    }

    /// Labels of `ids`, from the cache or in one request. A failure leaves
    /// them unnamed rather than failing the answer.
    async fn labels(ids: Vec<String>) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let mut missing = Vec::new();
        for id in ids {
            match LABELS.with(|c| c.get(&id)) {
                Some(label) => {
                    out.insert(id, label);
                }
                None => missing.push(id),
            }
        }
        if missing.is_empty() {
            return out;
        }
        let Ok(body) = get(api::entities_url(&missing, true)).await else {
            return out;
        };
        let Ok(entities) = api::parse_entities(&body) else {
            return out;
        };
        for (id, label) in api::labels(&entities) {
            LABELS.with(|c| c.put(id.clone(), label.clone()));
            out.insert(id, label);
        }
        out
    }

    /// The item `id` names: its own, or the one carrying it as a statement.
    /// `None` for a namespace Wikidata keeps no statement of, without a
    /// request.
    async fn resolve(id: &ExternalId) -> Result<Option<String>, PluginError> {
        if id.namespace == api::WIKIDATA {
            return Ok(api::qid(&id.value));
        }
        let Some(statements) = api::statements_for(&id.namespace, &id.value) else {
            return Ok(None);
        };
        let key = (id.namespace.clone(), id.value.trim().to_string());
        if let Some(found) = RESOLVED.with(|c| c.get(&key)) {
            return Ok(found);
        }
        let body = get(api::search_url(&statements)).await?;
        let found = api::parse_search(&body)
            .map_err(api_error)?
            .into_iter()
            .next();
        RESOLVED.with(|c| match &found {
            Some(_) => c.put(key, found.clone()),
            None => c.put_with_ttl(key, None, MISS_TTL),
        });
        Ok(found)
    }

    /// The work `id` names and, when it named one printing, that edition.
    async fn records(id: &ExternalId) -> Result<(Entity, Option<Entity>), PluginError> {
        let item = resolve(id).await?.ok_or(PluginError::NotFound)?;
        let item = entity(&item).await?;
        if !item.is_edition() {
            return Ok((item, None));
        }
        let work_id = item
            .items(api::prop::EDITION_OF)
            .into_iter()
            .next()
            .ok_or(PluginError::NotFound)?;
        Ok((entity(&work_id).await?, Some(item)))
    }

    fn wit_id(namespace: &str, value: String) -> ExternalId {
        ExternalId {
            namespace: namespace.into(),
            value,
        }
    }

    fn to_wit(p: api::Payload) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: p.ids.into_iter().map(|(ns, v)| wit_id(ns, v)).collect(),
            title: p.title,
            sort_title: None,
            original_title: None,
            year: p.year,
            release_date: p.release_date,
            overview: None,
            tagline: None,
            runtime_ms: None,
            genres: p.genres,
            studios: Vec::new(),
            people: p
                .authors
                .into_iter()
                .map(|a| MetadataPerson {
                    name: a.name,
                    role: Some("Author".into()),
                    character: None,
                    external_ids: vec![wit_id(api::WIKIDATA, a.id)],
                    // `fetch_person` reads their item.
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
                        position: s.position,
                        external_ids: vec![wit_id(api::WIKIDATA, s.id)],
                    })
                    .collect(),
                publisher: p.publisher,
                imprint: None,
                language: p.language,
                original_publication_date: p.first_published,
                edition_title: None,
                page_count: p.page_count,
                abridged: None,
                dramatized: false,
                chapters: Vec::new(),
                chapters_runtime_ms: None,
                chapters_lead_in_ms: None,
                chapters_lead_out_ms: None,
            }),
        }
    }

    /// The ids in a search's hints Wikidata can find a book by, most
    /// specific first.
    fn hint_ids(hints: &Hints) -> Vec<ExternalId> {
        let mut out: Vec<ExternalId> = hints
            .ids_in(api::WIKIDATA)
            .map(|v| wit_id(api::WIKIDATA, v.to_string()))
            .collect();
        if let Some(isbn) = &hints.isbn {
            out.push(wit_id("isbn", isbn.clone()));
        }
        for namespace in [
            "open-library",
            "goodreads-work",
            "isfdb-title",
            "bookbrainz-work",
            "librarything-work",
        ] {
            out.extend(
                hints
                    .ids_in(namespace)
                    .map(|v| wit_id(namespace, v.to_string())),
            );
        }
        out
    }

    struct Wikidata;

    impl metadata::Guest for Wikidata {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // Wikidata's data is CC0; this is a courtesy credit.
                text: "Series and identifiers from Wikidata".into(),
                url: Some("https://www.wikidata.org".into()),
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
                    "wikidata: unsupported work kind".into(),
                ));
            }
            let hints = Hints::parse(&query.hints);
            for id in hint_ids(&hints) {
                let (work, _) = match records(&id).await {
                    Ok(found) => found,
                    Err(PluginError::NotFound) => continue,
                    Err(e) => return Err(e),
                };
                let title = work.label.clone().unwrap_or_else(|| query.title.clone());
                return Ok(vec![metadata::MetadataMatch {
                    // The id itself, so the fetch reads the same edition.
                    external_id: id,
                    title,
                    year: work
                        .date(api::prop::PUBLISHED)
                        .as_deref()
                        .and_then(crate::book::year_of),
                    // An id another catalogue gave the book, but Wikidata's
                    // statements are edited by hand.
                    confidence: 0.95,
                }]);
            }
            Ok(Vec::new())
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let (work, edition) = records(&id).await?;
            let labels = labels(api::labels_wanted(&work, edition.as_ref())).await;
            let payload =
                api::payload(&work, edition.as_ref(), &labels).ok_or(PluginError::NotFound)?;
            Ok(to_wit(payload))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(id: ExternalId) -> Result<MetadataPerson, PluginError> {
            if id.namespace != api::WIKIDATA {
                return Err(PluginError::NotFound);
            }
            let qid = api::qid(&id.value).ok_or(PluginError::NotFound)?;
            let person = api::person(&entity(&qid).await?);
            let birthplace = match &person.birthplace {
                Some(place) => labels(vec![place.clone()]).await.remove(place),
                None => None,
            };
            Ok(MetadataPerson {
                name: person.name.unwrap_or_default(),
                role: None,
                character: None,
                external_ids: vec![wit_id(api::WIKIDATA, qid)],
                // An item's description is a few words ("American author"),
                // not a biography.
                biography: None,
                born: person.born,
                died: person.died,
                birthplace,
            })
        }
    }

    impl background::Guest for Wikidata {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "wikidata: unknown background task `{task}`"
            )))
        }
    }

    export!(Wikidata);
}
