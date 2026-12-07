// SPDX-License-Identifier: AGPL-3.0-only

//! Manifest routing and admission for plugin HTTP requests.

use std::{
    collections::{HashMap, HashSet},
    mem,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use bytes::Bytes;
use futures::{Stream, StreamExt as _, stream};
use noflex_core::{UserId, UserRole};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use wasmtime::{
    StoreContextMut,
    component::{
        Accessor, Component, Destination, Linker, Source, StreamConsumer, StreamProducer,
        StreamReader, StreamResult, TypedFunc,
    },
};

use crate::{
    HostError, LoadedPlugin, PluginCtx, PluginId, PluginRegistry, activation::Activation,
    dispatch::CallTable,
};

mod bindings {
    wasmtime::component::bindgen!({
        path: "../noflex-plugin-wit/wit",
        world: "http-routes-plugin",
    });
}

pub(crate) use bindings::HttpRoutesPlugin;
use bindings::exports::noflex::plugin::http_routes as wit;

const MAX_ROUTES: usize = 32;
const MAX_TEMPLATE_BYTES: usize = 256;
const MAX_KEY_BYTES: usize = 64;
const MAX_PLUGIN_ID_BYTES: usize = 128;
const MAX_SEGMENTS: usize = 16;
const MAX_PATH_BYTES: usize = 2048;
const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];
const MAX_LABEL_CHARS: usize = 64;
/// The first segment under a plugin's prefix that leads to its per-user
/// routes, `hooks/<token>/<path>`, so no route may begin with it.
pub const WEBHOOK_SEGMENT: &str = "hooks";
const CONCURRENT: usize = 4;
const RATE_INTERVAL: Duration = Duration::from_millis(125);
const BURST: u32 = 8;

/// Maximum buffered request body, checked before dispatch.
pub const MAX_REQUEST_BODY: usize = 256 * 1024;
/// Maximum streamed request body, counted across all HTTP frames.
pub const MAX_STREAM_REQUEST_BODY: usize = 8 * 1024 * 1024;
const REQUEST_CHUNK: usize = 16 * 1024;
const MAX_RESPONSE_BODY: usize = 1024 * 1024;
/// A streamed response is forwarded under backpressure rather than held,
/// so it can carry generated content (an export, an image) far past what a
/// buffered one may.
const MAX_STREAMED_RESPONSE_BODY: usize = 64 * 1024 * 1024;
const RESPONSE_CHUNK: usize = 16 * 1024;

/// Check the component exports the routes it declares.
pub(crate) fn validate_component(
    component: &Component,
    linker: &Linker<PluginCtx>,
    id: &PluginId,
) -> Result<(), HostError> {
    let pre = linker.instantiate_pre(component)?;
    bindings::HttpRoutesPluginPre::new(pre).map_err(|_| HostError::HookNotExported {
        id: id.0.clone(),
        hook: "http-routes",
    })?;
    Ok(())
}

/// One `[[routes]]` declaration, authenticated unless marked public.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSpec {
    /// One of GET, HEAD, POST, PUT, PATCH or DELETE.
    pub method: String,
    /// Relative, slash-delimited literals and whole-segment `{param}` names.
    pub path: String,
    /// Unique within the plugin, and handed to its export on a match.
    pub key: String,
    /// Require an exact operator grant; the route is absent without it.
    #[serde(default)]
    pub public: bool,
    /// Serve the route only through each user's own secret URL, acting for
    /// that user; requires `public`.
    #[serde(default)]
    pub per_user: bool,
    /// What a per-user route is for, shown beside its URL.
    #[serde(default)]
    pub label: Option<String>,
    /// Deliver provisional upload bytes under backpressure; public routes only.
    #[serde(default)]
    pub stream_request: bool,
    /// Send the response under backpressure instead of collecting it before the head.
    #[serde(default)]
    pub stream_response: bool,
    /// Lowercase request headers the handler receives beside `accept`,
    /// `accept-language` and `content-type`, such as a webhook's signature.
    /// Credentials, cookies and hop-by-hop headers can't be named.
    #[serde(default)]
    pub headers: Vec<String>,
}

/// Headers a route can't ask for: NoFlex's own credentials, cookies, and
/// what only describes one hop of the connection.
const DENIED_HEADERS: &[&str] = &[
    "authorization",
    "connection",
    "cookie",
    "host",
    "keep-alive",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "x-api-key",
    "x-emby-token",
];
const MAX_ROUTE_HEADERS: usize = 16;
const MAX_HEADER_NAME_BYTES: usize = 64;

fn requestable_header(name: &str) -> bool {
    (1..=MAX_HEADER_NAME_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !DENIED_HEADERS.contains(&name)
}

#[derive(Debug, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Param(String),
}

#[derive(Debug)]
struct CompiledRoute {
    method: &'static str,
    segments: Vec<Segment>,
    key: String,
    public: bool,
    per_user: bool,
    stream_request: bool,
    stream_response: bool,
    headers: Arc<[String]>,
}

/// Compiled once per generation and never modified while that generation serves.
pub(crate) struct CompiledRoutes {
    routes: Vec<CompiledRoute>,
    live: Activation,
    budget: Arc<Budget>,
}

impl CompiledRoutes {
    /// Validate the entire route set before making any entry visible.
    pub(crate) fn compile(plugin_id: &str, specs: &[RouteSpec]) -> Result<Self, String> {
        if specs.len() > MAX_ROUTES {
            return Err(format!("at most {MAX_ROUTES} HTTP routes are allowed"));
        }
        if !specs.is_empty() && plugin_id.len() > MAX_PLUGIN_ID_BYTES {
            return Err("plugin_id is too long for HTTP routes".into());
        }
        let mut routes = Vec::<CompiledRoute>::with_capacity(specs.len());
        let mut keys = HashSet::new();
        for spec in specs {
            if !identifier(&spec.key) || !keys.insert(spec.key.as_str()) {
                return Err("invalid or duplicate HTTP route key".into());
            }
            let method = METHODS
                .iter()
                .copied()
                .find(|method| *method == spec.method)
                .ok_or_else(|| format!("unsupported method for HTTP route `{}`", spec.key))?;
            if spec.stream_request && !spec.public {
                return Err(format!(
                    "HTTP route `{}`: stream_request requires an operator-granted public route",
                    spec.key
                ));
            }
            if spec.per_user && !spec.public {
                return Err(format!(
                    "HTTP route `{}`: per_user requires an operator-granted public route",
                    spec.key
                ));
            }
            if spec.label.as_ref().is_some_and(|label| {
                label.trim().is_empty()
                    || label.chars().count() > MAX_LABEL_CHARS
                    || label.chars().any(char::is_control)
            }) {
                return Err(format!("HTTP route `{}`: invalid label", spec.key));
            }
            if spec.headers.len() > MAX_ROUTE_HEADERS
                || !spec.headers.iter().all(|name| requestable_header(name))
            {
                return Err(format!(
                    "HTTP route `{}`: invalid or too many request headers",
                    spec.key
                ));
            }
            let invalid = || format!("invalid path template for HTTP route `{}`", spec.key);
            if spec.path.len() > MAX_TEMPLATE_BYTES {
                return Err(invalid());
            }
            let mut params = HashSet::new();
            let segments = spec
                .path
                .split('/')
                .map(|segment| {
                    if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
                    {
                        if identifier(name) && params.insert(name) {
                            return Ok(Segment::Param(name.to_owned()));
                        }
                    } else if !segment.is_empty()
                        && segment != "."
                        && segment != ".."
                        && segment.bytes().all(|b| {
                            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
                        })
                    {
                        return Ok(Segment::Literal(segment.to_owned()));
                    }
                    Err(invalid())
                })
                .collect::<Result<Vec<_>, _>>()?;
            if segments.len() > MAX_SEGMENTS
                || segments.first() == Some(&Segment::Literal(WEBHOOK_SEGMENT.into()))
            {
                return Err(invalid());
            }
            if routes.iter().any(|other| {
                other.method == method
                    && other.segments.len() == segments.len()
                    && other
                        .segments
                        .iter()
                        .zip(&segments)
                        .all(|(a, b)| match (a, b) {
                            (Segment::Literal(a), Segment::Literal(b)) => a == b,
                            _ => true,
                        })
            }) {
                return Err(format!("ambiguous HTTP route `{}`", spec.key));
            }
            routes.push(CompiledRoute {
                method,
                segments,
                key: spec.key.clone(),
                public: spec.public,
                per_user: spec.per_user,
                stream_request: spec.stream_request,
                stream_response: spec.stream_response,
                headers: spec.headers.clone().into(),
            });
        }
        Ok(Self {
            routes,
            live: Activation::default(),
            budget: Arc::new(Budget::new()),
        })
    }

    /// Serve under `live`: retiring it stops admitting work and invalidates
    /// the user bindings of pending calls.
    pub(crate) fn bind(&mut self, live: Activation) {
        self.live = live;
    }

    fn resolve(&self, method: &str, raw_path: &str) -> Result<(&CompiledRoute, Pairs), RouteError> {
        if self.routes.is_empty() || !self.live.is_live() {
            return Err(RouteError::NotFound);
        }
        if raw_path.len() > MAX_PATH_BYTES {
            return Err(RouteError::BadPath);
        }
        let parts = raw_path
            .split('/')
            .map(|segment| {
                let part = decode_component(segment, false).ok_or(RouteError::BadPath)?;
                if part.is_empty()
                    || part == "."
                    || part == ".."
                    || part
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '/' | '\\'))
                {
                    return Err(RouteError::BadPath);
                }
                Ok(part)
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.routes
            .iter()
            .filter(|r| r.method == method && r.segments.len() == parts.len())
            .find_map(|r| {
                let captures = r.segments.iter().zip(&parts).try_fold(
                    Vec::new(),
                    |mut captures, (segment, value)| {
                        match segment {
                            Segment::Literal(literal) if literal != value => return None,
                            Segment::Param(name) => captures.push((name.clone(), value.clone())),
                            _ => {}
                        }
                        Some(captures)
                    },
                )?;
                Some((r, captures))
            })
            .ok_or(RouteError::NotFound)
    }
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_KEY_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Decode one URL component exactly once, rejecting malformed escapes and UTF-8.
pub fn decode_component(raw: &str, plus_as_space: bool) -> Option<String> {
    let mut input = raw.bytes();
    let mut out = Vec::with_capacity(raw.len());
    while let Some(byte) = input.next() {
        let byte = match byte {
            b'%' => {
                let hi = char::from(input.next()?).to_digit(16)? as u8;
                let lo = char::from(input.next()?).to_digit(16)? as u8;
                (hi << 4) | lo
            }
            b'+' if plus_as_space => b' ',
            b => b,
        };
        out.push(byte);
    }
    String::from_utf8(out).ok()
}

/// Keep a plugin's admission counters shared with any generation still
/// draining, without retaining an entry for every ID ever installed.
#[derive(Default)]
pub(crate) struct RouteBudgets(Mutex<HashMap<PluginId, Weak<Budget>>>);

impl RouteBudgets {
    /// Attach a new route generation before publishing it in the registry.
    pub(crate) fn attach(&self, id: &PluginId, routes: &mut CompiledRoutes) {
        let mut budgets = self.0.lock().unwrap_or_else(|e| e.into_inner());
        budgets.retain(|_, budget| budget.strong_count() != 0);
        if !routes.routes.is_empty() {
            if let Some(budget) = budgets.get(id).and_then(Weak::upgrade) {
                routes.budget = budget;
            } else {
                budgets.insert(id.clone(), Arc::downgrade(&routes.budget));
            }
        }
    }
}

/// Single slot, keeping its budget alive across generation changes.
pub(crate) struct RoutePermit {
    _slot: OwnedSemaphorePermit,
    _budget: Arc<Budget>,
}

struct Budget {
    next: Mutex<Instant>,
    permits: Arc<Semaphore>,
}

impl Budget {
    fn new() -> Self {
        Self {
            next: Mutex::new(Instant::now()),
            permits: Arc::new(Semaphore::new(CONCURRENT)),
        }
    }

    fn admit(self: &Arc<Self>, now: Instant) -> Result<Arc<RoutePermit>, RouteError> {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        if next.saturating_duration_since(now) >= RATE_INTERVAL * BURST {
            return Err(RouteError::RateLimited);
        }
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| RouteError::Busy)?;
        *next = (*next).max(now) + RATE_INTERVAL;
        Ok(Arc::new(RoutePermit {
            _slot: permit,
            _budget: self.clone(),
        }))
    }
}

/// Client-safe failure classes; diagnostic details do not cross HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    #[error("route not found")]
    NotFound,
    #[error("missing authenticated user")]
    Unauthenticated,
    #[error("invalid request path")]
    BadPath,
    #[error("rate limit exceeded")]
    RateLimited,
    #[error("plugin busy")]
    Busy,
    #[error("plugin route failed")]
    BadGuest,
    #[error("deadline exceeded")]
    TimedOut,
    #[error("request body too large")]
    RequestTooLarge,
    #[error("invalid request body")]
    BadBody,
}

type Pairs = Vec<(String, String)>;

/// Sanitized data from the HTTP edge. Query and header order is preserved
/// within a repeated name; the host does not interpret the body.
pub struct RouteInput {
    /// Decoded form-style query pairs, without credential fields.
    pub query: Pairs,
    /// End-to-end headers on the edge's allowlist.
    pub headers: Pairs,
    /// Must match the admitted route's declared request delivery mode.
    pub body: RouteRequestBody,
}

/// Request body supplied by the HTTP edge after admission.
pub enum RouteRequestBody {
    /// Complete body, read before dispatch.
    Buffered(Vec<u8>),
    /// Raw HTTP chunks; the host checks their total before exposing a response.
    Streaming(RouteStream),
}

/// Host-owned response content policy selected by the guest.
pub use bindings::exports::noflex::plugin::http_routes::BodyFormat;

/// Validated, additive headers; the guest cannot name arbitrary fields.
#[derive(Default)]
pub struct RouteHeaders {
    retry_after: Option<u32>,
    content_language: Option<String>,
}

impl RouteHeaders {
    /// `Retry-After` in delta seconds.
    pub fn retry_after(&self) -> Option<u32> {
        self.retry_after
    }

    /// A single language tag with no parameters or list syntax.
    pub fn content_language(&self) -> Option<&str> {
        self.content_language.as_deref()
    }

    fn validate(headers: wit::ResponseHeaders) -> Option<Self> {
        if headers.retry_after.is_some_and(|seconds| seconds > 86_400)
            || headers
                .content_language
                .as_deref()
                .is_some_and(|tag| !language_tag(tag))
        {
            return None;
        }
        Some(Self {
            retry_after: headers.retry_after,
            content_language: headers.content_language,
        })
    }
}

fn language_tag(tag: &str) -> bool {
    if tag.len() > 12 {
        return false;
    }
    let letters = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
    let mut parts = tag.split('-');
    if !parts
        .next()
        .is_some_and(|s| matches!(s.len(), 2 | 3) && letters(s))
    {
        return false;
    }
    let mut region = parts.next();
    if region.is_some_and(|s| s.len() == 4 && letters(s)) {
        region = parts.next();
    }
    region.is_none_or(|s| match s.len() {
        2 => letters(s),
        3 => s.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    }) && parts.next().is_none()
}

/// A bounded response. Its bytes retain the admission permit for as long as
/// the HTTP stack holds them, including on a slow connection.
pub struct RouteResponse {
    /// Guest status code; the HTTP edge must validate it.
    pub status: u16,
    /// The only guest-controlled content-type choice.
    pub format: BodyFormat,
    /// Validated values for the only guest-controlled response headers.
    pub headers: RouteHeaders,
    /// Bounded body in the route's chosen delivery mode.
    pub body: RouteBody,
}

/// The body holds the admission slot until the HTTP stack releases it.
pub enum RouteBody {
    /// Complete, validated byte payload.
    Buffered(Bytes),
    /// Bounded chunks; an error after the head aborts the HTTP body.
    Streaming(RouteStream),
}

/// A backpressured stream of HTTP body chunks.
pub type RouteStream = Pin<Box<dyn Stream<Item = Result<Bytes, RouteError>> + Send>>;

/// A match tied to one plugin generation, not yet charged against its budget.
pub struct HttpRoute {
    id: PluginId,
    plugin: Weak<LoadedPlugin>,
    live: Activation,
    route_key: String,
    method: &'static str,
    path_params: Pairs,
    public: bool,
    per_user: bool,
    stream_request: bool,
    stream_response: bool,
    headers: Arc<[String]>,
    budget: Arc<Budget>,
}

impl PluginRegistry {
    /// Resolve the raw relative URI path against the current generation.
    /// A public route not granted now isn't visible, even to signed-in users,
    /// and a per-user route is reached only through [`Self::webhook_route`].
    pub fn http_route(&self, id: &str, method: &str, path: &str) -> Result<HttpRoute, RouteError> {
        self.resolve_route(id, method, path, false)
    }

    /// Resolve the path after a per-user URL's token: only a per-user route
    /// granted now matches. The caller checks the token names this plugin
    /// and [`HttpRoute::key`], and binds its user with
    /// [`AdmittedHttpRoute::invoke`].
    pub fn webhook_route(
        &self,
        id: &str,
        method: &str,
        path: &str,
    ) -> Result<HttpRoute, RouteError> {
        self.resolve_route(id, method, path, true)
    }

    fn resolve_route(
        &self,
        id: &str,
        method: &str,
        path: &str,
        per_user: bool,
    ) -> Result<HttpRoute, RouteError> {
        if id.len() > MAX_PLUGIN_ID_BYTES {
            return Err(RouteError::NotFound);
        }
        let id = PluginId(id.to_owned());
        let plugin = self.get_plugin(&id).ok_or(RouteError::NotFound)?;
        let compiled = &plugin.http_routes;
        let (route, path_params) = compiled.resolve(method, path)?;
        if route.per_user != per_user
            || (route.public
                && !self
                    .grants
                    .current()
                    .public_route_allowed(&id.0, &route.key))
        {
            return Err(RouteError::NotFound);
        }
        Ok(HttpRoute {
            id,
            plugin: Arc::downgrade(&plugin),
            live: compiled.live.clone(),
            route_key: route.key.clone(),
            method: route.method,
            path_params,
            public: route.public,
            per_user: route.per_user,
            stream_request: route.stream_request,
            stream_response: route.stream_response,
            headers: route.headers.clone(),
            budget: compiled.budget.clone(),
        })
    }
}

/// A per-user route of a loaded plugin, granted now, that any signed-in
/// user can make a URL for.
#[derive(Debug, Clone)]
pub struct WebhookRoute {
    pub plugin_id: String,
    pub plugin_name: String,
    pub key: String,
    pub label: Option<String>,
    pub method: String,
    /// The template under the URL's token, `{name}` captures included.
    pub path: String,
}

impl PluginRegistry {
    /// Every [`WebhookRoute`], by plugin id then manifest order.
    pub fn webhook_routes(&self) -> Vec<WebhookRoute> {
        let grants = self.grants.current();
        let mut plugins = self.loaded();
        plugins.sort_by(|a, b| a.id.0.cmp(&b.id.0));
        plugins
            .iter()
            .filter(|plugin| plugin.exports(crate::HookKind::HttpRoutes))
            .flat_map(|plugin| {
                plugin
                    .manifest
                    .routes
                    .iter()
                    .filter(|route| {
                        route.per_user && grants.public_route_allowed(&plugin.id.0, &route.key)
                    })
                    .map(|route| WebhookRoute {
                        plugin_id: plugin.id.0.clone(),
                        plugin_name: plugin.manifest.display_name.clone(),
                        key: route.key.clone(),
                        label: route.label.clone(),
                        method: route.method.clone(),
                        path: route.path.clone(),
                    })
            })
            .collect()
    }
}

impl HttpRoute {
    /// Whether this request must skip user authentication altogether. A
    /// per-user route is public too: its URL's token stands for its user.
    pub fn is_public(&self) -> bool {
        self.public
    }

    /// The route's manifest key.
    pub fn key(&self) -> &str {
        &self.route_key
    }

    /// Whether the call needs a caller: a protected route's signed-in user,
    /// or the user a per-user route's URL stands for.
    fn binds_caller(&self) -> bool {
        !self.public || self.per_user
    }

    /// The request headers the route declared, beyond the common ones.
    pub fn headers(&self) -> &[String] {
        &self.headers
    }

    /// Whether to start the guest before consuming the request body.
    pub fn streams_request(&self) -> bool {
        self.stream_request
    }

    /// Whether the response streams, which earns it a longer deadline.
    pub fn streams_response(&self) -> bool {
        self.stream_response
    }

    /// Reserve the body-read and dispatch budget without waiting. Protected
    /// callers should authenticate before charging the plugin's budget.
    pub fn admit(self) -> Result<AdmittedHttpRoute, RouteError> {
        if !self.live.is_live() {
            return Err(RouteError::NotFound);
        }
        let permit = self.budget.admit(Instant::now())?;
        Ok(AdmittedHttpRoute {
            route: self,
            permit,
        })
    }
}

/// An in-flight slot held before the body is read and through response delivery.
pub struct AdmittedHttpRoute {
    route: HttpRoute,
    permit: Arc<RoutePermit>,
}

impl AdmittedHttpRoute {
    /// Dispatch once under the HTTP edge's existing body-read deadline. A
    /// protected route requires a revalidated caller, and a per-user route
    /// the user its URL stands for; a public route discards any caller
    /// provided. Retirement invalidates pending work and replies.
    pub async fn invoke(
        self,
        input: RouteInput,
        caller: Option<(UserId, UserRole)>,
        deadline: Instant,
    ) -> Result<RouteResponse, RouteError> {
        let Self { route, permit } = self;
        let plugin = route.plugin.upgrade().ok_or(RouteError::NotFound)?;
        if !route.live.is_live() {
            return Err(RouteError::NotFound);
        }
        let caller = if route.binds_caller() {
            Some(caller.ok_or(RouteError::Unauthenticated)?)
        } else {
            None
        };
        let user = caller.map(|(user, _)| user);
        let (body, upload, request_bytes) = match input.body {
            RouteRequestBody::Buffered(bytes) if !route.stream_request => {
                if bytes.len() > MAX_REQUEST_BODY {
                    return Err(RouteError::RequestTooLarge);
                }
                let len = bytes.len();
                (CallBody::Buffered(bytes), None, Some(len))
            }
            RouteRequestBody::Streaming(body) if route.stream_request => {
                let (tx, rx) = mpsc::channel(1);
                let pipe = RequestPipe::new(rx);
                (
                    CallBody::Streaming(pipe.clone()),
                    Some((body, tx, pipe)),
                    None,
                )
            }
            _ => return Err(RouteError::BadBody),
        };
        let (output, receiver) = if route.stream_response && route.method != "HEAD" {
            let (head, head_rx) = oneshot::channel();
            let (chunks, chunks_rx) = mpsc::channel(1);
            (
                Some(StreamOutput { head, chunks }),
                Some((head_rx, chunks_rx)),
            )
        } else {
            (None, None)
        };
        let (client, connected) = watch::channel(());
        let call = RouteCall {
            request: RequestHead {
                route_key: route.route_key.clone(),
                method: route.method.to_owned(),
                path_params: route.path_params,
                query: input.query,
                headers: input.headers,
                caller: caller.map(|(user, role)| wit::Principal {
                    user_id: user.to_string(),
                    role: match role {
                        UserRole::Admin => wit::UserRole::Admin,
                        UserRole::User => wit::UserRole::User,
                        UserRole::Guest => wit::UserRole::Guest,
                    },
                }),
            },
            body,
            user,
            deadline,
            lifetime: RouteLifetime {
                generation: route.live.clone(),
                client: connected,
            },
            permit: permit.clone(),
            output,
        };
        tracing::info!(target: crate::audit::TARGET, event = "http_route_dispatch",
            plugin = %route.id, route = %route.route_key, user = user.map(tracing::field::display), request_bytes);
        let answer = plugin.queue_http_route(call).map_err(dispatch_error)?;
        let mut retired = route.live.subscribe();
        let wait = async {
            if let Some((head, chunks)) = receiver
                && let Ok((head, deadline)) = head.await
            {
                return Ok(head.with_body(RouteBody::Streaming(response_stream(
                    chunks,
                    answer,
                    deadline,
                    route.live.subscribe(),
                    permit,
                    client,
                ))));
            }
            match answer.await {
                Ok(Ok(Some(RouteCompletion::Buffered(head, bytes)))) => {
                    Ok(head.with_body(RouteBody::Buffered(charged(bytes, permit))))
                }
                Ok(Err(error)) => Err(dispatch_error(error)),
                _ => Err(RouteError::BadGuest),
            }
        };
        let result = tokio::select! {
            biased;
            _ = retired.wait_for(|live| !*live) => Err(RouteError::NotFound),
            _ = tokio::time::sleep_until(deadline.into()) => Err(RouteError::TimedOut),
            result = async {
                if let Some((body, tx, pipe)) = upload {
                    // The guest can answer before EOF. The HTTP head cannot.
                    let (_, response) = tokio::try_join!(pump_request(body, tx), wait)?;
                    drop(pipe);
                    Ok(response)
                } else {
                    wait.await
                }
            } => result,
        };
        let result = if route.live.is_live() {
            result
        } else {
            Err(RouteError::NotFound)
        };
        tracing::info!(target: crate::audit::TARGET, event = "http_route_result",
            plugin = %route.id, route = %route.route_key, user = user.map(tracing::field::display),
            response_bytes = result.as_ref().ok().and_then(|response| match &response.body {
                RouteBody::Buffered(bytes) => Some(bytes.len()),
                RouteBody::Streaming(_) => None,
            }),
            error = result.as_ref().err().map(tracing::field::display));
        result
    }
}

fn dispatch_error(error: HostError) -> RouteError {
    match error {
        HostError::Overloaded { .. } => RouteError::Busy,
        HostError::DeadlineExceeded { .. } => RouteError::TimedOut,
        _ => RouteError::BadGuest,
    }
}

fn response_stream(
    chunks: mpsc::Receiver<Bytes>,
    answer: oneshot::Receiver<RouteOutcome>,
    deadline: Instant,
    retired: watch::Receiver<bool>,
    permit: Arc<RoutePermit>,
    client: watch::Sender<()>,
) -> RouteStream {
    Box::pin(stream::try_unfold(
        (chunks, answer, retired, permit, client),
        move |(mut chunks, mut answer, mut retired, permit, client)| async move {
            let chunk = tokio::select! {
                biased;
                _ = retired.wait_for(|live| !*live) => return Err(RouteError::NotFound),
                _ = tokio::time::sleep_until(deadline.into()) => return Err(RouteError::TimedOut),
                chunk = chunks.recv() => chunk,
            };
            if let Some(chunk) = chunk {
                return Ok(Some((chunk, (chunks, answer, retired, permit, client))));
            }
            let outcome = tokio::select! {
                biased;
                _ = retired.wait_for(|live| !*live) => return Err(RouteError::NotFound),
                _ = tokio::time::sleep_until(deadline.into()) => return Err(RouteError::TimedOut),
                outcome = &mut answer => outcome,
            };
            match outcome {
                Ok(Ok(Some(RouteCompletion::Streamed(result)))) => result.map(|()| None),
                Ok(Err(error)) => Err(dispatch_error(error)),
                _ => Err(RouteError::BadGuest),
            }
        },
    ))
}

fn charged(bytes: Vec<u8>, permit: Arc<RoutePermit>) -> Bytes {
    Bytes::from_owner(ChargedBody {
        bytes,
        _permit: permit,
    })
}

struct ChargedBody {
    bytes: Vec<u8>,
    _permit: Arc<RoutePermit>,
}

impl AsRef<[u8]> for ChargedBody {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// The queued call owns the slot even if the HTTP client has gone away.
pub(crate) struct RouteCall {
    request: RequestHead,
    body: CallBody,
    user: Option<UserId>,
    /// Absolute ingress deadline, including body reads and queueing.
    pub(crate) deadline: Instant,
    lifetime: RouteLifetime,
    permit: Arc<RoutePermit>,
    output: Option<StreamOutput>,
}

/// Generation validity and HTTP caller lifetime are independent: disconnects
/// revoke caller authority but do not trap Wasmtime while its tail winds down.
pub(crate) struct RouteLifetime {
    generation: Activation,
    client: watch::Receiver<()>,
}

impl RouteLifetime {
    /// The matched generation has not been retired.
    pub(crate) fn generation_live(&self) -> bool {
        self.generation.is_live()
    }

    /// The handler or the streamed response still owns the transport guard.
    pub(crate) fn client_connected(&self) -> bool {
        self.client.has_changed().is_ok()
    }
}

struct RequestHead {
    route_key: String,
    method: String,
    path_params: Pairs,
    query: Pairs,
    headers: Pairs,
    caller: Option<wit::Principal>,
}

enum CallBody {
    Buffered(Vec<u8>),
    Streaming(RequestPipe),
}

struct StreamOutput {
    head: oneshot::Sender<(ResponseHead, Instant)>,
    chunks: mpsc::Sender<Bytes>,
}

/// A guest head after validating its additive headers.
pub(crate) struct ResponseHead {
    status: u16,
    format: BodyFormat,
    headers: RouteHeaders,
}

impl ResponseHead {
    fn with_body(self, body: RouteBody) -> RouteResponse {
        RouteResponse {
            status: self.status,
            format: self.format,
            headers: self.headers,
            body,
        }
    }
}

/// Guest rejection or invalid payload need not recycle the instance.
pub(crate) type RouteOutcome = Result<Option<RouteCompletion>, HostError>;

/// Result sent by the tracked call, after any streaming head.
pub(crate) enum RouteCompletion {
    Buffered(ResponseHead, Vec<u8>),
    Streamed(Result<(), RouteError>),
}

/// Bind the principal until the bounded response has been read. Unlike a
/// `list<u8>` result, this never allocates according to a guest-chosen length.
pub(crate) async fn call(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    func: TypedFunc<(wit::Request,), (Result<wit::Response, ()>,)>,
    call: RouteCall,
) -> RouteOutcome {
    let RouteCall {
        request,
        body,
        user,
        lifetime,
        permit,
        output,
        ..
    } = call;
    if !lifetime.generation_live() || !lifetime.client_connected() || deadline <= Instant::now() {
        return Ok(None);
    }
    let (finished, group_done) = if output.is_some() || matches!(body, CallBody::Streaming(_)) {
        let (tx, rx) = oneshot::channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let (call, registration, upload) = accessor.with(|mut access| {
        let (body, upload) = match body {
            CallBody::Buffered(bytes) => (wit::RequestBody::Buffered(bytes), None),
            CallBody::Streaming(pipe) => (
                wit::RequestBody::Streamed(StreamReader::new(&mut access, pipe.clone())?),
                Some(pipe),
            ),
        };
        let request = wit::Request {
            route_key: request.route_key,
            method: request.method,
            path_params: request.path_params,
            query: request.query,
            headers: request.headers,
            caller: request.caller,
            body,
        };
        let call = func.start_call_concurrent(&mut access, (request,))?;
        let registration = calls.register_http_route(
            call.group(),
            user,
            deadline,
            lifetime,
            permit.clone(),
            finished,
        );
        Ok::<_, wasmtime::Error>((call, registration, upload))
    })?;
    let (response,) = func.finish_call_concurrent(accessor, call).await?;
    drop(upload);
    let result = match response {
        Ok(response) => finish_response(accessor, deadline, &permit, response, output).await,
        Err(()) => {
            drop(output);
            Ok(None)
        }
    };
    drop(registration);
    if let Some(group_done) = group_done {
        let _ = group_done.await;
    }
    result
}

async fn finish_response(
    accessor: &Accessor<PluginCtx>,
    deadline: Instant,
    permit: &Arc<RoutePermit>,
    response: wit::Response,
    mut output: Option<StreamOutput>,
) -> RouteOutcome {
    let Some(headers) = RouteHeaders::validate(response.headers) else {
        if let Some(mut stream) = response.body {
            stream.close_with(accessor)?;
        }
        return Ok(None);
    };
    let response_head = ResponseHead {
        status: response.status,
        format: response.format,
        headers,
    };
    let body = if let Some(mut stream) = response.body {
        // For statuses that forbid bodies, verify emptiness before committing a head.
        if !matches!(response.status, 204 | 205)
            && let Some(StreamOutput { head, chunks }) = output.take()
        {
            if head.send((response_head, deadline)).is_err() {
                stream.close_with(accessor)?;
                return Ok(None);
            }
            let (done, pipe_done) = oneshot::channel();
            accessor.with(|access| {
                stream.pipe(
                    access,
                    ResponsePipe {
                        chunks: chunks.clone(),
                        reserve: None,
                        permit: Arc::downgrade(permit),
                        remaining: MAX_STREAMED_RESPONSE_BODY,
                        done: Some(done),
                        result: Ok(()),
                    },
                )
            })?;
            let result = tokio::select! {
                biased;
                // Wasmtime observes the disconnected channel on the next write.
                _ = chunks.closed() => return Ok(None),
                result = pipe_done => result.unwrap_or(Err(RouteError::BadGuest)),
            };
            return Ok(Some(RouteCompletion::Streamed(result)));
        }
        let (tx, rx) = oneshot::channel();
        accessor.with(|access| {
            stream.pipe(
                access,
                BoundedBody {
                    tx: Some(tx),
                    bytes: Vec::new(),
                },
            )
        })?;
        let Some(bytes) = rx
            .await
            .map_err(|_| HostError::Wasm("HTTP response stream closed".into()))?
        else {
            return Ok(None);
        };
        bytes
    } else {
        Vec::new()
    };
    Ok(Some(RouteCompletion::Buffered(response_head, body)))
}

async fn pump_request(
    mut body: RouteStream,
    chunks: mpsc::Sender<Bytes>,
) -> Result<(), RouteError> {
    let mut remaining = MAX_STREAM_REQUEST_BODY;
    let mut slot = chunks.reserve().await.ok();
    while let Some(frame) = body.next().await {
        // A discarded tail may be ready without any channel waits.
        tokio::task::consume_budget().await;
        let frame = frame?;
        remaining = remaining
            .checked_sub(frame.len())
            .ok_or(RouteError::RequestTooLarge)?;
        for part in frame.chunks(REQUEST_CHUNK) {
            let Some(permit) = slot.take() else {
                // The guest returned or dropped the reader. Still validate the tail.
                break;
            };
            permit.send(Bytes::copy_from_slice(part));
            slot = chunks.reserve().await.ok();
        }
    }
    Ok(())
}

// Dropping any endpoint detaches the channel from the store, even if a guest
// retains the WIT handle after returning. No buffered bytes outlive the call.
#[derive(Clone)]
struct RequestPipe(Arc<Mutex<Option<RequestChunks>>>);

struct RequestChunks {
    queued: mpsc::Receiver<Bytes>,
    current: Bytes,
    reader: Option<Waker>,
}

impl RequestPipe {
    fn new(queued: mpsc::Receiver<Bytes>) -> Self {
        Self(Arc::new(Mutex::new(Some(RequestChunks {
            queued,
            current: Bytes::new(),
            reader: None,
        }))))
    }
}

impl Drop for RequestPipe {
    fn drop(&mut self) {
        let chunks = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(reader) = chunks.and_then(|chunks| chunks.reader) {
            reader.wake();
        }
    }
}

impl StreamProducer<PluginCtx> for RequestPipe {
    type Item = u8;
    type Buffer = Bytes;

    fn poll_produce<'a>(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut store: StoreContextMut<'a, PluginCtx>,
        destination: Destination<'a, u8, Bytes>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        if finish {
            return Poll::Ready(Ok(StreamResult::Cancelled));
        }
        let mut pipe = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(chunks) = pipe.as_mut() else {
            return Poll::Ready(Ok(StreamResult::Dropped));
        };
        if destination.remaining(&mut store)? == Some(0) {
            return Poll::Ready(Ok(StreamResult::Completed));
        }
        if chunks.current.is_empty() {
            match chunks.queued.poll_recv(cx) {
                Poll::Pending => {
                    // Detaching the receiver wakes senders, not its pending Wasm read.
                    chunks.reader = Some(cx.waker().clone());
                    return Poll::Pending;
                }
                Poll::Ready(None) => return Poll::Ready(Ok(StreamResult::Dropped)),
                Poll::Ready(Some(chunk)) => {
                    chunks.reader = None;
                    chunks.current = chunk;
                }
            }
        }
        let mut destination = destination.as_direct(store, chunks.current.len());
        let target = destination.remaining()?;
        let count = target.len().min(chunks.current.len());
        target[..count].copy_from_slice(&chunks.current.split_to(count));
        destination.mark_written(count);
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

type ChunkSlot = mpsc::OwnedPermit<Bytes>;
type ChunkReserve =
    Pin<Box<dyn Future<Output = Result<ChunkSlot, mpsc::error::SendError<()>>> + Send>>;

struct ResponsePipe {
    chunks: mpsc::Sender<Bytes>,
    reserve: Option<ChunkReserve>,
    permit: Weak<RoutePermit>,
    remaining: usize,
    done: Option<oneshot::Sender<Result<(), RouteError>>>,
    result: Result<(), RouteError>,
}

impl StreamConsumer<PluginCtx> for ResponsePipe {
    type Item = u8;

    fn poll_consume(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        store: StoreContextMut<PluginCtx>,
        source: Source<'_, u8>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let this = self.get_mut();
        if this.chunks.is_closed() {
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        if finish {
            this.reserve = None;
            return Poll::Ready(Ok(StreamResult::Cancelled));
        }
        let mut source = source.as_direct(store);
        let chunk = source.remaining()?;
        if this.remaining == 0 && !chunk.is_empty() {
            this.result = Err(RouteError::BadGuest);
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        let reservation = this
            .reserve
            .get_or_insert_with(|| Box::pin(this.chunks.clone().reserve_owned()));
        let slot = std::task::ready!(reservation.as_mut().poll(cx));
        this.reserve = None;
        let (Ok(slot), Some(permit)) = (slot, this.permit.upgrade()) else {
            return Poll::Ready(Ok(StreamResult::Dropped));
        };
        if chunk.is_empty() {
            return Poll::Ready(Ok(StreamResult::Completed));
        }
        let count = chunk.len().min(RESPONSE_CHUNK).min(this.remaining);
        slot.send(charged(chunk[..count].to_vec(), permit));
        source.mark_read(count);
        this.remaining -= count;
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

impl Drop for ResponsePipe {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(self.result);
        }
    }
}

struct BoundedBody {
    tx: Option<oneshot::Sender<Option<Vec<u8>>>>,
    bytes: Vec<u8>,
}

impl StreamConsumer<PluginCtx> for BoundedBody {
    type Item = u8;

    fn poll_consume(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        store: StoreContextMut<PluginCtx>,
        source: Source<'_, u8>,
        _finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let this = self.get_mut();
        let mut source = source.as_direct(store);
        let chunk = source.remaining()?;
        if chunk.len() > MAX_RESPONSE_BODY - this.bytes.len() {
            if let Some(tx) = this.tx.take() {
                let _ = tx.send(None);
            }
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        let len = chunk.len();
        this.bytes.extend_from_slice(chunk);
        source.mark_read(len);
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

impl Drop for BoundedBody {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(mem::take(&mut self.bytes)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;

    fn spec(method: &str, path: &str, key: &str) -> RouteSpec {
        RouteSpec {
            method: method.into(),
            path: path.into(),
            key: key.into(),
            public: false,
            per_user: false,
            label: None,
            stream_request: false,
            stream_response: false,
            headers: Vec::new(),
        }
    }

    #[test]
    fn routes_cannot_ask_for_credentials_or_connection_headers() {
        let mut route = spec("POST", "hook", "hook");
        route.headers = vec!["x-signature-ed25519".into()];
        assert!(CompiledRoutes::compile("example", &[route.clone()]).is_ok());
        for name in [
            "authorization",
            "cookie",
            "x-api-key",
            "connection",
            "X-Upper",
        ] {
            route.headers = vec![name.into()];
            assert!(CompiledRoutes::compile("example", &[route.clone()]).is_err());
        }
    }

    #[test]
    fn streaming_requests_require_public_routes() {
        let mut route = spec("POST", "upload", "upload");
        route.stream_request = true;
        assert!(CompiledRoutes::compile("example", &[route.clone()]).is_err());
        route.public = true;
        let routes = CompiledRoutes::compile("example", &[route]).unwrap();
        assert!(routes.resolve("POST", "upload").unwrap().0.stream_request);
        assert!(matches!(
            routes.resolve("GET", "upload"),
            Err(RouteError::NotFound)
        ));
    }

    #[test]
    fn per_user_routes_are_public_and_hooks_is_reserved() {
        let mut route = spec("POST", "plays", "plays");
        route.per_user = true;
        assert!(CompiledRoutes::compile("example", &[route.clone()]).is_err());
        route.public = true;
        route.label = Some("Play events".into());
        assert!(CompiledRoutes::compile("example", &[route.clone()]).is_ok());
        for label in ["", " ", "a\nb"] {
            route.label = Some(label.into());
            assert!(CompiledRoutes::compile("example", &[route.clone()]).is_err());
        }
        for path in ["hooks", "hooks/{x}"] {
            assert!(CompiledRoutes::compile("example", &[spec("GET", path, "r")]).is_err());
        }
        assert!(CompiledRoutes::compile("example", &[spec("GET", "a/hooks", "r")]).is_ok());
    }

    #[tokio::test]
    async fn response_stream_keeps_the_transport_live_until_body_drop() {
        let (client, connected) = watch::channel(());
        let lifetime = RouteLifetime {
            generation: Activation::default(),
            client: connected,
        };
        let (chunks_tx, chunks) = mpsc::channel(1);
        let (_answer_tx, answer) = oneshot::channel();
        let live = Activation::default();
        let retired = live.subscribe();
        let permit = Arc::new(Budget::new()).admit(Instant::now()).unwrap();
        let mut body = response_stream(
            chunks,
            answer,
            Instant::now() + Duration::from_secs(5),
            retired,
            permit,
            client,
        );
        chunks_tx.send(Bytes::from_static(b"data")).await.unwrap();
        assert_eq!(body.next().await.unwrap().unwrap(), "data");
        assert!(lifetime.client_connected());
        drop(body);
        assert!(!lifetime.client_connected());
        assert!(lifetime.generation_live());
    }

    #[tokio::test]
    async fn request_pump_reserves_before_polling_another_frame() {
        let (tx, mut rx) = mpsc::channel(1);
        let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let body = stream::poll_fn({
            let polls = polls.clone();
            move |_| {
                let poll = polls.fetch_add(1, Ordering::Relaxed);
                Poll::Ready((poll < 2).then(|| Ok(Bytes::from(vec![0; REQUEST_CHUNK * 2]))))
            }
        });
        let mut pump = std::pin::pin!(pump_request(Box::pin(body), tx));
        assert!(futures::poll!(&mut pump).is_pending());
        assert_eq!(polls.load(Ordering::Relaxed), 1);
        assert_eq!(rx.try_recv().unwrap().len(), REQUEST_CHUNK);
        assert!(futures::poll!(&mut pump).is_pending());
        assert_eq!(polls.load(Ordering::Relaxed), 1);
        assert_eq!(rx.try_recv().unwrap().len(), REQUEST_CHUNK);
        assert!(futures::poll!(&mut pump).is_pending());
        assert_eq!(polls.load(Ordering::Relaxed), 2);
        assert_eq!(rx.try_recv().unwrap().len(), REQUEST_CHUNK);
        drop(rx);
        assert_eq!(pump.await, Ok(()));
        assert_eq!(polls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn rejects_overlapping_templates_even_without_identical_shapes() {
        let routes = [spec("GET", "a/{x}", "one"), spec("GET", "{y}/b", "two")];
        assert!(CompiledRoutes::compile("example", &routes).is_err());
        let routes = [spec("GET", "a/{x}", "one"), spec("POST", "{y}/b", "two")];
        assert!(CompiledRoutes::compile("example", &routes).is_ok());
        let routes = [spec("GET", "a", "same"), spec("POST", "b", "same")];
        assert!(CompiledRoutes::compile("example", &routes).is_err());
    }

    #[test]
    fn rejects_invalid_declarations() {
        for path in [
            "",
            "/x",
            "a/",
            "a//b",
            "../x",
            "a/%62",
            "{x}/{x}",
            "a/{*rest}",
            "a/{x}.txt",
        ] {
            assert!(
                CompiledRoutes::compile("example", &[spec("GET", path, "r")]).is_err(),
                "{path}"
            );
        }
        assert!(CompiledRoutes::compile("example", &[spec("CONNECT", "a", "r")]).is_err());
        assert!(CompiledRoutes::compile("example", &[spec("TRACE", "a", "r")]).is_err());
    }

    #[test]
    fn matches_once_decoded_segments_without_crossing_boundaries() {
        let routes =
            CompiledRoutes::compile("example", &[spec("GET", "lookup/{name}", "r")]).unwrap();
        let (route, captures) = routes.resolve("GET", "lookup/caf%C3%A9%252F+").unwrap();
        assert_eq!(route.key, "r");
        assert_eq!(captures, [("name".into(), "café%2F+".into())]);
        for path in [
            "lookup/%2F",
            "lookup/%5c",
            "lookup/%2e%2e",
            "lookup/%FF",
            "lookup/%0a",
            "lookup/%",
        ] {
            assert!(matches!(
                routes.resolve("GET", path),
                Err(RouteError::BadPath)
            ));
        }
        assert!(matches!(
            routes.resolve("HEAD", "lookup/a"),
            Err(RouteError::NotFound)
        ));
        routes.live.retire();
        assert!(matches!(
            routes.resolve("GET", "lookup/a"),
            Err(RouteError::NotFound)
        ));
    }

    #[test]
    fn a_draining_generation_shares_its_budget_after_unload_and_load() {
        let budgets = RouteBudgets::default();
        let id = PluginId("example".into());
        let new_routes = || CompiledRoutes::compile(&id.0, &[spec("GET", "echo", "r")]).unwrap();
        let mut first = new_routes();
        budgets.attach(&id, &mut first);
        let now = Instant::now();
        let permits: Vec<_> = (0..CONCURRENT)
            .map(|_| first.budget.admit(now).unwrap())
            .collect();
        first.live.retire();
        drop(first);
        let mut second = new_routes();
        budgets.attach(&id, &mut second);
        assert!(matches!(second.budget.admit(now), Err(RouteError::Busy)));
        drop(permits);
        assert!(second.budget.admit(now).is_ok());
    }

    #[test]
    fn budget_rejects_concurrency_and_burst_without_waiting() {
        let budget = Arc::new(Budget::new());
        let now = Instant::now();
        let permits: Vec<_> = (0..CONCURRENT)
            .map(|_| budget.admit(now).unwrap())
            .collect();
        assert!(matches!(budget.admit(now), Err(RouteError::Busy)));
        drop(permits);
        for _ in CONCURRENT..BURST as usize {
            drop(budget.admit(now).unwrap());
        }
        assert!(matches!(budget.admit(now), Err(RouteError::RateLimited)));
        assert!(budget.admit(now + RATE_INTERVAL).is_ok());
    }
}
