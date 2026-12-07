// SPDX-License-Identifier: AGPL-3.0-only
//
// Pure mapping core of the webhook plugin: event payload → JSON body,
// config-stanza parsing, request header construction. Nothing in here
// touches the WIT bindings (the event payload conversion
// lives in the wasm-only guest module), so `cargo test` exercises this
// file on the host target.

use serde::Deserialize;
use serde_json::json;

/// Parsed `[plugin.per_plugin_config.webhook]` stanza, with any settings
/// an administrator made from the admin UI over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub url: String,
    pub scan_summaries: bool,
}

/// Parse the TOML document `host-config.read` hands over. Errors are
/// strings because the guest's only error channel for operator misconfig
/// is the log.
pub fn parse_config(raw: &str) -> Result<Config, String> {
    #[derive(Deserialize)]
    struct Stanza {
        url: Option<String>,
        #[serde(default)]
        scan_summaries: bool,
    }

    let parsed: Stanza = toml::from_str(raw).map_err(|e| format!("invalid TOML: {e}"))?;
    let url = parsed
        .url
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "missing or empty `url`".to_string())?;
    Ok(Config {
        url,
        scan_summaries: parsed.scan_summaries,
    })
}

/// One outbound notification. Mirrors the WIT `event-payload` cases the
/// webhook posts, with owned plain types so the JSON mapping is testable off-wasm;
/// field names match the WIT records verbatim.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    WorkAdded {
        work: String,
        title: String,
    },
    WorkPlayed {
        user: String,
        work: String,
        title: String,
    },
    Favorite {
        user: String,
        work: String,
        title: String,
        favorite: bool,
    },
    ProgressAtStop {
        user: String,
        work: String,
        title: String,
        position_ms: u64,
    },
    PlaybackStarted {
        user: String,
        work: String,
        title: String,
        media_file: String,
    },
    PlaybackStopped {
        user: String,
        work: String,
        title: String,
        media_file: String,
    },
    ScanCompleted {
        library: String,
        added: u64,
        updated: u64,
        removed: u64,
    },
}

impl Event {
    /// The `event` value in the POST body. Matches `DomainEvent::kind_str`,
    /// which is also what a manifest `events` filter subscribes to.
    pub fn kind_str(&self) -> &'static str {
        match self {
            Event::WorkAdded { .. } => "work-added",
            Event::WorkPlayed { .. } => "work-played",
            Event::Favorite { .. } => "favorite",
            Event::ProgressAtStop { .. } => "progress-at-stop",
            Event::PlaybackStarted { .. } => "playback-started",
            Event::PlaybackStopped { .. } => "playback-stopped",
            Event::ScanCompleted { .. } => "scan-completed",
        }
    }

    /// The JSON body POSTed to the configured URL:
    /// `{"event": "<kind>", "data": { ...variant fields... }}`.
    pub fn body(&self) -> String {
        let data = match self {
            Event::WorkAdded { work, title } => json!({ "work": work, "title": title }),
            Event::WorkPlayed { user, work, title } => {
                json!({ "user": user, "work": work, "title": title })
            }
            Event::Favorite {
                user,
                work,
                title,
                favorite,
            } => json!({
                "user": user,
                "work": work,
                "title": title,
                "favorite": favorite,
            }),
            Event::ProgressAtStop {
                user,
                work,
                title,
                position_ms,
            } => json!({
                "user": user,
                "work": work,
                "title": title,
                "position_ms": position_ms,
            }),
            Event::PlaybackStarted {
                user,
                work,
                title,
                media_file,
            }
            | Event::PlaybackStopped {
                user,
                work,
                title,
                media_file,
            } => json!({
                "user": user,
                "work": work,
                "title": title,
                "media_file": media_file,
            }),
            Event::ScanCompleted {
                library,
                added,
                updated,
                removed,
            } => json!({
                "library": library,
                "added": added,
                "updated": updated,
                "removed": removed,
            }),
        };
        json!({ "event": self.kind_str(), "data": data }).to_string()
    }
}

/// Request headers for the POST. `auth` is the `auth_token` secret — its
/// absence (none set, or the read failed) just drops the header rather
/// than failing the notification.
pub fn headers(auth: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    if let Some(token) = auth {
        headers.push(("authorization".to_string(), format!("Bearer {token}")));
    }
    headers
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn body_json(event: &Event) -> Value {
        serde_json::from_str(&event.body()).expect("body is valid JSON")
    }

    #[test]
    fn config_parses_plain_document() {
        let cfg =
            parse_config("url = \"https://ntfy.example.com/noflex\"\n").expect("valid stanza");
        assert_eq!(cfg.url, "https://ntfy.example.com/noflex");
        assert!(!cfg.scan_summaries);
    }

    #[test]
    fn scan_summary_is_opt_in_and_counts_only() {
        let cfg = parse_config("url = 'https://example.com'\nscan_summaries = true").unwrap();
        assert!(cfg.scan_summaries);
        assert_eq!(
            body_json(&Event::ScanCompleted {
                library: "library-id".into(),
                added: 3,
                updated: 2,
                removed: 1,
            }),
            json!({"event":"scan-completed", "data":{"library":"library-id", "added":3, "updated":2, "removed":1}})
        );
    }

    #[test]
    fn config_rejects_missing_or_empty_url() {
        for raw in ["other = 1", "url = \"\"", ""] {
            let err = parse_config(raw).expect_err("no url, no config");
            assert!(err.contains("url"), "error names the missing key: {err}");
        }
    }

    #[test]
    fn config_rejects_malformed_toml() {
        let err = parse_config("url = [unterminated").expect_err("garbage is rejected");
        assert!(err.contains("invalid TOML"), "{err}");
    }

    #[test]
    fn work_added_body() {
        let v = body_json(&Event::WorkAdded {
            work: "01956c1f-b8a3-77a1-8000-000000000001".into(),
            title: "The Matrix".into(),
        });
        assert_eq!(v["event"], "work-added");
        assert_eq!(v["data"]["work"], "01956c1f-b8a3-77a1-8000-000000000001");
        assert_eq!(v["data"]["title"], "The Matrix");
        assert_eq!(v["data"].as_object().unwrap().len(), 2);
    }

    #[test]
    fn work_played_body() {
        let v = body_json(&Event::WorkPlayed {
            user: "u-1".into(),
            work: "w-1".into(),
            title: "Episode 4".into(),
        });
        assert_eq!(v["event"], "work-played");
        assert_eq!(
            v["data"],
            json!({"user": "u-1", "work": "w-1", "title": "Episode 4"})
        );
    }

    #[test]
    fn favorite_body() {
        let v = body_json(&Event::Favorite {
            user: "u-1".into(),
            work: "w-1".into(),
            title: "Alien".into(),
            favorite: true,
        });
        assert_eq!(v["event"], "favorite");
        assert_eq!(
            v["data"],
            json!({"user": "u-1", "work": "w-1", "title": "Alien", "favorite": true})
        );
    }

    #[test]
    fn progress_at_stop_body() {
        let v = body_json(&Event::ProgressAtStop {
            user: "u-1".into(),
            work: "w-1".into(),
            title: "Alien".into(),
            position_ms: 540_000,
        });
        assert_eq!(v["event"], "progress-at-stop");
        assert_eq!(v["data"]["position_ms"], 540_000);
        assert_eq!(v["data"]["user"], "u-1");
    }

    #[test]
    fn playback_bodies_carry_the_media_file() {
        for (event, kind) in [
            (
                Event::PlaybackStarted {
                    user: "u-1".into(),
                    work: "w-1".into(),
                    title: "Alien".into(),
                    media_file: "mf-1".into(),
                },
                "playback-started",
            ),
            (
                Event::PlaybackStopped {
                    user: "u-1".into(),
                    work: "w-1".into(),
                    title: "Alien".into(),
                    media_file: "mf-1".into(),
                },
                "playback-stopped",
            ),
        ] {
            let v = body_json(&event);
            assert_eq!(v["event"], kind);
            assert_eq!(v["data"]["media_file"], "mf-1");
            assert_eq!(v["data"].as_object().unwrap().len(), 4);
        }
    }

    #[test]
    fn headers_without_auth() {
        assert_eq!(
            headers(None),
            vec![("content-type".to_string(), "application/json".to_string())]
        );
    }

    #[test]
    fn headers_with_auth_adds_bearer() {
        let h = headers(Some("s3cret"));
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].0, "content-type");
        assert_eq!(
            h[1],
            ("authorization".to_string(), "Bearer s3cret".to_string())
        );
    }
}
