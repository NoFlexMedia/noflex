// SPDX-License-Identifier: AGPL-3.0-only
//
// Wikipedia artist biographies and album descriptions — first-party WASM
// plugin.
//
// It never matches anything. Its manifest says `enrich`, so after a music
// provider matches an artist or an album the host asks it, by the ids the
// work carries, to fill the overview the match left empty: the lead
// section of the article Wikidata links the work's MusicBrainz id to, in
// the configured language or else English, credited to Wikipedia under
// CC BY-SA with a link to the article. Request building and parsing live in
// `api`, testable off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` unused.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `metadata-plugin` world plus WASI 0.3's monotonic clock,
    // whose async `wait-until` lets the pacer sleep without blocking the
    // instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:wikipedia;

            world wikipedia {
                include noflex:plugin/metadata-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:wikipedia/wikipedia",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::{sync::OnceLock, time::Duration};

    use exports::noflex::plugin::{background, metadata};
    use noflex::plugin::{
        host_config, host_net,
        types::{ExternalId, MetadataPerson, PluginError, TextSource, WorkKind},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::api::{self, ApiError, Extract};

    const TIMEOUT_MS: u32 = 15_000;
    /// What Wikimedia asks a client to wait when it says it's lagging
    /// without saying how long.
    const LAG_BACKOFF_SECS: u32 = 5;

    /// Wikimedia asks bots to keep to about one request a second, across
    /// its wikis. Queue at most 20 s so a waiting fetch (up to three
    /// requests) stays inside its deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 20_000_000_000));
    /// Which item an id led to, or that it led to none.
    static ITEMS: Shared<TtlCache<String, Option<String>>> =
        Shared::new(|| TtlCache::new(1_024, Duration::from_secs(6 * 3_600)));
    /// Each item's article, read lately: a refresh of an album reads the
    /// same one again.
    static ARTICLES: Shared<TtlCache<String, Option<Extract>>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(3_600)));
    /// How long an id with no item or article is remembered: an editor may
    /// add one any day.
    const MISS_TTL: Duration = Duration::from_secs(3_600);
    /// The languages read, from the `language` setting; a settings change
    /// reloads the plugin.
    static LANGUAGES: OnceLock<Vec<String>> = OnceLock::new();

    fn languages() -> &'static [String] {
        LANGUAGES.get_or_init(|| {
            let config = host_config::read().parse::<toml::Table>().ok();
            let chosen = config
                .as_ref()
                .and_then(|c| c.get("language"))
                .and_then(toml::Value::as_str);
            api::languages(chosen)
        })
    }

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
        .map_err(|e| PluginError::Unavailable(format!("wikipedia request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            429 | 503 => {
                let secs = retry_after(&response.headers);
                PACER.with(|p| p.back_off(now(), secs));
                Err(PluginError::RateLimited(secs))
            }
            status => Err(PluginError::Unavailable(format!(
                "wikipedia answered {status}"
            ))),
        }
    }

    fn api_error(error: ApiError) -> PluginError {
        match error {
            ApiError::Lagged => {
                PACER.with(|p| p.back_off(now(), LAG_BACKOFF_SECS));
                PluginError::RateLimited(LAG_BACKOFF_SECS)
            }
            ApiError::Other(message) => PluginError::Unavailable(message),
        }
    }

    /// The item `id` names: its own, or the one carrying it as a statement.
    /// `None` for an id Wikidata keeps no statement of, without a request.
    async fn item(id: &ExternalId) -> Result<Option<String>, PluginError> {
        if id.namespace == api::WIKIDATA {
            return Ok(api::qid(&id.value));
        }
        let Some(statement) = api::statement_for(&id.namespace, &id.value) else {
            return Ok(None);
        };
        if let Some(found) = ITEMS.with(|c| c.get(&statement)) {
            return Ok(found);
        }
        let body = get(api::search_url(&statement)).await?;
        let found = api::parse_search(&body)
            .map_err(api_error)?
            .into_iter()
            .next();
        ITEMS.with(|c| match &found {
            Some(_) => c.put(statement, found.clone()),
            None => c.put_with_ttl(statement, None, MISS_TTL),
        });
        Ok(found)
    }

    /// The lead section of item `qid`'s article, in the first language it
    /// has one in.
    async fn article(qid: &str) -> Result<Option<Extract>, PluginError> {
        let key = qid.to_string();
        if let Some(found) = ARTICLES.with(|c| c.get(&key)) {
            return Ok(found);
        }
        let languages = languages();
        let body = get(api::sitelinks_url(qid, languages)).await?;
        let found = match api::parse_sitelinks(&body, qid, languages).map_err(api_error)? {
            Some((language, title)) => {
                let body = get(api::extract_url(&language, &title)).await?;
                api::parse_extract(&body).map_err(api_error)?
            }
            None => None,
        };
        ARTICLES.with(|c| match &found {
            Some(_) => c.put(key, found.clone()),
            None => c.put_with_ttl(key, None, MISS_TTL),
        });
        Ok(found)
    }

    fn payload(qid: String, extract: Extract) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            external_ids: vec![ExternalId {
                namespace: api::WIKIDATA.into(),
                value: qid,
            }],
            title: extract.title,
            sort_title: None,
            original_title: None,
            year: None,
            release_date: None,
            overview: Some(extract.text),
            tagline: None,
            runtime_ms: None,
            genres: Vec::new(),
            studios: Vec::new(),
            people: Vec::new(),
            images: Vec::new(),
            rating: None,
            ratings: Vec::new(),
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: None,
            album_type: None,
            overview_source: Some(TextSource {
                name: "Wikipedia".into(),
                url: Some(extract.url),
                license: Some(api::LICENSE.into()),
                license_url: Some(api::LICENSE_URL.into()),
            }),
        }
    }

    struct Wikipedia;

    impl metadata::Guest for Wikipedia {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                text: "Biographies and album descriptions from Wikipedia, under CC BY-SA 4.0"
                    .into(),
                url: Some("https://www.wikipedia.org".into()),
                logo: None,
            })
        }

        fn supports(kind: WorkKind) -> bool {
            matches!(kind, WorkKind::Artist | WorkKind::Album)
        }

        async fn search(
            _query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
            // Only ever asked to fill in, by the ids a match found.
            Ok(Vec::new())
        }

        async fn fetch(id: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
            let qid = item(&id).await?.ok_or(PluginError::NotFound)?;
            let extract = article(&qid).await?.ok_or(PluginError::NotFound)?;
            Ok(payload(qid, extract))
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

    impl background::Guest for Wikipedia {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "wikipedia: unknown background task `{task}`"
            )))
        }
    }

    export!(Wikipedia);
}
