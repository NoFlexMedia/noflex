// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for likes and comments in shared albums, and what's
//! new in an album since its people last looked.
//!
//! Only an album's owner and members like, comment on, or read either. A
//! photo's likes and comments are the album's, and show only while the album
//! shows the photo: taking it out, trashing or locking it hides them, and
//! they come back with it. A comment outlives its author's membership, marked
//! as a former member's; a like counts only while its author is in the album.

use std::{collections::HashMap, sync::Arc};

use async_graphql::{
    ComplexObject, Context, Error, ErrorExtensions, SimpleObject,
    dataloader::{DataLoader, Loader},
};
use noflex_core::{AlbumCommentId, AlbumId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{Storage, access::request_user, domain::complex_storage, photo_sharing::PhotoPerson};

/// The longest comment, in characters.
pub const MAX_COMMENT_CHARS: usize = 2000;

/// The most comments one read returns.
pub const MAX_COMMENTS: u32 = 500;

/// One person's like of an album or a photo in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumLike {
    pub id: uuid::Uuid,
    pub album_id: AlbumId,
    /// The photo liked; `None` is the album as a whole.
    pub work_id: Option<WorkId>,
    pub user_id: UserId,
    pub at: OffsetDateTime,
}

/// Who likes an album, or one photo in it, as its people see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct AlbumLikes {
    pub album_id: AlbumId,
    /// The photo; null is the album as a whole.
    pub work_id: Option<WorkId>,
    pub count: u32,
    /// Whether the reader is one of them.
    pub liked: bool,
    #[graphql(skip)]
    pub user_ids: Vec<UserId>,
}

impl AlbumLikes {
    /// The summary of `likes` of `album` (or `work` in it) as `reader` sees it.
    pub fn of(album: AlbumId, work: Option<WorkId>, reader: UserId, likes: &[AlbumLike]) -> Self {
        Self {
            album_id: album,
            work_id: work,
            count: u32::try_from(likes.len()).unwrap_or(u32::MAX),
            liked: likes.iter().any(|like| like.user_id == reader),
            user_ids: likes.iter().map(|like| like.user_id).collect(),
        }
    }
}

#[ComplexObject]
impl AlbumLikes {
    /// Who they are, longest-standing like first.
    async fn people(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoPerson>> {
        let mut out = Vec::with_capacity(self.user_ids.len());
        for user in &self.user_ids {
            if let Some(person) = PhotoPerson::of(ctx, *user).await? {
                out.push(person);
            }
        }
        Ok(out)
    }
}

/// A comment on a shared album, or on one photo in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct AlbumComment {
    pub id: AlbumCommentId,
    pub album_id: AlbumId,
    /// The photo it's about; null is the album as a whole.
    pub work_id: Option<WorkId>,
    #[graphql(skip)]
    pub author_id: UserId,
    /// Plain text, at most [`MAX_COMMENT_CHARS`] characters.
    pub body: String,
    pub at: OffsetDateTime,
    /// Whether its author has left the album or been taken off it since.
    /// Derived on read.
    pub former_member: bool,
    /// Who owns the album, which may delete it. Derived on read.
    #[graphql(skip)]
    pub album_owner_id: UserId,
}

#[ComplexObject]
impl AlbumComment {
    /// Who wrote it, by the name they show.
    async fn author(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoPerson>> {
        PhotoPerson::of(ctx, self.author_id).await
    }

    /// Whether the reader wrote it.
    async fn mine(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(request_user(ctx)?.user_id == self.author_id)
    }

    /// Whether the reader may delete it: its author, and the album's owner.
    async fn can_delete(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let reader = request_user(ctx)?.user_id;
        Ok(reader == self.author_id || reader == self.album_owner_id)
    }
}

/// What's new in an album for one of its people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct AlbumUnread {
    /// When they last looked; null is never.
    pub last_seen_at: Option<OffsetDateTime>,
    /// What counts as new is after this: their last look, or when they were
    /// given the album (made it, for its owner) when they've never looked.
    pub since: OffsetDateTime,
    /// Photos added, people coming and going, likes and comments by anyone
    /// else after `since`.
    pub count: u32,
}

/// Unread activity in an album for a particular viewer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PhotoUnreadKey(UserId, AlbumId);

/// Batches unread counts for each viewer without sharing results across viewers.
pub struct PhotoUnreadLoader {
    storage: Arc<dyn Storage>,
}

impl PhotoUnreadLoader {
    /// Loads through `storage`; install with [`DataLoader::new`] to avoid caching.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }
}

impl Loader<PhotoUnreadKey> for PhotoUnreadLoader {
    type Value = AlbumUnread;
    type Error = Error;

    async fn load(
        &self,
        keys: &[PhotoUnreadKey],
    ) -> Result<HashMap<PhotoUnreadKey, Self::Value>, Self::Error> {
        let mut by_user: HashMap<_, Vec<_>> = HashMap::new();
        for &PhotoUnreadKey(user, album) in keys {
            by_user.entry(user).or_default().push(album);
        }
        let mut unread = HashMap::new();
        for (user, albums) in by_user {
            unread.extend(
                self.storage
                    .photo_albums_unread(user, &albums)
                    .await
                    .map_err(|error| {
                        tracing::error!(%error, "photo album unread batch failed");
                        Error::new("internal server error")
                            .extend_with(|_, ext| ext.set("code", "INTERNAL"))
                    })?
                    .into_iter()
                    .map(|(album, unread)| (PhotoUnreadKey(user, album), unread)),
            );
        }
        Ok(unread)
    }
}

/// [`PhotoAlbum.likes`](crate::photo_sharing::PhotoAlbum): who likes `album`
/// or `work` in it, for a reader who's one of its people.
pub(crate) async fn likes_for(
    ctx: &Context<'_>,
    album: AlbumId,
    work: Option<WorkId>,
) -> async_graphql::Result<AlbumLikes> {
    let reader = request_user(ctx)?.user_id;
    let likes = complex_storage(ctx)?
        .photo_album_likes(album, work, reader)
        .await?;
    Ok(AlbumLikes::of(album, work, reader, &likes))
}

/// [`PhotoAlbum.comments`](crate::photo_sharing::PhotoAlbum): the newest
/// `first` comments on `album` or `work` in it, oldest first.
pub(crate) async fn comments_for(
    ctx: &Context<'_>,
    album: AlbumId,
    work: Option<WorkId>,
    first: u32,
) -> async_graphql::Result<Vec<AlbumComment>> {
    let reader = request_user(ctx)?.user_id;
    Ok(complex_storage(ctx)?
        .photo_album_comments(album, work, reader, first.clamp(1, MAX_COMMENTS))
        .await?)
}

/// [`PhotoAlbum.unread`](crate::photo_sharing::PhotoAlbum): what's new for
/// the reader; `None` when the album isn't theirs to see.
pub(crate) async fn unread_for(
    ctx: &Context<'_>,
    album: AlbumId,
) -> async_graphql::Result<Option<AlbumUnread>> {
    let reader = request_user(ctx)?.user_id;
    if let Some(loader) = ctx.data_opt::<DataLoader<PhotoUnreadLoader>>() {
        return loader.load_one(PhotoUnreadKey(reader, album)).await;
    }
    Ok(complex_storage(ctx)?
        .photo_album_unread(album, reader)
        .await?)
}
