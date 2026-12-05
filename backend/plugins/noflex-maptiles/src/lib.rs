// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' map — first-party WASM plugin. It fetches OpenFreeMap's style,
// vector tiles, fonts and sprites for the host, which caches them and serves
// them to clients from its own origin, so a viewer's address and where they
// look never reach OpenFreeMap. Off until an administrator turns on its
// `enabled` setting: until then every fetch is `unavailable` and nothing
// leaves the server. Only OpenFreeMap's own paths are served (`api`), and
// egress is allowlisted to its one host.

mod api;

#[cfg(target_arch = "wasm32")]
mod guest {
    wit_bindgen::generate!({
        inline: r#"
            package noflex:maptiles;

            world maptiles {
                include noflex:plugin/map-tiles-plugin@0.5.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:maptiles/maptiles",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use exports::noflex::plugin::{background, map_tiles};
    use noflex::plugin::{host_config, host_net, types::PluginError};
    use noflex_plugin_sdk::Shared;

    use crate::api::{self, Kind};

    const TIMEOUT_MS: u32 = 20_000;
    /// A tile or font is well under this; anything near it isn't one.
    const MAX_BYTES: usize = 8 << 20;

    static ENABLED: Shared<Option<bool>> = Shared::new(|| None);

    /// The setting is read once per load: changing it reloads the plugin.
    fn enabled() -> bool {
        if let Some(enabled) = ENABLED.with(|e| *e) {
            return enabled;
        }
        let enabled = host_config::read()
            .parse::<toml::Table>()
            .ok()
            .and_then(|config| config.get("enabled").and_then(toml::Value::as_bool))
            .unwrap_or(false);
        ENABLED.with(|e| *e = Some(enabled));
        enabled
    }

    struct MapTiles;

    impl map_tiles::Guest for MapTiles {
        fn style_path() -> Option<String> {
            enabled().then(|| api::STYLE.into())
        }

        fn attribution() -> String {
            api::ATTRIBUTION.into()
        }

        async fn fetch(path: String) -> Result<map_tiles::MapResource, PluginError> {
            if !enabled() {
                return Err(PluginError::Unavailable(
                    "the map is off; an administrator turns it on in the Photos Map plugin's settings"
                        .into(),
                ));
            }
            let kind = api::classify(&path)
                .ok_or_else(|| PluginError::BadInput("not a path the map serves".into()))?;
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: format!("{}{path}", api::ORIGIN),
                headers: vec![("user-agent".into(), api::USER_AGENT.into())],
                body: None,
                timeout_ms: Some(TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("openfreemap request failed: {e:?}")))?;
            match response.status {
                200 => {}
                404 => return Err(PluginError::NotFound),
                429 => return Err(PluginError::RateLimited(60)),
                status => {
                    return Err(PluginError::Unavailable(format!(
                        "openfreemap answered {status}"
                    )));
                }
            }
            if response.body.len() > MAX_BYTES {
                return Err(PluginError::Unavailable("openfreemap answered too much".into()));
            }
            let body = match kind {
                Kind::Json | Kind::Sprite if !path.ends_with(".png") => api::rewrite(&response.body),
                _ => response.body,
            };
            Ok(map_tiles::MapResource {
                content_type: kind.content_type(&path).into(),
                body,
                max_age_secs: kind.max_age(),
            })
        }
    }

    impl background::Guest for MapTiles {
        async fn run_task(
            task: String,
            cursor: Option<String>,
            payload: Option<String>,
        ) -> Result<background::TaskOutcome, PluginError> {
            let _ = (cursor, payload);
            Err(PluginError::BadInput(format!(
                "maptiles: unknown background task `{task}`"
            )))
        }
    }

    export!(MapTiles);
}
