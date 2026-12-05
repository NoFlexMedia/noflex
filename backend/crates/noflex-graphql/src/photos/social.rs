// SPDX-License-Identifier: AGPL-3.0-only

//! Likes and comments in shared albums, the album's activity as it happens,
//! and what's new for each of its people.
//!
//! Only an album's owner and members reach any of it: anyone else, an
//! administrator too, is told the album isn't there. Whatever changes an
//! album's activity says so on [`AlbumBus`], and `photoAlbumActivity`
//! subscribers read the feed again for themselves.

use std::{pin::Pin, sync::Arc};

use async_graphql::{Context, Object, SimpleObject};
use futures::Stream;
use noflex_core::{AlbumCommentId, AlbumId, ShareLinkId, UserId, WorkId};
use noflex_storage::{
    AlbumActivity, AlbumComment, AlbumLikes, MAX_COMMENT_CHARS, PhotoAlbum, ShareLink, Storage,
    StorageError,
};
use time::OffsetDateTime;
use tokio::sync::broadcast;

use super::storage;
use crate::{access, error::gql_err};

/// The most activity entries one read returns.
const MAX_ACTIVITY: u32 = 200;

/// Says which album's activity just changed, for its subscribers to read
/// again. Fire-and-forget: a subscriber that falls behind reads once more.
#[derive(Debug, Clone)]
pub struct AlbumBus {
    tx: broadcast::Sender<AlbumId>,
}

impl Default for AlbumBus {
    fn default() -> Self {
        Self {
            tx: broadcast::channel(256).0,
        }
    }
}

impl AlbumBus {
    fn subscribe(&self) -> broadcast::Receiver<AlbumId> {
        self.tx.subscribe()
    }
}

/// Tell `album`'s subscribers its activity changed.
pub(crate) fn album_changed(ctx: &Context<'_>, album: AlbumId) {
    if let Some(bus) = ctx.data_opt::<Arc<AlbumBus>>() {
        let _ = bus.tx.send(album);
    }
}

fn not_found() -> async_graphql::Error {
    async_graphql::Error::new("album not found")
}

/// Map storage's refusals to what the caller can act on: an album or photo
/// they can't reach reads as not there.
fn refused(error: StorageError, what: &'static str) -> async_graphql::Error {
    match error {
        StorageError::NotFound => async_graphql::Error::new(what),
        other => gql_err(other),
    }
}

async fn check_member(
    storage: &Arc<dyn Storage>,
    album: AlbumId,
    user: UserId,
) -> async_graphql::Result<()> {
    storage
        .photo_album_access(album, user)
        .await
        .map_err(gql_err)?
        .map(|_| ())
        .ok_or_else(not_found)
}

fn body(text: &str) -> async_graphql::Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_COMMENT_CHARS {
        return Err(async_graphql::Error::new(format!(
            "a comment is 1 to {MAX_COMMENT_CHARS} characters"
        )));
    }
    Ok(text.to_string())
}

async fn activity_of(
    storage: &Arc<dyn Storage>,
    album: AlbumId,
    user: UserId,
    first: u32,
) -> async_graphql::Result<Option<Vec<AlbumActivity>>> {
    if storage
        .photo_album_access(album, user)
        .await
        .map_err(gql_err)?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(
        storage
            .photo_album_activity(album, first.clamp(1, MAX_ACTIVITY))
            .await
            .map_err(gql_err)?,
    ))
}

/// The most comments a public link shows.
const MAX_SHARED_COMMENTS: u32 = 200;

/// A comment as a public link shows it: who said it, by the name they show,
/// and nothing else of theirs.
#[derive(SimpleObject)]
pub struct SharedComment {
    /// The photo it's about; null is the album.
    pub photo_id: Option<WorkId>,
    pub author_name: String,
    pub body: String,
    pub at: OffsetDateTime,
}

/// What `publicPhotoShare` shows of `link`'s album's comments.
pub(crate) async fn shared_comments(
    storage: &Arc<dyn Storage>,
    link: ShareLinkId,
) -> async_graphql::Result<Vec<SharedComment>> {
    let mut out = Vec::new();
    for comment in storage
        .share_link_comments(link, MAX_SHARED_COMMENTS)
        .await
        .map_err(gql_err)?
    {
        let author_name = storage
            .get_user(comment.author_id)
            .await
            .map_err(gql_err)?
            .map(|user| user.shown_name().to_string())
            .unwrap_or_default();
        out.push(SharedComment {
            photo_id: comment.work_id,
            author_name,
            body: comment.body,
            at: comment.at,
        });
    }
    Ok(out)
}

#[derive(Default)]
pub struct PhotoSocialQuery;

#[Object]
impl PhotoSocialQuery {
    /// What happened in an album, newest first: photos added, people coming
    /// and going, likes and comments. Empty for anyone but its owner and
    /// members. The same as `photoAlbum(id).activity`, and what the
    /// `photoAlbumActivity` subscription pushes.
    async fn photo_album_activity(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        #[graphql(default = 50)] first: u32,
    ) -> async_graphql::Result<Vec<AlbumActivity>> {
        let user = access::user(ctx)?;
        Ok(activity_of(storage(ctx)?, id, user, first)
            .await?
            .unwrap_or_default())
    }
}

#[derive(Default)]
pub struct PhotoSocialMutation;

#[Object]
impl PhotoSocialMutation {
    /// Like an album the caller owns or is a member of, or one of its photos
    /// (`workId`), or take the like back. Returns who likes it now.
    async fn set_photo_album_like(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        work_id: Option<WorkId>,
        liked: bool,
    ) -> async_graphql::Result<AlbumLikes> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        check_member(storage, id, user).await?;
        storage
            .set_photo_album_like(id, work_id, user, liked, OffsetDateTime::now_utc())
            .await
            .map_err(|e| refused(e, "that photo isn't in the album"))?;
        album_changed(ctx, id);
        let likes = storage
            .photo_album_likes(id, work_id, user)
            .await
            .map_err(gql_err)?;
        Ok(AlbumLikes::of(id, work_id, user, &likes))
    }

    /// Comment on an album the caller owns or is a member of, or on one of
    /// its photos (`workId`). Plain text, 1 to 2000 characters.
    async fn comment_on_photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        work_id: Option<WorkId>,
        body: String,
    ) -> async_graphql::Result<AlbumComment> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let body = self::body(&body)?;
        check_member(storage, id, user).await?;
        let comment = storage
            .add_photo_album_comment(&AlbumComment {
                id: AlbumCommentId::new(),
                album_id: id,
                work_id,
                author_id: user,
                body,
                at: OffsetDateTime::now_utc(),
                former_member: false,
                album_owner_id: user,
            })
            .await
            .map_err(|e| refused(e, "that photo isn't in the album"))?;
        album_changed(ctx, id);
        Ok(comment)
    }

    /// Delete a comment: the caller's own, or any in an album they own.
    /// Returns it as it was; null for one they can't see.
    async fn delete_photo_album_comment(
        &self,
        ctx: &Context<'_>,
        id: AlbumCommentId,
    ) -> async_graphql::Result<Option<AlbumComment>> {
        let user = access::user(ctx)?;
        let deleted = match storage(ctx)?.delete_photo_album_comment(id, user).await {
            Ok(deleted) => deleted,
            Err(StorageError::Conflict(_)) => {
                return Err(async_graphql::Error::new(
                    "only its author or the album's owner can delete a comment",
                ));
            }
            Err(error) => return Err(gql_err(error)),
        };
        if let Some(comment) = &deleted {
            album_changed(ctx, comment.album_id);
        }
        Ok(deleted)
    }

    /// Whether a public link to an album shows its comments to whoever opens
    /// it, with their authors' names. Off until its owner turns it on.
    async fn set_photo_share_link_comments(
        &self,
        ctx: &Context<'_>,
        id: ShareLinkId,
        show: bool,
    ) -> async_graphql::Result<ShareLink> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let not_found = || async_graphql::Error::new("link not found");
        storage
            .get_share_link(id)
            .await
            .map_err(gql_err)?
            .filter(|link| link.owner_id == user)
            .ok_or_else(not_found)?;
        storage
            .set_share_link_comments(id, show)
            .await
            .map_err(gql_err)?;
        storage
            .get_share_link(id)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_found)
    }

    /// Note that the caller has looked at an album now, so what's new in it
    /// starts again from here. Returns the album.
    async fn mark_photo_album_seen(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
    ) -> async_graphql::Result<PhotoAlbum> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        check_member(storage, id, user).await?;
        storage
            .mark_photo_album_seen(id, user, OffsetDateTime::now_utc())
            .await
            .map_err(gql_err)?;
        storage
            .get_photo_album(id)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_found)
    }
}

/// `Subscription.photoAlbumActivity`: the album's activity now, and again
/// whenever it changes, for as long as the caller is one of its people.
pub(crate) fn activity_stream(
    ctx: &Context<'_>,
    album: AlbumId,
    first: u32,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = Vec<AlbumActivity>> + Send + 'static>>> {
    let user = access::user(ctx)?;
    let storage = storage(ctx)?.clone();
    // Subscribed before the first read, so no change slips between them.
    let mut changes = ctx
        .data::<Arc<AlbumBus>>()
        .map_err(|_| async_graphql::Error::new("album activity not configured"))?
        .subscribe();
    Ok(Box::pin(async_stream::stream! {
        let mut last = None;
        loop {
            // Read again for each change, and stop once they're out of it.
            match activity_of(&storage, album, user, first).await {
                Ok(Some(feed)) => {
                    if last.as_ref() != Some(&feed) {
                        last = Some(feed.clone());
                        yield feed;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(album = %album, error = ?error.message, "album activity: read failed");
                }
            }
            loop {
                match changes.recv().await {
                    Ok(changed) if changed == album => break,
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
    }))
}
