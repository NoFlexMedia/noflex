// SPDX-License-Identifier: AGPL-3.0-only

//! Sharing a whole library with a partner, and public links.
//!
//! `publicPhotoShare` is the one resolver that shows photos without an
//! account. It reads only what its link shows, as `SharedPhoto`s that carry
//! nothing of where a photo was taken, its camera or its file, and its
//! pictures' URLs are signed for that link alone (`/photos/shared/…`, served
//! by the server, which checks the link again on every request). A link's
//! password is checked here, under the sign-in throttle, before any URL is
//! signed.

use std::sync::Arc;

use async_graphql::{Context, ErrorExtensions as _, InputObject, Object, SimpleObject};
use noflex_auth::JwtConfig;
use noflex_core::{AlbumId, PhotoClusterId, ShareLinkId, UserId, WorkId};
use noflex_storage::{
    LinkTokens, PartnerShare, ShareLink, Storage,
    domain::percent_encode,
    photos::{PhotoAsset, PhotoMedia},
};
use time::OffsetDateTime;

use super::{albums::person_named, organize::check_batch, own_library, storage};
use crate::{
    access,
    auth::{login_throttle, too_many_attempts},
    error::gql_err,
};

/// What a link token is signed for, so no other kind of token opens one.
const LINK_PURPOSE: &str = "photo-share";

/// The longest a link's title is, in characters.
const MAX_TITLE_CHARS: usize = 200;
/// Most people a partner share is limited to.
const MAX_SHARED_PEOPLE: usize = 100;

/// The token target a public link's pictures are signed for.
pub fn shared_photo_token_target(link: ShareLinkId) -> String {
    format!("photo-share:{link}")
}

/// Public link tokens signed under the server's token key.
pub(crate) struct JwtLinkTokens(pub Arc<JwtConfig>);

impl LinkTokens for JwtLinkTokens {
    fn token(&self, link: ShareLinkId) -> String {
        noflex_auth::sign_link_token(&self.0, LINK_PURPOSE, link.into_uuid())
    }

    fn link(&self, token: &str) -> Option<ShareLinkId> {
        noflex_auth::verify_link_token(&self.0, LINK_PURPOSE, token).map(ShareLinkId::from_uuid)
    }
}

/// Partner sharing as the caller sees it.
#[derive(SimpleObject)]
pub struct PhotoPartners {
    /// What the caller shares with their partner, if anything.
    pub outgoing: Option<PartnerShare>,
    /// What partners share with the caller.
    pub incoming: Vec<PartnerShare>,
}

#[derive(InputObject)]
pub struct CreatePhotoShareLinkInput {
    /// An album of the caller's, shown as it is whenever the link is opened.
    pub album_id: Option<AlbumId>,
    /// Or photos of the caller's own.
    #[graphql(default)]
    pub work_ids: Vec<WorkId>,
    /// What to call chosen photos.
    pub title: Option<String>,
    /// When it stops working; null is never.
    pub expires_at: Option<OffsetDateTime>,
    /// A password to ask for before showing anything; set once.
    pub password: Option<String>,
    /// Whether whoever opens it may save the pictures. Originals are never
    /// offered.
    #[graphql(default)]
    pub allow_download: bool,
}

#[derive(InputObject)]
pub struct UpdatePhotoShareLinkInput {
    /// When it stops working; null is never.
    pub expires_at: Option<OffsetDateTime>,
    pub allow_download: bool,
}

/// A photo as a public link shows it: pictures to look at, and nothing of
/// where it was taken, its camera, or its file.
#[derive(SimpleObject)]
pub struct SharedPhoto {
    pub id: WorkId,
    pub media: PhotoMedia,
    pub taken_at: OffsetDateTime,
    /// Width over height as shown.
    pub aspect_ratio: Option<f64>,
    /// A ThumbHash, base64, to show while the thumbnail loads.
    pub thumbhash: Option<String>,
    /// About 640 px (a video's from a frame of it); null until made.
    pub thumb_url: Option<String>,
    /// About 2048 px; null until made.
    pub preview_url: Option<String>,
    /// A video to play, as MP4 without its metadata; null for a photo.
    pub video_url: Option<String>,
    /// The preview, or a video as it plays, to save; null unless the link
    /// allows downloads.
    pub download_url: Option<String>,
}

/// What a public link shows.
#[derive(SimpleObject)]
pub struct PublicPhotoShare {
    pub title: String,
    pub description: Option<String>,
    /// Whose photos they are, by the name they show.
    pub owner_name: String,
    pub expires_at: Option<OffsetDateTime>,
    pub allow_download: bool,
    /// Newest first.
    pub items: Vec<SharedPhoto>,
    /// The album's comments, oldest first, when its owner chose to show them.
    pub comments: Vec<super::social::SharedComment>,
}

fn jwt<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<JwtConfig>> {
    ctx.data::<Arc<JwtConfig>>()
        .map_err(|_| async_graphql::Error::new("auth not configured"))
}

fn link_not_found() -> async_graphql::Error {
    async_graphql::Error::new("link not found")
}

async fn owned_link(
    storage: &Arc<dyn Storage>,
    id: ShareLinkId,
    user: UserId,
) -> async_graphql::Result<ShareLink> {
    storage
        .get_share_link(id)
        .await
        .map_err(gql_err)?
        .filter(|link| link.owner_id == user)
        .ok_or_else(link_not_found)
}

/// `asset` as `link` shows it, its pictures signed with `token`.
fn shared_photo(link: &ShareLink, asset: PhotoAsset, token: &str) -> SharedPhoto {
    use base64::Engine as _;
    let aspect_ratio = match (asset.width, asset.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            let (w, h) = (f64::from(w), f64::from(h));
            Some(if (5..=8).contains(&asset.orientation) {
                h / w
            } else {
                w / h
            })
        }
        _ => None,
    };
    // Its pictures are made once it has a ThumbHash; a video plays from then too.
    let pictures = asset.thumbhash.is_some();
    let url = |file: &str| {
        pictures.then(|| {
            format!(
                "/photos/shared/{}/{}/{file}?token={}",
                link.id,
                asset.work_id,
                percent_encode(token)
            )
        })
    };
    SharedPhoto {
        id: asset.work_id,
        media: asset.media,
        taken_at: asset.taken_at,
        aspect_ratio,
        thumbhash: asset
            .thumbhash
            .as_ref()
            .map(|hash| base64::engine::general_purpose::STANDARD.encode(hash)),
        thumb_url: url("thumb"),
        preview_url: url("preview"),
        video_url: if asset.media == PhotoMedia::Video {
            url("video")
        } else {
            None
        },
        download_url: if link.allow_download {
            url("download")
        } else {
            None
        },
    }
}

#[derive(Default)]
pub struct PhotoSharingQuery;

#[Object]
impl PhotoSharingQuery {
    /// Who the caller shares their library with, and who shares theirs with
    /// the caller. A partner's photos are `photoTimeline(scope: {partner})`.
    async fn photo_partners(&self, ctx: &Context<'_>) -> async_graphql::Result<PhotoPartners> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        Ok(PhotoPartners {
            outgoing: storage.partner_share_of(user).await.map_err(gql_err)?,
            incoming: storage.partner_shares_to(user).await.map_err(gql_err)?,
        })
    }

    /// The caller's public links, newest first.
    async fn photo_share_links(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ShareLink>> {
        let user = access::user(ctx)?;
        storage(ctx)?.share_links_of(user).await.map_err(gql_err)
    }

    /// What the public link `token` shows, to anyone holding it, signed in or
    /// not. Null for a link that doesn't exist or has expired, alike. One with
    /// a password answers code `SHARE_PASSWORD_REQUIRED` without `password`
    /// and `SHARE_PASSWORD_WRONG` with the wrong one; failures are throttled
    /// like sign-ins.
    #[graphql(complexity = "crate::CREDENTIAL_COMPLEXITY")]
    async fn public_photo_share(
        &self,
        ctx: &Context<'_>,
        token: String,
        password: Option<String>,
    ) -> async_graphql::Result<Option<PublicPhotoShare>> {
        let jwt = jwt(ctx)?;
        let storage = storage(ctx)?;
        let Some(id) = JwtLinkTokens(jwt.clone()).link(token.trim()) else {
            return Ok(None);
        };
        let now = OffsetDateTime::now_utc();
        let Some(link) = storage
            .get_share_link(id)
            .await
            .map_err(gql_err)?
            .filter(|link| link.live_at(now))
        else {
            return Ok(None);
        };
        if let Some(hash) = &link.password_hash {
            let Some(password) = password.filter(|p| !p.is_empty()) else {
                return Err(async_graphql::Error::new("this link needs a password")
                    .extend_with(|_, ext| ext.set("code", "SHARE_PASSWORD_REQUIRED")));
            };
            let throttle = login_throttle(ctx)?;
            let key = format!("photo-share:{}", link.id);
            let client = ctx.data_opt::<noflex_auth::ClientAddr>().copied();
            let attempt = throttle.begin(&key, client).map_err(too_many_attempts)?;
            if noflex_auth::verify_password(&password, hash).await.is_err() {
                attempt.failed();
                return Err(async_graphql::Error::new("that password isn't right")
                    .extend_with(|_, ext| ext.set("code", "SHARE_PASSWORD_WRONG")));
            }
            attempt.succeeded();
        }
        let album = match link.album_id {
            Some(album) => storage.get_photo_album(album).await.map_err(gql_err)?,
            None => None,
        };
        let owner_name = storage
            .get_user(link.owner_id)
            .await
            .map_err(gql_err)?
            .map(|owner| owner.shown_name().to_string())
            .unwrap_or_default();
        // Signed for nobody: the link is the only thing it opens.
        let token = noflex_auth::issue_bucketed_media_token(
            jwt,
            UserId::from_uuid(uuid::Uuid::nil()),
            None,
            &shared_photo_token_target(link.id),
            now,
        )
        .map_err(crate::error::internal)?;
        let items = storage
            .share_link_assets(link.id)
            .await
            .map_err(gql_err)?
            .into_iter()
            .map(|asset| shared_photo(&link, asset, &token))
            .collect();
        Ok(Some(PublicPhotoShare {
            title: album
                .as_ref()
                .map(|album| album.title.clone())
                .or_else(|| link.title.clone())
                .unwrap_or_else(|| format!("Photos from {owner_name}")),
            description: album.and_then(|album| album.description),
            owner_name,
            expires_at: link.expires_at,
            allow_download: link.allow_download,
            items,
            comments: super::social::shared_comments(storage, link.id).await?,
        }))
    }
}

#[derive(Default)]
pub struct PhotoSharingMutation;

#[Object]
impl PhotoSharingMutation {
    /// Share the caller's whole library with one partner on this server, by
    /// their username: what was taken from `since` on, or all of it, or with
    /// `people` (the caller's own people or pets, from `photoPeople`) only
    /// the photos with one of them in. Replaces any partner they had. Their
    /// partner sees it under Sharing and chooses whether it joins their
    /// timeline; it stays the caller's, on the caller's quota. Trashed and
    /// archived photos aren't shared. `shareLocation` says whether they see
    /// where photos were taken; left out, a new partner doesn't and the same
    /// partner keeps what they had.
    async fn share_photo_library(
        &self,
        ctx: &Context<'_>,
        username: String,
        since: Option<OffsetDateTime>,
        #[graphql(default)] people: Vec<PhotoClusterId>,
        share_location: Option<bool>,
    ) -> async_graphql::Result<PartnerShare> {
        if people.len() > MAX_SHARED_PEOPLE {
            return Err(async_graphql::Error::new(format!(
                "a share names at most {MAX_SHARED_PEOPLE} people"
            )));
        }
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        own_library(storage, user).await?;
        let partner = person_named(ctx, storage, user, &username).await?;
        if partner.id == user {
            return Err(async_graphql::Error::new(
                "share your library with someone else",
            ));
        }
        let share = storage
            .set_partner_share(&PartnerShare {
                owner_id: user,
                partner_id: partner.id,
                since,
                in_timeline: false,
                created_at: OffsetDateTime::now_utc(),
                people,
            })
            .await
            .map_err(gql_err)?;
        match share_location {
            Some(shown) => storage
                .set_partner_share_location(user, partner.id, shown)
                .await
                .map_err(gql_err)?
                .ok_or_else(|| async_graphql::Error::new("the share changed meanwhile")),
            None => Ok(share),
        }
    }

    /// Change who the caller's partner share is limited to: their own people
    /// or pets, or with none, the whole library again. Their partner's choice
    /// of timeline stays.
    async fn set_partner_share_people(
        &self,
        ctx: &Context<'_>,
        people: Vec<PhotoClusterId>,
    ) -> async_graphql::Result<PartnerShare> {
        if people.len() > MAX_SHARED_PEOPLE {
            return Err(async_graphql::Error::new(format!(
                "a share names at most {MAX_SHARED_PEOPLE} people"
            )));
        }
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let not_sharing =
            || async_graphql::Error::new("you aren't sharing your library with anyone");
        let Some(share) = storage.partner_share_of(user).await.map_err(gql_err)? else {
            return Err(not_sharing());
        };
        // Storage checks the share is still this partner's as it writes: one
        // stopped or replaced since the read above stays so.
        storage
            .set_partner_share_people(user, share.partner_id, &people)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_sharing)
    }

    /// Stop sharing the caller's library, returning what they shared.
    async fn stop_sharing_photo_library(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<PartnerShare>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let Some(share) = storage.partner_share_of(user).await.map_err(gql_err)? else {
            return Ok(None);
        };
        storage
            .delete_partner_share(user, share.partner_id)
            .await
            .map_err(gql_err)
    }

    /// Stop seeing what `ownerId` shares with the caller.
    async fn leave_partner_share(
        &self,
        ctx: &Context<'_>,
        owner_id: UserId,
    ) -> async_graphql::Result<Option<PartnerShare>> {
        let user = access::user(ctx)?;
        storage(ctx)?
            .delete_partner_share(owner_id, user)
            .await
            .map_err(gql_err)
    }

    /// Whether what `ownerId` shares joins the caller's own timeline.
    async fn set_partner_share_in_timeline(
        &self,
        ctx: &Context<'_>,
        owner_id: UserId,
        in_timeline: bool,
    ) -> async_graphql::Result<PartnerShare> {
        let user = access::user(ctx)?;
        storage(ctx)?
            .set_partner_share_in_timeline(owner_id, user, in_timeline)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("they don't share their library with you"))
    }

    /// Make a public link to an album of the caller's, or to photos of their
    /// own. Anyone holding it can open it, signed in or not, until it expires
    /// or is deleted.
    async fn create_photo_share_link(
        &self,
        ctx: &Context<'_>,
        input: CreatePhotoShareLinkInput,
    ) -> async_graphql::Result<ShareLink> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        match (input.album_id, input.work_ids.is_empty()) {
            (Some(_), false) | (None, true) => {
                return Err(async_graphql::Error::new(
                    "a link shows an album or some photos",
                ));
            }
            (None, false) => check_batch(&input.work_ids)?,
            (Some(album), true) => {
                let owned = storage
                    .get_photo_album(album)
                    .await
                    .map_err(gql_err)?
                    .is_some_and(|a| a.owner_id == user);
                if !owned {
                    return Err(async_graphql::Error::new(
                        "only the album's owner can share it by link",
                    ));
                }
            }
        }
        let now = OffsetDateTime::now_utc();
        if input.expires_at.is_some_and(|at| at <= now) {
            return Err(async_graphql::Error::new("a link expires in the future"));
        }
        let title = input
            .title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        if title
            .as_ref()
            .is_some_and(|t| t.chars().count() > MAX_TITLE_CHARS)
        {
            return Err(async_graphql::Error::new(format!(
                "a title is at most {MAX_TITLE_CHARS} characters"
            )));
        }
        let password_hash = match input.password.filter(|p| !p.is_empty()) {
            Some(password) => Some(
                noflex_auth::hash_password(&password)
                    .await
                    .map_err(|_| async_graphql::Error::new("that password can't be used"))?,
            ),
            None => None,
        };
        let link = ShareLink {
            id: ShareLinkId::new(),
            owner_id: user,
            album_id: input.album_id,
            title,
            created_at: now,
            expires_at: input.expires_at,
            password_hash,
            allow_download: input.allow_download,
            item_count: 0,
        };
        storage
            .create_share_link(&link, &input.work_ids)
            .await
            .map_err(gql_err)?;
        storage
            .get_share_link(link.id)
            .await
            .map_err(gql_err)?
            .ok_or_else(link_not_found)
    }

    /// Change when a link expires and whether it allows downloads.
    async fn update_photo_share_link(
        &self,
        ctx: &Context<'_>,
        id: ShareLinkId,
        input: UpdatePhotoShareLinkInput,
    ) -> async_graphql::Result<ShareLink> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let link = owned_link(storage, id, user).await?;
        storage
            .update_share_link(&ShareLink {
                expires_at: input.expires_at,
                allow_download: input.allow_download,
                ..link
            })
            .await
            .map_err(gql_err)
    }

    /// Delete a link, which stops it opening at once. Returns it as it was.
    async fn delete_photo_share_link(
        &self,
        ctx: &Context<'_>,
        id: ShareLinkId,
    ) -> async_graphql::Result<Option<ShareLink>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        owned_link(storage, id, user).await?;
        storage.delete_share_link(id).await.map_err(gql_err)
    }
}
