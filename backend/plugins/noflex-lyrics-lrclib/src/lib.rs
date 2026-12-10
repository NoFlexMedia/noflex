// SPDX-License-Identifier: AGPL-3.0-only
//
// LRCLIB online lyrics — first-party WASM plugin.
//
// The host asks about a track whose files carry no lyrics. LRCLIB is asked
// for the exact recording (artist, title, album and length), then, when it
// knows none, searched by artist and title for the closest in length; timed
// lyrics are preferred over plain. The host keeps the answer, and when to
// ask again after a miss, so this plugin keeps only a short cache. Request
// building and parsing live in `api`, testable off-target; this module is
// the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// `api` unused.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `lyrics-plugin` world plus WASI 0.3's monotonic clock,
    // whose async `wait-until` lets the pacer sleep without blocking the
    // instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:lrclib;

            world lrclib {
                include noflex:plugin/lyrics-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:lrclib/lrclib",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, lyrics};
    use noflex::plugin::{
        host_net,
        types::{PluginError, TextSource},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::api::{self, Record, Track};

    const TIMEOUT_MS: u32 = 12_000;
    /// What to wait when LRCLIB is busy without saying for how long.
    const BUSY_BACKOFF_SECS: u32 = 30;

    /// LRCLIB asks for no particular pace; two requests a second keeps a
    /// library's worth of first plays from crowding it. Queue at most 10 s.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(500_000_000, 10_000_000_000));
    /// Answers given lately, misses included: two devices opening one
    /// track's lyrics at once ask once.
    static ANSWERS: Shared<TtlCache<String, Option<Record>>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(600)));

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

    /// GET `url`, its status and body; a busy server is a rate limit.
    async fn get(url: String) -> Result<(u16, Vec<u8>), PluginError> {
        paced().await?;
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: api::headers(),
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("lrclib request failed: {e:?}")))?;
        if matches!(response.status, 429 | 503) {
            let secs = response
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("retry-after"))
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(BUSY_BACKOFF_SECS);
            PACER.with(|p| p.back_off(now(), secs));
            return Err(PluginError::RateLimited(secs));
        }
        Ok((response.status, response.body))
    }

    async fn find(track: &Track) -> Result<Option<Record>, PluginError> {
        let (status, body) = get(api::get_url(track)).await?;
        if let Some(record) = api::parse_get(status, &body).map_err(PluginError::Unavailable)? {
            return Ok(Some(record));
        }
        let (status, body) = get(api::search_url(track)).await?;
        if status != 200 {
            return Err(PluginError::Unavailable(format!(
                "lrclib answered {status}"
            )));
        }
        api::best_hit(&body, track).map_err(PluginError::Unavailable)
    }

    struct Lrclib;

    impl lyrics::Guest for Lrclib {
        async fn fetch(query: lyrics::LyricsQuery) -> Result<lyrics::LyricsAnswer, PluginError> {
            let track = Track::new(
                &query.artist,
                &query.title,
                query.album.as_deref(),
                query.duration_ms,
            );
            if !track.askable() {
                return Err(PluginError::NotFound);
            }
            let key = api::get_url(&track);
            let record = match ANSWERS.with(|c| c.get(&key)) {
                Some(cached) => cached,
                None => {
                    let found = find(&track).await?;
                    ANSWERS.with(|c| c.put(key, found.clone()));
                    found
                }
            };
            let record = record.ok_or(PluginError::NotFound)?;
            let (synced, plain) = record.words();
            if !record.instrumental && synced.is_none() && plain.is_none() {
                return Err(PluginError::NotFound);
            }
            Ok(lyrics::LyricsAnswer {
                synced,
                plain,
                instrumental: record.instrumental,
                source: TextSource {
                    name: "LRCLIB".into(),
                    url: Some("https://lrclib.net".into()),
                    license: None,
                    license_url: None,
                },
            })
        }
    }

    impl background::Guest for Lrclib {
        async fn run_task(
            task: String,
            _cursor: Option<String>,
            _payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            Err(PluginError::BadInput(format!(
                "lrclib: unknown background task `{task}`"
            )))
        }
    }

    export!(Lrclib);
}
