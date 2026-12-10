// SPDX-License-Identifier: AGPL-3.0-only

//! Each user's own Photos library, and what an administrator lets them do
//! with it.

use std::sync::Arc;

use async_graphql::{Context, Enum, ErrorExtensions as _, InputObject, Object, SimpleObject};
use noflex_core::{LibraryId, MediaFileId, UserId, WorkId};
use noflex_storage::{
    Library, LibraryConfig, LibraryKind, MediaUrlSigner, Storage, StorageError,
    domain::{ScanSchedule, percent_encode},
    photos::{
        PhotoAsset, PhotoFidelity, PhotoLibrary, PhotoMonth, PhotoPolicy, PhotoUpload, UploadStart,
    },
};
use time::OffsetDateTime;

use crate::access;

mod locked;
pub mod service;
mod transfer;

pub use locked::{LockedFolderMutation, LockedFolderQuery, PhotoLockedFolder, RESET_CONFIRMATION};
pub use service::{
    PhotoCaller, PhotoDownloadOptions, PhotoStrip, PhotoVaultError, PhotoVaultService,
    ServerKeyExport, ServerKeyFile,
};
pub use transfer::{PhotoTransferMutation, PhotoTransferQuery};
mod albums;
mod organize;
mod playback;
mod privacy;
mod sharing;
mod social;

pub(crate) use albums::person_named;
pub use albums::{PhotoAlbumsMutation, PhotoAlbumsQuery};
pub use organize::PhotoOrganizeMutation;
use organize::{PhotoScopeInput, scope_of};
pub use playback::PhotoPlaybackMutation;
pub use privacy::PhotoPrivacyMutation;
pub(crate) use sharing::JwtLinkTokens;
pub use sharing::{PhotoSharingMutation, PhotoSharingQuery, shared_photo_token_target};
pub(crate) use social::activity_stream as album_activity_stream;
pub use social::{AlbumBus, PhotoSocialMutation, PhotoSocialQuery, SharedComment};
pub(crate) mod edits;
pub(crate) mod encryption;
pub mod events;
pub(crate) mod memories;

/// The longest name a Photos library can have, in characters.
const MAX_NAME_CHARS: usize = 100;

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn gql_err(e: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

async fn policy_of(storage: &Arc<dyn Storage>, user: UserId) -> async_graphql::Result<PhotoPolicy> {
    Ok(storage
        .get_photo_policy(user)
        .await
        .map_err(gql_err)?
        .unwrap_or_else(|| PhotoPolicy::default_for(user)))
}

/// A library's grace period is the administrator's at most.
fn check_grace_days(ctx: &Context<'_>, days: Option<u32>) -> async_graphql::Result<()> {
    let most = ctx
        .data_opt::<noflex_storage::PhotoServerSettings>()
        .copied()
        .unwrap_or_default()
        .original_grace_days;
    match days {
        Some(days) if days > most => Err(async_graphql::Error::new(format!(
            "an original is kept at most {most} days"
        ))),
        _ => Ok(()),
    }
}

#[derive(InputObject)]
pub struct PhotoPolicyInput {
    pub can_create_library: bool,
    /// Bytes the user's photos may take up; null is no limit.
    pub quota_bytes: Option<u64>,
    pub allow_original: bool,
    pub allow_pregenerated_previews: bool,
    /// The user's library must be encrypted on disk; setting it encrypts
    /// one that isn't.
    #[graphql(default)]
    pub require_encryption: bool,
}

#[derive(InputObject)]
pub struct PhotoLibrarySettingsInput {
    pub default_fidelity: PhotoFidelity,
    /// Days an optimized photo's original is kept; null is the server's
    /// default. At most `maxOriginalGraceDays`.
    pub original_grace_days: Option<u32>,
    pub pregenerate_previews: bool,
    /// Whether its files are encrypted on disk; null leaves it. A change
    /// converts every file in the background (`conversion`).
    pub encrypted: Option<bool>,
    /// What the storage saver makes a still's copy as; null leaves it.
    /// Copies already made stay as they are.
    pub saver_format: Option<noflex_storage::PhotoImageFormat>,
    /// The most a still's copy keeps; null leaves it. Copies already made
    /// stay as they are.
    pub saver_max_size: Option<noflex_storage::PhotoCopySize>,
    /// How the storage saver makes a video's copy, one of
    /// `videoChoices.offered`; null leaves it. Copies already made stay as
    /// they are.
    pub video_encoding: Option<noflex_storage::PhotoVideoEncoding>,
    /// How hard the processor's encoders work, at most
    /// `videoChoices.maxEffort`; null leaves it.
    pub video_effort: Option<noflex_storage::PhotoVideoEffort>,
}

/// The largest file an upload takes, in bytes.
const MAX_UPLOAD_BYTES: u64 = 64 << 30;

/// The most checksums one `photoChecksumsPresent` asks about.
pub(crate) const MAX_CHECKSUMS: usize = 1000;

const QUOTA_EXCEEDED: &str = "PHOTO_QUOTA_EXCEEDED";

pub(crate) fn is_checksum(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

async fn own_library(
    storage: &Arc<dyn Storage>,
    user: UserId,
) -> async_graphql::Result<PhotoLibrary> {
    storage
        .photo_library_of(user)
        .await
        .map_err(gql_err)?
        .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))
}

#[derive(InputObject)]
pub struct BeginPhotoUploadInput {
    /// The file's name, whose extension says what it is.
    pub file_name: String,
    pub size_bytes: u64,
    /// SHA-256 of the whole file, lowercase hex.
    pub sha256: String,
    /// The device's own id for it, for telling what's backed up.
    pub device_asset_id: Option<String>,
    /// How to keep it; null is the library's default.
    pub fidelity: Option<PhotoFidelity>,
    /// When the device says it was taken, for a file that doesn't say
    /// itself or keeps no offset.
    pub taken_at: Option<OffsetDateTime>,
    /// Send it straight to the Locked Folder, which this session must have
    /// unlocked, and send it before the unlock runs out. A photo the library
    /// has out of the folder already is moved in, and is `EXISTING`.
    #[graphql(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum PhotoUploadStatus {
    /// Send the file from the start.
    New,
    /// The same file was already being sent: carry on where `HEAD` on the URL
    /// says it stopped.
    Resume,
    /// The library has it already; nothing to send.
    Existing,
    /// The library has the photo but only as its optimized copy: send the
    /// file from the start to bring its original back, kept as original
    /// from then on. `existing` is that photo.
    Restore,
}

/// How to send an upload, or that there's no need.
#[derive(SimpleObject)]
pub struct PhotoUploadStart {
    pub status: PhotoUploadStatus,
    /// The upload, when there's something to send.
    pub upload_id: Option<MediaFileId>,
    /// Where to `PUT` the file, signed for a week: it needs no other
    /// credential, so a background transfer can carry it.
    pub url: Option<String>,
    /// The photo the library already has, when it does.
    pub existing: Option<PhotoAsset>,
}

#[derive(Default)]
pub struct PhotosQuery;

#[Object]
impl PhotosQuery {
    /// The caller's own Photos library; null until they create one.
    async fn photo_library(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<PhotoLibrary>> {
        let user = access::user(ctx)?;
        storage(ctx)?.photo_library_of(user).await.map_err(gql_err)
    }

    /// Which of `checksums` (SHA-256, hex) the caller's library already has, so a device
    /// skips sending them. At most 1000 a call.
    ///
    /// Ask with `locked` about files bound for the Locked Folder, which this session must have
    /// unlocked: only what's in the folder counts, as beginning the upload of a photo out in the
    /// library moves it in. With `restore`, a photo kept only as its optimized copy doesn't
    /// count when sending it would bring its original back (`RESTORE`): a deliberate upload
    /// asks this, while backup leaves it off so the storage saver's discards aren't undone. A Live
    /// Photo's clip the storage saver discarded counts either way: nothing brings it back.
    async fn photo_checksums_present(
        &self,
        ctx: &Context<'_>,
        checksums: Vec<String>,
        #[graphql(default)] locked: bool,
        #[graphql(default)] restore: bool,
    ) -> async_graphql::Result<Vec<String>> {
        if checksums.len() > MAX_CHECKSUMS {
            return Err(async_graphql::Error::new(format!(
                "ask about at most {MAX_CHECKSUMS} checksums at once"
            )));
        }
        let checksums: Vec<String> = checksums
            .into_iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if !checksums.iter().all(|c| is_checksum(c)) {
            return Err(async_graphql::Error::new("a checksum is 64 hex digits"));
        }
        let storage = storage(ctx)?;
        let user = access::user(ctx)?;
        let library = own_library(storage, user).await?;
        let caller = PhotoCaller {
            user,
            session: noflex_storage::access::caller_session(ctx),
            library: library.library_id,
        };
        if locked && !locked::unlocked(ctx, caller) {
            return Err(crate::error::gql_err(PhotoVaultError::Locked));
        }
        storage
            .photo_checksums_present(library.library_id, &checksums, locked, restore)
            .await
            .map_err(gql_err)
    }

    /// The months `scope` has photos and videos in, newest first, with how
    /// many: enough to lay out a scrubber and placeholders for all of it
    /// before loading any. Without `scope` it's the caller's timeline, which
    /// leaves archived and trashed photos out and takes in what partners
    /// share into it. Empty for a scope the caller can't see.
    async fn photo_timeline(
        &self,
        ctx: &Context<'_>,
        scope: Option<PhotoScopeInput>,
    ) -> async_graphql::Result<Vec<PhotoMonth>> {
        storage(ctx)?
            .photo_months(access::user(ctx)?, scope_of(scope))
            .await
            .map_err(gql_err)
    }

    /// `scope`'s photos and videos taken in `month` (`YYYY-MM`), newest
    /// first; see `photoTimeline`.
    async fn photo_month(
        &self,
        ctx: &Context<'_>,
        month: String,
        scope: Option<PhotoScopeInput>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        let valid = month.len() == 7
            && month.as_bytes()[4] == b'-'
            && month[..4].bytes().all(|b| b.is_ascii_digit())
            && month[5..]
                .parse::<u8>()
                .is_ok_and(|m| (1..=12).contains(&m));
        if !valid {
            return Err(async_graphql::Error::new("a month is written YYYY-MM"));
        }
        storage(ctx)?
            .photo_month_assets(access::user(ctx)?, scope_of(scope), &month)
            .await
            .map_err(gql_err)
    }

    /// A photo or video the caller can see; null otherwise.
    async fn photo_asset(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
    ) -> async_graphql::Result<Option<PhotoAsset>> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        if access::can_work(storage, user, work_id).await? {
            return storage.get_photo_asset(work_id).await.map_err(gql_err);
        }
        // A locked photo shows only to a session holding its folder open.
        let Ok(caller) = locked::caller(ctx).await else {
            return Ok(None);
        };
        let asset = storage.get_photo_asset(work_id).await.map_err(gql_err)?;
        Ok(asset.filter(|asset| {
            asset.locked && asset.library_id == caller.library && locked::unlocked(ctx, caller)
        }))
    }

    /// What a user may do with Photos. Without `userId` it's the caller's
    /// own; anyone else's is for administrators.
    async fn photo_policy(
        &self,
        ctx: &Context<'_>,
        user_id: Option<UserId>,
    ) -> async_graphql::Result<PhotoPolicy> {
        let caller = access::request_user(ctx)?;
        let user = match user_id {
            Some(user) if user != caller.user_id => {
                access::require_admin(ctx)?;
                user
            }
            _ => caller.user_id,
        };
        policy_of(storage(ctx)?, user).await
    }
}

#[derive(Default)]
pub struct PhotosMutation;

#[Object]
impl PhotosMutation {
    /// Set what a user may do with Photos. It gates only what comes next:
    /// a library they already have stays. Administrator only.
    async fn set_photo_policy(
        &self,
        ctx: &Context<'_>,
        user_id: UserId,
        input: PhotoPolicyInput,
    ) -> async_graphql::Result<PhotoPolicy> {
        access::require_admin(ctx)?;
        let policy = PhotoPolicy {
            user_id,
            can_create_library: input.can_create_library,
            quota_bytes: input.quota_bytes,
            allow_original: input.allow_original,
            allow_pregenerated_previews: input.allow_pregenerated_previews,
            require_encryption: input.require_encryption,
        };
        let storage = storage(ctx)?;
        match storage.set_photo_policy(&policy).await {
            Ok(()) => {}
            Err(StorageError::NotFound) => return Err(async_graphql::Error::new("user not found")),
            Err(e) => return Err(gql_err(e)),
        }
        // Taking away originals makes everything optimized from now.
        if let Some(mut library) = storage.photo_library_of(user_id).await.map_err(gql_err)? {
            if policy.require_encryption {
                encryption::set(ctx, storage, &mut library, true).await?;
            }
            storage
                .refresh_photo_fidelity(
                    library.library_id,
                    crate::photo_saver::discard_at(ctx, &library),
                )
                .await
                .map_err(gql_err)?;
        }
        Ok(policy)
    }

    /// Create the caller's own Photos library, private to them,
    /// administrators included. Needs an administrator's permission, which
    /// administrators always have. A user has one at most. `encrypted`
    /// says whether its files are encrypted on disk, unless an
    /// administrator requires it.
    async fn create_photo_library(
        &self,
        ctx: &Context<'_>,
        name: String,
        #[graphql(default = true)] encrypted: bool,
    ) -> async_graphql::Result<PhotoLibrary> {
        let caller = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(async_graphql::Error::new("name is required"));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a name is at most {MAX_NAME_CHARS} characters"
            )));
        }
        if !caller.is_admin && !policy_of(storage, caller.user_id).await?.can_create_library {
            return Err(async_graphql::Error::new(
                "an administrator hasn't let you create a Photos library",
            ));
        }
        encryption::check_allowed(storage, caller.user_id, encrypted).await?;
        let library = Library {
            id: LibraryId::new(),
            name,
            kind: LibraryKind::Photos,
            paths: Vec::new(),
            config: LibraryConfig {
                watch_enabled: false,
                scan_schedule: ScanSchedule::Disabled,
                ..LibraryConfig::default()
            },
        };
        let photos = PhotoLibrary {
            library_id: library.id,
            owner_id: caller.user_id,
            default_fidelity: PhotoFidelity::default(),
            original_grace_days: None,
            pregenerate_previews: true,
            encrypted,
            created_at: OffsetDateTime::now_utc(),
            saver_format: noflex_storage::PhotoImageFormat::Avif,
            saver_max_megapixels: Some(noflex_storage::DEFAULT_SAVER_MEGAPIXELS),
            video_encoding: None,
            video_effort: Default::default(),
        };
        match storage.create_photo_library(&library, &photos).await {
            Ok(()) => Ok(photos),
            Err(StorageError::Conflict(_)) => Err(async_graphql::Error::new(
                "you already have a Photos library",
            )),
            Err(e) => Err(gql_err(e)),
        }
    }

    /// Start sending a photo or video to the caller's library. A file the
    /// library has already, or is already receiving, isn't sent twice. One
    /// that would take the library past its quota is refused with code
    /// `PHOTO_QUOTA_EXCEEDED`.
    ///
    /// The original of a photo the library keeps only optimized, matched by
    /// checksum or `deviceAssetId`, is `NEW` when the caller may keep
    /// originals: sending it brings the original back, and keeps the photo
    /// as `ORIGINAL`.
    async fn begin_photo_upload(
        &self,
        ctx: &Context<'_>,
        input: BeginPhotoUploadInput,
    ) -> async_graphql::Result<PhotoUploadStart> {
        let caller = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let file_name = input.file_name.trim().to_string();
        if file_name.is_empty() || file_name.len() > 255 || file_name.contains(['/', '\\', '\0']) {
            return Err(async_graphql::Error::new(
                "a file name is 1 to 255 bytes, without slashes",
            ));
        }
        if noflex_photos::formats::format_of(&file_name).is_none() {
            return Err(async_graphql::Error::new(
                "a Photos library takes photos and videos, which this file's name doesn't say it is",
            ));
        }
        if input.size_bytes == 0 || input.size_bytes > MAX_UPLOAD_BYTES {
            return Err(async_graphql::Error::new("a file is 1 byte to 64 GiB"));
        }
        let checksum = input.sha256.to_ascii_lowercase();
        if !is_checksum(&checksum) {
            return Err(async_graphql::Error::new("a checksum is 64 hex digits"));
        }
        if input
            .device_asset_id
            .as_ref()
            .is_some_and(|id| id.len() > 512)
        {
            return Err(async_graphql::Error::new(
                "a device's id for a file is at most 512 bytes",
            ));
        }
        let library = own_library(storage, caller.user_id).await?;
        let session = noflex_storage::access::caller_session(ctx);
        let vault_caller = PhotoCaller {
            user: caller.user_id,
            session,
            library: library.library_id,
        };
        let open = locked::unlocked(ctx, vault_caller);
        if input.locked && !open {
            return Err(crate::error::gql_err(PhotoVaultError::Locked));
        }
        let quota = policy_of(storage, caller.user_id).await?.quota_bytes;
        let upload = PhotoUpload {
            id: MediaFileId::new(),
            library_id: library.library_id,
            file_name,
            size_bytes: input.size_bytes,
            checksum,
            device_asset_id: input.device_asset_id,
            fidelity: input.fidelity,
            taken_at_hint: input.taken_at,
            created_at: OffsetDateTime::now_utc(),
            locked: input.locked,
            // Uploads while the library converts arrive as it's becoming.
            sealed: library.encrypted,
            restores: None,
        };
        let started = storage
            .begin_photo_upload(&upload, quota)
            .await
            .map_err(gql_err)?;
        let ticket = |status, upload: PhotoUpload| -> async_graphql::Result<PhotoUploadStart> {
            let path = format!("/photos/uploads/{}", upload.id);
            let url = match ctx.data_opt::<Arc<dyn MediaUrlSigner>>() {
                Some(signer) => {
                    let token = signer
                        .sign_photo_upload_token(
                            caller.user_id,
                            noflex_storage::access::caller_session(ctx),
                            upload.id,
                        )
                        .map_err(async_graphql::Error::new)?;
                    format!("{path}?token={}", percent_encode(&token))
                }
                None => path,
            };
            Ok(PhotoUploadStart {
                status,
                upload_id: Some(upload.id),
                url: Some(url),
                existing: None,
            })
        };
        match started {
            UploadStart::New(upload) => match upload.restores {
                Some(work) => Ok(PhotoUploadStart {
                    existing: storage
                        .get_photo_asset(work)
                        .await
                        .map_err(gql_err)?
                        .filter(|asset| !asset.locked || open),
                    ..ticket(PhotoUploadStatus::Restore, upload)?
                }),
                None => ticket(PhotoUploadStatus::New, upload),
            },
            UploadStart::Resume(upload) => ticket(PhotoUploadStatus::Resume, upload),
            UploadStart::Existing(work) => {
                let mut existing = storage.get_photo_asset(work).await.map_err(gql_err)?;
                // Sent to the Locked Folder, a photo out in the library goes
                // in, rather than stay on show beside a locked copy.
                if input.locked && existing.as_ref().is_some_and(|asset| !asset.locked) {
                    locked::vault(ctx)?
                        .move_photos(vault_caller, &[work], true)
                        .await
                        .map_err(gql_err)?;
                    existing = storage.get_photo_asset(work).await.map_err(gql_err)?;
                }
                Ok(PhotoUploadStart {
                    status: PhotoUploadStatus::Existing,
                    upload_id: None,
                    url: None,
                    existing: existing.filter(|asset| !asset.locked || open),
                })
            }
            UploadStart::OverQuota {
                used_bytes,
                quota_bytes,
            } => Err(async_graphql::Error::new(format!(
                "this would take your library past its {quota_bytes}-byte quota"
            ))
            .extend_with(|_, ext| {
                ext.set("code", QUOTA_EXCEEDED);
                ext.set("usedBytes", used_bytes);
                ext.set("quotaBytes", quota_bytes);
            })),
        }
    }

    /// Change the settings across the caller's own Photos library.
    async fn update_photo_library(
        &self,
        ctx: &Context<'_>,
        input: PhotoLibrarySettingsInput,
    ) -> async_graphql::Result<PhotoLibrary> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        check_grace_days(ctx, input.original_grace_days)?;
        let mut photos = storage
            .photo_library_of(user)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        photos.default_fidelity = input.default_fidelity;
        photos.original_grace_days = input.original_grace_days;
        photos.pregenerate_previews = input.pregenerate_previews;
        if let Some(format) = input.saver_format {
            photos.saver_format = format;
        }
        if let Some(size) = input.saver_max_size {
            photos.saver_max_megapixels = size.megapixels();
        }
        if input.video_encoding.is_some() || input.video_effort.is_some() {
            let policy = storage.photo_video_policy().await.map_err(gql_err)?;
            let choices = noflex_storage::photos::video_encoders(ctx).choices(&policy);
            if let Some(encoding) = input.video_encoding {
                if !choices.offered.iter().any(|o| o.encoding == encoding) {
                    return Err(async_graphql::Error::new(
                        "that way of keeping videos isn't offered on this server",
                    ));
                }
                photos.video_encoding = Some(encoding);
            }
            if let Some(effort) = input.video_effort {
                if effort > choices.max_effort {
                    return Err(async_graphql::Error::new(
                        "your administrator allows less effort than that",
                    ));
                }
                photos.video_effort = effort;
            }
        }
        storage
            .update_photo_library(&photos)
            .await
            .map_err(gql_err)?;
        if let Some(encrypted) = input.encrypted {
            encryption::set(ctx, storage, &mut photos, encrypted).await?;
        }
        storage
            .refresh_photo_fidelity(
                photos.library_id,
                crate::photo_saver::discard_at(ctx, &photos),
            )
            .await
            .map_err(gql_err)?;
        Ok(photos)
    }

    /// Rename the caller's own Photos library.
    async fn rename_photo_library(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<PhotoLibrary> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let name = name.trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a name is 1 to {MAX_NAME_CHARS} characters"
            )));
        }
        let photos = storage
            .photo_library_of(user)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        let mut library = storage
            .get_library(photos.library_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        library.name = name;
        storage.upsert_library(&library).await.map_err(gql_err)?;
        Ok(photos)
    }
}
