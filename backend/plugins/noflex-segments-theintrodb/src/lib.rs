// SPDX-License-Identifier: AGPL-3.0-only
//
// TheIntroDB skip markers — first-party WASM plugin. It exports `segments`
// alone: the host asks it for editions it can't time itself, and it answers
// with the recap, intro, credits and preview ranges TheIntroDB's
// contributors timed, checked but not clamped (the host checks each against
// the edition's runtime).
//
// Lookups need no key; an administrator's optional `api_key` secret raises
// TheIntroDB's limits. Answers are cached in host-storage for the household
// (a day when they carry an intro and credits, six hours otherwise, misses
// included), so a reload or a second edition of one release asks again only
// once they expire. Nothing is ever submitted upstream.
//
// Pacing follows the burst ceiling TheIntroDB reports, keeping a fifth of
// it back, and every wait stays inside the host's 30 s call deadline:
// past it a call answers `rate-limited` instead of waiting. Request
// building and parsing live in `api` so they are testable off-target; this
// module is only the WIT glue.

mod api;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The segments world plus WASI 0.3's monotonic clock, whose async
    // `wait-until` lets pacing and retries sleep without blocking the
    // instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:theintrodb;

            world theintrodb {
                include noflex:plugin/segments-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:theintrodb/theintrodb",
        generate_all,
    });

    /// Embedded plugin manifest, preserved as a custom section in the
    /// final component so the host can read it without a post-build step.
    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::{
        collections::HashSet,
        sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use exports::noflex::plugin::{background, segments};
    use noflex::plugin::{
        host_net, host_secrets,
        host_storage::{self, Operation, PutValue, Scope},
        types::{ExternalId, PluginError, WorkKind},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache};

    use crate::api::{self, Answer, Bucket, Cached, Kind, Outcome, Query, Refusal, Request};

    const NANOS_PER_SEC: u64 = 1_000_000_000;
    const SECRET_KEY: &str = "api_key";
    /// Everything a call waits for (pacing, a coalesced lookup, retries)
    /// fits in this, leaving the host's 30 s deadline a margin.
    const BUDGET_NS: u64 = 25 * NANOS_PER_SEC;
    const TIMEOUT_MS: u32 = 10_000;
    const RETRIES: u32 = 3;
    /// A Cloudflare block isn't about one title, and more lookups can
    /// prolong it.
    const BLOCKED_SECS: u64 = 300;
    /// How often a call waiting on another's identical lookup checks back.
    const POLL_NS: u64 = 50_000_000;

    static BUCKET: Shared<Bucket> = Shared::new(Bucket::default);
    /// The monotonic mark before which Cloudflare's block stands.
    static BLOCKED_UNTIL: AtomicU64 = AtomicU64::new(0);
    /// Read once: every secret read is audit-logged host-side, and a
    /// change of key reloads the plugin.
    static API_KEY: Shared<Option<Option<String>>> = Shared::new(|| None);
    static KEY_REFUSED: AtomicBool = AtomicBool::new(false);
    /// Answers in front of host-storage, so a burst for one release asks
    /// the host once; expiry matches the stored copy's.
    static ANSWERS: Shared<TtlCache<String, Cached>> =
        Shared::new(|| TtlCache::new(512, Duration::from_secs(u64::from(api::PARTIAL_TTL_SECS))));
    /// The last failure per lookup, so calls that waited on it share it
    /// rather than each asking again.
    static FAILURES: Shared<TtlCache<String, PluginError>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(5)));
    /// Titles whose own daily budget is spent, with the mark it resets at.
    static TITLE_LIMITED: Shared<TtlCache<String, u64>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(25 * 3600)));
    /// Lookups some call is making now.
    static IN_FLIGHT: Shared<HashSet<String>> = Shared::new(HashSet::new);

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    fn secs_until(mark: u64) -> Option<u32> {
        let left = mark.saturating_sub(now());
        (left > 0).then(|| left.div_ceil(NANOS_PER_SEC).try_into().unwrap_or(u32::MAX))
    }

    async fn api_key() -> Option<String> {
        if let Some(key) = API_KEY.with(|k| k.clone()) {
            return key;
        }
        // Unset is the usual case, and the key only raises limits, so an
        // unreadable one looks up anonymously too.
        let key = host_secrets::read(SECRET_KEY.into())
            .await
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        API_KEY.with(|k| *k = Some(key.clone()));
        key
    }

    /// Takes `key` out of [`IN_FLIGHT`] however the call ends, a cancelled
    /// one included.
    struct Flight(String);

    impl Drop for Flight {
        fn drop(&mut self) {
            IN_FLIGHT.with(|set| set.remove(&self.0));
        }
    }

    /// Waits until `mark`, or answers how long the caller should come back
    /// after when that is past `deadline`.
    async fn sleep_until(mark: u64, deadline: u64) -> Result<(), PluginError> {
        if mark > deadline {
            return Err(PluginError::RateLimited(secs_until(mark).unwrap_or(1)));
        }
        if mark > now() {
            wasi::clocks::monotonic_clock::wait_until(mark).await;
        }
        Ok(())
    }

    /// One lookup, paced, retrying a server error with backoff while the
    /// budget allows.
    async fn look_up(request: &Request, deadline: u64) -> Result<Cached, PluginError> {
        let key = api_key().await;
        let mut headers = vec![
            ("accept".to_string(), "application/json".to_string()),
            ("user-agent".to_string(), api::USER_AGENT.to_string()),
        ];
        if let Some(key) = &key {
            headers.push(("authorization".into(), format!("Bearer {key}")));
        }
        let mut attempt = 0;
        loop {
            let sent = now();
            let slot = BUCKET
                .with(|b| b.reserve(sent, deadline.saturating_sub(sent)))
                .map_err(PluginError::RateLimited)?;
            sleep_until(slot, deadline).await?;
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: request.url(),
                headers: headers.clone(),
                body: None,
                timeout_ms: Some(TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("theintrodb request failed: {e:?}")))?;
            if let Some(ceiling) = api::ceiling(&response.headers) {
                BUCKET.with(|b| b.follow(ceiling));
            }
            if let Some(secs) = api::exhausted_for(&response.headers) {
                BUCKET.with(|b| b.hold(sent, secs));
            }
            match api::classify(response.status, &response.headers, &response.body) {
                Outcome::Found(answer) => return Ok(Cached::Found(answer)),
                Outcome::NotFound => return Ok(Cached::NotFound),
                Outcome::Limited(secs) => {
                    BUCKET.with(|b| b.hold(sent, secs));
                    return Err(PluginError::RateLimited(secs));
                }
                Outcome::TitleLimited(secs) => {
                    let until = sent.saturating_add(u64::from(secs) * NANOS_PER_SEC);
                    TITLE_LIMITED.with(|c| {
                        c.put_with_ttl(request.cache_key(), until, Duration::from_secs(secs.into()))
                    });
                    return Err(PluginError::RateLimited(secs));
                }
                Outcome::Blocked => {
                    BLOCKED_UNTIL.store(sent + BLOCKED_SECS * NANOS_PER_SEC, Relaxed);
                    return Err(blocked());
                }
                Outcome::KeyRefused if key.is_some() => {
                    KEY_REFUSED.store(true, Relaxed);
                    return Err(key_refused());
                }
                Outcome::KeyRefused => {
                    return Err(PluginError::Unavailable(
                        "theintrodb refused an anonymous lookup".into(),
                    ));
                }
                Outcome::ServerError(status) => {
                    let backoff = u64::from(1u32 << attempt) * NANOS_PER_SEC;
                    let retry_at = now() + backoff;
                    let fits = retry_at + u64::from(TIMEOUT_MS) * 1_000_000 <= deadline;
                    if attempt == RETRIES || !fits {
                        return Err(PluginError::Unavailable(format!(
                            "theintrodb answered {status}; it may be down"
                        )));
                    }
                    attempt += 1;
                    sleep_until(retry_at, deadline).await?;
                }
                Outcome::BadRequest(reason) => {
                    return Err(PluginError::BadInput(format!(
                        "theintrodb refused the lookup: {reason}"
                    )));
                }
                Outcome::Failed(reason) => return Err(PluginError::Unavailable(reason)),
            }
        }
    }

    fn blocked() -> PluginError {
        PluginError::Unavailable(format!(
            "theintrodb: Cloudflare is blocking this server's lookups; \
             trying again in {} minutes",
            BLOCKED_SECS / 60
        ))
    }

    fn key_refused() -> PluginError {
        PluginError::Unavailable(
            "theintrodb refused the API key; correct or clear it in the TheIntroDB plugin's settings"
                .into(),
        )
    }

    /// A stored answer and how long it has left.
    async fn stored(key: &str) -> Option<(Cached, Duration)> {
        let entry = host_storage::get(Scope::Plugin, key.into()).await.ok()??;
        let expires = u64::try_from(entry.expires_unix_secs?).ok()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let left = Duration::from_secs(expires.checked_sub(now)?.max(1));
        Some((Cached::decode(&entry.value)?, left))
    }

    async fn store(key: String, answer: &Cached) {
        let ttl_secs = answer.ttl_secs();
        ANSWERS.with(|c| {
            c.put_with_ttl(
                key.clone(),
                answer.clone(),
                Duration::from_secs(ttl_secs.into()),
            )
        });
        if let Some(value) = answer.encode() {
            // A full store (its 4,096 records) only costs a later lookup.
            let _ = host_storage::apply(
                Scope::Plugin,
                vec![Operation::Put(PutValue {
                    key,
                    value,
                    ttl_secs: Some(ttl_secs),
                })],
            )
            .await;
        }
    }

    /// The answer for `request`, from a cache, another call's identical
    /// lookup, or TheIntroDB.
    async fn answer(request: &Request, deadline: u64) -> Result<Cached, PluginError> {
        let key = request.cache_key();
        let _flight = loop {
            if let Some(answer) = ANSWERS.with(|c| c.get(&key)) {
                return Ok(answer);
            }
            if let Some(error) = FAILURES.with(|c| c.get(&key)) {
                return Err(error);
            }
            if IN_FLIGHT.with(|set| set.insert(key.clone())) {
                break Flight(key.clone());
            }
            sleep_until(now() + POLL_NS, deadline).await?;
        };
        if let Some((answer, left)) = stored(&key).await {
            ANSWERS.with(|c| c.put_with_ttl(key.clone(), answer.clone(), left));
            return Ok(answer);
        }
        if let Some(secs) = TITLE_LIMITED.with(|c| c.get(&key)).and_then(secs_until) {
            return Err(PluginError::RateLimited(secs));
        }
        if secs_until(BLOCKED_UNTIL.load(Relaxed)).is_some() {
            return Err(blocked());
        }
        if KEY_REFUSED.load(Relaxed) {
            return Err(key_refused());
        }
        match look_up(request, deadline).await {
            Ok(answer) => {
                store(key, &answer).await;
                Ok(answer)
            }
            Err(error) => {
                FAILURES.with(|c| c.put(key, error.clone()));
                Err(error)
            }
        }
    }

    fn query(query: &segments::SegmentQuery) -> Result<Query, PluginError> {
        let ids = |ids: &[ExternalId]| {
            ids.iter()
                .filter_map(|id| {
                    let kind = match id.namespace.as_str() {
                        "tvdb" => api::IdKind::Tvdb,
                        "tmdb" => api::IdKind::Tmdb,
                        "imdb" => api::IdKind::Imdb,
                        _ => return None,
                    };
                    Some((kind, id.value.clone()))
                })
                .collect()
        };
        let episode = match query.kind {
            WorkKind::Movie => None,
            WorkKind::Episode => match (query.season, query.episode) {
                (Some(season), Some(episode)) => Some((season, episode)),
                _ => {
                    return Err(PluginError::BadInput(
                        "theintrodb: an episode needs its season and episode numbers".into(),
                    ));
                }
            },
            _ => {
                return Err(PluginError::BadInput(
                    "theintrodb: only films and episodes have segments".into(),
                ));
            }
        };
        Ok(Query {
            episode,
            ids: ids(&query.external_ids),
            series_ids: ids(&query.series_external_ids),
            duration_ms: query.duration_ms,
        })
    }

    fn wit_kind(kind: Kind) -> segments::SegmentKind {
        match kind {
            Kind::Recap => segments::SegmentKind::Recap,
            Kind::Intro => segments::SegmentKind::Intro,
            Kind::Credits => segments::SegmentKind::Credits,
            Kind::Preview => segments::SegmentKind::Preview,
        }
    }

    fn to_wit(answer: Answer) -> segments::SegmentsAnswer {
        segments::SegmentsAnswer {
            segments: answer
                .segments
                .into_iter()
                .map(|s| segments::RemoteSegment {
                    kind: wit_kind(s.kind),
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    confidence: s.confidence,
                })
                .collect(),
            absent: answer.absent.into_iter().map(wit_kind).collect(),
            matched_duration_ms: answer.matched_duration_ms,
        }
    }

    struct TheIntroDb;

    impl segments::Guest for TheIntroDb {
        async fn fetch(
            query: segments::SegmentQuery,
        ) -> Result<segments::SegmentsAnswer, PluginError> {
            let deadline = now() + BUDGET_NS;
            let request = Request::new(&self::query(&query)?).map_err(|refusal| match refusal {
                Refusal::NoId => PluginError::NotFound,
                Refusal::Bad(reason) => PluginError::BadInput(reason),
            })?;
            match answer(&request, deadline).await? {
                Cached::Found(answer) => Ok(to_wit(answer)),
                Cached::NotFound => Err(PluginError::NotFound),
            }
        }
    }

    // -------- Background hook (stub — this plugin registers no [[tasks]]) --------

    impl background::Guest for TheIntroDb {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, background::PluginError> {
            Err(background::PluginError::BadInput(format!(
                "theintrodb: unknown task `{task}`"
            )))
        }
    }

    export!(TheIntroDb);
}
