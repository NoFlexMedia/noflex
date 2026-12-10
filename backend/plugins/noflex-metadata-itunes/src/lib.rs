// SPDX-License-Identifier: AGPL-3.0-only
//
// Apple Books audiobooks through the iTunes Search API — first-party WASM
// plugin.
//
// The API names neither narrator nor runtime, so a match is by title and
// author alone and scores below a provider that knows the recording
// unless both are exact.
// Apple allows about 20 requests a minute, so answers are cached for a day.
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
            package noflex:itunes;

            world itunes {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:itunes/itunes",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, image, metadata};
    use noflex::plugin::{
        host_config, host_net,
        types::{
            BookDetails, ExternalId, ImageKind, MetadataImage, MetadataPerson, PluginError,
            WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Audiobook},
        book::{self, Hints},
    };

    const TIMEOUT_MS: u32 = 15_000;
    const IMAGE_TIMEOUT_MS: u32 = 30_000;
    const DAY: Duration = Duration::from_secs(24 * 3600);

    /// One request every 3 s, under Apple's ~20 a minute; queue at most
    /// 15 s.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(3_000_000_000, 15_000_000_000));
    static COUNTRY: Shared<Option<String>> = Shared::new(|| None);
    static SEARCHES: Shared<TtlCache<String, Vec<Audiobook>>> =
        Shared::new(|| TtlCache::new(256, DAY));
    static BOOKS: Shared<TtlCache<u64, Audiobook>> = Shared::new(|| TtlCache::new(512, DAY));

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    /// The configured store, read once: a settings change reloads the
    /// plugin.
    fn country() -> String {
        if let Some(country) = COUNTRY.with(|c| c.clone()) {
            return country;
        }
        let country = host_config::read()
            .parse::<toml::Table>()
            .ok()
            .and_then(|config| {
                config
                    .get("country")
                    .and_then(toml::Value::as_str)
                    .map(api::country)
            })
            .unwrap_or_else(|| "us".into());
        COUNTRY.with(|c| *c = Some(country.clone()));
        country
    }

    async fn get(url: String, paced: bool, timeout_ms: u32) -> Result<Vec<u8>, PluginError> {
        if paced {
            let now = now();
            let slot = PACER
                .with(|p| p.reserve(now))
                .map_err(PluginError::RateLimited)?;
            if slot > now {
                wasi::clocks::monotonic_clock::wait_until(slot).await;
            }
        }
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: api::headers(),
            body: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("itunes request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            404 => Err(PluginError::NotFound),
            // Apple answers 403 as well as 429 past its rate.
            403 | 429 | 503 => {
                let secs = 60;
                PACER.with(|p| p.back_off(now(), secs));
                Err(PluginError::RateLimited(secs))
            }
            status => Err(PluginError::Unavailable(format!(
                "itunes answered {status}"
            ))),
        }
    }

    async fn search(url: String) -> Result<Vec<Audiobook>, PluginError> {
        if let Some(found) = SEARCHES.with(|c| c.get(&url)) {
            return Ok(found);
        }
        let body = get(url.clone(), true, TIMEOUT_MS).await?;
        let found = api::parse(&body).map_err(PluginError::Internal)?;
        SEARCHES.with(|c| c.put(url, found.clone()));
        BOOKS.with(|c| {
            for book in &found {
                c.put(book.id(), book.clone());
            }
        });
        Ok(found)
    }

    const ITUNES: &str = "itunes";

    fn itunes_id(id: u64) -> ExternalId {
        ExternalId {
            namespace: ITUNES.into(),
            value: id.to_string(),
        }
    }

    async fn audiobook(id: &ExternalId) -> Result<Audiobook, PluginError> {
        let id = (id.namespace == ITUNES)
            .then(|| api::collection_id(&id.value))
            .flatten()
            .ok_or(PluginError::NotFound)?;
        if let Some(book) = BOOKS.with(|c| c.get(&id)) {
            return Ok(book);
        }
        let body = get(api::lookup_url(&country(), id), true, TIMEOUT_MS).await?;
        let book = api::parse(&body)
            .map_err(PluginError::Internal)?
            .into_iter()
            .find(|b| b.id() == id)
            .ok_or(PluginError::NotFound)?;
        BOOKS.with(|c| c.put(id, book.clone()));
        Ok(book)
    }

    fn to_wit(payload: api::Payload) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![itunes_id(payload.id)],
            title: payload.title,
            sort_title: None,
            original_title: None,
            // Apple knows only the recording's release; it's the best year it
            // has for the book too.
            year: payload.year,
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
                    external_ids: Vec::new(),
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images: payload
                .artwork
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
            ratings: Vec::new(),
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: None,
                series: Vec::new(),
                publisher: payload.publisher,
                imprint: None,
                language: None,
                original_publication_date: None,
                edition_title: None,
                page_count: None,
                abridged: payload.abridged,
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
        url: &str,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        let url = book::redirect_target("", url, api::IMAGE_HOSTS)
            .ok_or_else(|| PluginError::BadInput("itunes: unexpected image host".into()))?;
        let bytes = get(url, false, IMAGE_TIMEOUT_MS).await?;
        let mime = book::sniff_image(&bytes).ok_or(PluginError::NotFound)?;
        let meta = image::ImageMeta {
            kind: ImageKind::Primary,
            language: None,
            mime: mime.into(),
            width: None,
            height: None,
        };
        Ok((meta, stream_of(bytes)))
    }

    struct Itunes;

    impl metadata::Guest for Itunes {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                text: "Audiobook data from Apple Books".into(),
                url: Some("https://books.apple.com".into()),
                logo: None,
            })
        }

        fn supports(kind: WorkKind) -> bool {
            kind == WorkKind::AudioBook
        }

        async fn search(
            query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
            if query.kind != WorkKind::AudioBook {
                return Err(PluginError::BadInput(
                    "itunes: unsupported work kind".into(),
                ));
            }
            if query.title.trim().is_empty() {
                return Ok(Vec::new());
            }
            let hints = Hints::parse(&query.hints);
            let url = api::search_url(
                &country(),
                &query.title,
                hints.authors.first().map(String::as_str),
            );
            let mut matches: Vec<metadata::MetadataMatch> = search(url)
                .await?
                .iter()
                .map(|b| metadata::MetadataMatch {
                    external_id: itunes_id(b.id()),
                    title: b.title().0,
                    year: b.year(),
                    confidence: b.confidence(&query.title, &hints),
                })
                .collect();
            matches.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
            Ok(matches)
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            Ok(to_wit(api::payload(&audiobook(&id).await?)))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        // The Search API knows an author by name and store link alone.
        async fn fetch_person(_id: ExternalId) -> Result<MetadataPerson, PluginError> {
            Err(PluginError::NotFound)
        }
    }

    impl image::Guest for Itunes {
        async fn fetch(
            id: ExternalId,
            kind: ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            if kind != ImageKind::Primary {
                return Err(PluginError::NotFound);
            }
            let url = audiobook(&id)
                .await?
                .artwork()
                .ok_or(PluginError::NotFound)?;
            download(&url).await
        }

        async fn list_candidates(
            id: ExternalId,
            kind: ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, PluginError> {
            if kind != ImageKind::Primary || id.namespace != ITUNES {
                return Ok(Vec::new());
            }
            Ok(audiobook(&id)
                .await?
                .artwork()
                .map(|handle| image::ImageCandidate {
                    handle,
                    kind,
                    language: None,
                    width: None,
                    height: None,
                    score: None,
                })
                .into_iter()
                .collect())
        }

        async fn fetch_candidate(
            handle: String,
            preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            let url = if preview {
                handle.replace("3000x3000bb", "600x600bb")
            } else {
                handle
            };
            download(&url).await
        }
    }

    impl background::Guest for Itunes {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "itunes: unknown background task `{task}`"
            )))
        }
    }

    export!(Itunes);
}
