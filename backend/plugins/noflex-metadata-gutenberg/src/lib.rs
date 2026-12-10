// SPDX-License-Identifier: AGPL-3.0-only
//
// Project Gutenberg ebook metadata and covers — first-party WASM plugin.
//
// Matches only the ebook the scanner names with a `gutenberg:<n>` hint and
// reads that book's RDF, the catalog file Gutenberg offers robots; its
// website, search included, is for people. Requests are at least 2 s apart
// as its robot policy asks. Parsing lives in `api` and `book`, testable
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
            package noflex:gutenberg;

            world gutenberg {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:gutenberg/gutenberg",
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
            BookDetails, ExternalId, ImageKind, MetadataImage, MetadataPerson, PluginError,
            WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, Ebook},
        book::{self, Hints, Hop},
    };

    const TIMEOUT_MS: u32 = 20_000;
    const MAX_HOPS: usize = 3;

    /// Gutenberg's robot policy waits 2 s between requests; queue at most
    /// 20 s.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(2_000_000_000, 20_000_000_000));
    /// The host fetches its pick right after searching, then the cover.
    static EBOOKS: Shared<TtlCache<u64, Ebook>> =
        Shared::new(|| TtlCache::new(64, Duration::from_secs(3600)));

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    async fn get(url: String) -> Result<Vec<u8>, PluginError> {
        let mut url = url;
        for _ in 0..MAX_HOPS {
            let now = now();
            let slot = PACER
                .with(|p| p.reserve(now))
                .map_err(PluginError::RateLimited)?;
            if slot > now {
                wasi::clocks::monotonic_clock::wait_until(slot).await;
            }
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: api::headers(),
                body: None,
                timeout_ms: Some(TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("gutenberg request failed: {e:?}")))?;
            match book::hop(&url, response.status, &response.headers, api::HOSTS) {
                Hop::Final => {}
                Hop::Follow(next) => {
                    url = next;
                    continue;
                }
                Hop::Refused => {
                    return Err(PluginError::Unavailable(
                        "gutenberg redirected somewhere unexpected".into(),
                    ));
                }
            }
            return match response.status {
                200 => Ok(response.body),
                404 => Err(PluginError::NotFound),
                429 => {
                    let secs = 60;
                    PACER.with(|p| p.back_off(now, secs));
                    Err(PluginError::RateLimited(secs))
                }
                status => Err(PluginError::Unavailable(format!(
                    "gutenberg answered {status}"
                ))),
            };
        }
        Err(PluginError::Unavailable(
            "gutenberg redirected too many times".into(),
        ))
    }

    async fn ebook(number: u64) -> Result<Ebook, PluginError> {
        if let Some(ebook) = EBOOKS.with(|c| c.get(&number)) {
            return Ok(ebook);
        }
        let body = get(api::rdf_url(number)).await?;
        let ebook = api::parse(&body).map_err(PluginError::Internal)?;
        if ebook.number != number {
            return Err(PluginError::Internal(
                "gutenberg sent another book's RDF".into(),
            ));
        }
        EBOOKS.with(|c| c.put(number, ebook.clone()));
        Ok(ebook)
    }

    const GUTENBERG: &str = "gutenberg";
    /// A person's agent number, apart from ebook numbers so neither is
    /// mistaken for the other.
    const GUTENBERG_AGENT: &str = "gutenberg-agent";

    fn ebook_id(number: impl ToString) -> ExternalId {
        ExternalId {
            namespace: GUTENBERG.into(),
            value: number.to_string(),
        }
    }

    fn number(id: &ExternalId) -> Option<u64> {
        (id.namespace == GUTENBERG)
            .then(|| api::number(&id.value))
            .flatten()
    }

    fn to_wit(ebook: Ebook) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![ebook_id(ebook.number)],
            title: ebook.title,
            sort_title: None,
            original_title: ebook.original_title,
            year: ebook.year,
            release_date: ebook.issued,
            overview: ebook.overview,
            tagline: None,
            runtime_ms: None,
            genres: ebook.genres,
            studios: Vec::new(),
            people: ebook
                .people
                .into_iter()
                .map(|p| MetadataPerson {
                    name: p.name,
                    role: Some(p.role.into()),
                    character: None,
                    external_ids: p
                        .agent
                        .map(|agent| ExternalId {
                            namespace: GUTENBERG_AGENT.into(),
                            value: agent.to_string(),
                        })
                        .into_iter()
                        .collect(),
                    biography: None,
                    born: p.born,
                    died: p.died,
                    birthplace: None,
                })
                .collect(),
            images: ebook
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
            ratings: Vec::new(),
            original_language: None,
            origin_countries: Vec::new(),
            keywords: ebook.keywords,
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: ebook.subtitle,
                series: Vec::new(),
                publisher: Some("Project Gutenberg".into()),
                imprint: None,
                language: ebook.language,
                original_publication_date: ebook.year.map(|y| format!("{y:04}")),
                edition_title: None,
                page_count: None,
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

    async fn cover(
        id: &ExternalId,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        let number = number(id).ok_or(PluginError::NotFound)?;
        let url = ebook(number).await?.cover.ok_or(PluginError::NotFound)?;
        let bytes = get(url).await?;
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

    struct Gutenberg;

    impl metadata::Guest for Gutenberg {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                text: "From Project Gutenberg".into(),
                url: Some("https://www.gutenberg.org".into()),
                logo: None,
            })
        }

        fn supports(kind: WorkKind) -> bool {
            kind == WorkKind::Book
        }

        async fn search(
            query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
            if query.kind != WorkKind::Book {
                return Err(PluginError::BadInput(
                    "gutenberg: unsupported work kind".into(),
                ));
            }
            let Some(number) = Hints::parse(&query.hints).gutenberg else {
                return Ok(Vec::new());
            };
            let ebook = match ebook(number).await {
                Ok(ebook) => ebook,
                Err(PluginError::NotFound) => return Ok(Vec::new()),
                Err(e) => return Err(e),
            };
            if ebook.is_sound {
                return Ok(Vec::new());
            }
            Ok(vec![metadata::MetadataMatch {
                external_id: ebook_id(number),
                title: ebook.title,
                year: ebook.year,
                confidence: 1.0,
            }])
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let number = number(&id).ok_or(PluginError::NotFound)?;
            Ok(to_wit(ebook(number).await?))
        }

        async fn fetch_children(
            _parent: ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
            Ok(Vec::new())
        }

        // An agent's years come with each book's credits; Gutenberg offers
        // robots nothing more about a person.
        async fn fetch_person(_id: ExternalId) -> Result<MetadataPerson, PluginError> {
            Err(PluginError::NotFound)
        }
    }

    impl image::Guest for Gutenberg {
        async fn fetch(
            id: ExternalId,
            kind: ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            if kind != ImageKind::Primary {
                return Err(PluginError::NotFound);
            }
            cover(&id).await
        }

        async fn list_candidates(
            id: ExternalId,
            kind: ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, PluginError> {
            let Some(number) = number(&id).filter(|_| kind == ImageKind::Primary) else {
                return Ok(Vec::new());
            };
            Ok(ebook(number)
                .await?
                .cover
                .map(|_| image::ImageCandidate {
                    handle: number.to_string(),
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
            _preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
            // The medium cover is already picker-sized.
            cover(&ebook_id(handle)).await
        }
    }

    impl background::Guest for Gutenberg {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "gutenberg: unknown background task `{task}`"
            )))
        }
    }

    export!(Gutenberg);
}
