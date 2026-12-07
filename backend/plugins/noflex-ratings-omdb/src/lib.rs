// SPDX-License-Identifier: AGPL-3.0-only
//
// OMDb ratings provider — first-party WASM plugin. It exports `ratings`
// alone: OMDb's own records are IMDb's, so another provider describes the
// work and this adds what OMDb has of IMDb, Rotten Tomatoes and Metacritic.
//
// A lookup needs an IMDb id and an administrator's key (the `api_key`
// secret); a work without the one gets no ratings, and without the other
// every call is `unavailable`. Films and series are looked up, episodes only
// with the `episodes` setting, as each costs one of a free key's 1,000
// lookups a day. Durable cache hits save lookups even after a reload;
// on a miss, a spent allowance is answered `rate-limited` for an hour
// without asking OMDb again. Parsing lives in `api` so it is testable
// off-target; this module is only the WIT glue.

mod api;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The ratings world doesn't require storage or a monotonic clock; OMDb
    // uses them to save lookups and time its allowance backoff.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:omdb;

            world omdb {
                include noflex:plugin/ratings-plugin@0.1.0;
                import noflex:plugin/host-storage@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:omdb/omdb",
        generate_all,
    });

    /// Embedded plugin manifest, preserved as a custom section in the
    /// final component so the host can read it without a post-build step.
    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use exports::noflex::plugin::{background, ratings};
    use noflex::plugin::{
        host_config, host_net, host_secrets,
        host_storage::{self, Operation, PutValue, Scope},
        types::{ExternalId, ExternalIdKind, PluginError, Rating, WorkKind},
    };
    use noflex_plugin_sdk::Shared;

    use crate::api::{self, Answer, CachedAnswer};

    const TIMEOUT_MS: u32 = 15_000;
    const SECRET_KEY: &str = "api_key";
    const NANOS_PER_SEC: u64 = 1_000_000_000;

    /// Read once: every secret read is audit-logged host-side, and a
    /// change of key reloads the plugin.
    static API_KEY: Shared<Option<String>> = Shared::new(|| None);
    static EPISODES: Shared<Option<bool>> = Shared::new(|| None);
    /// The monotonic mark before which the allowance is spent.
    static LIMITED_UNTIL: AtomicU64 = AtomicU64::new(0);

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    async fn api_key() -> Result<String, PluginError> {
        if let Some(key) = API_KEY.with(|k| k.clone()) {
            return Ok(key);
        }
        let key = match host_secrets::read(SECRET_KEY.into()).await {
            Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
            Ok(_) | Err(PluginError::Unavailable(_)) => {
                return Err(PluginError::Unavailable(
                    "omdb: no API key; set one in the OMDb plugin's settings".into(),
                ));
            }
            Err(e) => {
                return Err(PluginError::Unavailable(format!(
                    "omdb: secret `{SECRET_KEY}` unreadable: {e:?}"
                )));
            }
        };
        API_KEY.with(|k| *k = Some(key.clone()));
        Ok(key)
    }

    fn rates_episodes() -> bool {
        if let Some(episodes) = EPISODES.with(|e| *e) {
            return episodes;
        }
        let episodes = host_config::read()
            .parse::<toml::Table>()
            .ok()
            .and_then(|config| config.get("episodes").and_then(toml::Value::as_bool))
            .unwrap_or(false);
        EPISODES.with(|e| *e = Some(episodes));
        episodes
    }

    fn limited_for() -> Option<u32> {
        let left = LIMITED_UNTIL.load(Relaxed).saturating_sub(now());
        (left > 0).then(|| left.div_ceil(NANOS_PER_SEC).try_into().unwrap_or(u32::MAX))
    }

    async fn lookup(url: String) -> Result<(Answer, u16), PluginError> {
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: vec![
                ("accept".into(), "application/json".into()),
                ("user-agent".into(), api::USER_AGENT.into()),
            ],
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("omdb request failed: {e:?}")))?;
        // A refusal is JSON under 200 or 401 alike; anything else that isn't
        // is OMDb having trouble.
        match api::parse(&response.body) {
            Ok(answer) => Ok((answer, response.status)),
            Err(error) if response.status == 200 => Err(PluginError::Internal(error)),
            Err(_) => Err(PluginError::Unavailable(format!(
                "omdb answered {}",
                response.status
            ))),
        }
    }

    fn into_ratings(answer: CachedAnswer) -> Vec<Rating> {
        match answer {
            CachedAnswer::Ratings(found) => found
                .into_iter()
                .map(|r| Rating {
                    source: r.source,
                    value: r.value,
                    scale: r.scale,
                    votes: r.votes,
                })
                .collect(),
            CachedAnswer::NotFound => Vec::new(),
        }
    }

    struct Omdb;

    impl ratings::Guest for Omdb {
        fn attribution() -> Option<ratings::ProviderAttribution> {
            Some(ratings::ProviderAttribution {
                // OMDb licenses its data CC BY-NC 4.0, which asks for credit
                // and a link to the licence.
                text: "Ratings from OMDb, the Open Movie Database, licensed CC BY-NC 4.0 \
                       (creativecommons.org/licenses/by-nc/4.0)."
                    .into(),
                url: Some("https://www.omdbapi.com/".into()),
                logo: None,
            })
        }

        async fn fetch(ids: Vec<ExternalId>, kind: WorkKind) -> Result<Vec<Rating>, PluginError> {
            let rated = match kind {
                WorkKind::Movie | WorkKind::Series => true,
                WorkKind::Episode => rates_episodes(),
                _ => false,
            };
            let imdb_id = ids.iter().find(|id| id.kind == ExternalIdKind::Imdb);
            let Some(imdb_id) = imdb_id.filter(|_| rated) else {
                return Ok(Vec::new());
            };
            let key = api_key().await?;
            let Some(url) = api::lookup_url(&imdb_id.value, &key) else {
                return Ok(Vec::new());
            };
            let cache_key = format!("ratings/v1/{}", imdb_id.value);
            if let Ok(Some(entry)) = host_storage::get(Scope::Plugin, cache_key.clone()).await
                && entry.expires_unix_secs.is_some()
                && let Some(answer) = CachedAnswer::decode(&entry.value)
            {
                return Ok(into_ratings(answer));
            }
            if let Some(secs) = limited_for() {
                return Err(PluginError::RateLimited(secs));
            }

            let (answer, status) = lookup(url).await?;
            let answer = match answer {
                Answer::Ratings(found) => CachedAnswer::Ratings(found),
                Answer::NotFound => CachedAnswer::NotFound,
                Answer::KeyRefused(error) => {
                    API_KEY.with(|k| *k = None);
                    return Err(PluginError::Unavailable(format!(
                        "omdb refused the API key: {error}"
                    )));
                }
                Answer::LimitReached(_) => {
                    let secs = api::LIMIT_BACKOFF_SECS;
                    LIMITED_UNTIL.store(
                        now().saturating_add(u64::from(secs) * NANOS_PER_SEC),
                        Relaxed,
                    );
                    return Err(PluginError::RateLimited(secs));
                }
                Answer::Refused(error) => {
                    return Err(PluginError::Unavailable(format!("omdb: {error}")));
                }
            };
            let ttl_secs = answer
                .ttl_secs(status)
                .ok_or_else(|| PluginError::Unavailable(format!("omdb answered {status}")))?;
            if let Ok(value) = serde_json::to_vec(&answer) {
                let _ = host_storage::apply(
                    Scope::Plugin,
                    vec![Operation::Put(PutValue {
                        key: cache_key,
                        value,
                        ttl_secs: Some(ttl_secs),
                    })],
                )
                .await;
            }
            Ok(into_ratings(answer))
        }
    }

    impl background::Guest for Omdb {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, background::PluginError> {
            Err(background::PluginError::BadInput(format!(
                "omdb: unknown task `{task}`"
            )))
        }
    }

    export!(Omdb);
}
