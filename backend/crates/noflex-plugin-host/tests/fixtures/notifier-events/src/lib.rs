// SPDX-License-Identifier: AGPL-3.0-only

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

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use exports::noflex::plugin::{background, event_consumer};
use noflex::plugin::{
    host_config, host_events, host_tasks,
    types::{EventEnvelope, EventPayload, PluginError},
};

static RECEIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static BATCH_SIZES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static PUBLISHED: AtomicBool = AtomicBool::new(false);
const TOPIC: &str = "fixture-notifier-events:notice";

struct Fixture;

impl event_consumer::Guest for Fixture {
    async fn on_event(events: Vec<EventEnvelope>) -> Result<(), PluginError> {
        assert!(!events.is_empty());
        BATCH_SIZES.lock().unwrap().push(events.len());
        for event in events {
            receive(event).await?;
        }
        Ok(())
    }
}

async fn receive(event: EventEnvelope) -> Result<(), PluginError> {
    let line = match &event.payload {
        EventPayload::Favorite(e) => {
            assert_eq!(event.scope.user.as_ref(), Some(&e.user));
            assert_eq!(event.scope.work.as_ref(), Some(&e.work));
            assert!(event.scope.library.is_none());
            assert!(event.scope.media_file.is_none());
            format!("favorite:{}:{}:{}:{}", e.user, e.work, e.title, e.favorite)
        }
        EventPayload::Custom(e) => {
            assert_eq!(e.topic, TOPIC);
            assert_eq!(event.version, 2);
            assert_eq!(e.data, b"publication");
            assert!(
                event.scope.user.is_none()
                    && event.scope.library.is_none()
                    && event.scope.kind.is_none()
            );
            assert!(matches!(
                host_events::publish(TOPIC, 2, b"loop"),
                Err(PluginError::CapabilityDenied(_))
            ));
            host_tasks::enqueue("publish".into(), Some("inherited".into())).await?;
            "custom:handler-denied".into()
        }
        _ => "unexpected topic".into(),
    };
    RECEIVED
        .lock()
        .expect("received log poisoned")
        .push(format!("{}|{}|{line}", event.id, event.version));
    Ok(())
}

impl background::Guest for Fixture {
    async fn run_task(
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        match task.as_str() {
            "report" => Ok(background::TaskOutcome::More(
                RECEIVED.lock().expect("received log poisoned").join("\n"),
            )),
            "batch-sizes" => Ok(background::TaskOutcome::More(
                BATCH_SIZES
                    .lock()
                    .unwrap()
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            )),
            "publish" if !host_config::read().contains("test_publish = true") => {
                Ok(background::TaskOutcome::Done)
            }
            "publish" if cursor.is_some() || payload.is_some() => {
                assert!(matches!(
                    host_events::publish(TOPIC, 2, b"loop"),
                    Err(PluginError::CapabilityDenied(_))
                ));
                RECEIVED.lock().unwrap().push(
                    if payload.is_some() {
                        "queued-denied"
                    } else {
                        "continuation-denied"
                    }
                    .into(),
                );
                Ok(match (payload, cursor) {
                    (Some(_), Some(cursor)) => background::TaskOutcome::More(cursor),
                    _ => background::TaskOutcome::Done,
                })
            }
            "publish" if !PUBLISHED.swap(true, Ordering::Relaxed) => {
                assert!(matches!(
                    host_events::publish("other:notice", 2, b"foreign"),
                    Err(PluginError::CapabilityDenied(_))
                ));
                assert!(matches!(
                    host_events::publish(TOPIC, 1, b"wrong-version"),
                    Err(PluginError::CapabilityDenied(_))
                ));
                assert!(matches!(
                    host_events::publish(TOPIC, 2, &vec![0; 16 * 1024 + 1]),
                    Err(PluginError::BadInput(_))
                ));
                host_events::publish(TOPIC, 2, b"publication")?;
                assert!(matches!(
                    host_events::publish(TOPIC, 2, b"flood"),
                    Err(PluginError::CapabilityDenied(_))
                ));
                Ok(background::TaskOutcome::More("next".into()))
            }
            "publish" => Ok(background::TaskOutcome::Done),
            other => Err(background::PluginError::BadInput(format!(
                "fixture-notifier-events: unknown task `{other}`"
            ))),
        }
    }
}

export!(Fixture);
