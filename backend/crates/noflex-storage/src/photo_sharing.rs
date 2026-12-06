// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for organizing and sharing photos: the views of a
//! library, albums and who they're shared with, partner sharing, and public
//! links.
//!
//! Who may read what is the access predicate's: an album's members see its
//! items and nothing else of its owners' libraries, a partner sees the owner's
//! library from the share's date on, and a public link is a narrow path of
//! its own that reads only the link's photos.

use async_graphql::{ComplexObject, Context, Enum, SimpleObject};
use noflex_core::{AlbumId, PhotoClusterId, ShareLinkId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, UtcOffset};

use crate::{
    access::request_user,
    domain::complex_storage,
    photo_social::{AlbumComment, AlbumLikes, AlbumUnread},
    photos::{PhotoAsset, PhotoFidelity, PhotoLocation},
};

/// How long a photo stays in the trash before it's deleted for good.
pub const TRASH_DAYS: i64 = 30;

/// The most photos one album activity entry names; it counts the rest.
pub const ACTIVITY_SAMPLE: usize = 6;

/// Which photos a timeline read covers, as seen by the user reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhotoScope {
    /// The reader's own timeline: what isn't archived or trashed, with the
    /// libraries partners share into it.
    Timeline,
    /// The reader's own favorites that aren't trashed.
    Favorites,
    /// The reader's own archived photos that aren't trashed.
    Archive,
    /// The reader's own trash.
    Trash,
    /// An album the reader owns or is a member of, without trashed items.
    Album(AlbumId),
    /// What a partner shares with the reader.
    Partner(UserId),
}

/// The `YYYY-MM` a photo taken at `taken_at` is grouped under: the month
/// where it was taken, or in UTC when the camera kept no offset.
pub fn month_of(taken_at: OffsetDateTime, offset_minutes: Option<i32>) -> String {
    let offset = offset_minutes
        .and_then(|minutes| UtcOffset::from_whole_seconds(minutes.saturating_mul(60)).ok())
        .unwrap_or(UtcOffset::UTC);
    let local = taken_at.to_offset(offset);
    format!("{:04}-{:02}", local.year(), u8::from(local.month()))
}

/// When a photo was taken, as an edit sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakenEdit {
    /// This moment, at this offset from UTC in minutes (none: unknown).
    At {
        taken_at: OffsetDateTime,
        offset_minutes: Option<i32>,
    },
    /// Each photo moved by this much, keeping its offset.
    Shift(time::Duration),
}

/// A change to some of an owner's photos.
#[derive(Debug, Clone, PartialEq)]
pub enum PhotoChange {
    Favorite(bool),
    Archived(bool),
    /// Into the trash at this moment.
    Trash(OffsetDateTime),
    /// Out of the trash.
    Restore,
    /// When and where they were taken. `location` of `Some(None)` clears it.
    Edit {
        taken: Option<TakenEdit>,
        location: Option<Option<PhotoLocation>>,
    },
}

/// Which trashed photos to delete for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashPurge {
    /// Everyone's, trashed before this moment.
    Expired(OffsetDateTime),
    /// One owner's: all of their trash, or only these photos in it.
    Owner {
        owner: UserId,
        works: Option<Vec<WorkId>>,
    },
}

/// A person a photo or album belongs to, or that it's shared with, as other
/// users see them: never their username, which signs them in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoPerson {
    pub id: UserId,
    pub name: String,
}

impl PhotoPerson {
    /// `user` as others see them; `None` for a user who's gone.
    pub async fn of(ctx: &Context<'_>, user: UserId) -> async_graphql::Result<Option<PhotoPerson>> {
        Ok(complex_storage(ctx)?
            .get_user(user)
            .await?
            .map(|user| PhotoPerson {
                id: user.id,
                name: user.shown_name().to_string(),
            }))
    }
}

/// What an album's member may do beyond seeing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum AlbumRole {
    /// Sees the album.
    Viewer,
    /// Sees it, and adds photos of their own.
    Contributor,
}

/// The reader's standing in an album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum AlbumAccess {
    Owner,
    Contributor,
    Viewer,
}

impl From<AlbumRole> for AlbumAccess {
    fn from(role: AlbumRole) -> Self {
        match role {
            AlbumRole::Viewer => Self::Viewer,
            AlbumRole::Contributor => Self::Contributor,
        }
    }
}

/// An album: an owner's selection of photos, in the order they were taken,
/// which they can share with other users on the server and by link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoAlbum {
    pub id: AlbumId,
    pub owner_id: UserId,
    pub title: String,
    pub description: Option<String>,
    /// The photo chosen to stand for it; null is its newest.
    pub cover_work_id: Option<WorkId>,
    /// How its owner's photos in it are kept, when the album says: above
    /// their device folder's rule and the library's default, below a
    /// photo's own. Original wins between albums that disagree.
    pub fidelity: Option<PhotoFidelity>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    /// Photos and videos in it, trashed ones aside. Derived on read.
    pub item_count: u32,
    /// Users it's shared with, the owner aside. Derived on read.
    pub member_count: u32,
}

#[ComplexObject]
impl PhotoAlbum {
    /// Who it belongs to.
    async fn owner(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoPerson>> {
        PhotoPerson::of(ctx, self.owner_id).await
    }

    /// Whether its members see where its photos were taken. Off, they get
    /// them, and their originals and downloads, without location.
    async fn share_location(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(complex_storage(ctx)?
            .photo_album_shares_location(self.id)
            .await?)
    }

    /// What the reader may do with it.
    async fn access(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<AlbumAccess>> {
        let user = request_user(ctx)?;
        Ok(complex_storage(ctx)?
            .photo_album_access(self.id, user.user_id)
            .await?)
    }

    /// The picture that stands for it: the chosen cover while it's in the
    /// album, else its newest photo.
    async fn cover(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoAsset>> {
        let user = request_user(ctx)?;
        Ok(complex_storage(ctx)?
            .photo_album_cover(self.id, user.user_id)
            .await?)
    }

    /// Who it's shared with, for its owner and members.
    async fn members(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<AlbumMember>> {
        let user = request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        if storage
            .photo_album_access(self.id, user.user_id)
            .await?
            .is_none()
        {
            return Ok(Vec::new());
        }
        Ok(storage.photo_album_members(self.id).await?)
    }

    /// What happened in it, newest first.
    async fn activity(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 50)] first: u32,
    ) -> async_graphql::Result<Vec<AlbumActivity>> {
        let user = request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        if storage
            .photo_album_access(self.id, user.user_id)
            .await?
            .is_none()
        {
            return Ok(Vec::new());
        }
        Ok(storage
            .photo_album_activity(self.id, first.clamp(1, 200))
            .await?)
    }

    /// Who likes it as a whole, or one of its photos (`workId`), for its
    /// owner and members; nobody for anyone else, or for a photo it doesn't
    /// show now.
    async fn likes(
        &self,
        ctx: &Context<'_>,
        work_id: Option<WorkId>,
    ) -> async_graphql::Result<AlbumLikes> {
        crate::photo_social::likes_for(ctx, self.id, work_id).await
    }

    /// The newest `first` comments on it as a whole, or on one of its photos
    /// (`workId`), oldest first, for its owner and members.
    async fn comments(
        &self,
        ctx: &Context<'_>,
        work_id: Option<WorkId>,
        #[graphql(default = 200)] first: u32,
    ) -> async_graphql::Result<Vec<AlbumComment>> {
        crate::photo_social::comments_for(ctx, self.id, work_id, first).await
    }

    /// What's new in it since the reader last looked; null for anyone not its
    /// owner or a member.
    async fn unread(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<AlbumUnread>> {
        crate::photo_social::unread_for(ctx, self.id).await
    }

    /// Its public links, for its owner.
    async fn links(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ShareLink>> {
        let user = request_user(ctx)?;
        if user.user_id != self.owner_id {
            return Ok(Vec::new());
        }
        Ok(complex_storage(ctx)?
            .share_links_of(self.owner_id)
            .await?
            .into_iter()
            .filter(|link| link.album_id == Some(self.id))
            .collect())
    }
}

/// Someone an album is shared with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct AlbumMember {
    pub album_id: AlbumId,
    pub user_id: UserId,
    pub role: AlbumRole,
    pub added_at: OffsetDateTime,
}

#[ComplexObject]
impl AlbumMember {
    /// The member's name; null once they're gone.
    async fn name(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        Ok(PhotoPerson::of(ctx, self.user_id).await?.map(|p| p.name))
    }
}

/// What happened in a shared album. Likes and comments are read from
/// themselves, so one taken back or deleted leaves the feed with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum AlbumActivityKind {
    /// Photos were added.
    Added,
    /// Someone was given the album.
    Joined,
    /// Someone left it or was taken off it.
    Left,
    /// Someone liked it, or a photo in it.
    Liked,
    /// Someone commented on it, or on a photo in it.
    Commented,
}

/// One thing that happened in an album.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct AlbumActivity {
    #[graphql(skip)]
    pub id: uuid::Uuid,
    pub album_id: AlbumId,
    pub actor_id: UserId,
    pub kind: AlbumActivityKind,
    /// Up to a few of the photos it was about.
    #[graphql(skip)]
    pub work_ids: Vec<WorkId>,
    /// How many photos it was about, all told.
    pub item_count: u32,
    pub at: OffsetDateTime,
    /// What was said, for a comment.
    pub comment: Option<AlbumComment>,
}

#[ComplexObject]
impl AlbumActivity {
    async fn id(&self) -> async_graphql::ID {
        async_graphql::ID(self.id.to_string())
    }

    /// Who did it.
    async fn actor(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoPerson>> {
        PhotoPerson::of(ctx, self.actor_id).await
    }

    /// Up to a few of the photos it was about that the reader can still see.
    async fn items(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoAsset>> {
        let user = request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let visible = storage
            .accessible_work_ids(user.user_id, &self.work_ids)
            .await?;
        let mut out = Vec::new();
        for work in self.work_ids.iter().filter(|w| visible.contains(w)) {
            if let Some(asset) = storage.get_photo_asset(*work).await?
                && asset.trashed_at.is_none()
            {
                out.push(asset);
            }
        }
        Ok(out)
    }
}

/// An owner's Photos library shared with their partner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PartnerShare {
    pub owner_id: UserId,
    pub partner_id: UserId,
    /// Photos taken from this moment on are shared; null is all of them.
    pub since: Option<OffsetDateTime>,
    /// Whether the partner has them in their own timeline. The partner's
    /// choice; they stay the owner's.
    pub in_timeline: bool,
    pub created_at: OffsetDateTime,
    /// The people (or pets) the share is limited to: the owner's photos with
    /// any of them in, from `since` on. Empty shares the whole library. Only
    /// the owner reads who they are (`people`).
    #[graphql(skip)]
    pub people: Vec<PhotoClusterId>,
}

#[ComplexObject]
impl PartnerShare {
    /// Whether the partner sees where the photos were taken. Off, they get
    /// them, and their originals and downloads, without location.
    async fn share_location(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(complex_storage(ctx)?
            .partner_share_shows_location(self.owner_id)
            .await?)
    }

    /// Whether only photos of chosen people are shared.
    async fn people_only(&self) -> bool {
        !self.people.is_empty()
    }

    /// Who the share is limited to, for its owner; empty for the partner,
    /// whom the owner's people aren't named to.
    async fn people(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<crate::photo_intelligence::PhotoCluster>> {
        let viewer = request_user(ctx)?;
        if viewer.user_id != self.owner_id || self.people.is_empty() {
            return Ok(Vec::new());
        }
        let storage = ctx.data::<std::sync::Arc<dyn crate::Storage>>()?;
        let internal = |e: crate::StorageError| {
            tracing::error!(error = %e, "reading a share's people failed");
            async_graphql::Error::new("internal server error")
        };
        let Some(library) = storage
            .photo_library_of(self.owner_id)
            .await
            .map_err(internal)?
        else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for cluster in &self.people {
            if let Some(found) = storage
                .photo_cluster(library.library_id, *cluster)
                .await
                .map_err(internal)?
            {
                out.push(found);
            }
        }
        Ok(out)
    }

    async fn owner(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoPerson>> {
        PhotoPerson::of(ctx, self.owner_id).await
    }

    async fn partner(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoPerson>> {
        PhotoPerson::of(ctx, self.partner_id).await
    }
}

/// Mints and reads public links' tokens. A token is derived from its link's
/// id under a server secret, so storage keeps nothing that opens a link.
pub trait LinkTokens: Send + Sync {
    /// The token that opens `link`.
    fn token(&self, link: ShareLinkId) -> String;
    /// The link `token` opens, if it's one this server made.
    fn link(&self, token: &str) -> Option<ShareLinkId>;
}

/// A public link to an album or some photos, which anyone holding it can open
/// at `/s/{token}`. It never shows where they were taken, and never offers
/// originals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct ShareLink {
    pub id: ShareLinkId,
    pub owner_id: UserId,
    /// The album it shows as it is now; null when it shows chosen photos.
    pub album_id: Option<AlbumId>,
    /// What to call chosen photos; an album's link shows the album's title.
    pub title: Option<String>,
    pub created_at: OffsetDateTime,
    /// When it stops working; null is never.
    pub expires_at: Option<OffsetDateTime>,
    #[graphql(skip)]
    pub password_hash: Option<String>,
    /// Whether whoever opens it may save the pictures.
    pub allow_download: bool,
    /// Photos and videos it shows now. Derived on read.
    pub item_count: u32,
}

impl ShareLink {
    /// Whether it still opens at `now`.
    pub fn live_at(&self, now: OffsetDateTime) -> bool {
        self.expires_at.is_none_or(|at| at > now)
    }
}

#[ComplexObject]
impl ShareLink {
    /// Whether opening it asks for a password.
    async fn has_password(&self) -> bool {
        self.password_hash.is_some()
    }

    /// The token at the end of its address, `/s/{token}`; for its owner only.
    async fn token(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        let user = request_user(ctx)?;
        if user.user_id != self.owner_id {
            return Ok(None);
        }
        Ok(ctx
            .data_opt::<std::sync::Arc<dyn LinkTokens>>()
            .map(|tokens| tokens.token(self.id)))
    }

    /// Whether it shows its album's comments, with their authors' names.
    async fn show_comments(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(complex_storage(ctx)?
            .share_link_shows_comments(self.id)
            .await?)
    }

    /// The album it shows, if it shows one.
    async fn album(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoAlbum>> {
        let Some(album) = self.album_id else {
            return Ok(None);
        };
        Ok(complex_storage(ctx)?.get_photo_album(album).await?)
    }
}
