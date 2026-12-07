// SPDX-License-Identifier: AGPL-3.0-only
//
// The host reads scan events back through the `report` background task.

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    world: "event-consumer-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use std::sync::Mutex;

use exports::noflex::plugin::{background, event_consumer};
use noflex::plugin::types::{EventEnvelope, EventPayload, PluginError};

static RECEIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Fixture;

impl event_consumer::Guest for Fixture {
    async fn on_event(events: Vec<EventEnvelope>) -> Result<(), PluginError> {
        let [event]: [EventEnvelope; 1] = events
            .try_into()
            .map_err(|_| PluginError::BadInput("expected one event".into()))?;
        let library_scope = event.scope.library.as_deref().unwrap_or_default();
        let version = event.version;
        let EventPayload::ScanCompleted(scan) = event.payload else {
            return Err(PluginError::BadInput("expected scan-completed".into()));
        };
        let line = format!(
            "scan-completed:{version}:{library_scope}:{}:{},{},{}:{}|{}|{}",
            scan.library,
            scan.added,
            scan.updated,
            scan.removed,
            scan.added_works.join(","),
            scan.updated_works.join(","),
            scan.removed_works.join(",")
        );
        RECEIVED.lock().expect("received log poisoned").push(line);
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
            // Hand the whole log back as the cursor; `more` is just the
            // transport, the host test never re-invokes.
            "report" => Ok(background::TaskOutcome::More(
                RECEIVED.lock().expect("received log poisoned").join("\n"),
            )),
            other => Err(background::PluginError::BadInput(format!(
                "fixture-post-scan: unknown task `{other}`"
            ))),
        }
    }
}

export!(Fixture);
