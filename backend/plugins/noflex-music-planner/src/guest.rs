// SPDX-License-Identifier: AGPL-3.0-only
//
// Music planner guest: sends the description to the operator's
// OpenAI-compatible endpoint through the capability-gated `host-net` import
// and answers the plan it reads back. Compiled only for wasm32; the prompt
// and parsing live in `crate::plan`.

use exports::noflex::plugin::{background, music_planner};
use noflex::plugin::{host_config, host_log, host_net, host_secrets, types::PluginError};

use crate::plan::{self, Vocabulary};

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "music-planner-plugin",
    generate_all,
});

/// Embedded plugin manifest, read by the host from the component's custom
/// section.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

/// A language model can take a while; a listener won't wait much longer.
const TIMEOUT_MS: u32 = 30_000;
const API_KEY: &str = "api_key";

struct Planner;

fn log(level: host_log::Level, message: &str) {
    host_log::log(level, "music-planner", message, &[]);
}

impl music_planner::Guest for Planner {
    async fn plan(
        request: music_planner::PlanRequest,
    ) -> Result<music_planner::MusicPlan, PluginError> {
        // Read fresh each call: settings change without a restart, and a
        // plan is rare enough that the read costs nothing.
        let config = plan::parse_config(&host_config::read())
            .map_err(|e| PluginError::Unavailable(format!("not set up: {e}")))?;
        let prompt = request.prompt.trim();
        if prompt.is_empty() {
            return Err(PluginError::BadInput("an empty description".into()));
        }
        let vocabulary = Vocabulary {
            genres: request.genres,
            moods: request.moods,
            styles: request.styles,
        };
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        match host_secrets::read(API_KEY.into()).await {
            Ok(key) if !key.is_empty() => headers.push(("Authorization".into(), format!("Bearer {key}"))),
            Ok(_) | Err(PluginError::Unavailable(_)) => {}
            Err(e) => log(
                host_log::Level::Warn,
                &format!("api_key unreadable, asking without it: {e:?}"),
            ),
        }
        let response = host_net::request(host_net::HttpRequest {
            method: "POST".into(),
            url: format!("{}/chat/completions", config.endpoint),
            headers,
            body: Some(plan::request_body(&config, prompt, &vocabulary).into_bytes()),
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await?;
        match response.status {
            200..=299 => {}
            429 => return Err(PluginError::RateLimited(30)),
            status => {
                return Err(PluginError::Unavailable(format!(
                    "the model's endpoint answered {status}"
                )));
            }
        }
        let plan = plan::parse_response(&response.body, prompt, &vocabulary)
            .map_err(PluginError::Unavailable)?;
        Ok(music_planner::MusicPlan {
            sound: plan.sound,
            year_from: plan.year_from,
            year_to: plan.year_to,
            genres: plan.genres,
            moods: plan.moods,
            styles: plan.styles,
            artists: plan.artists,
            exclude_artists: plan.exclude_artists,
            title: plan.title,
        })
    }
}

// This plugin registers no [[tasks]].
impl background::Guest for Planner {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Err(background::PluginError::BadInput(format!(
            "music-planner: unknown background task `{task}`"
        )))
    }
}

export!(Planner);
