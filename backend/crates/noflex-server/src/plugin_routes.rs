// SPDX-License-Identifier: AGPL-3.0-only

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use futures::StreamExt as _;
use noflex_auth::{JwtConfig, Principal, principal_from_headers, webhook_for_token};
use noflex_core::UserId;
use noflex_plugin_host::{
    PluginRegistry,
    http_routes::{
        BodyFormat, MAX_REQUEST_BODY, RouteBody, RouteError, RouteInput, RouteRequestBody,
        RouteResponse, WEBHOOK_SEGMENT, decode_component,
    },
};
use noflex_storage::Storage;
use tokio::time::Instant;

const PREFIX: &str = "/api/plugins/";
const TIMEOUT: Duration = Duration::from_secs(5);
/// A route streaming its response may take this long to finish it.
const STREAMED_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_QUERY_BYTES: usize = 4 * 1024;
const MAX_QUERY_PAIRS: usize = 64;

type Pairs = Vec<(String, String)>;

#[derive(Clone)]
struct Ingress {
    registry: Arc<PluginRegistry>,
    jwt: Arc<JwtConfig>,
    storage: Arc<dyn Storage>,
}

/// A public route answers while its grant stands, checked per request.
/// Protected routes use the ordinary principal resolver without the query
/// API-key fallback for byte handlers. A per-user route answers only at
/// `/api/plugins/<id>/hooks/<token>/<path>`, acting for the token's user.
pub(crate) fn routes(
    registry: Arc<PluginRegistry>,
    jwt: Arc<JwtConfig>,
    storage: Arc<dyn Storage>,
) -> Router {
    Router::new()
        .route("/api/plugins/{plugin_id}/{*route}", any(handle))
        .with_state(Ingress {
            registry,
            jwt,
            storage,
        })
}

async fn handle(State(state): State<Ingress>, request: Request) -> Result<Response, StatusCode> {
    let started = Instant::now();
    // The response head is due within `TIMEOUT` either way; a streamed body
    // may then keep flowing until `STREAMED_TIMEOUT`.
    let deadline = started + TIMEOUT;
    tokio::time::timeout_at(deadline, async {
        let (parts, body) = request.into_parts();
        let (id, path) = parts
            .uri
            .path()
            .strip_prefix(PREFIX)
            .and_then(|path| path.split_once('/'))
            .ok_or(StatusCode::NOT_FOUND)?;
        let method = parts.method.as_str();
        // The token is never logged and never reaches the guest: only the
        // path after it is resolved and handed on.
        let (route, token) = match path
            .strip_prefix(WEBHOOK_SEGMENT)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(rest) => {
                let (token, path) = rest.split_once('/').ok_or(StatusCode::NOT_FOUND)?;
                let route = state.registry.webhook_route(id, method, path);
                (route.map_err(route_status)?, Some(token))
            }
            None => {
                let route = state.registry.http_route(id, method, path);
                (route.map_err(route_status)?, None)
            }
        };
        let headers = safe_headers(&parts.headers, route.headers())?;
        let bound = if let Some(token) = token {
            Bound::Webhook(webhook_user(&state, id, route.key(), token).await?)
        } else if route.is_public() {
            Bound::Anonymous
        } else {
            let principal =
                principal_from_headers(&parts.headers, &state.jwt, state.storage.as_ref()).await;
            if !principal.is_authenticated() {
                return Err(StatusCode::UNAUTHORIZED);
            }
            Bound::Caller(principal)
        };
        let query = query_pairs(parts.uri.query().unwrap_or_default())?;
        let streamed = route.streams_request();
        let call_deadline = if route.streams_response() {
            started + STREAMED_TIMEOUT
        } else {
            deadline
        };
        let key = route.key().to_owned();
        let route = route.admit().map_err(route_status)?;
        let body = if streamed {
            RouteRequestBody::Streaming(Box::pin(
                body.into_data_stream()
                    .map(|frame| frame.map_err(|_| RouteError::BadBody)),
            ))
        } else {
            RouteRequestBody::Buffered(read_body(body).await?)
        };
        // A slow upload must not keep authority from a session, key or URL
        // revoked while the body was in flight.
        let caller = match bound {
            Bound::Anonymous => None,
            Bound::Caller(principal) => {
                let refreshed =
                    principal_from_headers(&parts.headers, &state.jwt, state.storage.as_ref())
                        .await;
                if !refreshed.is_authenticated()
                    || refreshed.user_id != principal.user_id
                    || refreshed.session_id != principal.session_id
                {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                Some((refreshed.user_id, role_of(&state, refreshed.user_id).await?))
            }
            Bound::Webhook(user) => {
                let token = token.ok_or(StatusCode::NOT_FOUND)?;
                if webhook_user(&state, id, &key, token).await? != user {
                    return Err(StatusCode::NOT_FOUND);
                }
                Some((user, role_of(&state, user).await?))
            }
        };
        let response = route
            .invoke(
                RouteInput {
                    query,
                    headers,
                    body,
                },
                caller,
                call_deadline.into_std(),
            )
            .await
            .map_err(route_status)?;
        guest_response(&parts.method, response)
    })
    .await
    .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
}

/// Who a request's call acts for, before its body is read.
enum Bound {
    /// A public route's handler runs for no one.
    Anonymous,
    /// A protected route's signed-in caller.
    Caller(Principal),
    /// The user a per-user route's URL stands for.
    Webhook(UserId),
}

/// The user whose URL for route `key` of plugin `id` carries `token`; any
/// other token, a rotated or revoked one included, is not found.
async fn webhook_user(
    state: &Ingress,
    id: &str,
    key: &str,
    token: &str,
) -> Result<UserId, StatusCode> {
    webhook_for_token(state.storage.as_ref(), token)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .filter(|webhook| webhook.plugin_id == id && webhook.route_key == key)
        .map(|webhook| webhook.user_id)
        .ok_or(StatusCode::NOT_FOUND)
}

/// `user`'s role now, as the call acts with it.
async fn role_of(state: &Ingress, user: UserId) -> Result<noflex_core::UserRole, StatusCode> {
    Ok(state
        .storage
        .get_user(user)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?
        .role)
}

fn safe_headers(headers: &HeaderMap, declared: &[String]) -> Result<Pairs, StatusCode> {
    if headers.len() > MAX_HEADERS
        || headers
            .iter()
            .map(|(name, value)| name.as_str().len() + value.as_bytes().len())
            .sum::<usize>()
            > MAX_HEADER_BYTES
    {
        return Err(StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE);
    }
    let mut safe = Vec::new();
    let common = ["accept", "accept-language", "content-type"];
    for name in common
        .into_iter()
        .chain(declared.iter().map(String::as_str))
    {
        let hop_by_hop = headers.get_all(header::CONNECTION).iter().any(|value| {
            // Even allowlisted fields cannot cross if Connection nominates one.
            value.to_str().map_or(true, |value| {
                value
                    .split(',')
                    .any(|part| name.eq_ignore_ascii_case(part.trim()))
            })
        });
        if !hop_by_hop {
            safe.extend(
                headers
                    .get_all(name)
                    .iter()
                    .filter_map(|value| Some((name.to_owned(), value.to_str().ok()?.to_owned()))),
            );
        }
    }
    Ok(safe)
}

fn query_pairs(raw: &str) -> Result<Pairs, StatusCode> {
    if raw.len() > MAX_QUERY_BYTES {
        return Err(StatusCode::URI_TOO_LONG);
    }
    let mut pairs = Vec::new();
    for (i, pair) in raw.split('&').filter(|pair| !pair.is_empty()).enumerate() {
        if i >= MAX_QUERY_PAIRS {
            return Err(StatusCode::URI_TOO_LONG);
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_component(key, true).ok_or(StatusCode::BAD_REQUEST)?;
        if matches!(
            key.to_ascii_lowercase().replace(['-', '_'], "").as_str(),
            "apikey"
                | "token"
                | "accesstoken"
                | "refreshtoken"
                | "idtoken"
                | "mediatoken"
                | "jwt"
                | "session"
                | "sessionid"
                | "sessiontoken"
                | "xsessionid"
                | "xsessiontoken"
                | "auth"
                | "authtoken"
                | "authorization"
                | "proxyauthorization"
                | "cookie"
                | "xapikey"
                | "xembytoken"
                | "xembyauthorization"
        ) {
            continue;
        }
        let value = decode_component(value, true).ok_or(StatusCode::BAD_REQUEST)?;
        pairs.push((key, value));
    }
    Ok(pairs)
}

async fn read_body(body: Body) -> Result<Vec<u8>, StatusCode> {
    let mut data = body.into_data_stream();
    let mut body = Vec::new();
    while let Some(chunk) = data.next().await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        if chunk.len() > MAX_REQUEST_BODY - body.len() {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn route_status(error: RouteError) -> StatusCode {
    match error {
        RouteError::NotFound => StatusCode::NOT_FOUND,
        RouteError::Unauthenticated => StatusCode::UNAUTHORIZED,
        RouteError::BadPath | RouteError::BadBody => StatusCode::BAD_REQUEST,
        RouteError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        RouteError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        RouteError::BadGuest => StatusCode::BAD_GATEWAY,
        RouteError::TimedOut => StatusCode::GATEWAY_TIMEOUT,
        RouteError::RequestTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
    }
}

fn guest_response(method: &Method, guest: RouteResponse) -> Result<Response, StatusCode> {
    let status = match guest.status {
        200..=205 | 400..=406 | 408..=418 | 422 | 429 | 451 | 500..=504 => {
            StatusCode::from_u16(guest.status).map_err(|_| StatusCode::BAD_GATEWAY)?
        }
        _ => return Err(StatusCode::BAD_GATEWAY),
    };
    let body = match guest.body {
        RouteBody::Buffered(bytes) => {
            if matches!(guest.status, 204 | 205) && !bytes.is_empty() {
                return Err(StatusCode::BAD_GATEWAY);
            }
            if *method == Method::HEAD {
                Body::empty()
            } else {
                Body::from(bytes)
            }
        }
        RouteBody::Streaming(_) if matches!(guest.status, 204 | 205) => {
            return Err(StatusCode::BAD_GATEWAY);
        }
        RouteBody::Streaming(_) if *method == Method::HEAD => Body::empty(),
        RouteBody::Streaming(stream) => Body::from_stream(stream),
    };
    let content_type = match guest.format {
        BodyFormat::Json => "application/json",
        BodyFormat::Text => "text/plain; charset=utf-8",
        BodyFormat::Download => "application/octet-stream",
    };
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    if let Some(seconds) = guest.headers.retry_after() {
        headers.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    }
    if let Some(language) = guest.headers.content_language() {
        let value = HeaderValue::from_str(language).map_err(|_| StatusCode::BAD_GATEWAY)?;
        headers.insert(header::CONTENT_LANGUAGE, value);
    }
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if matches!(guest.format, BodyFormat::Download) {
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(response)
}

#[cfg(test)]
#[path = "../tests/it/fixtures.rs"]
mod fixtures;

#[cfg(test)]
mod tests {
    use axum::body::{Bytes, to_bytes};
    use futures::FutureExt as _;
    use noflex_auth::{generate_api_key, hash_api_key, issue_media_token};
    use noflex_core::{UserId, UserRole};
    use noflex_plugin_host::{
        EngineConfig, PluginGrant, PluginGrants, PluginId, build_engine,
        http_routes::MAX_STREAM_REQUEST_BODY,
    };
    use noflex_storage::domain::{PluginWebhook, User};
    use noflex_storage_turso::TursoStore;
    use time::OffsetDateTime;
    use tower::ServiceExt as _;

    use super::*;

    const PLUGIN_ID: &str = "fixture-http";
    const ECHO: &str = "/api/plugins/fixture-http/echo/test";
    const UPLOAD: &str = "/api/plugins/fixture-http/upload/";

    async fn grant_public(registry: &PluginRegistry, routes: &[&str]) {
        registry
            .set_grant(
                &PluginId(PLUGIN_ID.into()),
                PluginGrant::PublicRoutes {
                    routes: routes.iter().map(|key| (*key).into()).collect(),
                },
            )
            .await
            .unwrap();
    }

    async fn grant_uploads(registry: &PluginRegistry) {
        grant_public(registry, &["upload", "upload-stream"]).await;
    }

    fn never_read_body() -> Body {
        Body::from_stream(futures::stream::poll_fn(
            |_| -> std::task::Poll<Option<Result<Bytes, std::io::Error>>> {
                panic!("body read before route admission")
            },
        ))
    }

    async fn test_user(role: UserRole) -> (Arc<TursoStore>, User) {
        let storage = Arc::new(TursoStore::open_temp().await.unwrap());
        storage.migrate().await.unwrap();
        let user = User {
            id: UserId::new(),
            username: "ingress".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: role == UserRole::Admin,
            role,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        storage.upsert_user(&user).await.unwrap();
        (storage, user)
    }

    fn loaded_registry(storage: Arc<dyn Storage>) -> Option<Arc<PluginRegistry>> {
        let wasm = fixtures::wasm("http-routes")?;
        let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
            .unwrap()
            .with_storage(storage);
        registry.load_from(&wasm).unwrap();
        Some(Arc::new(registry))
    }

    fn test_jwt() -> Arc<JwtConfig> {
        Arc::new(JwtConfig::dev(b"ingress-test-secret-32-bytes-long").unwrap())
    }

    #[tokio::test]
    async fn ingress_ignores_query_api_keys_and_media_credentials_even_with_cors() {
        let (storage, user) = test_user(UserRole::User).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        let key = generate_api_key().unwrap();
        storage
            .create_api_key(
                user.id,
                "ingress",
                &hash_api_key(&key),
                noflex_storage::domain::ApiKeyScope::Full,
            )
            .await
            .unwrap();
        let jwt = test_jwt();
        let media =
            issue_media_token(&jwt, user.id, None, "stream:test", Duration::from_secs(60)).unwrap();
        let app = routes(registry, jwt, storage.clone())
            .layer(noflex_server::web::cross_origin_layer(storage));
        let path = ECHO;
        for (url, credential, expected) in [
            (
                format!("{path}?api_key={key}"),
                None,
                StatusCode::UNAUTHORIZED,
            ),
            (
                format!("{path}?api_key={key}"),
                Some(String::new()),
                StatusCode::UNAUTHORIZED,
            ),
            (
                format!("{path}?api_key={key}"),
                Some("Bearer invalid".into()),
                StatusCode::UNAUTHORIZED,
            ),
            (
                format!("{path}?token={media}"),
                None,
                StatusCode::UNAUTHORIZED,
            ),
            (
                path.into(),
                Some(format!("Bearer {media}")),
                StatusCode::UNAUTHORIZED,
            ),
            (path.into(), Some(format!("Bearer {key}")), StatusCode::OK),
        ] {
            let mut req = Request::builder()
                .method(Method::POST)
                .uri(url)
                .header(header::ORIGIN, "https://remote.test");
            if let Some(credential) = credential {
                req = req.header(header::AUTHORIZATION, credential);
            }
            let res = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), expected);
            assert!(
                !res.headers()
                    .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            );
        }
    }

    #[tokio::test]
    async fn public_requires_exact_grant_and_ignores_even_valid_credentials() {
        let (storage, user) = test_user(UserRole::Admin).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        let key = generate_api_key().unwrap();
        storage
            .create_api_key(
                user.id,
                "ingress",
                &hash_api_key(&key),
                noflex_storage::domain::ApiKeyScope::Full,
            )
            .await
            .unwrap();
        let request = |with_credentials: bool| {
            let mut req = Request::post(format!(
                "/api/plugins/{PLUGIN_ID}/callback/{}?q=kept&api_key={key}&SESSION-ID=hidden",
                user.id,
            ))
            .header("stripe-signature", "t=1,v1=fixture")
            .header("x-hub-signature-256", "nominated")
            .header(header::CONNECTION, "x-hub-signature-256")
            .header("x-arbitrary", "not-allowlisted");
            if with_credentials {
                req = req
                    .header(header::AUTHORIZATION, format!("Bearer {key}"))
                    .header("x-api-key", &key)
                    .header(header::COOKIE, "session=hidden");
            }
            req.body(Body::empty()).unwrap()
        };
        let app = routes(registry.clone(), test_jwt(), storage);
        assert_eq!(
            app.clone().oneshot(request(true)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        grant_public(&registry, &["callback"]).await;
        for with_credentials in [false, true] {
            let response = app
                .clone()
                .oneshot(request(with_credentials))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()[header::X_CONTENT_TYPE_OPTIONS],
                "nosniff"
            );
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                "anonymous; [(\"q\", \"kept\")]; [(\"stripe-signature\", \"t=1,v1=fixture\")]"
            );
        }
        assert_eq!(
            app.clone()
                .oneshot(Request::post(ECHO).body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        grant_public(&registry, &[]).await;
        assert_eq!(
            app.oneshot(request(false)).await.unwrap().status(),
            StatusCode::NOT_FOUND,
            "a revoked public route is gone for the next request"
        );
    }

    /// Keep a fresh URL token for `user`'s `route` of `plugin`, replacing any.
    async fn mint_webhook(storage: &TursoStore, plugin: &str, route: &str, user: UserId) -> String {
        let minted = noflex_auth::generate_webhook_token().unwrap();
        storage
            .put_plugin_webhook(&PluginWebhook {
                plugin_id: plugin.into(),
                route_key: route.into(),
                user_id: user,
                selector: minted.selector,
                token_hash: minted.hash,
                created_at: OffsetDateTime::now_utc(),
            })
            .await
            .unwrap();
        minted.token
    }

    #[tokio::test]
    async fn a_webhook_url_acts_for_its_user_until_rotated_or_revoked() {
        let (storage, user) = test_user(UserRole::User).await;
        let Some(wasm) = fixtures::wasm("http-routes") else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        // Grants kept in storage, so a revocation reaches the URLs there.
        let grants = PluginGrants::load(storage.clone()).await.unwrap();
        let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
            .unwrap()
            .with_storage(storage.clone())
            .with_grants(Arc::new(grants));
        registry.load_from(&wasm).unwrap();
        let registry = Arc::new(registry);
        let app = routes(registry.clone(), test_jwt(), storage.clone());
        let post = |path: String| {
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::post(path)
                        .header("x-hub-signature-256", "sha256=fixture")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };
        let hook = |token: &str| format!("/api/plugins/{PLUGIN_ID}/hooks/{token}/plays/started");

        let token = mint_webhook(&storage, PLUGIN_ID, "plays", user.id).await;
        assert_eq!(
            post(hook(&token)).await.status(),
            StatusCode::NOT_FOUND,
            "nothing answers until the route is granted"
        );
        grant_public(&registry, &["plays"]).await;
        let token = mint_webhook(&storage, PLUGIN_ID, "plays", user.id).await;
        let response = post(hook(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            std::str::from_utf8(&body).unwrap(),
            format!(
                "{} user POST [(\"event\", \"started\")] [] \
                 [(\"x-hub-signature-256\", \"sha256=fixture\")]\n{{}}",
                user.id
            ),
            "the handler acts for the URL's user and never sees the token"
        );

        let elsewhere = mint_webhook(&storage, "another-plugin", "plays", user.id).await;
        let last = token.chars().last().unwrap();
        let wrong = format!(
            "{}{}",
            &token[..token.len() - 1],
            if last == '0' { '1' } else { '0' }
        );
        for path in [
            hook(&wrong),
            hook(&elsewhere),
            hook("nfh_"),
            format!("/api/plugins/{PLUGIN_ID}/plays/started"),
            format!("/api/plugins/{PLUGIN_ID}/hooks/{token}"),
            format!("/api/plugins/{PLUGIN_ID}/hooks/{token}/callback/x"),
        ] {
            assert_eq!(
                post(path.clone()).await.status(),
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }

        let rotated = mint_webhook(&storage, PLUGIN_ID, "plays", user.id).await;
        assert_eq!(post(hook(&token)).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(post(hook(&rotated)).await.status(), StatusCode::OK);
        storage
            .delete_plugin_webhook(user.id, PLUGIN_ID, "plays")
            .await
            .unwrap();
        assert_eq!(post(hook(&rotated)).await.status(), StatusCode::NOT_FOUND);

        let token = mint_webhook(&storage, PLUGIN_ID, "plays", user.id).await;
        grant_public(&registry, &[]).await;
        grant_public(&registry, &["plays"]).await;
        assert_eq!(
            post(hook(&token)).await.status(),
            StatusCode::NOT_FOUND,
            "revoking the grant kills the URL for good"
        );
    }

    #[tokio::test]
    async fn protected_dispatch_rechecks_role_and_key_after_reading_body() {
        let (storage, mut user) = test_user(UserRole::Admin).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        let key = generate_api_key().unwrap();
        let key_id = storage
            .create_api_key(
                user.id,
                "ingress",
                &hash_api_key(&key),
                noflex_storage::domain::ApiKeyScope::Full,
            )
            .await
            .unwrap()
            .id;
        let app = routes(registry, test_jwt(), storage.clone());
        let request = |body| {
            Request::post(ECHO)
                .header("x-api-key", &key)
                .body(body)
                .unwrap()
        };
        let writes = storage.clone();
        let body = Body::from_stream(futures::stream::once(async move {
            user.is_admin = false;
            user.role = UserRole::Guest;
            writes.upsert_user(&user).await.unwrap();
            Ok::<_, std::io::Error>(Bytes::from_static(b"after demotion"))
        }));
        let response = app.clone().oneshot(request(body)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::RETRY_AFTER], "30");
        assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en-US");
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains(" guest POST "));
        let body = Body::from_stream(futures::stream::once(async move {
            assert!(storage.revoke_api_key(key_id).await.unwrap());
            Ok::<_, std::io::Error>(Bytes::from_static(b"after revocation"))
        }));
        assert_eq!(
            app.oneshot(request(body)).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn streams_response_through_axum_with_inert_headers() {
        let (storage, user) = test_user(UserRole::User).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        let key = generate_api_key().unwrap();
        storage
            .create_api_key(
                user.id,
                "ingress",
                &hash_api_key(&key),
                noflex_storage::domain::ApiKeyScope::Full,
            )
            .await
            .unwrap();
        let app = routes(registry, test_jwt(), storage);
        let response = app
            .clone()
            .oneshot(
                Request::get("/api/plugins/fixture-http/stream/normal")
                    .header("x-api-key", &key)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
        assert_eq!(response.headers()[header::RETRY_AFTER], "30");
        assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en-US");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let mut body = response.into_body().into_data_stream();
        assert_eq!(body.next().await.unwrap().unwrap(), "first");
        assert!(body.next().now_or_never().is_none());
        assert_eq!(body.next().await.unwrap().unwrap(), "second");
        assert!(body.next().await.is_none());

        let rejected = app
            .oneshot(
                Request::get("/api/plugins/fixture-http/stream/bad-language")
                    .header("x-api-key", key)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::BAD_GATEWAY);
        assert!(!rejected.headers().contains_key(header::CONTENT_LANGUAGE));
    }

    #[tokio::test]
    async fn public_upload_stream_requires_a_grant_and_accepts_more_than_buffered_routes() {
        let (storage, user) = test_user(UserRole::User).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        let key = generate_api_key().unwrap();
        storage
            .create_api_key(
                user.id,
                "ingress",
                &hash_api_key(&key),
                noflex_storage::domain::ApiKeyScope::Full,
            )
            .await
            .unwrap();
        let app = routes(registry.clone(), test_jwt(), storage.clone());
        let path = format!("{UPLOAD}echo");
        for (granted, method) in [(false, Method::POST), (true, Method::GET)] {
            if granted {
                grant_uploads(&registry).await;
            }
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&path)
                        .method(method)
                        .body(never_read_body())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        let frame = Bytes::from(vec![b'x'; MAX_REQUEST_BODY / 2]);
        let upload = || {
            Body::from_stream(futures::stream::iter(
                [frame.clone(), frame.clone(), frame.clone()]
                    .into_iter()
                    .map(Ok::<_, std::io::Error>),
            ))
        };
        let buffered = app
            .clone()
            .oneshot(
                Request::post(ECHO)
                    .header("x-api-key", &key)
                    .body(upload())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(buffered.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let response = app
            .clone()
            .oneshot(
                Request::put(path)
                    .header("x-api-key", &key)
                    .body(upload())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
        assert_eq!(response.headers()[header::RETRY_AFTER], "30");
        assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en-US");
        assert_eq!(
            to_bytes(response.into_body(), MAX_STREAM_REQUEST_BODY)
                .await
                .unwrap(),
            frame.repeat(3)
        );
    }

    #[tokio::test]
    async fn early_guest_answer_does_not_commit_before_chunked_upload_validation() {
        let (storage, _) = test_user(UserRole::User).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        grant_uploads(&registry).await;
        let app = routes(registry, test_jwt(), storage);
        let frame = Bytes::from(vec![0; 64 * 1024]);
        for (tail, status) in [
            (Ok(Bytes::new()), StatusCode::OK),
            (Ok(Bytes::from_static(b"!")), StatusCode::PAYLOAD_TOO_LARGE),
            (
                Err(std::io::Error::other("body failed")),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let count = MAX_STREAM_REQUEST_BODY / frame.len();
            let frame = frame.clone();
            let frames = (0..count).map(move |_| Ok(frame.clone()));
            let body = Body::from_stream(futures::stream::iter(frames.chain([tail])));
            let response = app
                .clone()
                .oneshot(Request::put(format!("{UPLOAD}early")).body(body).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), status);
            if status == StatusCode::OK {
                assert_eq!(to_bytes(response.into_body(), 32).await.unwrap(), "early");
            } else {
                assert!(!response.headers().contains_key(header::RETRY_AFTER));
            }
        }
        let response = app
            .oneshot(
                Request::post(format!("{UPLOAD}bad-retry"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert!(!response.headers().contains_key(header::RETRY_AFTER));
    }

    #[tokio::test]
    async fn disconnect_drops_the_upload_and_releases_the_guests_slot() {
        let (storage, _) = test_user(UserRole::User).await;
        let Some(registry) = loaded_registry(storage.clone()) else {
            eprintln!("skipping: could not build HTTP route fixture");
            return;
        };
        grant_uploads(&registry).await;
        let app = routes(registry.clone(), test_jwt(), storage);
        let admit = || {
            registry
                .http_route(PLUGIN_ID, "POST", "upload/echo")
                .and_then(|route| route.admit())
        };
        let (polled, second_frame) = tokio::sync::oneshot::channel();
        let (dropped, dropped_rx) = tokio::sync::oneshot::channel::<()>();
        let body =
            futures::stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"first")) })
                .chain(futures::stream::once(async move {
                    let _dropped = dropped;
                    let _ = polled.send(());
                    std::future::pending::<Result<Bytes, std::io::Error>>().await
                }));
        let request = Request::post(format!("{UPLOAD}echo"))
            .body(Body::from_stream(body))
            .unwrap();
        let request = tokio::spawn(app.clone().oneshot(request));
        tokio::time::timeout(Duration::from_secs(2), second_frame)
            .await
            .unwrap()
            .unwrap();
        // Polling frame two requires Wasmtime to have pulled frame one.
        let _other_slots: Vec<_> = (0..3).map(|_| admit().unwrap()).collect();
        let busy = app
            .oneshot(
                Request::post(format!("{UPLOAD}echo"))
                    .body(never_read_body())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        assert!(dropped_rx.await.is_err());
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match admit() {
                    Ok(_) => break,
                    Err(RouteError::Busy) => tokio::time::sleep(Duration::from_millis(10)).await,
                    Err(error) => panic!("unexpected admission error: {error}"),
                }
            }
        })
        .await
        .expect("a guest reading a disconnected upload must release its permit");
        let plugin = registry.get_plugin(&PluginId(PLUGIN_ID.into())).unwrap();
        assert_eq!(plugin.health.read().unwrap().instance_restarts, 0);
    }

    #[test]
    fn forwards_repeat_values_but_never_auth_or_connection_fields() {
        let mut incoming = HeaderMap::new();
        for (name, value) in [
            ("authorization", "Bearer secret"),
            ("x-emby-token", "secret"),
            ("x-api-key", "secret"),
            ("proxy-authorization", "secret"),
            ("cookie", "session=secret"),
            ("forwarded", "for=192.0.2.1"),
            ("connection", "keep-alive, Content-Type"),
            ("content-type", "application/json"),
            ("accept", "text/plain"),
            ("accept", "application/json"),
            ("stripe-signature", "undeclared"),
            ("x-signature-ed25519", "declared"),
        ] {
            incoming.append(name, HeaderValue::from_static(value));
        }
        assert_eq!(
            safe_headers(&incoming, &["x-signature-ed25519".into()]).unwrap(),
            [
                ("accept".into(), "text/plain".into()),
                ("accept".into(), "application/json".into()),
                ("x-signature-ed25519".into(), "declared".into()),
            ]
        );
        assert_eq!(
            query_pairs(
                "q=one+two&q=%2B&%61pi_key=secret&TOKEN=secret&access-token=secret&accessToken=secret"
            )
            .unwrap(),
            [("q".into(), "one two".into()), ("q".into(), "+".into()),]
        );
    }

    #[test]
    fn guest_cannot_redirect_upgrade_or_serve_active_content() {
        let response = |status, format| RouteResponse {
            status,
            format,
            headers: Default::default(),
            body: RouteBody::Buffered(Bytes::from_static(b"<script>alert(1)</script>")),
        };
        for status in [101, 204, 205, 206, 302, 304, 407, 426, 999] {
            assert_eq!(
                guest_response(&Method::GET, response(status, BodyFormat::Text)).unwrap_err(),
                StatusCode::BAD_GATEWAY
            );
        }
        let served = guest_response(&Method::GET, response(200, BodyFormat::Text)).unwrap();
        assert_eq!(
            served.headers()[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(served.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(served.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(
            served.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("sandbox")
        );
        let served = guest_response(&Method::GET, response(200, BodyFormat::Download)).unwrap();
        assert_eq!(served.headers()[header::CONTENT_DISPOSITION], "attachment");
    }

    #[tokio::test]
    async fn request_limit_counts_all_chunks() {
        let chunks = futures::stream::iter([
            Ok::<_, std::io::Error>(vec![0; MAX_REQUEST_BODY]),
            Ok(vec![1]),
        ]);
        assert_eq!(
            read_body(Body::from_stream(chunks)).await,
            Err(StatusCode::PAYLOAD_TOO_LARGE)
        );
    }
}
