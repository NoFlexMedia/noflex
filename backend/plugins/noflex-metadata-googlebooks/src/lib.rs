// SPDX-License-Identifier: AGPL-3.0-only
//
// Google Books metadata and covers — first-party WASM plugin.
//
// Ebooks match by the scanner's ISBN or else by title and author;
// audiobooks only by ISBN, since a volume carries no runtime to tell
// recordings apart. A volume is an edition, so its id is edition-scoped.
// It needs an administrator's API key: NoFlex has no shared one, and
// Google's anonymous quota runs out. Without a key every call answers
// `unavailable` before any request. Request building and parsing live in `api` and `book`,
// testable off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` and `book` unused.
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
            package noflex:googlebooks;

            world googlebooks {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:googlebooks/googlebooks",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, image, metadata};
    use noflex::plugin::{
        host_net, host_secrets,
        types::{
            BookDetails, BookSeries, ExternalId, ImageKind, MetadataImage, MetadataPerson,
            PluginError, Rating, WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Lookup, Volume},
        book::{self, Hints, Hop},
    };

    const TIMEOUT_MS: u32 = 20_000;
    const IMAGE_TIMEOUT_MS: u32 = 30_000;
    /// The cover service may redirect to its user-content host.
    const MAX_HOPS: usize = 3;
    const SECRET_KEY: &str = "api_key";

    /// Google counts a minute's burst against a key as well as its day;
    /// one request a second stays well inside both. Queue at most 20 s so a waiting fetch (up to three
    /// requests) stays inside its deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 20_000_000_000));
    /// Covers aren't counted against the API's quota; space them anyway.
    static COVER_PACER: Shared<Pacer> = Shared::new(|| Pacer::new(250_000_000, 20_000_000_000));
    /// A day keeps a library's scan from spending its quota twice on a book.
    const CACHE_TTL: Duration = Duration::from_secs(24 * 3600);
    static VOLUMES: Shared<TtlCache<String, Volume>> =
        Shared::new(|| TtlCache::new(256, CACHE_TTL));
    /// The volume each ISBN names, `None` when Google has none.
    static ISBNS: Shared<TtlCache<String, Option<String>>> =
        Shared::new(|| TtlCache::new(512, CACHE_TTL));
    static SERIES: Shared<TtlCache<String, Option<String>>> =
        Shared::new(|| TtlCache::new(128, CACHE_TTL));
    /// Until when Google refuses for its quota (monotonic ns). Meanwhile
    /// every lookup is `unavailable` at once: the host goes on to the next
    /// provider rather than holding the library's matching back for an hour.
    static QUOTA_UNTIL: Shared<u64> = Shared::new(|| 0);
    /// The key, once read: settings changes reload the plugin.
    static API_KEY: Shared<Option<Option<String>>> = Shared::new(|| None);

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

    /// The administrator's key, `None` when unset or unreadable.
    async fn api_key() -> Option<String> {
        if let Some(key) = API_KEY.with(|k| k.clone()) {
            return key;
        }
        let key = host_secrets::read(SECRET_KEY.into())
            .await
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        API_KEY.with(|k| *k = Some(key.clone()));
        key
    }

    fn no_key() -> PluginError {
        PluginError::Unavailable(api::NO_KEY.into())
    }

    /// `unavailable` until an administrator sets a key.
    async fn require_key() -> Result<(), PluginError> {
        api_key().await.map(|_| ()).ok_or_else(no_key)
    }

    /// GET an API `url`; nothing without a key.
    async fn get_api(url: String) -> Result<Vec<u8>, PluginError> {
        let headers = api::api_headers(api_key().await.as_deref()).ok_or_else(no_key)?;
        if QUOTA_UNTIL.with(|until| *until > now()) {
            return Err(PluginError::Unavailable(
                "google books quota exhausted for now".into(),
            ));
        }
        paced(&PACER).await?;
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers,
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("google books request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            404 => Err(PluginError::NotFound),
            status => match api::rate_limit(status, &response.body) {
                Some(secs) => {
                    let until = now().saturating_add(u64::from(secs) * 1_000_000_000);
                    QUOTA_UNTIL.with(|u| *u = until);
                    Err(PluginError::Unavailable(
                        "google books quota exhausted for now".into(),
                    ))
                }
                None => Err(PluginError::Unavailable(format!(
                    "google books answered {status}"
                ))),
            },
        }
    }

    async fn volume(id: &str) -> Result<Volume, PluginError> {
        if let Some(found) = VOLUMES.with(|c| c.get(&id.to_string())) {
            return Ok(found);
        }
        let found = api::parse_volume(&get_api(api::volume_url(id)).await?)
            .map_err(PluginError::Internal)?;
        VOLUMES.with(|c| c.put(id.to_string(), found.clone()));
        Ok(found)
    }

    /// The volume that carries `isbn`, when Google has one, in its listing
    /// form.
    async fn volume_by_isbn(isbn: &str) -> Result<Option<Volume>, PluginError> {
        if let Some(found) = ISBNS.with(|c| c.get(&isbn.to_string())) {
            return match found {
                Some(id) => volume(&id).await.map(Some),
                None => Ok(None),
            };
        }
        let volumes = api::parse_volumes(&get_api(api::isbn_url(isbn)).await?)
            .map_err(PluginError::Internal)?;
        let found = api::volume_for_isbn(volumes, isbn);
        ISBNS.with(|c| c.put(isbn.to_string(), found.as_ref().map(|v| v.id.clone())));
        Ok(found)
    }

    /// The volume `lookup` names, its own record where that can be read:
    /// only it carries the larger covers and the series.
    async fn lookup_volume(lookup: &Lookup) -> Result<Volume, PluginError> {
        match lookup {
            Lookup::Volume(id) => volume(id).await,
            Lookup::Isbn(isbn) => {
                let listed = volume_by_isbn(isbn).await?.ok_or(PluginError::NotFound)?;
                Ok(volume(&listed.id).await.unwrap_or(listed))
            }
        }
    }

    /// The name of series `id`; `None` when it can't be read, which only
    /// leaves the series out.
    async fn series_name(id: &str) -> Option<String> {
        if let Some(found) = SERIES.with(|c| c.get(&id.to_string())) {
            return found;
        }
        let body = get_api(api::series_url(id)).await.ok()?;
        let found = api::parse_series_title(&body, id).ok()?;
        SERIES.with(|c| c.put(id.to_string(), found.clone()));
        found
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
            // A volume's date is its edition's; Google doesn't say when the
            // book first came out.
            year: None,
            release_date: payload.release_date,
            overview: payload.overview,
            tagline: None,
            runtime_ms: None,
            genres: payload.genres,
            studios: Vec::new(),
            people: payload
                .authors
                .into_iter()
                .map(|name| MetadataPerson {
                    name,
                    role: Some("Author".into()),
                    character: None,
                    // Google keeps no records of people.
                    external_ids: Vec::new(),
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images: payload
                .cover
                .map(|url| MetadataImage {
                    kind: ImageKind::Primary,
                    url,
                    language: None,
                    width: None,
                    height: None,
                })
                .into_iter()
                .collect(),
            rating: None,
            ratings: payload
                .rating
                .map(|(value, votes)| Rating {
                    source: "googlebooks".into(),
                    value,
                    scale: 5.0,
                    votes: Some(votes),
                })
                .into_iter()
                .collect(),
            original_language: None,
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
                        external_ids: vec![external(api::GOOGLEBOOKS_SERIES, s.id)],
                    })
                    .collect(),
                publisher: payload.publisher,
                imprint: None,
                language: payload.language,
                original_publication_date: None,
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

    /// Download a cover, following redirects to Google's cover hosts only.
    /// The cover service takes no key, but nothing is asked of Google
    /// without one.
    async fn download(
        url: String,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        require_key().await?;
        let asked = url.clone();
        let mut url = url;
        for _ in 0..MAX_HOPS {
            paced(&COVER_PACER).await?;
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: api::cover_headers(),
                body: None,
                timeout_ms: Some(IMAGE_TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("google books cover failed: {e:?}")))?;
            match book::hop(&url, response.status, &response.headers, api::COVER_HOSTS) {
                Hop::Final => {}
                Hop::Follow(next) => {
                    url = next;
                    continue;
                }
                Hop::Refused => {
                    return Err(PluginError::Unavailable(
                        "google books cover redirected somewhere unexpected".into(),
                    ));
                }
            }
            return match response.status {
                200 => {
                    let mime = book::sniff_image(&response.body).ok_or(PluginError::NotFound)?;
                    if api::is_placeholder(&asked, mime) {
                        return Err(PluginError::NotFound);
                    }
                    let meta = image::ImageMeta {
                        kind: ImageKind::Primary,
                        language: None,
                        mime: mime.into(),
                        width: None,
                        height: None,
                    };
                    Ok((meta, stream_of(response.body)))
                }
                404 => Err(PluginError::NotFound),
                429 | 503 => Err(PluginError::RateLimited(5)),
                status => Err(PluginError::Unavailable(format!(
                    "google books cover answered {status}"
                ))),
            };
        }
        Err(PluginError::Unavailable(
            "google books cover redirected too many times".into(),
        ))
    }

    /// The cover of the volume `id` names. A volume id needs no API request:
    /// its cover service is keyed by it.
    async fn cover_of(id: &ExternalId) -> Result<String, PluginError> {
        match Lookup::from_external(&id.namespace, &id.value).ok_or(PluginError::NotFound)? {
            Lookup::Volume(volume_id) => match VOLUMES.with(|c| c.get(&volume_id)) {
                Some(volume) => volume.cover().ok_or(PluginError::NotFound),
                None => Ok(api::cover_url(&volume_id, false)),
            },
            lookup @ Lookup::Isbn(_) => lookup_volume(&lookup)
                .await?
                .cover()
                .ok_or(PluginError::NotFound),
        }
    }

    struct GoogleBooks;

    impl metadata::Guest for GoogleBooks {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                text: "Book data from Google Books".into(),
                url: Some("https://books.google.com".into()),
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
                    "google books: unsupported work kind".into(),
                ));
            }
            // Not even a match by id, which would need no request, as its
            // fetch couldn't follow.
            require_key().await?;
            let hints = Hints::parse(&query.hints);
            let exact = |id: String, title: String, confidence| metadata::MetadataMatch {
                external_id: external(api::GOOGLEBOOKS, id),
                title,
                year: query.year,
                confidence,
            };
            if let Some(id) = hints.ids_in(api::GOOGLEBOOKS).find_map(api::volume_id) {
                return Ok(vec![exact(id, query.title.clone(), 0.97)]);
            }
            if let Some(isbn) = &hints.isbn
                && let Some(volume) = volume_by_isbn(isbn).await?
            {
                let title = volume.title().unwrap_or(&query.title).to_string();
                // Below an exact match from the catalog ahead of it, which
                // should win a tie.
                return Ok(vec![exact(volume.id, title, 0.97)]);
            }
            // A volume carries no runtime to tell recordings apart, so
            // Google Books matches audiobooks by ISBN alone.
            if query.kind == WorkKind::AudioBook || query.title.trim().is_empty() {
                return Ok(Vec::new());
            }
            let body = get_api(api::search_url(&query.title, &hints.authors)).await?;
            let volumes = api::parse_volumes(&body).map_err(PluginError::Internal)?;
            Ok(api::matches(&volumes, &query.title, &hints)
                .into_iter()
                .map(|m| metadata::MetadataMatch {
                    external_id: external(api::GOOGLEBOOKS, m.id),
                    title: m.title,
                    year: m.year,
                    confidence: m.confidence,
                })
                .collect())
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let lookup =
                Lookup::from_external(&id.namespace, &id.value).ok_or(PluginError::NotFound)?;
            let volume = lookup_volume(&lookup).await?;
            let series_name = match volume.series() {
                Some((series, _)) => series_name(&series).await,
                None => None,
            };
            let asked = match &lookup {
                Lookup::Isbn(isbn) => Some(isbn.as_str()),
                Lookup::Volume(_) => None,
            };
            Ok(to_wit(api::payload(&volume, asked, series_name)))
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

    impl image::Guest for GoogleBooks {
        async fn fetch(
            id: ExternalId,
            kind: ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            if kind != ImageKind::Primary {
                return Err(PluginError::NotFound);
            }
            download(cover_of(&id).await?).await
        }

        async fn list_candidates(
            id: ExternalId,
            kind: ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, PluginError> {
            if kind != ImageKind::Primary {
                return Ok(Vec::new());
            }
            require_key().await?;
            let volume_id = match Lookup::from_external(&id.namespace, &id.value)
                .ok_or(PluginError::NotFound)?
            {
                Lookup::Volume(volume_id) => volume_id,
                lookup @ Lookup::Isbn(_) => lookup_volume(&lookup).await?.id,
            };
            Ok(vec![image::ImageCandidate {
                handle: volume_id,
                kind,
                language: None,
                width: None,
                height: None,
                score: None,
            }])
        }

        async fn fetch_candidate(
            handle: String,
            preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            let id = api::volume_id(&handle)
                .ok_or_else(|| PluginError::BadInput("google books: bad cover handle".into()))?;
            download(api::cover_url(&id, preview)).await
        }
    }

    impl background::Guest for GoogleBooks {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "googlebooks: unknown background task `{task}`"
            )))
        }
    }

    export!(GoogleBooks);
}
