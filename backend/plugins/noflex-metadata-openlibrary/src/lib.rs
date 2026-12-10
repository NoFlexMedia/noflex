// SPDX-License-Identifier: AGPL-3.0-only
//
// Open Library book metadata and covers — first-party WASM plugin.
//
// Ebooks match by the scanner's ISBN (`/isbn/{isbn}`, which redirects to the
// edition) or else by title and author; audiobooks only by ISBN, since Open
// Library's audio editions carry no runtime to tell recordings apart.
// Request building and parsing live in `api` and `book`, testable
// off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` unused.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;
mod book;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `metadata-image-plugin` world plus WASI 0.3's monotonic
    // clock, whose async `wait-until` lets the pacer sleep without blocking
    // the instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:openlibrary;

            world openlibrary {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:openlibrary/openlibrary",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, image, metadata};
    use noflex::plugin::{
        host_net,
        types::{
            BookDetails, BookSeries, ExternalId, ImageKind, MetadataImage, MetadataPerson,
            PluginError, Rating, WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Edition, Id, OlId, Work, WorkIndex},
        book::{self, Hints, Hop},
    };

    const TIMEOUT_MS: u32 = 20_000;
    const IMAGE_TIMEOUT_MS: u32 = 30_000;
    /// Open Library answers an ISBN with a redirect to its edition, and a
    /// cover with one or two to the Internet Archive.
    const MAX_HOPS: usize = 4;
    /// A fetch names at most this many authors from their own records when
    /// the search index doesn't.
    const MAX_AUTHOR_LOOKUPS: usize = 3;

    /// Open Library's anonymous rate is 1 request/s. Queue at most 20 s so a
    /// waiting call (a fetch makes three or four requests) stays inside its
    /// deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 20_000_000_000));
    /// Covers by id aren't rate-limited like the API; space them anyway.
    static COVER_PACER: Shared<Pacer> = Shared::new(|| Pacer::new(250_000_000, 20_000_000_000));
    /// The records a fetch read, for the cover requests that follow it.
    static RECORDS: Shared<TtlCache<OlId, (Option<Edition>, Work)>> =
        Shared::new(|| TtlCache::new(64, Duration::from_secs(600)));

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    async fn paced(pacer: &'static Shared<Pacer>) -> Result<(), PluginError> {
        let now = now();
        let slot = pacer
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
            .unwrap_or(5)
    }

    /// GET `url`, following redirects to `hosts` only.
    async fn get(
        url: String,
        hosts: &[&str],
        pacer: &'static Shared<Pacer>,
        timeout_ms: u32,
    ) -> Result<host_net::HttpResponse, PluginError> {
        let mut url = url;
        for _ in 0..MAX_HOPS {
            paced(pacer).await?;
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: api::headers(),
                body: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("open library request failed: {e:?}")))?;
            match book::hop(&url, response.status, &response.headers, hosts) {
                Hop::Final => {}
                Hop::Follow(next) => {
                    url = next;
                    continue;
                }
                Hop::Refused => {
                    return Err(PluginError::Unavailable(
                        "open library redirected somewhere unexpected".into(),
                    ));
                }
            }
            return match response.status {
                200 => Ok(response),
                404 => Err(PluginError::NotFound),
                429 | 503 => {
                    let secs = retry_after(&response.headers);
                    pacer.with(|p| p.back_off(now(), secs));
                    Err(PluginError::RateLimited(secs))
                }
                status => Err(PluginError::Unavailable(format!(
                    "open library answered {status}"
                ))),
            };
        }
        Err(PluginError::Unavailable(
            "open library redirected too many times".into(),
        ))
    }

    async fn get_api(url: String) -> Result<Vec<u8>, PluginError> {
        Ok(get(url, &["openlibrary.org"], &PACER, TIMEOUT_MS)
            .await?
            .body)
    }

    async fn edition(key: &str) -> Result<Edition, PluginError> {
        let body = get_api(OlId::Edition(key.to_string()).url()).await?;
        api::parse_edition(&body).map_err(PluginError::Internal)
    }

    async fn work(key: &str) -> Result<Work, PluginError> {
        let body = get_api(OlId::Work(key.to_string()).url()).await?;
        api::parse_work(&body).map_err(PluginError::Internal)
    }

    /// The search index's entry for a work, which only enriches a fetch.
    async fn work_index(key: &str) -> Option<WorkIndex> {
        let body = get_api(api::work_search_url(key)).await.ok()?;
        api::parse_work_index(&body).ok().flatten()
    }

    /// The edition and work behind `id` (an edition's work, or the work
    /// alone), from the cache or upstream.
    async fn records(id: &OlId) -> Result<(Option<Edition>, Work), PluginError> {
        if let Some(found) = RECORDS.with(|c| c.get(id)) {
            return Ok(found);
        }
        let found = match id {
            OlId::Edition(key) => {
                let edition = edition(key).await?;
                let work_key = edition.work_key().ok_or_else(|| {
                    PluginError::Internal("open library edition without a work".into())
                })?;
                (Some(edition), work(&work_key).await?)
            }
            OlId::Work(key) => (None, work(key).await?),
            OlId::Author(_) => return Err(PluginError::NotFound),
        };
        RECORDS.with(|c| c.put(id.clone(), found.clone()));
        Ok(found)
    }

    /// The edition the scanner's ISBN names, when Open Library has it.
    async fn edition_by_isbn(isbn: &str) -> Result<Option<Edition>, PluginError> {
        let body = match get_api(api::isbn_url(isbn)).await {
            Ok(body) => body,
            Err(PluginError::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        };
        let edition = api::parse_edition(&body).map_err(PluginError::Internal)?;
        // Open Library imports unknown ISBNs from booksellers on demand; only
        // trust an edition that really carries it.
        Ok(edition.isbns().iter().any(|i| i == isbn).then_some(edition))
    }

    /// The record `id` names. Another provider's id, or an Open Library
    /// one this plugin can't fetch (a series), is `not-found`, so the host
    /// moves on to the next provider.
    fn ol_id(id: &ExternalId) -> Result<OlId, PluginError> {
        OlId::from_external(&id.namespace, &id.value).ok_or(PluginError::NotFound)
    }

    fn wit_id(id: &Id) -> ExternalId {
        ExternalId {
            namespace: id.namespace.into(),
            value: id.value.clone(),
        }
    }

    fn ol_external(id: &OlId) -> ExternalId {
        ExternalId {
            namespace: id.namespace().into(),
            value: id.path(),
        }
    }

    fn to_wit(payload: api::Payload) -> metadata::MetadataPayload {
        let images = payload
            .covers
            .first()
            .map(|cover| MetadataImage {
                kind: ImageKind::Primary,
                url: api::cover_url(*cover, false),
                language: None,
                width: None,
                height: None,
            })
            .into_iter()
            .collect();
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: payload.ids.iter().map(wit_id).collect(),
            title: payload.title,
            sort_title: None,
            original_title: payload.original_title,
            year: payload.year,
            release_date: payload.release_date,
            overview: payload.overview,
            tagline: None,
            runtime_ms: None,
            genres: payload.genres,
            studios: Vec::new(),
            people: payload
                .people
                .into_iter()
                .map(|p| MetadataPerson {
                    name: p.name,
                    role: Some(p.role.into()),
                    character: None,
                    external_ids: p
                        .key
                        .map(|key| ol_external(&OlId::Author(key)))
                        .into_iter()
                        .collect(),
                    // A book's credits name its people only; `fetch_person`
                    // reads their records.
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images,
            rating: None,
            ratings: payload
                .rating
                .map(|(value, votes)| Rating {
                    source: "openlibrary".into(),
                    value,
                    scale: 5.0,
                    votes: Some(votes),
                })
                .into_iter()
                .collect(),
            original_language: payload.original_language,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: payload.subtitle,
                series: payload
                    .series
                    .into_iter()
                    .map(|s| BookSeries {
                        name: s.name,
                        position: s.position,
                        external_ids: s
                            .key
                            .map(|key| ExternalId {
                                namespace: api::OPEN_LIBRARY.into(),
                                value: format!("series/{key}"),
                            })
                            .into_iter()
                            .collect(),
                    })
                    .collect(),
                publisher: payload.publisher,
                imprint: None,
                language: payload.language,
                original_publication_date: payload.original_publication_date,
                edition_title: payload.edition_title,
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

    /// `bytes` as the read end of a stream the host can drain.
    fn stream_of(bytes: Vec<u8>) -> wit_bindgen::StreamReader<u8> {
        let (mut writer, reader) = wit_stream::new::<u8>();
        // The host reads only after the export returns the read end, so an
        // inline (backpressured) write would deadlock.
        wit_bindgen::spawn_local(async move {
            writer.write_all(bytes).await;
        });
        reader
    }

    async fn download(
        url: String,
        kind: ImageKind,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        let response = get(url, api::COVER_HOSTS, &COVER_PACER, IMAGE_TIMEOUT_MS).await?;
        // `default=false` answers 404 for a missing cover, but guard against
        // a placeholder page all the same.
        let mime = book::sniff_image(&response.body).ok_or(PluginError::NotFound)?;
        let meta = image::ImageMeta {
            kind,
            language: None,
            mime: mime.into(),
            width: None,
            height: None,
        };
        Ok((meta, stream_of(response.body)))
    }

    async fn covers(id: &OlId) -> Result<Vec<i64>, PluginError> {
        let (edition, work) = records(id).await?;
        let mut covers = edition.as_ref().map(Edition::covers).unwrap_or_default();
        for cover in work.covers() {
            if !covers.contains(&cover) {
                covers.push(cover);
            }
        }
        Ok(covers)
    }

    struct OpenLibrary;

    impl metadata::Guest for OpenLibrary {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // Open Library's data is CC0; this is a courtesy credit.
                text: "Book data from Open Library".into(),
                url: Some("https://openlibrary.org".into()),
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
                    "open library: unsupported work kind".into(),
                ));
            }
            let hints = Hints::parse(&query.hints);
            if let Some(isbn) = &hints.isbn
                && let Some(edition) = edition_by_isbn(isbn).await?
            {
                let wants_book = query.kind == WorkKind::Book;
                // An ebook's ISBN that Open Library files under an audio
                // edition still names the book: offer its work instead.
                let (id, confidence) = match (wants_book && edition.is_audio(), edition.key()) {
                    (false, Some(key)) => (OlId::Edition(key), 0.99),
                    _ => (
                        OlId::Work(edition.work_key().ok_or(PluginError::NotFound)?),
                        0.9,
                    ),
                };
                return Ok(vec![metadata::MetadataMatch {
                    external_id: ol_external(&id),
                    title: edition.title().unwrap_or(&query.title).to_string(),
                    year: query.year,
                    confidence,
                }]);
            }
            // Open Library can't tell one recording from another, so it
            // matches audiobooks by ISBN alone.
            if query.kind == WorkKind::AudioBook || query.title.trim().is_empty() {
                return Ok(Vec::new());
            }
            let body = get_api(api::search_url(&query.title, &hints.authors)).await?;
            let matches =
                api::parse_search(&body, &query.title, &hints).map_err(PluginError::Internal)?;
            Ok(matches
                .into_iter()
                .map(|m| metadata::MetadataMatch {
                    external_id: ol_external(&m.id),
                    title: m.title,
                    year: m.year,
                    confidence: m.confidence,
                })
                .collect())
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let id = match id.namespace.as_str() {
                // Another provider's match, which this one fills in.
                "isbn" => {
                    let isbn = book::isbn13(&id.value).ok_or(PluginError::NotFound)?;
                    let edition = edition_by_isbn(&isbn).await?.ok_or(PluginError::NotFound)?;
                    OlId::Edition(edition.key().ok_or(PluginError::NotFound)?)
                }
                _ => ol_id(&id)?,
            };
            let (edition, work) = records(&id).await?;
            let work_key = work
                .key()
                .ok_or_else(|| PluginError::Internal("open library work without a key".into()))?;
            let index = work_index(&work_key).await;
            let mut payload = api::payload(edition.as_ref(), &work, index.as_ref());
            for key in payload
                .unnamed_authors()
                .into_iter()
                .take(MAX_AUTHOR_LOOKUPS)
            {
                let Ok(body) = get_api(OlId::Author(key.clone()).url()).await else {
                    continue;
                };
                if let Some(name) = api::parse_author(&body).ok().and_then(|a| a.name()) {
                    payload.name_author(&key, name);
                }
            }
            payload.finish();
            Ok(to_wit(payload))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(id: ExternalId) -> Result<MetadataPerson, PluginError> {
            let id = ol_id(&id)?;
            if !matches!(id, OlId::Author(_)) {
                return Err(PluginError::NotFound);
            }
            let author =
                api::parse_author(&get_api(id.url()).await?).map_err(PluginError::Internal)?;
            Ok(MetadataPerson {
                name: author.name().unwrap_or_default(),
                role: None,
                character: None,
                biography: author.bio(),
                born: author.born(),
                died: author.died(),
                // Author records keep no birthplace field.
                birthplace: None,
                external_ids: vec![ol_external(&id)],
            })
        }
    }

    impl image::Guest for OpenLibrary {
        async fn fetch(
            id: ExternalId,
            kind: ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            if kind != ImageKind::Primary {
                return Err(PluginError::NotFound);
            }
            match ol_id(&id)? {
                OlId::Author(key) => download(api::author_photo_url(&key), kind).await,
                record => {
                    let cover = *covers(&record)
                        .await?
                        .first()
                        .ok_or(PluginError::NotFound)?;
                    download(api::cover_url(cover, false), kind).await
                }
            }
        }

        async fn list_candidates(
            id: ExternalId,
            kind: ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, PluginError> {
            let record = ol_id(&id)?;
            if kind != ImageKind::Primary || matches!(record, OlId::Author(_)) {
                return Ok(Vec::new());
            }
            let covers = covers(&record).await?;
            let count = covers.len() as f32;
            Ok(covers
                .into_iter()
                .enumerate()
                .map(|(i, cover)| image::ImageCandidate {
                    handle: cover.to_string(),
                    kind,
                    language: None,
                    width: None,
                    height: None,
                    // The edition's own covers, then the work's, in Open
                    // Library's order.
                    score: Some(count - i as f32),
                })
                .collect())
        }

        async fn fetch_candidate(
            handle: String,
            preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            let cover: i64 =
                handle.parse().ok().filter(|c| *c > 0).ok_or_else(|| {
                    PluginError::BadInput("open library: bad cover handle".into())
                })?;
            download(api::cover_url(cover, preview), ImageKind::Primary).await
        }
    }

    impl background::Guest for OpenLibrary {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "openlibrary: unknown background task `{task}`"
            )))
        }
    }

    export!(OpenLibrary);
}
