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
    RequestChanged(Box<RequestChange>),
    ReportChanged(Box<ReportChange>),
}

/// A `request-changed` event, with its enums as the strings the WIT names
/// them by (`partly-available`, `partially_available` for a status, as
/// the GraphQL API spells it in lower case).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RequestChange {
    pub request: String,
    pub action: String,
    /// `movie` or `series`.
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    /// `(namespace, value)`: `("tmdb", "movie/603")`.
    pub external_ids: Vec<(String, String)>,
    pub quality_4k: bool,
    pub seasons: Vec<u32>,
    pub status: String,
    pub actor: Option<String>,
    pub requester: Option<String>,
    pub note: Option<String>,
    pub detail: Option<String>,
}

impl RequestChange {
    /// One line for a chat or a push notification, so a receiver that only
    /// shows text (ntfy, Gotify) reads it as is.
    pub fn message(&self) -> String {
        let what = match self.year {
            Some(year) => format!("{} ({year})", self.title),
            None => self.title.clone(),
        };
        let what = if self.quality_4k {
            format!("{what} in 4K")
        } else {
            what
        };
        let line = match self.action.as_str() {
            "created" => format!("{what} was requested"),
            "joined" => format!("Someone else asked for {what} too"),
            "approved" => format!("{what} was approved"),
            "rejected" => format!("{what} wasn't approved"),
            "edited" => format!("The request for {what} was changed"),
            "partly-available" => format!("Some of {what} is ready to watch"),
            "available" => format!("{what} is ready to watch"),
            "failed" => format!("{what} couldn't be found"),
            "cancelled" => format!("The request for {what} was withdrawn"),
            "retried" => format!("{what} is being looked for again"),
            _ => format!("{what}: {}", self.status.replace('_', " ")),
        };
        match self.detail.as_deref().or(self.note.as_deref()) {
            Some(more) if !more.is_empty() => format!("{line}: {more}"),
            _ => line,
        }
    }
}

/// A `report-changed` event, with its enums as the strings the WIT names
/// them by. Ids are NoFlex's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReportChange {
    pub report: String,
    /// `created`, `joined`, `commented`, `resolved` or `reopened`.
    pub action: String,
    /// `video`, `audio`, `subtitles`, `playback`, `metadata` or `other`.
    pub category: String,
    pub work: String,
    pub edition: Option<String>,
    pub media_file: Option<String>,
    pub title: String,
    pub actor: Option<String>,
    pub reporter: Option<String>,
}

impl ReportChange {
    /// One line for a chat or a push notification, as
    /// [`RequestChange::message`] is.
    pub fn message(&self) -> String {
        let problem = match self.category.as_str() {
            "video" => "the picture",
            "audio" => "the sound",
            "subtitles" => "the subtitles",
            "playback" => "playing it",
            "metadata" => "its title or details",
            _ => "it",
        };
        let what = &self.title;
        match self.action.as_str() {
            "created" => format!("A problem with {problem} was reported on {what}"),
            "joined" => format!("Someone else sees the problem with {problem} on {what}"),
            "commented" => format!("New comment on the problem with {problem} on {what}"),
            "resolved" => format!("The problem with {problem} on {what} was resolved"),
            "reopened" => format!("The problem with {problem} on {what} was reopened"),
            other => format!("{what}: report {other}"),
        }
    }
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
            Event::RequestChanged(_) => "request-changed",
            Event::ReportChanged(_) => "report-changed",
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
            Event::RequestChanged(r) => json!({
                "request": r.request,
                "action": r.action,
                "kind": r.kind,
                "title": r.title,
                "year": r.year,
                "external_ids": r.external_ids.iter()
                    .map(|(kind, value)| json!({ "kind": kind, "value": value }))
                    .collect::<Vec<_>>(),
                "quality": if r.quality_4k { "4k" } else { "standard" },
                "seasons": r.seasons,
                "status": r.status,
                "actor": r.actor,
                "requester": r.requester,
                "note": r.note,
                "detail": r.detail,
                "message": r.message(),
            }),
            Event::ReportChanged(r) => json!({
                "report": r.report,
                "action": r.action,
                "category": r.category,
                "work": r.work,
                "edition": r.edition,
                "media_file": r.media_file,
                "title": r.title,
                "actor": r.actor,
                "reporter": r.reporter,
                "message": r.message(),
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
    fn request_changed_body_reads_as_a_line_too() {
        let change = RequestChange {
            request: "r-1".into(),
            action: "edited".into(),
            kind: "movie".into(),
            title: "The Matrix".into(),
            year: Some(1999),
            external_ids: vec![("tmdb".into(), "movie/603".into())],
            quality_4k: true,
            seasons: vec![],
            status: "pending".into(),
            actor: Some("u-admin".into()),
            requester: Some("u-1".into()),
            note: Some("Better in 4K".into()),
            detail: Some("Quality: Standard → 4K".into()),
        };
        let v = body_json(&Event::RequestChanged(Box::new(change.clone())));
        assert_eq!(v["event"], "request-changed");
        assert_eq!(v["data"]["quality"], "4k");
        assert_eq!(v["data"]["requester"], "u-1");
        assert_eq!(v["data"]["actor"], "u-admin");
        assert_eq!(
            v["data"]["external_ids"],
            json!([{"kind": "tmdb", "value": "movie/603"}])
        );
        assert_eq!(
            v["data"]["message"],
            "The request for The Matrix (1999) in 4K was changed: Quality: Standard → 4K"
        );
        let available = RequestChange {
            action: "available".into(),
            quality_4k: false,
            detail: None,
            note: None,
            ..change
        };
        assert_eq!(available.message(), "The Matrix (1999) is ready to watch");
    }

    #[test]
    fn report_changed_body_reads_as_a_line_too() {
        let change = ReportChange {
            report: "p-1".into(),
            action: "created".into(),
            category: "audio".into(),
            work: "w-1".into(),
            edition: Some("e-1".into()),
            media_file: Some("f-1".into()),
            title: "Caminandes · S1E2 · Gran Dillama".into(),
            actor: Some("u-1".into()),
            reporter: Some("u-1".into()),
        };
        let v = body_json(&Event::ReportChanged(Box::new(change.clone())));
        assert_eq!(v["event"], "report-changed");
        assert_eq!(v["data"]["media_file"], "f-1");
        assert_eq!(v["data"]["reporter"], "u-1");
        assert_eq!(
            v["data"]["message"],
            "A problem with the sound was reported on Caminandes · S1E2 · Gran Dillama"
        );
        let resolved = ReportChange {
            action: "resolved".into(),
            category: "metadata".into(),
            title: "Sintel (2010)".into(),
            ..change
        };
        assert_eq!(
            resolved.message(),
            "The problem with its title or details on Sintel (2010) was resolved"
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
