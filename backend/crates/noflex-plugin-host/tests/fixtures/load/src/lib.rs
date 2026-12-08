// SPDX-License-Identifier: AGPL-3.0-only
//
// Test-fixture plugin for noflex-plugin-host's host-pressure suite. "grow"
// allocates and keeps 16 MiB, so the instance's linear memory grows the way
// a plugin's does after one large call. "probe" reports what `host-load`
// says, as the `more` cursor: "<overall> <memory> <used> <limit>".

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    world: "metadata-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use std::sync::Mutex;

use exports::noflex::plugin::{background, metadata};
use noflex::plugin::host_load;

static HELD: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

fn level(level: host_load::Level) -> &'static str {
    match level {
        host_load::Level::Normal => "normal",
        host_load::Level::Elevated => "elevated",
        host_load::Level::Critical => "critical",
    }
}

struct Fixture;

impl background::Guest for Fixture {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        match task.as_str() {
            "grow" => {
                let block = std::hint::black_box(vec![1u8; 16 * 1024 * 1024]);
                HELD.lock().unwrap_or_else(|e| e.into_inner()).push(block);
                Ok(background::TaskOutcome::Done)
            }
            "probe" => {
                let pressure = host_load::read_pressure();
                let memory = host_load::read_memory_budget();
                Ok(background::TaskOutcome::More(format!(
                    "{} {} {} {}",
                    level(pressure.overall),
                    level(pressure.memory),
                    memory.used_bytes,
                    memory.limit_bytes
                )))
            }
            other => Err(background::PluginError::BadInput(format!(
                "fixture-load: unknown task `{other}`"
            ))),
        }
    }
}

impl metadata::Guest for Fixture {
    fn attribution() -> Option<metadata::ProviderAttribution> {
        None
    }

    fn supports(_kind: metadata::WorkKind) -> bool {
        false
    }

    async fn search(
        _query: metadata::SearchQuery,
    ) -> Result<Vec<metadata::MetadataMatch>, metadata::PluginError> {
        Ok(Vec::new())
    }

    async fn fetch(
        _id: metadata::ExternalId,
    ) -> Result<metadata::MetadataPayload, metadata::PluginError> {
        Err(metadata::PluginError::NotFound)
    }

    async fn fetch_children(
        _parent: metadata::ExternalId,
        _parent_work: metadata::WorkId,
    ) -> Result<Vec<metadata::MetadataPayload>, metadata::PluginError> {
        Ok(Vec::new())
    }

    async fn fetch_person(
        _id: metadata::ExternalId,
    ) -> Result<metadata::MetadataPerson, metadata::PluginError> {
        Err(metadata::PluginError::NotFound)
    }
}

export!(Fixture);
