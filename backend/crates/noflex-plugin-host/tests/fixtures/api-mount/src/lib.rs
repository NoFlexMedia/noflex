// SPDX-License-Identifier: AGPL-3.0-only

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    world: "api-mount-plugin",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::api_mount::{
    Artwork, AudioFormat, AuthFailure, Body, BodyFormat, Guest, Media, Request, Response,
};
use noflex::plugin::{host_music, types::PluginError};

struct Fixture;

fn text(content: String) -> Response {
    Response::Body(Body {
        status: 200,
        format: BodyFormat::Text,
        content: content.into_bytes(),
    })
}

fn param<'a>(request: &'a Request, name: &str) -> &'a str {
    request
        .params
        .iter()
        .find(|(key, _)| key == name)
        .map_or("", |(_, value)| value.as_str())
}

fn error(e: PluginError) -> String {
    match e {
        PluginError::Unavailable(_) => "unavailable".into(),
        PluginError::CapabilityDenied(_) => "denied".into(),
        PluginError::NotFound => "not-found".into(),
        PluginError::BadInput(_) => "bad-input".into(),
        other => format!("{other:?}"),
    }
}

impl Guest for Fixture {
    async fn handle(request: Request) -> Response {
        let who = match &request.auth {
            Ok(caller) => caller.username.clone(),
            Err(AuthFailure::Missing) => "missing".into(),
            Err(AuthFailure::Unsupported) => "unsupported".into(),
            Err(AuthFailure::Conflicting) => "conflicting".into(),
            Err(AuthFailure::Invalid) => "invalid".into(),
        };
        match request.path.as_str() {
            "whoami" => text(format!(
                "{who} {} {:?}",
                request.method, request.params
            )),
            "folders" => text(match host_music::folders().await {
                Ok(folders) => folders
                    .into_iter()
                    .map(|f| f.name)
                    .collect::<Vec<_>>()
                    .join(","),
                Err(e) => error(e),
            }),
            "track" => text(match host_music::get_track(param(&request, "id").into()).await {
                Ok(track) => track.title,
                Err(e) => error(e),
            }),
            "star" => text(
                match host_music::star(vec![param(&request, "id").into()], true).await {
                    Ok(()) => "starred".into(),
                    Err(e) => error(e),
                },
            ),
            "stream" => Response::Media(Media {
                track: param(&request, "id").into(),
                format: AudioFormat::Aac,
                max_bitrate_kbps: Some(128),
                start_ms: 0,
                download: false,
            }),
            "cover" => Response::Artwork(Artwork {
                work: param(&request, "id").into(),
                size: Some(300),
            }),
            "large" => text("x".repeat(64 * 1024)),
            _ => Response::Body(Body {
                status: 404,
                format: BodyFormat::Text,
                content: b"unknown".to_vec(),
            }),
        }
    }
}

export!(Fixture);
