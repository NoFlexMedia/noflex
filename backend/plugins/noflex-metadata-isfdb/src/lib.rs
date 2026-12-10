// SPDX-License-Identifier: AGPL-3.0-only
//
// ISFDB (the Internet Speculative Fiction Database) — first-party WASM
// plugin for science fiction, fantasy and horror.
//
// It matches by ISBN or by an ISFDB record another provider names, never by
// title: ISFDB knows little outside its genres, and what it adds over the
// general catalogs is series and their order, which the host takes from it
// to fill what the matched provider left out. Request building and parsing
// live in `api` and `book`, testable off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` and `book` unused.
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
            package noflex:isfdb;

            world isfdb {
                include noflex:plugin/metadata-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:isfdb/isfdb",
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
        api::{self, Lookup, Publication, Title},
        book::{self, Hints, Hop},
    };

    const TIMEOUT_MS: u32 = 20_000;
    /// The site redirects its bare name to `www`.
    const MAX_HOPS: usize = 3;

    /// ISFDB is a volunteer-run site behind a small server, and asks bots to
    /// go slowly: one request every 2 s. Queue at most 20 s so a waiting
    /// fetch (up to three requests) stays inside its deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(2_000_000_000, 20_000_000_000));
    /// Records change rarely; a day keeps a library's scan from asking twice.
    const CACHE_TTL: Duration = Duration::from_secs(24 * 3600);
    static PUBLICATIONS: Shared<TtlCache<Lookup, Vec<Publication>>> =
        Shared::new(|| TtlCache::new(256, CACHE_TTL));
    /// A publication's reference title record, `None` when its page names
    /// none.
    static REFERENCES: Shared<TtlCache<u64, Option<u64>>> =
        Shared::new(|| TtlCache::new(256, CACHE_TTL));
    static TITLES: Shared<TtlCache<u64, Title>> = Shared::new(|| TtlCache::new(256, CACHE_TTL));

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
            .unwrap_or(30)
    }

    /// GET `url`, following redirects within ISFDB only.
    async fn get(url: String) -> Result<Vec<u8>, PluginError> {
        let mut url = url;
        for _ in 0..MAX_HOPS {
            paced().await?;
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: api::headers(),
                body: None,
                timeout_ms: Some(TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("isfdb request failed: {e:?}")))?;
            match book::hop(&url, response.status, &response.headers, api::HOSTS) {
                Hop::Final => {}
                Hop::Follow(next) => {
                    url = next;
                    continue;
                }
                Hop::Refused => {
                    return Err(PluginError::Unavailable(
                        "isfdb redirected somewhere unexpected".into(),
                    ));
                }
            }
            return match response.status {
                200 => Ok(response.body),
                404 => Err(PluginError::NotFound),
                // Cloudflare in front of the site answers a client it wants
                // to slow down with 429 or a 403 challenge.
                429 | 503 | 403 => {
                    let secs = retry_after(&response.headers);
                    PACER.with(|p| p.back_off(now(), secs));
                    Err(PluginError::RateLimited(secs))
                }
                status => Err(PluginError::Unavailable(format!("isfdb answered {status}"))),
            };
        }
        Err(PluginError::Unavailable(
            "isfdb redirected too many times".into(),
        ))
    }

    /// The publications an ISBN or publication record names, best first.
    async fn publications(lookup: &Lookup) -> Result<Vec<Publication>, PluginError> {
        if let Some(found) = PUBLICATIONS.with(|c| c.get(lookup)) {
            return Ok(found);
        }
        let url = match lookup {
            Lookup::Isbn(isbn) => api::isbn_url(isbn),
            Lookup::Publication(record) => api::publication_xml_url(*record),
            Lookup::Title(_) => return Ok(Vec::new()),
        };
        let found = api::parse_publications(&get(url).await?).map_err(PluginError::Internal)?;
        PUBLICATIONS.with(|c| c.put(lookup.clone(), found.clone()));
        Ok(found)
    }

    /// The title record a publication is, from its page.
    async fn reference(publication: &Publication) -> Result<Option<u64>, PluginError> {
        if let Some(found) = REFERENCES.with(|c| c.get(&publication.record)) {
            return Ok(found);
        }
        let page = get(api::publication_page_url(publication.record)).await?;
        let found = api::parse_reference_title(&page, publication).map(|c| c.title_record);
        REFERENCES.with(|c| c.put(publication.record, found));
        Ok(found)
    }

    async fn title(record: u64) -> Result<Title, PluginError> {
        if let Some(found) = TITLES.with(|c| c.get(&record)) {
            return Ok(found);
        }
        let page = get(api::title_page_url(record)).await?;
        let found = api::parse_title(&page).ok_or(PluginError::NotFound)?;
        TITLES.with(|c| c.put(record, found.clone()));
        Ok(found)
    }

    /// What ISFDB knows of the book `lookup` names. The title record only
    /// enriches a publication's answer, so failing to read it leaves the
    /// publication's.
    async fn lookup_payload(lookup: &Lookup) -> Result<api::Payload, PluginError> {
        let (publication, title, asked_isbn) = match lookup {
            Lookup::Title(record) => (None, Some(title(*record).await?), None),
            Lookup::Isbn(_) | Lookup::Publication(_) => {
                let publication = publications(lookup)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or(PluginError::NotFound)?;
                let title = match reference(&publication).await {
                    Ok(Some(record)) => title(record).await.ok(),
                    Ok(None) | Err(_) => None,
                };
                let asked = match lookup {
                    Lookup::Isbn(isbn) => Some(isbn.clone()),
                    _ => None,
                };
                (Some(publication), title, asked)
            }
        };
        api::payload(publication.as_ref(), title.as_ref(), asked_isbn.as_deref())
            .ok_or(PluginError::NotFound)
    }

    fn external(namespace: &str, value: String) -> ExternalId {
        ExternalId {
            namespace: namespace.into(),
            value,
        }
    }

    fn to_wit(payload: api::Payload) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: payload
                .ids
                .into_iter()
                .map(|(namespace, value)| external(namespace, value))
                .collect(),
            title: payload.title,
            sort_title: None,
            original_title: None,
            year: payload.year,
            release_date: payload.release_date,
            overview: None,
            tagline: None,
            runtime_ms: None,
            genres: payload.genres,
            studios: Vec::new(),
            people: payload
                .people
                .into_iter()
                .map(|p| MetadataPerson {
                    name: p.name,
                    role: Some("Author".into()),
                    character: None,
                    external_ids: p
                        .record
                        .map(|r| external(api::ISFDB_AUTHOR, r.to_string()))
                        .into_iter()
                        .collect(),
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images: Vec::new(),
            rating: None,
            // A handful of votes per title: too few to stand beside the
            // general catalogs' ratings.
            ratings: Vec::new(),
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: None,
                series: payload
                    .series
                    .into_iter()
                    .map(|s| BookSeries {
                        name: s.name,
                        position: s.position,
                        external_ids: vec![external(api::ISFDB_SERIES, s.record.to_string())],
                    })
                    .collect(),
                publisher: payload.publisher,
                imprint: None,
                language: payload.language,
                original_publication_date: payload.original_publication_date,
                edition_title: None,
                page_count: payload.page_count,
                abridged: None,
                dramatized: false,
                chapters: Vec::new(),
                chapters_runtime_ms: None,
                chapters_lead_in_ms: None,
                chapters_lead_out_ms: None,
            }),
        }
    }

    struct Isfdb;

    impl metadata::Guest for Isfdb {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // ISFDB's data is CC BY 4.0, which asks for this credit.
                text: "Series and book data from the Internet Speculative Fiction Database (ISFDB), CC BY 4.0".into(),
                url: Some("https://www.isfdb.org".into()),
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
                return Err(PluginError::BadInput("isfdb: unsupported work kind".into()));
            }
            let Some(lookup) = Lookup::from_hints(&Hints::parse(&query.hints)) else {
                return Ok(Vec::new());
            };
            let (id, title) = match &lookup {
                Lookup::Title(record) => (
                    external(api::ISFDB_TITLE, record.to_string()),
                    query.title.clone(),
                ),
                Lookup::Isbn(_) | Lookup::Publication(_) => {
                    let Some(publication) = publications(&lookup).await?.into_iter().next() else {
                        return Ok(Vec::new());
                    };
                    (
                        external(api::ISFDB_PUBLICATION, publication.record.to_string()),
                        publication.title,
                    )
                }
            };
            Ok(vec![metadata::MetadataMatch {
                external_id: id,
                title,
                year: query.year,
                // An exact id names the book, but ISFDB's record is thin
                // beside a general catalog's, which should win a tie.
                confidence: 0.95,
            }])
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let lookup =
                Lookup::from_external(&id.namespace, &id.value).ok_or(PluginError::NotFound)?;
            Ok(to_wit(lookup_payload(&lookup).await?))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(_id: ExternalId) -> Result<MetadataPerson, PluginError> {
            // Author pages carry dates and birthplaces, but a credit is all
            // an enricher's people are for.
            Err(PluginError::NotFound)
        }
    }

    impl background::Guest for Isfdb {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, background::PluginError> {
            Err(background::PluginError::BadInput(format!(
                "isfdb: unknown background task `{task}`"
            )))
        }
    }

    export!(Isfdb);
}
