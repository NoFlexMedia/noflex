// SPDX-License-Identifier: AGPL-3.0-only

//! Albums, and sharing them with other users on the server.
//!
//! A user is invited by their exact username, or, by an owner an
//! administrator lets see who's on the server, picked from `shareDirectory`.
//! Looking up a name that isn't there counts against the caller like a
//! failed sign-in, so names can't be fished for.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object};
use noflex_core::{AlbumId, UserId, WorkId};
use noflex_storage::{
    AlbumAccess, AlbumMember, AlbumRole, PhotoAlbum, Storage, StorageError, domain::User,
};
use time::OffsetDateTime;

use super::{organize::check_batch, storage};
use crate::{
    access,
    auth::{login_throttle, too_many_attempts},
    error::gql_err,
};

/// The longest title an album has, in characters.
const MAX_TITLE_CHARS: usize = 200;

/// The longest description an album has, in characters.
const MAX_DESCRIPTION_CHARS: usize = 2000;

fn not_found() -> async_graphql::Error {
    async_graphql::Error::new("album not found")
}

fn title(text: &str) -> async_graphql::Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_TITLE_CHARS {
        return Err(async_graphql::Error::new(format!(
            "a title is 1 to {MAX_TITLE_CHARS} characters"
        )));
    }
    Ok(text.to_string())
}

fn description(text: Option<String>) -> async_graphql::Result<Option<String>> {
    let text = text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if text
        .as_ref()
        .is_some_and(|t| t.chars().count() > MAX_DESCRIPTION_CHARS)
    {
        return Err(async_graphql::Error::new(format!(
            "a description is at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(text)
}

/// `album` and the caller's standing in it, or "album not found" for one
/// they can't see, which says nothing about whether it exists.
async fn album_for(
    storage: &Arc<dyn Storage>,
    album: AlbumId,
    user: UserId,
) -> async_graphql::Result<(PhotoAlbum, AlbumAccess)> {
    let access = storage
        .photo_album_access(album, user)
        .await
        .map_err(gql_err)?
        .ok_or_else(not_found)?;
    let found = storage
        .get_photo_album(album)
        .await
        .map_err(gql_err)?
        .ok_or_else(not_found)?;
    Ok((found, access))
}

pub(super) async fn owned_album(
    storage: &Arc<dyn Storage>,
    album: AlbumId,
    user: UserId,
) -> async_graphql::Result<PhotoAlbum> {
    match album_for(storage, album, user).await? {
        (album, AlbumAccess::Owner) => Ok(album),
        _ => Err(async_graphql::Error::new(
            "only the album's owner can do that",
        )),
    }
}

/// The user going by `username`, for sharing with. A name nobody goes by
/// counts as a failed attempt against the caller.
pub(crate) async fn person_named(
    ctx: &Context<'_>,
    storage: &Arc<dyn Storage>,
    caller: UserId,
    username: &str,
) -> async_graphql::Result<User> {
    let throttle = login_throttle(ctx)?;
    let key = format!("photo-share-lookup:{caller}");
    let client = ctx.data_opt::<noflex_auth::ClientAddr>().copied();
    let attempt = throttle.begin(&key, client).map_err(too_many_attempts)?;
    let username = username.trim();
    if username.is_empty() || username.len() > noflex_auth::MAX_USERNAME_BYTES {
        return Err(async_graphql::Error::new("enter their username"));
    }
    match storage
        .get_user_by_username(username)
        .await
        .map_err(gql_err)?
    {
        Some(user) => Ok(user),
        None => {
            attempt.failed();
            Err(async_graphql::Error::new(
                "nobody on this server goes by that username",
            ))
        }
    }
}

#[derive(InputObject)]
pub struct CreatePhotoAlbumInput {
    pub title: String,
    pub description: Option<String>,
    /// Photos of the caller's own to start it with.
    #[graphql(default)]
    pub work_ids: Vec<WorkId>,
}

#[derive(InputObject)]
pub struct UpdatePhotoAlbumInput {
    pub title: String,
    pub description: Option<String>,
    /// One of its photos to stand for it; null is its newest.
    pub cover_work_id: Option<WorkId>,
}

#[derive(Default)]
pub struct PhotoAlbumsQuery;

#[Object]
impl PhotoAlbumsQuery {
    /// The albums the caller owns or is a member of, most recently changed
    /// first. Its photos are `photoTimeline(scope: {album})`.
    async fn photo_albums(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoAlbum>> {
        let user = access::user(ctx)?;
        storage(ctx)?.photo_albums_for(user).await.map_err(gql_err)
    }

    /// An album the caller owns or is a member of; null otherwise.
    async fn photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
    ) -> async_graphql::Result<Option<PhotoAlbum>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        if storage
            .photo_album_access(id, user)
            .await
            .map_err(gql_err)?
            .is_none()
        {
            return Ok(None);
        }
        storage.get_photo_album(id).await.map_err(gql_err)
    }
}

#[derive(Default)]
pub struct PhotoAlbumsMutation;

#[Object]
impl PhotoAlbumsMutation {
    /// Start an album of the caller's own.
    async fn create_photo_album(
        &self,
        ctx: &Context<'_>,
        input: CreatePhotoAlbumInput,
    ) -> async_graphql::Result<PhotoAlbum> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        if !input.work_ids.is_empty() {
            check_batch(&input.work_ids)?;
        }
        let now = OffsetDateTime::now_utc();
        let album = PhotoAlbum {
            id: AlbumId::new(),
            owner_id: user,
            title: title(&input.title)?,
            description: description(input.description)?,
            cover_work_id: None,
            fidelity: None,
            created_at: now,
            updated_at: now,
            item_count: 0,
            member_count: 0,
        };
        storage.create_photo_album(&album).await.map_err(gql_err)?;
        if !input.work_ids.is_empty() {
            storage
                .add_photo_album_items(album.id, user, &input.work_ids, now)
                .await
                .map_err(gql_err)?;
        }
        storage
            .get_photo_album(album.id)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_found)
    }

    /// Change an album's title, description, cover or fidelity. Owner only.
    async fn update_photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        input: UpdatePhotoAlbumInput,
    ) -> async_graphql::Result<PhotoAlbum> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let album = owned_album(storage, id, user).await?;
        storage
            .update_photo_album(&PhotoAlbum {
                title: title(&input.title)?,
                description: description(input.description)?,
                cover_work_id: input.cover_work_id,
                updated_at: OffsetDateTime::now_utc(),
                ..album
            })
            .await
            .map_err(gql_err)
    }

    /// Delete an album, returning it as it was. Its photos stay in their
    /// owners' libraries; its members and links go. Owner only.
    async fn delete_photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
    ) -> async_graphql::Result<Option<PhotoAlbum>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        owned_album(storage, id, user).await?;
        let deleted = storage.delete_photo_album(id).await.map_err(gql_err)?;
        if deleted
            .as_ref()
            .is_some_and(|album| album.fidelity.is_some())
        {
            crate::photo_saver::refresh_library_of(ctx, user).await?;
        }
        Ok(deleted)
    }

    /// Add photos of the caller's own to an album they own or contribute to.
    /// Anyone else's are left out; a contributor's stay in their own library
    /// and on their own quota.
    async fn add_to_photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<PhotoAlbum> {
        check_batch(&work_ids)?;
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let (album, access) = album_for(storage, id, user).await?;
        if access == AlbumAccess::Viewer {
            return Err(async_graphql::Error::new(
                "you can see this album but not add to it",
            ));
        }
        // Checked again as it's written, against a removal or downgrade since.
        storage
            .add_photo_album_items(album.id, user, &work_ids, OffsetDateTime::now_utc())
            .await
            .map_err(gql_err)?;
        if album.fidelity.is_some() {
            crate::photo_saver::refresh_library_of(ctx, album.owner_id).await?;
        }
        super::social::album_changed(ctx, album.id);
        storage
            .get_photo_album(album.id)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_found)
    }

    /// Take photos out of an album: any, for its owner; those they added, for
    /// a contributor. The photos themselves stay.
    async fn remove_from_photo_album(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<PhotoAlbum> {
        check_batch(&work_ids)?;
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let (album, access) = album_for(storage, id, user).await?;
        if access == AlbumAccess::Viewer {
            return Err(async_graphql::Error::new(
                "you can see this album but not change it",
            ));
        }
        // Checked again as it's written, against a removal or downgrade since;
        // a contributor takes out only what they added.
        storage
            .remove_photo_album_items(album.id, user, &work_ids)
            .await
            .map_err(gql_err)?;
        if album.fidelity.is_some() {
            crate::photo_saver::refresh_library_of(ctx, album.owner_id).await?;
        }
        super::social::album_changed(ctx, album.id);
        storage
            .get_photo_album(album.id)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_found)
    }

    /// Share an album with someone on this server: by their exact
    /// `username`, or by `userId` when the owner may browse
    /// `shareDirectory`. Owner only. They see it at once, in Sharing.
    async fn add_photo_album_member(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        username: Option<String>,
        user_id: Option<UserId>,
        role: AlbumRole,
    ) -> async_graphql::Result<AlbumMember> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let album = owned_album(storage, id, user).await?;
        let person = match (username, user_id) {
            (Some(username), None) => person_named(ctx, storage, user, &username).await?,
            (None, Some(user_id)) => crate::users::listed_person(storage, user, user_id).await?,
            _ => {
                return Err(async_graphql::Error::new(
                    "name one person: a username or someone from the list",
                ));
            }
        };
        if person.id == user {
            return Err(async_graphql::Error::new("it's your album already"));
        }
        let member = storage
            .set_photo_album_member(&AlbumMember {
                album_id: album.id,
                user_id: person.id,
                role,
                added_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(gql_err)?;
        super::social::album_changed(ctx, album.id);
        Ok(member)
    }

    /// Change what a member may do. Owner only.
    async fn set_photo_album_member_role(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        user_id: UserId,
        role: AlbumRole,
    ) -> async_graphql::Result<AlbumMember> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let album = owned_album(storage, id, user).await?;
        let current = storage
            .photo_album_members(album.id)
            .await
            .map_err(gql_err)?
            .into_iter()
            .find(|m| m.user_id == user_id)
            .ok_or_else(|| async_graphql::Error::new("they aren't a member"))?;
        match storage
            .set_photo_album_member(&AlbumMember { role, ..current })
            .await
        {
            Ok(member) => Ok(member),
            Err(StorageError::NotFound) => Err(not_found()),
            Err(error) => Err(gql_err(error)),
        }
    }

    /// Take someone off an album, with the photos they added; the owner takes
    /// anyone off, a member themselves. Returns the membership they had.
    async fn remove_photo_album_member(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        user_id: UserId,
    ) -> async_graphql::Result<Option<AlbumMember>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let (album, access) = album_for(storage, id, user).await?;
        if access != AlbumAccess::Owner && user_id != user {
            return Err(async_graphql::Error::new(
                "only the album's owner can do that",
            ));
        }
        let removed = storage
            .remove_photo_album_member(album.id, user_id, OffsetDateTime::now_utc())
            .await
            .map_err(gql_err)?;
        super::social::album_changed(ctx, album.id);
        Ok(removed)
    }
}
