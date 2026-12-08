// SPDX-License-Identifier: AGPL-3.0-only
//
// Webhook guest: POSTs each subscribed notification topic
// to the operator-configured URL through the capability-gated
// `host-net` import (guests have no socket access). Compiled only for
// wasm32 — the host-testable mapping lives in `crate::payload`.

use std::sync::OnceLock;

use exports::noflex::plugin::{background, event_consumer};
use noflex::plugin::{
    host_config, host_log, host_net, host_secrets,
    types::{
        EventEnvelope, EventPayload, PluginError, ReportAction, ReportCategory,
        RequestAction, RequestStatus, WorkKind,
    },
};

use crate::payload::{self, Config};

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "event-consumer-plugin",
    generate_all,
});

/// Embedded plugin manifest. wit-bindgen + the wasm32-wasip3 linker
/// preserves `#[link_section]` items as custom sections in the final
/// component binary, so the host can read this without a post-build step.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

const TIMEOUT_MS: u32 = 10_000;
/// The secret sent as a bearer token, if set.
const AUTH_TOKEN: &str = "auth_token";

/// Config is read once and cached: the host re-instantiates the plugin on
/// config change, so a stale cache is impossible. `None` means "parsed once,
/// unusable" — misconfig is an operator error, logged once, and every notify
/// no-ops rather than trapping the instance.
static CONFIG: OnceLock<Option<Config>> = OnceLock::new();

struct Webhook;

fn log(level: host_log::Level, message: &str) {
    host_log::log(level, "webhook", message, &[]);
}

fn config() -> Option<Config> {
    CONFIG
        .get_or_init(|| match payload::parse_config(&host_config::read()) {
            Ok(cfg) => Some(cfg),
            Err(e) => {
                log(
                    host_log::Level::Error,
                    &format!("webhook: unusable config, every notify is a no-op: {e}"),
                );
                None
            }
        })
        .clone()
}

fn webhook_event(event: EventPayload) -> Option<payload::Event> {
    use payload::Event as E;
    Some(match event {
        EventPayload::WorkAdded(e) => E::WorkAdded {
            work: e.work,
            title: e.title,
        },
        EventPayload::WorkPlayed(e) => E::WorkPlayed {
            user: e.user,
            work: e.work,
            title: e.title,
        },
        EventPayload::Favorite(e) => E::Favorite {
            user: e.user,
            work: e.work,
            title: e.title,
            favorite: e.favorite,
        },
        EventPayload::ProgressAtStop(e) => E::ProgressAtStop {
            user: e.user,
            work: e.work,
            title: e.title,
            position_ms: e.position_ms,
        },
        EventPayload::PlaybackStarted(e) => E::PlaybackStarted {
            user: e.user,
            work: e.work,
            title: e.title,
            media_file: e.media_file,
        },
        EventPayload::PlaybackStopped(e) => E::PlaybackStopped {
            user: e.user,
            work: e.work,
            title: e.title,
            media_file: e.media_file,
        },
        EventPayload::ScanCompleted(e) => E::ScanCompleted {
            library: e.library,
            added: e.added,
            updated: e.updated,
            removed: e.removed,
        },
        EventPayload::RequestChanged(e) => E::RequestChanged(Box::new(payload::RequestChange {
            request: e.request,
            action: request_action(e.action).into(),
            kind: match e.kind {
                WorkKind::Series => "series",
                _ => "movie",
            }
            .into(),
            title: e.title,
            year: e.year,
            external_ids: e
                .external_ids
                .into_iter()
                .map(|id| (id.namespace, id.value))
                .collect(),
            quality_4k: e.quality_4k,
            seasons: e.seasons,
            status: request_status(e.status).into(),
            actor: e.actor,
            requester: e.requester,
            note: e.note,
            detail: e.detail,
        })),
        EventPayload::ReportChanged(e) => E::ReportChanged(Box::new(payload::ReportChange {
            report: e.report,
            action: report_action(e.action).into(),
            category: report_category(e.category).into(),
            work: e.work,
            edition: e.edition,
            media_file: e.media_file,
            title: e.title,
            actor: e.actor,
            reporter: e.reporter,
        })),
        _ => return None,
    })
}

fn report_action(action: ReportAction) -> &'static str {
    match action {
        ReportAction::Created => "created",
        ReportAction::Joined => "joined",
        ReportAction::Commented => "commented",
        ReportAction::Resolved => "resolved",
        ReportAction::Reopened => "reopened",
    }
}

fn report_category(category: ReportCategory) -> &'static str {
    match category {
        ReportCategory::Video => "video",
        ReportCategory::Audio => "audio",
        ReportCategory::Subtitles => "subtitles",
        ReportCategory::Playback => "playback",
        ReportCategory::Metadata => "metadata",
        ReportCategory::Other => "other",
    }
}

fn request_action(action: RequestAction) -> &'static str {
    use RequestAction as A;
    match action {
        A::Created => "created",
        A::Joined => "joined",
        A::Approved => "approved",
        A::Rejected => "rejected",
        A::Edited => "edited",
        A::StatusChanged => "status-changed",
        A::PartlyAvailable => "partly-available",
        A::Available => "available",
        A::Failed => "failed",
        A::Cancelled => "cancelled",
        A::Retried => "retried",
    }
}

fn request_status(status: RequestStatus) -> &'static str {
    use RequestStatus as S;
    match status {
        S::Pending => "pending",
        S::Approved => "approved",
        S::Rejected => "rejected",
        S::Submitted => "submitted",
        S::Searching => "searching",
        S::AwaitingRelease => "awaiting_release",
        S::Queued => "queued",
        S::Downloading => "downloading",
        S::Importing => "importing",
        S::PartiallyAvailable => "partially_available",
        S::Available => "available",
        S::Failed => "failed",
        S::Cancelled => "cancelled",
    }
}

impl event_consumer::Guest for Webhook {
    async fn on_event(events: Vec<EventEnvelope>) -> Result<(), PluginError> {
        let [event]: [EventEnvelope; 1] = events
            .try_into()
            .map_err(|_| PluginError::BadInput("expected one event".into()))?;
        let event_id = event.id;
        let Some(event) = webhook_event(event.payload) else {
            return Ok(());
        };
        let Some(cfg) = config() else {
            return Ok(());
        };
        if matches!(event, payload::Event::ScanCompleted { .. }) && !cfg.scan_summaries {
            return Ok(());
        }

        // Most webhooks take no token, so only a failed read is worth a
        // warning; either way the POST goes out, as webhooks are lossy.
        let auth = match host_secrets::read(AUTH_TOKEN.into()).await {
            Ok(token) if !token.is_empty() => Some(token),
            Ok(_) | Err(PluginError::Unavailable(_)) => None,
            Err(e) => {
                log(
                    host_log::Level::Warn,
                    &format!(
                        "webhook: auth_token unreadable, sending without Authorization: {e:?}"
                    ),
                );
                None
            }
        };

        let mut headers = payload::headers(auth.as_deref());
        headers.push(("X-NoFlex-Event-Id".into(), event_id));
        let request = host_net::HttpRequest {
            method: "POST".into(),
            url: cfg.url.clone(),
            headers,
            body: Some(event.body().into_bytes()),
            timeout_ms: Some(TIMEOUT_MS),
        };
        match host_net::request(request).await {
            Ok(resp) if matches!(resp.status, 408 | 425 | 429 | 500..=599) => {
                return Err(PluginError::Unavailable(
                    "webhook endpoint unavailable".into(),
                ));
            }
            Ok(resp) if resp.status >= 400 => log(
                host_log::Level::Warn,
                &format!("webhook: endpoint answered {}", resp.status),
            ),
            Ok(_) => {}
            Err(PluginError::Unavailable(_)) => {
                return Err(PluginError::Unavailable("webhook POST failed".into()));
            }
            Err(e) => log(
                host_log::Level::Error,
                &format!("webhook: POST failed: {e:?}"),
            ),
        }
        Ok(())
    }
}

// -------- Background hook (stub — this plugin registers no [[tasks]]) --------

impl background::Guest for Webhook {
    async fn run_task(
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        let _ = (cursor, payload);
        Err(background::PluginError::BadInput(format!(
            "webhook: unknown background task `{task}`"
        )))
    }
}

export!(Webhook);
