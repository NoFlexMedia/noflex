// SPDX-License-Identifier: AGPL-3.0-only
//
// Audnexus audiobook metadata, chapters, covers and author photos —
// first-party WASM plugin.
//
// A recording matches only by an ASIN: the scanner's, or one another
// provider found (it fills in then, its manifest saying `enrich`). Audnexus
// fetches a book it hasn't cached from Audible on the spot and sometimes
// fails at it, so a failure or a timeout is `unavailable`, remembered for a
// while per book, and never a search error: the host moves on to the next
// provider rather than holding the work back. Request building and parsing
// live in `api` and `book`, testable off-target; this module is the WIT glue.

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
            package noflex:audnexus;

            world audnexus {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:audnexus/audnexus",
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
            BookDetails, BookSeries, ChapterMark, ExternalId, ImageKind, MetadataImage,
            MetadataPerson, PluginError, Rating, WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Book, Chapters, Region},
        book::{self, Hints},
    };

    /// Audnexus asks Audible for a book it hasn't cached, which takes a few
    /// seconds when it works.
    const TIMEOUT_MS: u32 = 20_000;
    const IMAGE_TIMEOUT_MS: u32 = 30_000;
    /// A title this close to the file's makes its ASIN a sure match.
    const SURE: f32 = 0.97;

    /// Audnexus allows 300 requests a minute; stay at half that. Queue at
    /// most 15 s so a waiting call stays inside its deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(400_000_000, 15_000_000_000));
    static REGION: Shared<Option<Region>> = Shared::new(|| None);
    static BOOKS: Shared<TtlCache<String, Book>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(3600)));
    /// Books Audnexus just failed on, asked again only after a while: an
    /// uncached book it can't fetch from Audible fails every time for a bit.
    static FAILED: Shared<TtlCache<String, ()>> =
        Shared::new(|| TtlCache::new(1024, Duration::from_secs(30 * 60)));

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    /// The configured storefront, read once: a settings change reloads the
    /// plugin.
    fn region() -> Region {
        if let Some(region) = REGION.with(|r| *r) {
            return region;
        }
        let region = host_config::read()
            .parse::<toml::Table>()
            .ok()
            .and_then(|config| {
                config
                    .get("region")
                    .and_then(toml::Value::as_str)
                    .map(Region::parse)
            })
            .unwrap_or(Region::Us);
        REGION.with(|r| *r = Some(region));
        region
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

    /// GET `url`. Anything but an answer or a 404 is `unavailable`: a 429
    /// backs the pacer off, but the host isn't asked to wait, as another
    /// provider can answer meanwhile.
    async fn get(url: String, timeout_ms: u32) -> Result<Vec<u8>, PluginError> {
        paced().await?;
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: api::headers(),
            body: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("audnexus request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            404 => Err(PluginError::NotFound),
            429 => {
                let secs = response
                    .headers
                    .iter()
                    .find(|(n, _)| {
                        n.eq_ignore_ascii_case("retry-after")
                            || n.eq_ignore_ascii_case("x-ratelimit-reset")
                    })
                    .and_then(|(_, v)| v.trim().parse().ok())
                    .unwrap_or(30);
                PACER.with(|p| p.back_off(now(), secs));
                Err(PluginError::Unavailable("audnexus is rate-limiting".into()))
            }
            status => Err(PluginError::Unavailable(format!(
                "audnexus answered {status}"
            ))),
        }
    }

    /// The book `asin` names in the configured storefront.
    async fn book(asin: &str) -> Result<Book, PluginError> {
        let key = asin.to_string();
        if let Some(book) = BOOKS.with(|c| c.get(&key)) {
            return Ok(book);
        }
        if FAILED.with(|c| c.get(&key)).is_some() {
            return Err(PluginError::Unavailable(
                "audnexus failed on this book a moment ago".into(),
            ));
        }
        let body = match get(api::book_url(region(), asin), TIMEOUT_MS).await {
            Ok(body) => body,
            Err(PluginError::Unavailable(reason)) => {
                FAILED.with(|c| c.put(key, ()));
                return Err(PluginError::Unavailable(reason));
            }
            Err(e) => return Err(e),
        };
        let book = api::parse_book(&body)
            .map_err(PluginError::Internal)?
            .ok_or(PluginError::NotFound)?;
        BOOKS.with(|c| c.put(key, book.clone()));
        Ok(book)
    }

    /// The recording's chapters; one without them still has its metadata.
    async fn chapters(asin: &str) -> Option<Chapters> {
        let body = get(api::chapters_url(region(), asin), TIMEOUT_MS)
            .await
            .ok()?;
        api::parse_chapters(&body).ok().flatten()
    }

    fn asin_id(value: String) -> ExternalId {
        ExternalId {
            namespace: "asin".into(),
            value,
        }
    }

    /// The recording `id` names; another namespace is `not-found`, so the
    /// host moves on.
    fn book_asin(id: &ExternalId) -> Option<String> {
        (id.namespace == "asin")
            .then(|| api::asin(&id.value))
            .flatten()
    }

    fn author_asin(id: &ExternalId) -> Option<String> {
        (id.namespace == api::AUTHOR_NAMESPACE)
            .then(|| api::asin(&id.value))
            .flatten()
    }

    fn to_wit(payload: api::Payload) -> metadata::MetadataPayload {
        let chapters = payload.chapters.unwrap_or(Chapters {
            chapters: Vec::new(),
            runtime_ms: None,
            lead_in_ms: None,
            lead_out_ms: None,
        });
        let mut external_ids = vec![asin_id(payload.asin)];
        if let Some(isbn) = payload.isbn {
            external_ids.push(ExternalId {
                namespace: "isbn".into(),
                value: isbn,
            });
        }
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids,
            title: payload.title,
            sort_title: None,
            original_title: None,
            year: payload.year,
            release_date: payload.release_date,
            overview: payload.overview,
            tagline: None,
            runtime_ms: payload.runtime_ms,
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
                        .asin
                        .map(|asin| ExternalId {
                            namespace: api::AUTHOR_NAMESPACE.into(),
                            value: asin,
                        })
                        .into_iter()
                        .collect(),
                    // `fetch_person` reads the author's record.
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
                    source: "audible".into(),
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
                        external_ids: s
                            .asin
                            .map(|asin| ExternalId {
                                namespace: api::SERIES_NAMESPACE.into(),
                                value: asin,
                            })
                            .into_iter()
                            .collect(),
                    })
                    .collect(),
                publisher: payload.publisher,
                imprint: None,
                language: payload.language,
                original_publication_date: None,
                edition_title: None,
                page_count: None,
                abridged: payload.abridged,
                dramatized: payload.dramatized,
                chapters: chapters
                    .chapters
                    .into_iter()
                    .map(|c| ChapterMark {
                        title: c.title,
                        start_ms: c.start_ms,
                        length_ms: c.length_ms,
                    })
                    .collect(),
                chapters_runtime_ms: chapters.runtime_ms,
                chapters_lead_in_ms: chapters.lead_in_ms,
                chapters_lead_out_ms: chapters.lead_out_ms,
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
        kind: ImageKind,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        // Only Amazon's image hosts, whatever a response named.
        let url = book::redirect_target("", url, api::IMAGE_HOSTS)
            .ok_or_else(|| PluginError::BadInput("audnexus: unexpected image host".into()))?;
        let bytes = get(url, IMAGE_TIMEOUT_MS).await?;
        let mime = book::sniff_image(&bytes).ok_or(PluginError::NotFound)?;
        let meta = image::ImageMeta {
            kind,
            language: None,
            mime: mime.into(),
            width: None,
            height: None,
        };
        Ok((meta, stream_of(bytes)))
    }

    struct Audnexus;

    impl metadata::Guest for Audnexus {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                text: "Audiobook data from Audnexus".into(),
                url: Some("https://github.com/laxamentumtech/audnexus".into()),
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
                return Ok(Vec::new());
            }
            let hints = Hints::parse(&query.hints);
            let Some(asin) = hints.asin.clone() else {
                // No title search: without an ASIN there's nothing to ask.
                return Ok(Vec::new());
            };
            let found = match book(&asin).await {
                Ok(found) => found,
                Err(PluginError::RateLimited(secs)) => return Err(PluginError::RateLimited(secs)),
                // Not in this storefront, or Audnexus can't say for now: the
                // next provider gets the work.
                Err(_) => return Ok(Vec::new()),
            };
            let evidence = found.evidence(&query.title, &hints);
            let confidence = if evidence.title >= book::TITLE_MATCH {
                SURE.max(evidence.confidence())
            } else {
                evidence.confidence()
            };
            Ok(vec![metadata::MetadataMatch {
                external_id: asin_id(found.asin.clone()),
                title: found.title().unwrap_or(&query.title).to_string(),
                year: found.year(),
                confidence,
            }])
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let asin = book_asin(&id).ok_or(PluginError::NotFound)?;
            let found = book(&asin).await?;
            let chapters = chapters(&asin).await;
            Ok(to_wit(api::payload(&found, chapters)))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(id: ExternalId) -> Result<MetadataPerson, PluginError> {
            let asin = author_asin(&id).ok_or(PluginError::NotFound)?;
            let body = get(api::author_url(region(), &asin), TIMEOUT_MS).await?;
            let author = api::parse_author(&body).map_err(PluginError::Internal)?;
            Ok(MetadataPerson {
                name: author.name.clone(),
                role: None,
                character: None,
                external_ids: vec![ExternalId {
                    namespace: api::AUTHOR_NAMESPACE.into(),
                    value: asin,
                }],
                biography: author.biography(),
                // Audible keeps no dates or birthplaces for its authors.
                born: None,
                died: None,
                birthplace: None,
            })
        }
    }

    impl image::Guest for Audnexus {
        async fn fetch(
            id: ExternalId,
            kind: ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            if kind != ImageKind::Primary {
                return Err(PluginError::NotFound);
            }
            if let Some(author) = author_asin(&id) {
                let body = get(api::author_url(region(), &author), TIMEOUT_MS).await?;
                let url = api::parse_author(&body)
                    .map_err(PluginError::Internal)?
                    .photo()
                    .ok_or(PluginError::NotFound)?;
                return download(&url, kind).await;
            }
            let asin = book_asin(&id).ok_or(PluginError::NotFound)?;
            let url = book(&asin).await?.cover().ok_or(PluginError::NotFound)?;
            download(&url, kind).await
        }

        async fn list_candidates(
            id: ExternalId,
            kind: ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, PluginError> {
            let Some(asin) = book_asin(&id).filter(|_| kind == ImageKind::Primary) else {
                return Ok(Vec::new());
            };
            Ok(book(&asin)
                .await?
                .cover()
                .map(|url| image::ImageCandidate {
                    handle: url,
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
                api::preview_url(&handle)
            } else {
                handle
            };
            download(&url, ImageKind::Primary).await
        }
    }

    impl background::Guest for Audnexus {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "audnexus: unknown background task `{task}`"
            )))
        }
    }

    export!(Audnexus);
}
