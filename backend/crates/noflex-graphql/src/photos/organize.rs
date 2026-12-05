// SPDX-License-Identifier: AGPL-3.0-only

//! Organizing one's own photos: favorites, the archive, the trash, and
//! correcting when and where they were taken, one or many at a time.

use std::sync::Arc;

use async_graphql::{Context, Enum, InputObject, Object, OneofObject};
use noflex_core::{AlbumId, UserId, WorkId};
use noflex_storage::{
    PhotoChange, PhotoScope, Storage, TakenEdit, TrashPurge,
    photos::{PhotoAsset, PhotoLocation},
};
use time::OffsetDateTime;

use super::storage;
use crate::{access, error::gql_err};

/// The most photos one call changes.
pub(crate) const MAX_BATCH: usize = 5000;

/// The furthest from UTC a clock is, in minutes.
const MAX_OFFSET_MINUTES: i32 = 18 * 60;

pub(crate) fn check_batch(works: &[WorkId]) -> async_graphql::Result<()> {
    if works.is_empty() || works.len() > MAX_BATCH {
        return Err(async_graphql::Error::new(format!(
            "choose 1 to {MAX_BATCH} photos"
        )));
    }
    Ok(())
}

/// A part of one's own library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum PhotoView {
    /// Everything not archived or trashed, with what partners share into it.
    Timeline,
    Favorites,
    Archive,
    /// Trashed photos, deleted for good 30 days after they went in.
    Trash,
}

/// Which photos a timeline shows.
#[derive(OneofObject)]
pub enum PhotoScopeInput {
    /// A part of the caller's own library.
    View(PhotoView),
    /// An album the caller owns or is a member of.
    Album(AlbumId),
    /// What a partner shares with the caller.
    Partner(UserId),
}

/// What `scope` asks for; none is the caller's timeline.
pub(crate) fn scope_of(scope: Option<PhotoScopeInput>) -> PhotoScope {
    match scope {
        None | Some(PhotoScopeInput::View(PhotoView::Timeline)) => PhotoScope::Timeline,
        Some(PhotoScopeInput::View(PhotoView::Favorites)) => PhotoScope::Favorites,
        Some(PhotoScopeInput::View(PhotoView::Archive)) => PhotoScope::Archive,
        Some(PhotoScopeInput::View(PhotoView::Trash)) => PhotoScope::Trash,
        Some(PhotoScopeInput::Album(album)) => PhotoScope::Album(album),
        Some(PhotoScopeInput::Partner(owner)) => PhotoScope::Partner(owner),
    }
}

#[derive(InputObject)]
pub struct PhotoLocationInput {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

/// When and where photos were taken. Give `takenAt` to set one moment for
/// all of them, or `shiftMinutes` to move each by the same amount.
#[derive(InputObject)]
pub struct EditPhotosInput {
    /// The moment, with the offset from UTC the camera's clock was at.
    pub taken_at: Option<OffsetDateTime>,
    /// Minutes to move each photo by, keeping its offset.
    pub shift_minutes: Option<i64>,
    pub location: Option<PhotoLocationInput>,
    /// Forget where they were taken.
    #[graphql(default)]
    pub clear_location: bool,
}

impl EditPhotosInput {
    fn into_change(self) -> async_graphql::Result<PhotoChange> {
        let taken = match (self.taken_at, self.shift_minutes) {
            (Some(_), Some(_)) => {
                return Err(async_graphql::Error::new(
                    "set a moment or shift by an amount, not both",
                ));
            }
            (Some(at), None) => {
                let offset = i32::from(at.offset().whole_minutes());
                if offset.abs() > MAX_OFFSET_MINUTES {
                    return Err(async_graphql::Error::new(
                        "a clock is within 18 hours of UTC",
                    ));
                }
                Some(TakenEdit::At {
                    taken_at: at.to_offset(time::UtcOffset::UTC),
                    offset_minutes: Some(offset),
                })
            }
            (None, Some(minutes)) => {
                // A shift of more than ten thousand years is a mistake.
                if minutes.unsigned_abs() > 10_000 * 366 * 24 * 60 {
                    return Err(async_graphql::Error::new("that's too far to move a photo"));
                }
                Some(TakenEdit::Shift(time::Duration::minutes(minutes)))
            }
            (None, None) => None,
        };
        let location = match (self.location, self.clear_location) {
            (Some(_), true) => {
                return Err(async_graphql::Error::new(
                    "set a place or clear it, not both",
                ));
            }
            (Some(place), false) => {
                let valid = (-90.0..=90.0).contains(&place.latitude)
                    && (-180.0..=180.0).contains(&place.longitude)
                    && place.altitude.is_none_or(f64::is_finite);
                if !valid {
                    return Err(async_graphql::Error::new(
                        "a place is a latitude within ±90° and a longitude within ±180°",
                    ));
                }
                Some(Some(PhotoLocation {
                    latitude: place.latitude,
                    longitude: place.longitude,
                    altitude: place.altitude,
                }))
            }
            (None, true) => Some(None),
            (None, false) => None,
        };
        if taken.is_none() && location.is_none() {
            return Err(async_graphql::Error::new("say what to change"));
        }
        Ok(PhotoChange::Edit { taken, location })
    }
}

async fn change(
    ctx: &Context<'_>,
    works: &[WorkId],
    change: PhotoChange,
) -> async_graphql::Result<Vec<PhotoAsset>> {
    check_batch(works)?;
    let user = access::user(ctx)?;
    storage(ctx)?
        .change_photo_assets(user, works, &change)
        .await
        .map_err(gql_err)
}

async fn purge(
    storage: &Arc<dyn Storage>,
    purge: TrashPurge,
) -> async_graphql::Result<Vec<WorkId>> {
    storage.purge_trashed_photos(&purge).await.map_err(gql_err)
}

#[derive(Default)]
pub struct PhotoOrganizeMutation;

/// Each takes the caller's own photos among those named and leaves the rest:
/// a photo seen through an album or a partner is its owner's to change.
#[Object]
impl PhotoOrganizeMutation {
    /// Mark photos as favorites, or not. Returns them as they are now.
    async fn set_photos_favorite(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
        favorite: bool,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        change(ctx, &work_ids, PhotoChange::Favorite(favorite)).await
    }

    /// Archive photos, which keeps them out of the timeline, or bring them
    /// back.
    async fn set_photos_archived(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
        archived: bool,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        change(ctx, &work_ids, PhotoChange::Archived(archived)).await
    }

    /// Put photos in the trash. They leave every album, link and partner's
    /// view, still count toward the quota, and are deleted for good after 30
    /// days unless restored.
    async fn trash_photos(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        change(
            ctx,
            &work_ids,
            PhotoChange::Trash(OffsetDateTime::now_utc()),
        )
        .await
    }

    /// Take photos out of the trash, back where they were.
    async fn restore_photos(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        change(ctx, &work_ids, PhotoChange::Restore).await
    }

    /// Change when or where photos were taken. Trashed ones are left as they
    /// are.
    async fn edit_photos(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
        input: EditPhotosInput,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        let edit = input.into_change()?;
        change(ctx, &work_ids, edit).await
    }

    /// Delete photos in the trash for good, returning the ones deleted.
    /// Photos not in the trash are left.
    async fn delete_photos(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<WorkId>> {
        check_batch(&work_ids)?;
        let owner = access::user(ctx)?;
        purge(
            storage(ctx)?,
            TrashPurge::Owner {
                owner,
                works: Some(work_ids),
            },
        )
        .await
    }

    /// Delete everything in the trash for good, returning what went.
    async fn empty_photo_trash(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<WorkId>> {
        let owner = access::user(ctx)?;
        purge(storage(ctx)?, TrashPurge::Owner { owner, works: None }).await
    }
}
