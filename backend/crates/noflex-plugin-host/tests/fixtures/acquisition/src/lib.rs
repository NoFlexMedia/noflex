// SPDX-License-Identifier: AGPL-3.0-only
//
// Test-fixture acquisition service. It keeps what it was given in memory:
// `submit` adds a title once per request id and connection (a repeat
// adopts it) and answers queued; each `status` after that moves it one step
// on, queued → downloading at half → importing; `update` starts it over at
// queued, and refuses a change of quality as a direct service would;
// `cancel` records the reference it was asked to stop. `list-requests`
// reports what was cancelled (`cancelled:<ref>`) and updated
// (`updated:<ref>;seasons=…;profile=…`) back as declined requests, so a
// test can see them. A title named `Refuse` fails.

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    world: "acquisition-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use std::sync::Mutex;

use exports::noflex::plugin::{acquisition as acq, background};
use noflex::plugin::types::{PluginError, WorkKind};

struct Item {
    connection: String,
    request: String,
    reference: String,
    steps: u32,
}

static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static CANCELLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static UPDATED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn status(reference: &str, steps: u32) -> acq::AcquisitionStatus {
    let (state, progress) = match steps {
        0 => (acq::AcquisitionState::Queued, None),
        1 => (acq::AcquisitionState::Downloading, Some(0.5)),
        _ => (acq::AcquisitionState::Importing, None),
    };
    acq::AcquisitionStatus {
        upstream_ref: reference.to_string(),
        state,
        progress,
        downloads: Vec::new(),
        message: None,
        complete_seasons: Vec::new(),
        upstream_url: None,
    }
}

struct Fixture;

impl acq::Guest for Fixture {
    async fn describe(_connection: String) -> Result<acq::ConnectionInfo, PluginError> {
        Ok(acq::ConnectionInfo {
            service: "Fixture".into(),
            version: Some("1.0".into()),
            capabilities: acq::Capabilities::MOVIES
                | acq::Capabilities::SERIES
                | acq::Capabilities::CANCEL
                | acq::Capabilities::MIRROR,
            kinds: vec![WorkKind::Movie, WorkKind::Series],
            namespaces: Vec::new(),
            // Free text, so a test can choose any profile and read it back
            // from `updated:` (`list-requests`).
            options: vec![acq::OptionField {
                key: "profile".into(),
                label: "Quality profile".into(),
                description: None,
                kind: acq::OptionKind::Text,
                kinds: Vec::new(),
                depends_on: None,
                choices: Vec::new(),
            }],
            quality_4k: false,
            anime: false,
            warnings: Vec::new(),
        })
    }

    async fn inspect(
        _connection: String,
        _target: acq::AcquisitionTarget,
        _quality_4k: bool,
    ) -> Result<acq::LookupResult, PluginError> {
        Ok(acq::LookupResult {
            managed: false,
            monitored: false,
            has_file: false,
            upstream_ref: None,
            complete_seasons: Vec::new(),
            monitored_seasons: Vec::new(),
            requested: false,
        })
    }

    async fn submit(
        connection: String,
        submission: acq::AcquisitionSubmission,
    ) -> Result<acq::AcquisitionStatus, PluginError> {
        if submission.target.title == "Refuse" {
            return Err(PluginError::BadInput("no such title upstream".into()));
        }
        let mut items = ITEMS.lock().unwrap();
        if let Some(item) = items
            .iter()
            .find(|i| i.request == submission.request_id && i.connection == connection)
        {
            return Ok(status(&item.reference, item.steps));
        }
        let reference = format!("item/{}", items.len() + 1);
        items.push(Item {
            connection,
            request: submission.request_id,
            reference: reference.clone(),
            steps: 0,
        });
        Ok(status(&reference, 0))
    }

    async fn update(
        _connection: String,
        change: acq::AcquisitionChange,
    ) -> Result<acq::AcquisitionStatus, PluginError> {
        if change.previous.quality_4k != change.submission.options.quality_4k {
            return Err(PluginError::BadInput(
                "this connection keeps one quality".into(),
            ));
        }
        let mut items = ITEMS.lock().unwrap();
        let item = items
            .iter_mut()
            .find(|i| i.reference == change.previous.upstream_ref)
            .ok_or(PluginError::NotFound)?;
        item.steps = 0;
        let seasons: Vec<String> = change
            .submission
            .seasons
            .iter()
            .map(u32::to_string)
            .collect();
        UPDATED.lock().unwrap().push(format!(
            "{};seasons={};profile={}",
            item.reference,
            seasons.join(","),
            change
                .submission
                .options
                .values
                .iter()
                .find(|v| v.key == "profile")
                .and_then(|v| v.values.first())
                .cloned()
                .unwrap_or_default()
        ));
        Ok(status(&item.reference, 0))
    }

    async fn status(
        _connection: String,
        queries: Vec<acq::StatusQuery>,
    ) -> Result<Vec<acq::AcquisitionStatus>, PluginError> {
        let mut items = ITEMS.lock().unwrap();
        Ok(queries
            .iter()
            .map(|q| match items.iter_mut().find(|i| i.reference == q.upstream_ref) {
                Some(item) => {
                    item.steps += 1;
                    status(&item.reference, item.steps)
                }
                None => acq::AcquisitionStatus {
                    state: acq::AcquisitionState::Missing,
                    ..status(&q.upstream_ref, 0)
                },
            })
            .collect())
    }

    async fn cancel(_connection: String, query: acq::StatusQuery) -> Result<(), PluginError> {
        CANCELLED.lock().unwrap().push(query.upstream_ref);
        Ok(())
    }

    async fn retry(
        _connection: String,
        query: acq::StatusQuery,
    ) -> Result<acq::AcquisitionStatus, PluginError> {
        Ok(status(&query.upstream_ref, 0))
    }

    async fn list_requests(
        _connection: String,
        _since: Option<String>,
    ) -> Result<Vec<acq::ExternalRequest>, PluginError> {
        let cancelled = CANCELLED.lock().unwrap().clone();
        let updated = UPDATED.lock().unwrap().clone();
        Ok(cancelled
            .iter()
            .map(|reference| format!("cancelled:{reference}"))
            .chain(updated.iter().map(|change| format!("updated:{change}")))
            .map(|upstream_ref| acq::ExternalRequest {
                upstream_ref,
                target: acq::AcquisitionTarget {
                    kind: WorkKind::Movie,
                    external_ids: Vec::new(),
                    title: String::new(),
                    year: None,
                },
                seasons: Vec::new(),
                quality_4k: false,
                requested_by: None,
                requested_at: "2026-01-01T00:00:00Z".into(),
                state: acq::UpstreamRequestState::Declined,
            })
            .collect())
    }

    async fn decide(
        _connection: String,
        _upstream_ref: String,
        _approve: bool,
    ) -> Result<(), PluginError> {
        Err(PluginError::BadInput("nothing to decide".into()))
    }
}

impl background::Guest for Fixture {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, PluginError> {
        Err(PluginError::BadInput(format!("unknown task `{task}`")))
    }
}

export!(Fixture);
