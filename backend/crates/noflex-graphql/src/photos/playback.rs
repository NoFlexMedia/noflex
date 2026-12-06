// SPDX-License-Identifier: AGPL-3.0-only

//! Playing a photo's video through the same sessions titles play through:
//! the server decides direct play, remux or transcode by what the client
//! says it decodes, and hands back a [`PlaybackSession`] its player opens
//! as it would a title's.
//!
//! A signed-in viewer plays what the photo access rules let them see. A
//! public link's viewer plays only what that link shows, by the token its
//! pictures are signed with, and always as a stream the server writes, so
//! nothing of where it was taken leaves with it.

use std::sync::Arc;

use async_graphql::{Context, ID, Object};
use noflex_core::{ShareLinkId, WorkId};
use noflex_transcoder::ClientCapabilities;

use super::sharing::shared_photo_token_target;
use crate::{
    access,
    error::gql_err,
    playback_session::{PhotoPlaybackStart, PhotoViewer, PlaybackSession, PlaybackSessionService},
};

fn service<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn PlaybackSessionService>> {
    ctx.data::<Arc<dyn PlaybackSessionService>>()
        .map_err(|_| async_graphql::Error::new("playback sessions unavailable"))
}

/// The link a public link's media token is signed for.
fn link_of(ctx: &Context<'_>, token: &str) -> async_graphql::Result<ShareLinkId> {
    let jwt = ctx
        .data::<Arc<noflex_auth::JwtConfig>>()
        .map_err(|_| async_graphql::Error::new("auth not configured"))?;
    noflex_auth::verify_media_token(jwt, token.trim())
        .and_then(|claims| {
            let link = claims.target.strip_prefix("photo-share:")?;
            let link = ShareLinkId::from_uuid(link.parse().ok()?);
            (claims.target == shared_photo_token_target(link)).then_some(link)
        })
        .ok_or_else(|| async_graphql::Error::new("link not found"))
}

#[derive(Default)]
pub struct PhotoPlaybackMutation;

#[Object]
impl PhotoPlaybackMutation {
    /// Play the caller's photo video `workId`, or with `motion` its motion
    /// photo's or Live Photo's clip, as `startPlaybackSession` plays a
    /// title's file: the original where the client decodes it, otherwise
    /// remuxed or transcoded live. A locked video plays only from a session
    /// holding its Locked Folder open (code `LOCKED_FOLDER_LOCKED`), and
    /// stops when it locks. End it with `stopPlaybackSession`.
    async fn start_photo_playback(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
        #[graphql(default)] motion: bool,
        mut capabilities: ClientCapabilities,
        start_position_ms: Option<i64>,
        #[graphql(default)] adaptive: bool,
    ) -> async_graphql::Result<PlaybackSession> {
        let user = access::user(ctx)?;
        if let Ok(storage) = ctx.data::<Arc<dyn noflex_storage::Storage>>() {
            crate::playback_preferences::playback_preferences(storage, user)
                .await
                .limit(&mut capabilities);
        }
        let viewer = PhotoViewer::User {
            user,
            login: noflex_storage::access::caller_session(ctx),
        };
        service(ctx)?
            .start_photo(
                viewer,
                PhotoPlaybackStart {
                    work: work_id,
                    motion,
                    capabilities,
                    start_position_ms,
                    adaptive,
                },
            )
            .await
            .map_err(gql_err)
    }

    /// Play video `workId` of the public link whose pictures `token` signs
    /// (`PublicPhotoShare.token`), to anyone holding it: as a stream the
    /// server writes without the video's metadata, remuxed where the client
    /// decodes it, and cut to its owner's trim.
    #[graphql(complexity = "crate::CREDENTIAL_COMPLEXITY")]
    async fn start_shared_photo_playback(
        &self,
        ctx: &Context<'_>,
        token: String,
        work_id: WorkId,
        capabilities: ClientCapabilities,
        start_position_ms: Option<i64>,
        #[graphql(default)] adaptive: bool,
    ) -> async_graphql::Result<PlaybackSession> {
        let link = link_of(ctx, &token)?;
        service(ctx)?
            .start_photo(
                PhotoViewer::Link(link),
                PhotoPlaybackStart {
                    work: work_id,
                    motion: false,
                    capabilities,
                    start_position_ms,
                    adaptive,
                },
            )
            .await
            .map_err(gql_err)
    }

    /// End a session `startSharedPhotoPlayback` started with `token`.
    async fn stop_shared_photo_playback(
        &self,
        ctx: &Context<'_>,
        token: String,
        session_id: ID,
    ) -> async_graphql::Result<bool> {
        let link = link_of(ctx, &token)?;
        service(ctx)?
            .stop_shared_photo(link, &session_id.0)
            .await
            .map_err(gql_err)?;
        Ok(true)
    }
}
