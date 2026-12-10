// SPDX-License-Identifier: AGPL-3.0-only
//
// Sharing playlists: an owner shares one with chosen people on the server,
// each to listen or to edit its items, and they find it among their own,
// play it, and may save a copy. A person is found by their exact username
// (`photos::person_named`, throttled), among those the owner already shares
// with, or, for an owner an administrator lets see who's on the server, in
// `shareDirectory`.

use std::sync::Arc;

use async_graphql::{Context, Object, connection::Connection};
use noflex_core::{PlayTarget, PlaylistId, UserId};
use noflex_storage::{
    Storage,
    domain::{Playlist, PlaylistAccess, PlaylistPerson, PlaylistShareView},
    query::{ITEM_PAGE_DEFAULT, ITEM_PAGE_MAX},
};
use time::OffsetDateTime;

use crate::{
    access,
    collections::{Need, authed_playlist_for},
    error::gql_err,
    paging,
};

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// The most entries a copy takes: what a playlist holds.
const COPY_MAX: usize = 5_000;

#[derive(Default)]
pub(crate) struct PlaylistSharingQuery;

#[Object]
impl PlaylistSharingQuery {
    /// Playlists others have shared with the caller, ordered by title.
    /// `first` defaults to 50, max 100.
    #[graphql(
        complexity = "paging::cost(first, ITEM_PAGE_DEFAULT, ITEM_PAGE_MAX, child_complexity)"
    )]
    async fn shared_playlists(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, Playlist>> {
        let window = paging::Window::new(first, after, ITEM_PAGE_DEFAULT, ITEM_PAGE_MAX)?;
        let user = access::request_user(ctx)?;
        let resumed = window.after.is_some();
        let page = storage(ctx)?
            .list_shared_playlists(user.user_id, window.first, window.after)
            .await
            .map_err(gql_err)?;
        Ok(paging::from_item_page(page, resumed))
    }

    /// The people the caller shares playlists with, or has them shared by,
    /// most recent first: whom to offer when sharing another.
    async fn playlist_share_contacts(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PlaylistPerson>> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let mut out = Vec::new();
        for id in storage
            .playlist_share_contacts(user.user_id)
            .await
            .map_err(gql_err)?
        {
            if let Some(person) = PlaylistPerson::of(storage.as_ref(), id)
                .await
                .map_err(gql_err)?
            {
                out.push(person);
            }
        }
        Ok(out)
    }
}

#[derive(Default)]
pub(crate) struct PlaylistSharingMutation;

#[Object]
impl PlaylistSharingMutation {
    /// Share a playlist of the caller's with someone, to edit its items or
    /// only to listen, or change how it's shared with them. Name them by
    /// their exact `username`, or by `userId` when they're among
    /// `playlistShareContacts`, already have it, or the caller may browse
    /// `shareDirectory`. Owner or admin only.
    async fn share_playlist(
        &self,
        ctx: &Context<'_>,
        id: PlaylistId,
        username: Option<String>,
        user_id: Option<UserId>,
        can_edit: bool,
    ) -> async_graphql::Result<Playlist> {
        let storage = storage(ctx)?;
        let (playlist, _) = authed_playlist_for(ctx, storage, id, Need::Own).await?;
        let caller = access::request_user(ctx)?;
        let person = match (username, user_id) {
            (Some(username), None) => {
                crate::photos::person_named(ctx, storage, caller.user_id, &username)
                    .await?
                    .id
            }
            (None, Some(user_id)) => {
                let known = storage
                    .playlist_share_contacts(caller.user_id)
                    .await
                    .map_err(gql_err)?
                    .contains(&user_id)
                    || storage
                        .playlist_shares(playlist.id)
                        .await
                        .map_err(gql_err)?
                        .iter()
                        .any(|share| share.user_id == user_id);
                if !known {
                    // An unknown id reads as one the caller can't name, so ids
                    // can't be fished for either.
                    let listed = crate::users::browses_people(storage, caller.user_id).await?
                        && storage.get_user(user_id).await.map_err(gql_err)?.is_some();
                    if !listed {
                        return Err(async_graphql::Error::new("enter their username"));
                    }
                }
                user_id
            }
            _ => {
                return Err(async_graphql::Error::new(
                    "name one person: a username or someone you've shared with",
                ));
            }
        };
        if person == playlist.owner_id {
            return Err(async_graphql::Error::new("it's already theirs"));
        }
        storage
            .share_playlist(playlist.id, person, can_edit)
            .await
            .map_err(gql_err)?;
        Ok(playlist)
    }

    /// Stop sharing a playlist with someone: its owner (or an admin) may
    /// take it from anyone, and anyone it's shared with may give it up.
    /// Returns the share removed, or null when there was none.
    async fn unshare_playlist(
        &self,
        ctx: &Context<'_>,
        id: PlaylistId,
        user_id: UserId,
    ) -> async_graphql::Result<Option<PlaylistShareView>> {
        let storage = storage(ctx)?;
        let caller = access::request_user(ctx)?;
        let need = if user_id == caller.user_id {
            Need::Listen
        } else {
            Need::Own
        };
        let (playlist, _) = authed_playlist_for(ctx, storage, id, need).await?;
        let Some(removed) = storage
            .unshare_playlist(playlist.id, user_id)
            .await
            .map_err(gql_err)?
        else {
            return Ok(None);
        };
        let Some(person) = PlaylistPerson::of(storage.as_ref(), removed.user_id)
            .await
            .map_err(gql_err)?
        else {
            return Ok(None);
        };
        Ok(Some(PlaylistShareView {
            person,
            can_edit: removed.can_edit,
            shared_at: removed.shared_at,
        }))
    }

    /// A playlist of the caller's own with what one they can play holds:
    /// a smart playlist's rules (which then read their own view of the
    /// library), or the entries of another that they can see, in order.
    /// Named `title`, or after the original.
    async fn copy_playlist(
        &self,
        ctx: &Context<'_>,
        id: PlaylistId,
        title: Option<String>,
    ) -> async_graphql::Result<Playlist> {
        let storage = storage(ctx)?;
        let (original, access) = authed_playlist_for(ctx, storage, id, Need::Listen).await?;
        let user = access::request_user(ctx)?;
        let title = match title.map(|t| t.trim().to_string()) {
            Some(title) if !title.is_empty() => title,
            Some(_) => return Err(async_graphql::Error::new("title cannot be empty")),
            None if access == PlaylistAccess::Owner => format!("{} (copy)", original.title),
            None => original.title.clone(),
        };
        let mut targets: Vec<PlayTarget> = Vec::new();
        if original.smart.is_none() {
            let mut cursor = None;
            loop {
                let page = storage
                    .playlist_items(original.id, user, ITEM_PAGE_MAX, cursor)
                    .await
                    .map_err(gql_err)?;
                targets.extend(page.items.iter().copied());
                cursor = page.next_cursor();
                if cursor.is_none() || targets.len() >= COPY_MAX {
                    break;
                }
            }
            targets.truncate(COPY_MAX);
        }
        let now = OffsetDateTime::now_utc();
        let copy = Playlist {
            id: PlaylistId::new(),
            owner_id: user.user_id,
            title,
            overview: original.overview.clone(),
            created_at: now,
            updated_at: now,
            smart: original.smart.clone(),
            version: 0,
        };
        storage.create_playlist(&copy).await.map_err(gql_err)?;
        if !targets.is_empty()
            && let Err(e) = storage
                .set_playlist_items(copy.id, &targets, None, None)
                .await
        {
            // Half a copy is worse than none.
            let _ = storage.delete_playlist(copy.id).await;
            return Err(gql_err(e));
        }
        storage
            .get_playlist(copy.id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("playlist not found"))
    }
}
