// SPDX-License-Identifier: AGPL-3.0-only

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    path: "../../../../noflex-plugin-wit/wit",
    inline: "
        package noflex:http-routes-fixture;

        world fixture {
            import noflex:plugin/host-secrets@0.1.0;
            import noflex:plugin/host-media@0.1.0;
            import wasi:clocks/monotonic-clock@0.3.0;
            export noflex:plugin/http-routes@0.1.0;
        }
    ",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::http_routes::{
    BodyFormat, Guest, Request, RequestBody, Response, ResponseHeaders, UserRole,
};
use noflex::plugin::{host_media, host_secrets, types::PluginError};

struct Fixture;

impl Guest for Fixture {
    async fn handle_request(req: Request) -> Result<Response, ()> {
        let mut headers = ResponseHeaders {
            retry_after: Some(30),
            content_language: Some("en-US".into()),
        };
        if req.route_key == "stream" {
            let mode = req.path_params.first().ok_or(())?.1.clone();
            if mode == "bad-language" {
                headers.content_language = Some("en\r\nCache-Control: public".into());
            }
            let (mut writer, reader) = wit_stream::new::<u8>();
            wit_bindgen::spawn_local(async move {
                writer.write_all(b"first".to_vec()).await;
                wasi::clocks::monotonic_clock::wait_for(350_000_000).await;
                match mode.as_str() {
                    // Past the 64 MiB cap, a MiB at a time to stay inside guest memory.
                    "large" => {
                        for _ in 0..64 {
                            if !writer.write_all(vec![0; 1024 * 1024]).await.is_empty() {
                                break;
                            }
                        }
                        Vec::new()
                    }
                    "trap" => panic!("fixture stream trapped"),
                    _ => writer.write_all(b"second".to_vec()).await,
                };
            });
            return Ok(Response {
                status: 200,
                format: BodyFormat::Text,
                headers,
                body: Some(reader),
            });
        }
        let bytes = match req.route_key.as_str() {
            "echo" => {
                let caller = req.caller.ok_or(())?;
                let role = match caller.role {
                    UserRole::User => "user",
                    UserRole::Admin => "admin",
                    UserRole::Guest => "guest",
                };
                let mut bytes = format!(
                    "{} {role} {} {:?} {:?} {:?}\n",
                    caller.user_id, req.method, req.path_params, req.query, req.headers,
                )
                .into_bytes();
                let RequestBody::Buffered(body) = req.body else {
                    return Err(());
                };
                bytes.extend(body);
                bytes
            }
            "callback" => {
                if req.caller.is_some() {
                    return Err(());
                }
                let user = &req.path_params.first().ok_or(())?.1;
                match host_secrets::read_for_user(user.clone(), "fixture".into()).await {
                    Err(PluginError::Unavailable(_)) => (),
                    _ => return Err(()),
                }
                format!("anonymous; {:?}; {:?}", req.query, req.headers).into_bytes()
            }
            "upload" | "upload-stream" => {
                if req.caller.is_some()
                    || req.headers.iter().any(|(name, _)| name == "authorization")
                {
                    return Err(());
                }
                let RequestBody::Streamed(body) = req.body else {
                    return Err(());
                };
                match req.path_params.first().ok_or(())?.1.as_str() {
                    "early" => {
                        drop(body);
                        b"early".to_vec()
                    }
                    "bad-retry" => {
                        drop(body);
                        headers.retry_after = Some(86_401);
                        Vec::new()
                    }
                    _ => body.collect().await,
                }
            }
            "oversize" => vec![0; 1024 * 1024 + 1],
            "photo" | "public-photo" => {
                let work = req.path_params.first().ok_or(())?.1.clone();
                if !matches!(
                    host_media::info(work.clone()).await,
                    Err(host_media::MediaError::Denied)
                ) {
                    return Err(());
                }
                let request = host_media::PhotoPreviewRequest {
                    width: 2,
                    height: 1,
                    format: host_media::PhotoPixelFormat::Rgb24,
                };
                match host_media::photo_preview(work, request).await {
                    Ok(pixels) => pixels,
                    Err(host_media::MediaError::Denied) => b"denied".to_vec(),
                    Err(_) => return Err(()),
                }
            }
            "principal" => {
                let value = &req.path_params.first().ok_or(())?.1;
                match host_secrets::read_for_user(value.clone(), "fixture".into()).await {
                    Ok(secret) => secret.into_bytes(),
                    Err(PluginError::CapabilityDenied(_)) => b"denied".to_vec(),
                    _ => return Err(()),
                }
            }
            _ => return Err(()),
        };
        let (mut writer, reader) = wit_stream::new::<u8>();
        wit_bindgen::spawn_local(async move {
            writer.write_all(bytes).await;
        });
        Ok(Response {
            status: 200,
            format: BodyFormat::Text,
            headers,
            body: Some(reader),
        })
    }
}

export!(Fixture);
