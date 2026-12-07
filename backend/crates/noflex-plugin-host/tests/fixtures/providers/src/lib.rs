// SPDX-License-Identifier: AGPL-3.0-only

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    inline: "
        package noflex:provider-fixture;

        world fixture {
            import noflex:plugin/host-providers@0.1.0;
            import noflex:plugin/host-inference@0.1.0;
            import noflex:plugin/host-net@0.1.0;
            import wasi:clocks/monotonic-clock@0.3.0;
            export noflex:plugin/provider-operations@0.1.0;
            export noflex:plugin/user-link@0.1.0;
            export noflex:plugin/background@0.1.0;
        }
    ",
    generate_all,
});

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use exports::noflex::plugin::{background, provider_operations, user_link};
use noflex::plugin::{
    host_inference, host_net,
    host_providers::{self, CallError, EmbedInput, EmbeddingPurpose, Operation},
    types::{ExternalId, ExternalIdKind, PluginError, WorkKind},
};
use wit_bindgen::StreamReader;

static WAITING: AtomicBool = AtomicBool::new(false);

struct Fixture;

fn operation(name: &str) -> Operation {
    Operation {
        contract: "fixture/echo".into(),
        major: 1,
        min_minor: 2,
        name: name.into(),
    }
}

fn error_tag(error: CallError) -> &'static str {
    match error {
        CallError::Denied => "denied",
        CallError::InvalidRequest => "invalid-request",
        CallError::PayloadTooLarge => "payload-too-large",
        CallError::Unavailable => "unavailable",
        CallError::Reentrant => "reentrant",
        CallError::LimitExceeded => "limit-exceeded",
        CallError::DeadlineExceeded => "deadline-exceeded",
        CallError::Failed => "failed",
    }
}

fn stream(payload: Vec<u8>) -> StreamReader<u8> {
    let (mut writer, reader) = wit_stream::new::<u8>();
    wit_bindgen::spawn_local(async move {
        writer.write_all(payload).await;
    });
    reader
}

fn answer(result: Result<host_providers::Answer, CallError>) -> String {
    match result {
        Ok(answer) => format!(
            "{}:{}",
            answer.provider.plugin_id,
            String::from_utf8_lossy(&answer.payload)
        ),
        Err(error) => error_tag(error).into(),
    }
}

impl provider_operations::Guest for Fixture {
    async fn handle_operation(
        req: provider_operations::Invocation,
    ) -> Result<StreamReader<u8>, ()> {
        match req.operation.as_str() {
            "reject" | "unsafe-reject" if req.minor == 3 => return Err(()),
            "large-response" => return Ok(stream(vec![0; 64 * 1024 + 1])),
            "nested" | "cycle" | "ungranted" => {
                let provider = match req.operation.as_str() {
                    "cycle" => Some(req.origin_plugin),
                    "ungranted" => Some("private".into()),
                    _ => None,
                };
                let value = answer(
                    host_providers::invoke(operation("echo"), provider, stream(req.payload)).await,
                );
                return Ok(stream(value.into_bytes()));
            }
            "budget" => {
                for _ in 0..7 {
                    host_providers::discover(operation("echo"))
                        .await
                        .map_err(|_| ())?;
                }
                let error = host_providers::discover(operation("echo"))
                    .await
                    .err()
                    .ok_or(())?;
                return Ok(stream(error_tag(error).as_bytes().to_vec()));
            }
            "legacy-inference" => {
                let outcome =
                    host_inference::embed_tokens("fixture-model.onnx".into(), vec![vec![1]]).await;
                if matches!(outcome, Err(PluginError::CapabilityDenied(_))) {
                    return Ok(stream(b"denied".to_vec()));
                }
                return Err(());
            }
            "private-egress" => {
                let outcome = host_net::request(host_net::HttpRequest {
                    method: "GET".into(),
                    url: "http://127.0.0.1:1/".into(),
                    headers: vec![],
                    body: None,
                    timeout_ms: Some(25),
                })
                .await;
                if matches!(outcome, Err(PluginError::CapabilityDenied(_))) {
                    return Ok(stream(b"denied".to_vec()));
                }
                return Err(());
            }
            "slow" => {
                WAITING.store(true, Relaxed);
                wasi::clocks::monotonic_clock::wait_for(500_000_000).await;
            }
            _ => {}
        }
        let origin = match req.origin {
            provider_operations::InvocationOrigin::Hook => "hook",
            provider_operations::InvocationOrigin::HttpRoute => "http-route",
            provider_operations::InvocationOrigin::Event => "event",
            provider_operations::InvocationOrigin::Background => "background",
        };
        let mut payload = format!(
            "{}:{}:{origin}:{}:",
            req.caller_plugin,
            req.origin_plugin,
            req.user_id.ok_or(())?
        )
        .into_bytes();
        payload.extend(req.payload);
        Ok(stream(payload))
    }
}

async fn embeddings() -> Result<Vec<host_providers::Candidate>, CallError> {
    host_providers::discover(Operation {
        contract: "noflex/text-embeddings".into(),
        major: 1,
        min_minor: 0,
        name: "embed".into(),
    })
    .await
}

async fn embed(provider: &str, mismatch: bool) -> Result<String, CallError> {
    let candidates = embeddings().await?;
    let candidate = candidates
        .into_iter()
        .find(|c| c.plugin_id == provider)
        .ok_or(CallError::Unavailable)?;
    let mut model = candidate.embedding.ok_or(CallError::Unavailable)?;
    if mismatch {
        model.namespace.push_str("-wrong");
    }
    let outcome =
        host_providers::embed_text(model, vec![EmbedInput::Query("text".into())], None, true)
            .await?;
    Ok(format!(
        "{}:{}:{}",
        outcome.provider.plugin_id,
        outcome
            .provider
            .embedding
            .ok_or(CallError::Failed)?
            .namespace,
        outcome.vectors[0].len()
    ))
}

impl user_link::Guest for Fixture {
    async fn link_start(user: String) -> Result<user_link::LinkChallenge, user_link::PluginError> {
        let state = if user == "waiting" {
            WAITING.load(Relaxed).to_string()
        } else {
            match host_providers::discover(operation("echo")).await {
                Ok(candidates) => candidates
                    .iter()
                    .map(|c| format!("{}:{}", c.plugin_id, c.minor))
                    .collect::<Vec<_>>()
                    .join(","),
                Err(error) => error_tag(error).into(),
            }
        };
        Ok(user_link::LinkChallenge {
            auth_url: "https://example.invalid".into(),
            state,
            user_code: None,
        })
    }

    async fn link_complete(
        _: String,
        name: String,
        provider: String,
    ) -> Result<Vec<user_link::UserSecret>, user_link::PluginError> {
        let value = match name.as_str() {
            "fetch-ratings" => {
                let id = ExternalId {
                    kind: ExternalIdKind::Imdb,
                    value: "tt0133093".into(),
                };
                match host_providers::fetch_ratings(vec![id], WorkKind::Movie, None, false).await {
                    Ok(reply) => format!(
                        "{}:{}:{}",
                        reply.provider.plugin_id, reply.ratings[0].source, reply.ratings[0].value
                    ),
                    Err(error) => error_tag(error).into(),
                }
            }
            "discover-embeddings" => match embeddings().await {
                Ok(candidates) => candidates
                    .iter()
                    .filter_map(|candidate| {
                        let model = candidate.embedding.as_ref()?;
                        let purpose = match model.purpose {
                            EmbeddingPurpose::Works => "works",
                            EmbeddingPurpose::Photos => "photos",
                        };
                        Some(format!(
                            "{}:{}:{}:{}:{purpose}",
                            candidate.plugin_id, model.namespace, model.model_id, model.dimensions
                        ))
                    })
                    .collect::<Vec<_>>()
                    .join(","),
                Err(error) => error_tag(error).into(),
            },
            "embed" | "embed-mismatch" => embed(&provider, name == "embed-mismatch")
                .await
                .unwrap_or_else(|err| error_tag(err).into()),
            "fallback" => answer(
                host_providers::invoke_fallback(operation(&provider), stream(b"hello".to_vec()))
                    .await,
            ),
            _ => {
                let payload = if name == "large-request" {
                    vec![0; 64 * 1024 + 1]
                } else {
                    b"hello".to_vec()
                };
                answer(
                    host_providers::invoke(
                        operation(&name),
                        (!provider.is_empty()).then_some(provider),
                        stream(payload),
                    )
                    .await,
                )
            }
        };
        Ok(vec![user_link::UserSecret {
            key: "result".into(),
            value,
        }])
    }

    async fn unlink(_: String) -> Result<(), user_link::PluginError> {
        Ok(())
    }
}

impl background::Guest for Fixture {
    async fn run_task(
        _: String,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Ok(background::TaskOutcome::Done)
    }
}

export!(Fixture);
