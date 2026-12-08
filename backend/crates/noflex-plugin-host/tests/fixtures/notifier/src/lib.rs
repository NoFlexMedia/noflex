// SPDX-License-Identifier: AGPL-3.0-only

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    inline: "
        package noflex:fixture-notifier;
        world fixture-notifier {
            include noflex:plugin/event-consumer-plugin@0.1.0;
            import wasi:clocks/monotonic-clock@0.3.0;
        }
    ",
    world: "noflex:fixture-notifier/fixture-notifier",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use exports::noflex::plugin::{background, event_consumer};
use noflex::plugin::types::{EventEnvelope, EventPayload, PluginError};

static RECEIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static RELEASED: AtomicBool = AtomicBool::new(false);

struct Fixture;

fn record(line: String) {
    RECEIVED.lock().expect("received log poisoned").push(line);
}

impl event_consumer::Guest for Fixture {
    async fn on_event(events: Vec<EventEnvelope>) -> Result<(), PluginError> {
        let [event]: [EventEnvelope; 1] = events
            .try_into()
            .map_err(|_| PluginError::BadInput("expected one event".into()))?;
        let line = match &event.payload {
            EventPayload::WorkAdded(e) if e.title == "hold" => {
                record("holding".into());
                while !RELEASED.load(Ordering::Relaxed) {
                    wasi::clocks::monotonic_clock::wait_for(10_000_000).await;
                }
                "released".into()
            }
            EventPayload::WorkAdded(e) => format!(
                "work-added:{}:{}:{}",
                e.work,
                e.title,
                event.scope.library.as_deref().unwrap_or_default()
            ),
            EventPayload::WorkPlayed(e) => format!("work-played:{}:{}:{}", e.user, e.work, e.title),
            EventPayload::Favorite(e) => {
                format!("favorite:{}:{}:{}:{}", e.user, e.work, e.title, e.favorite)
            }
            EventPayload::ProgressAtStop(e) => format!(
                "progress-at-stop:{}:{}:{}:{}",
                e.user, e.work, e.title, e.position_ms
            ),
            EventPayload::PlaybackStarted(e) => format!(
                "playback-started:{}:{}:{}:{}",
                e.user, e.work, e.title, e.media_file
            ),
            EventPayload::PlaybackStopped(e) => format!(
                "playback-stopped:{}:{}:{}:{}",
                e.user, e.work, e.title, e.media_file
            ),
            EventPayload::RequestChanged(e) => format!(
                "request-changed:{}:{:?}:{}:{:?}:{}:{}:{}:{}:{}",
                e.request,
                e.action,
                e.title,
                e.status,
                e.quality_4k,
                e.requester.as_deref().unwrap_or("-"),
                event.scope.user.as_deref().unwrap_or("-"),
                e.actor.as_deref().unwrap_or("-"),
                e.detail.as_deref().unwrap_or("-")
            ),
            EventPayload::ReportChanged(e) => format!(
                "report-changed:{}:{:?}:{:?}:{}:{}:{}:{}:{}:{}",
                e.report,
                e.action,
                e.category,
                e.title,
                e.media_file.as_deref().unwrap_or("-"),
                e.reporter.as_deref().unwrap_or("-"),
                event.scope.user.as_deref().unwrap_or("-"),
                e.actor.as_deref().unwrap_or("-"),
                event.scope.library.as_deref().unwrap_or("-")
            ),
            _ => "unexpected topic".into(),
        };
        assert!(!line.contains("boom"), "fixture-notifier: boom");
        record(format!("{}|{}|{line}", event.id, event.version));
        Ok(())
    }
}

impl background::Guest for Fixture {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        match task.as_str() {
            "report" => Ok(background::TaskOutcome::More(
                RECEIVED.lock().expect("received log poisoned").join("\n"),
            )),
            "release" => {
                RELEASED.store(true, Ordering::Relaxed);
                Ok(background::TaskOutcome::Done)
            }
            other => Err(background::PluginError::BadInput(format!(
                "fixture-notifier: unknown task `{other}`"
            ))),
        }
    }
}

export!(Fixture);
