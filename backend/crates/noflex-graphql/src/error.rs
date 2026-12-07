// SPDX-License-Identifier: AGPL-3.0-only
//
// What of a failure reaches a client. A message written for the caller
// does; anything carrying an engine's, a subprocess's or the filesystem's
// text is logged here and answered with a generic `INTERNAL` error.

use std::{fmt::Display, sync::Arc};

use async_graphql::{
    ErrorExtensions, Response, ServerError,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextRequest, NextSubscribe},
};
use futures::stream::{BoxStream, StreamExt};
use noflex_plugin_host::{HostError, MetadataError, RemoteEmbedError, SettingsError};
use noflex_storage::error::StorageError;

/// What a client is told of a failure it can't act on.
const INTERNAL_MESSAGE: &str = "internal server error";

/// `extensions.code` of an error whose detail stayed on the server.
const INTERNAL: &str = "INTERNAL";

/// A failure whose detail a client mustn't see: logged, with the detail,
/// and answered with a generic message and code `INTERNAL`.
pub(crate) fn internal(error: impl Display) -> async_graphql::Error {
    tracing::error!(%error, "request failed");
    async_graphql::Error::new(INTERNAL_MESSAGE).extend_with(|_, e| e.set("code", INTERNAL))
}

/// An error that knows which of itself a client may see.
pub(crate) trait ClientError {
    /// This error as a client sees it. Detail it mustn't see is logged
    /// instead, through [`internal`].
    fn into_client_error(self) -> async_graphql::Error;
}

impl ClientError for StorageError {
    fn into_client_error(self) -> async_graphql::Error {
        if storage_error_is_internal(&self) {
            internal(self)
        } else {
            async_graphql::Error::new(self.to_string())
        }
    }
}

impl ClientError for noflex_auth::AuthError {
    fn into_client_error(self) -> async_graphql::Error {
        internal(self)
    }
}

impl ClientError for anyhow::Error {
    fn into_client_error(self) -> async_graphql::Error {
        internal(format!("{self:#}"))
    }
}

impl ClientError for std::io::Error {
    fn into_client_error(self) -> async_graphql::Error {
        internal(self)
    }
}

impl ClientError for serde_json::Error {
    fn into_client_error(self) -> async_graphql::Error {
        internal(self)
    }
}

impl ClientError for tokio::task::JoinError {
    fn into_client_error(self) -> async_graphql::Error {
        internal(self)
    }
}

/// Says what the administrator's own embeddings endpoint answered, which is
/// what they need to fix it.
impl ClientError for RemoteEmbedError {
    fn into_client_error(self) -> async_graphql::Error {
        async_graphql::Error::new(self.to_string())
    }
}

/// What went wrong with a model the administrator chose; theirs to see.
impl ClientError for noflex_plugin_host::ProbeError {
    fn into_client_error(self) -> async_graphql::Error {
        async_graphql::Error::new(self.to_string())
    }
}

/// What stopped an accelerator pack; the administrator's to act on.
impl ClientError for noflex_plugin_host::inference::PackError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Io(error) => internal(error),
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

impl ClientError for noflex_plugin_host::inference::WorkloadError {
    fn into_client_error(self) -> async_graphql::Error {
        async_graphql::Error::new(self.to_string())
    }
}

impl ClientError for noflex_plugin_host::ModelStoreError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Io(error) => internal(error),
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

impl ClientError for HostError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Storage(error) => error.into_client_error(),
            Self::RemoteEmbedder(error) => error.into_client_error(),
            error if host_error_is_internal(&error) => internal(error),
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

impl ClientError for SettingsError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Storage(error) => error.into_client_error(),
            Self::Reload(error) => error.into_client_error(),
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

/// A grant a plugin can't be given says why, under `INVALID_PLUGIN_GRANT`.
impl ClientError for noflex_plugin_host::GrantError {
    fn into_client_error(self) -> async_graphql::Error {
        use async_graphql::ErrorExtensions as _;
        match self {
            Self::Storage(error) => error.into_client_error(),
            error => async_graphql::Error::new(error.to_string())
                .extend_with(|_, ext| ext.set("code", crate::plugin_grants::INVALID_PLUGIN_GRANT)),
        }
    }
}

impl ClientError for MetadataError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Dispatch(ref error) if host_error_is_internal(error) => internal(self),
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

/// A failure for a client, as its type says it may see it; for
/// `.map_err(gql_err)`.
pub(crate) fn gql_err(error: impl ClientError) -> async_graphql::Error {
    error.into_client_error()
}

/// `NotFound`, `Conflict` and `InvalidInput` are written for the caller;
/// the rest carry the engine's own text (constraint names, SQL, I/O).
fn storage_error_is_internal(error: &StorageError) -> bool {
    match error {
        StorageError::NotFound | StorageError::Conflict(_) | StorageError::InvalidInput(_) => false,
        StorageError::Constraint(_) | StorageError::Transient(_) | StorageError::Backend(_) => true,
    }
}

/// I/O, the engine, manifests (with their paths) and what a plugin itself
/// returned; the rest say what state a plugin or its queue is in.
fn host_error_is_internal(error: &HostError) -> bool {
    match error {
        HostError::Storage(error) => storage_error_is_internal(error),
        HostError::Io(_)
        | HostError::Wasm(_)
        | HostError::Manifest { .. }
        | HostError::ManifestMissing { .. }
        | HostError::Plugin { .. } => true,
        HostError::RemoteEmbedder(_)
        | HostError::ApiVersionMismatch { .. }
        | HostError::Overloaded { .. }
        | HostError::DeadlineExceeded { .. }
        | HostError::PayloadTooLarge { .. }
        | HostError::Unknown { .. }
        | HostError::Disabled { .. }
        | HostError::Unhealthy { .. }
        | HostError::HookNotExported { .. }
        | HostError::MissingCapability { .. }
        | HostError::UnknownTask { .. }
        | HostError::TaskPayloadTooLarge { .. }
        | HostError::TaskQueueUnavailable => false,
    }
}

/// Redacts what a resolver's `?` lets through. async-graphql makes any
/// `Display` error a client error carrying its text, and keeps the original
/// as `source`; one of a type known to carry internal detail is logged and
/// replaced here, in responses and in every subscription event.
pub(crate) struct RedactInternalErrors;

impl ExtensionFactory for RedactInternalErrors {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(RedactInternalErrors)
    }
}

#[async_trait::async_trait]
impl Extension for RedactInternalErrors {
    async fn request(&self, ctx: &ExtensionContext<'_>, next: NextRequest<'_>) -> Response {
        redact_response(next.run(ctx).await)
    }

    fn subscribe<'s>(
        &self,
        ctx: &ExtensionContext<'_>,
        stream: BoxStream<'s, Response>,
        next: NextSubscribe<'_>,
    ) -> BoxStream<'s, Response> {
        next.run(ctx, stream).map(redact_response).boxed()
    }
}

fn redact_response(mut response: Response) -> Response {
    for error in &mut response.errors {
        redact(error);
    }
    response
}

/// Whether a `source` async-graphql kept is one of the types above that
/// carry internal detail, and that instance does.
fn source_is_internal(source: &(dyn std::any::Any + Send + Sync)) -> bool {
    if let Some(error) = source.downcast_ref::<StorageError>() {
        return storage_error_is_internal(error);
    }
    if let Some(error) = source.downcast_ref::<HostError>() {
        return host_error_is_internal(error);
    }
    if let Some(error) = source.downcast_ref::<SettingsError>() {
        return match error {
            SettingsError::Storage(error) => storage_error_is_internal(error),
            SettingsError::Reload(error) => host_error_is_internal(error),
            _ => false,
        };
    }
    if let Some(MetadataError::Dispatch(error)) = source.downcast_ref::<MetadataError>() {
        return host_error_is_internal(error);
    }
    source.is::<anyhow::Error>()
        || source.is::<std::io::Error>()
        || source.is::<serde_json::Error>()
        || source.is::<tokio::task::JoinError>()
}

fn redact(error: &mut ServerError) {
    let Some(source) = error.source.as_deref() else {
        return;
    };
    if !source_is_internal(source) {
        return;
    }
    tracing::error!(error = %error.message, path = ?error.path, "request failed");
    error.message = INTERNAL_MESSAGE.to_string();
    error
        .extensions
        .get_or_insert_with(Default::default)
        .set("code", INTERNAL);
}

#[cfg(test)]
mod tests {
    use async_graphql::Pos;

    use super::*;

    fn engine_failure() -> StorageError {
        StorageError::Backend("no such table: users_secret".into())
    }

    fn code(error: &ServerError) -> Option<String> {
        error
            .extensions
            .as_ref()?
            .get("code")
            .map(|code| code.to_string())
    }

    #[test]
    fn storage_errors_written_for_the_caller_keep_their_message() {
        assert_eq!(gql_err(StorageError::NotFound).message, "not found");
        let conflict = gql_err(StorageError::Conflict("recording is active".into()));
        assert_eq!(conflict.message, "conflict: recording is active");
    }

    #[test]
    fn engine_text_never_reaches_the_client() {
        for error in [
            engine_failure(),
            StorageError::Constraint("UNIQUE constraint failed: users.username".into()),
            StorageError::Transient("database is locked".into()),
        ] {
            let error = gql_err(error).into_server_error(Pos::default());
            assert_eq!(error.message, INTERNAL_MESSAGE);
            assert_eq!(code(&error).as_deref(), Some("\"INTERNAL\""));
        }
        let error = gql_err(anyhow::anyhow!("ffprobe: /srv/media/a.mkv: denied"));
        assert_eq!(error.message, INTERNAL_MESSAGE);
    }

    #[test]
    fn what_a_question_mark_lets_through_is_redacted_by_type() {
        let mut leaked =
            async_graphql::Error::from(engine_failure()).into_server_error(Pos::default());
        assert!(leaked.message.contains("users_secret"));
        redact(&mut leaked);
        assert_eq!(leaked.message, INTERNAL_MESSAGE);
        assert_eq!(code(&leaked).as_deref(), Some("\"INTERNAL\""));

        let mut ours =
            async_graphql::Error::from(StorageError::NotFound).into_server_error(Pos::default());
        redact(&mut ours);
        assert_eq!(ours.message, "not found");

        let mut written =
            async_graphql::Error::new("a model is required").into_server_error(Pos::default());
        redact(&mut written);
        assert_eq!(written.message, "a model is required");
    }
}
