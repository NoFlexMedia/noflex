// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for Photos: each user's own private library and
//! what an administrator lets them do with it.

use async_graphql::{Enum, SimpleObject};
use noflex_core::{LibraryId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// What an administrator lets a user do with Photos.
///
/// A user an administrator hasn't set one for can't create a library;
/// administrators may create one regardless.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoPolicy {
    pub user_id: UserId,
    /// Whether the user may create their own Photos library.
    pub can_create_library: bool,
    /// Bytes the user's photos may take up; null is no limit.
    pub quota_bytes: Option<u64>,
    /// Whether the user may keep originals. Without it every photo is kept
    /// only as its optimized copy once the grace period ends.
    pub allow_original: bool,
    /// Whether previews may be made ahead of time. Without it they're made
    /// when first asked for, which spends less disk and more waiting.
    pub allow_pregenerated_previews: bool,
    /// Whether the user's library must be encrypted on disk: they can't
    /// turn it off, and setting it encrypts a library that isn't.
    #[serde(default)]
    pub require_encryption: bool,
}

impl PhotoPolicy {
    /// The policy of a user an administrator hasn't set one for.
    pub fn default_for(user_id: UserId) -> Self {
        Self {
            user_id,
            can_create_library: false,
            quota_bytes: None,
            allow_original: true,
            allow_pregenerated_previews: true,
            require_encryption: false,
        }
    }
}

/// How a photo or video is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Enum)]
pub enum PhotoFidelity {
    /// An AVIF or AV1 copy is kept; the original goes after the grace
    /// period.
    #[default]
    Optimized,
    /// The original is kept as it was uploaded.
    Original,
}

/// A user's own Photos library: a library private to its owner,
/// administrators included, with the settings that apply across it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoLibrary {
    pub library_id: LibraryId,
    pub owner_id: UserId,
    /// How a new photo is kept when nothing more specific says.
    pub default_fidelity: PhotoFidelity,
    /// Days an optimized photo's original is kept before it's discarded;
    /// null is the server's default.
    pub original_grace_days: Option<u32>,
    /// Whether previews are made ahead of time, when the owner's photo
    /// policy allows it.
    pub pregenerate_previews: bool,
    /// Whether its files are encrypted on disk. Changing it converts the
    /// library's files in the background, one photo at a time.
    pub encrypted: bool,
    pub created_at: OffsetDateTime,
    /// What the storage saver makes a still's copy as. A change applies to
    /// copies made from then on.
    #[serde(default)]
    pub saver_format: crate::PhotoImageFormat,
    /// The most megapixels a still's copy keeps; `None` keeps every pixel,
    /// up to what's decoded safely. Read as `saverMaxSize`.
    #[serde(default = "default_saver_megapixels")]
    #[graphql(skip)]
    pub saver_max_megapixels: Option<u32>,
    /// How the storage saver makes a video's copy, as the owner chose it;
    /// `None` takes what the server recommends. Read through
    /// `videoEncoding`, which says what applies.
    #[serde(default)]
    #[graphql(skip)]
    pub video_encoding: Option<crate::PhotoVideoEncoding>,
    /// How hard a processor encoder works on a video's copy, as the owner
    /// chose it. Read through `videoEffort`.
    #[serde(default)]
    #[graphql(skip)]
    pub video_effort: crate::PhotoVideoEffort,
}

/// The most a still's storage-saver copy keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoCopySize {
    Mp16,
    Mp24,
    Mp50,
    Mp100,
    /// Every pixel, up to what's decoded safely.
    Full,
}

impl PhotoCopySize {
    /// Its megapixels; `None` for every pixel.
    pub fn megapixels(self) -> Option<u32> {
        match self {
            Self::Mp16 => Some(16),
            Self::Mp24 => Some(24),
            Self::Mp50 => Some(50),
            Self::Mp100 => Some(100),
            Self::Full => None,
        }
    }

    /// The size keeping at most `megapixels`, or the smallest there is.
    pub fn of(megapixels: Option<u32>) -> Self {
        let Some(megapixels) = megapixels else {
            return Self::Full;
        };
        [Self::Mp100, Self::Mp50, Self::Mp24, Self::Mp16]
            .into_iter()
            .find(|size| size.megapixels().is_some_and(|mp| mp <= megapixels))
            .unwrap_or(Self::Mp16)
    }
}

/// The most megapixels a new library's storage saver keeps.
pub const DEFAULT_SAVER_MEGAPIXELS: u32 = 50;

fn default_saver_megapixels() -> Option<u32> {
    Some(DEFAULT_SAVER_MEGAPIXELS)
}

#[async_graphql::ComplexObject]
impl PhotoAsset {
    /// A ThumbHash of the picture as shown, edited if it is, base64, to
    /// show while its thumbnail loads; null until it's made.
    async fn thumbhash(&self) -> Option<String> {
        use base64::Engine as _;
        self.rendition()
            .map(|rendition| &rendition.thumbhash)
            .or(self.thumbhash.as_ref())
            .map(|hash| base64::engine::general_purpose::STANDARD.encode(hash))
    }

    /// Width over height as shown upright, edited if it is, when known.
    async fn aspect_ratio(&self) -> Option<f64> {
        if let Some(rendition) = self.rendition()
            && rendition.width > 0
            && rendition.height > 0
        {
            return Some(f64::from(rendition.width) / f64::from(rendition.height));
        }
        let (w, h) = (f64::from(self.width?), f64::from(self.height?));
        if w == 0.0 || h == 0.0 {
            return None;
        }
        Some(if (5..=8).contains(&self.orientation) {
            h / w
        } else {
            w / h
        })
    }

    /// Where it was taken. Its owner always sees it; an album's member or a
    /// partner only when the album or the share shows location, and
    /// otherwise gets it, and its files, without.
    async fn location(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PhotoLocation>> {
        let Some(location) = self.location else {
            return Ok(None);
        };
        let Ok(viewer) = crate::access::request_user(ctx) else {
            return Ok(None);
        };
        if viewer.user_id == self.owner_id {
            return Ok(Some(location));
        }
        let shown = crate::domain::complex_storage(ctx)?
            .photo_location_shown(viewer.user_id, self.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(shown.then_some(location))
    }

    /// Whose library it's in.
    async fn owner(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::photo_sharing::PhotoPerson>> {
        crate::photo_sharing::PhotoPerson::of(ctx, self.owner_id).await
    }

    /// A small picture for grids, about 640 px on its long edge: a video's
    /// is a frame of it, an edited photo's is of the edit. AVIF when the
    /// request accepts it, JPEG otherwise; null until it's made.
    async fn thumb_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        self.shown(ctx, "thumb").await
    }

    /// For a still, a screen-sized picture for viewing, about 2048 px on its
    /// long edge, of the edit if it's edited, AVIF when the request accepts
    /// it and JPEG otherwise; null until it can be shown. For a video, the
    /// file it's kept as, honouring byte ranges; players start
    /// `startPhotoPlayback`, which transcodes for one that can't play it.
    async fn preview_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        match self.media {
            PhotoMedia::Video => self.signed(ctx, "video").await.map(Some),
            PhotoMedia::Still => self.shown(ctx, "preview").await,
        }
    }

    /// A still picture of it at preview size, AVIF when the request accepts
    /// it and JPEG otherwise: a video's frame, or a photo's preview as
    /// shown. Null until it's made.
    async fn poster_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        match self.media {
            PhotoMedia::Video if self.thumbhash.is_none() => Ok(None),
            PhotoMedia::Video => self.signed(ctx, "preview").await.map(Some),
            PhotoMedia::Still => self.shown(ctx, "preview").await,
        }
    }

    /// A still's preview as it was before any edit, which an editor starts
    /// from; null until it can be shown, and for a video.
    async fn original_preview_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if self.media == PhotoMedia::Video || self.thumbhash.is_none() {
            return Ok(None);
        }
        self.signed(ctx, "preview").await.map(Some)
    }

    /// The clip of a motion photo or Live Photo as it's kept; null when it
    /// has none. Honours byte ranges; players start `startPhotoPlayback`
    /// with `motion`.
    async fn motion_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if !self.has_motion {
            return Ok(None);
        }
        self.signed(ctx, "motion").await.map(Some)
    }

    /// Every file it's kept as: the original while it's kept, its optimized
    /// copy, a clip, alternate frames, a RAW.
    async fn files(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<crate::photo_saver::PhotoFile>> {
        crate::domain::complex_storage(ctx)?
            .photo_files(self.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Why the storage saver keeps its original rather than a copy, while
    /// it's kept optimized; null once it has a copy, before the saver has
    /// looked, and for a photo kept as original.
    async fn kept_original(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::photo_saver::PhotoKeptReason>> {
        if self.fidelity != PhotoFidelity::Optimized {
            return Ok(None);
        }
        crate::domain::complex_storage(ctx)?
            .photo_kept_original(self.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// The frames of the burst it's the cover of, cover first then in the
    /// order they were taken; empty when it isn't a burst's cover. Only
    /// frames the caller may see come, and trashed ones only with a
    /// trashed cover.
    async fn burst_frames(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        if self.burst_count == 0 {
            return Ok(Vec::new());
        }
        let storage = crate::domain::complex_storage(ctx)?;
        let viewer = crate::access::request_user(ctx)?;
        let internal = |e: crate::StorageError| async_graphql::Error::new(e.to_string());
        let frames: Vec<PhotoAsset> = storage
            .photo_burst(self.work_id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|frame| frame.trashed_at.is_none() || self.trashed_at.is_some())
            .collect();
        // A locked cover reaches only its owner with the folder open, and
        // its frames are locked with it; anything else is checked frame by
        // frame, as sharing can show some and not others.
        if self.locked {
            return Ok(if viewer.user_id == self.owner_id {
                frames.into_iter().filter(|f| f.locked).collect()
            } else {
                Vec::new()
            });
        }
        let ids: Vec<noflex_core::WorkId> = frames.iter().map(|f| f.work_id).collect();
        let visible = storage
            .accessible_work_ids(viewer.user_id, &ids)
            .await
            .map_err(internal)?;
        Ok(frames
            .into_iter()
            .filter(|f| !f.locked && visible.contains(&f.work_id))
            .collect())
    }

    /// Where it was taken, by the names its position resolves to. Only its
    /// owner sees it, and never while it's in the Locked Folder; null too
    /// when it has no position or the gazetteer hasn't placed it yet.
    async fn place(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::photo_intelligence::PhotoAssetPlace>> {
        let Ok(viewer) = crate::access::request_user(ctx) else {
            return Ok(None);
        };
        if self.locked || self.location.is_none() || viewer.user_id != self.owner_id {
            return Ok(None);
        }
        let names = crate::domain::complex_storage(ctx)?
            .photo_place_of(self.library_id, self.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(crate::photo_intelligence::PhotoAssetPlace::from_levels(
            &names,
        ))
    }

    /// The name it was uploaded under, for saving it as.
    async fn file_name(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        let storage = ctx.data::<std::sync::Arc<dyn crate::Storage>>()?;
        let work = storage
            .get_work(self.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(work.map(|work| work.title).unwrap_or_default())
    }

    /// The original as uploaded, for viewing full size or downloading,
    /// while it's kept. Honours byte ranges.
    async fn original_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if !self.has_original {
            return Ok(None);
        }
        self.signed(ctx, "original").await.map(Some)
    }
}

impl PhotoAsset {
    /// `/photos/assets/{id}/{file}`, signed for the caller, and versioned
    /// when it's the owner's so it's kept for good.
    async fn signed(
        &self,
        ctx: &async_graphql::Context<'_>,
        file: &str,
    ) -> async_graphql::Result<String> {
        let version = crate::photo_versions::owner_version(ctx, self).await?;
        signed_photo_url(ctx, self.work_id, file, version.as_deref())
    }

    /// The picture an edit made, once one has.
    fn rendition(&self) -> Option<&crate::photo_edits::PhotoRendition> {
        self.edit.as_ref()?.rendition.as_ref()
    }

    /// `picture` (`thumb` or `preview`) as shown: the edit's when one is
    /// made, else the original's once that's made.
    async fn shown(
        &self,
        ctx: &async_graphql::Context<'_>,
        picture: &str,
    ) -> async_graphql::Result<Option<String>> {
        if let Some(rendition) = self.rendition() {
            let file = crate::photo_edits::rendition_file(rendition.media_file_id, picture);
            return self.signed(ctx, &file).await.map(Some);
        }
        if self.thumbhash.is_none() {
            return Ok(None);
        }
        self.signed(ctx, picture).await.map(Some)
    }
}

/// `/photos/assets/{work}/{file}`, signed for the caller, with `version`
/// ahead of the token, which a client leaves out of its cache's key.
pub(crate) fn signed_photo_url(
    ctx: &async_graphql::Context<'_>,
    work: noflex_core::WorkId,
    file: &str,
    version: Option<&str>,
) -> async_graphql::Result<String> {
    let mut url = format!("/photos/assets/{work}/{file}");
    if let Some(version) = version {
        url = format!("{url}?v={version}");
    }
    let user = crate::access::request_user(ctx)?;
    let Some(signer) = ctx.data_opt::<std::sync::Arc<dyn crate::MediaUrlSigner>>() else {
        return Ok(url);
    };
    let token = signer
        .sign_photo_token(user.user_id, crate::access::caller_session(ctx), work)
        .map_err(async_graphql::Error::new)?;
    let joint = if version.is_some() { '&' } else { '?' };
    Ok(format!(
        "{url}{joint}token={}",
        crate::domain::percent_encode(&token)
    ))
}

/// What the administrator set for every Photos library, in the server's
/// configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoServerSettings {
    /// Days an optimized photo's original is kept after it lands: the
    /// default, and the most a library may ask for.
    pub original_grace_days: u32,
}

impl Default for PhotoServerSettings {
    fn default() -> Self {
        Self {
            original_grace_days: 30,
        }
    }
}

#[async_graphql::ComplexObject]
impl PhotoLibrary {
    /// The most a still's storage-saver copy keeps. A change applies to
    /// copies made from then on.
    async fn saver_max_size(&self) -> PhotoCopySize {
        PhotoCopySize::of(self.saver_max_megapixels)
    }

    /// How the storage saver makes a video's copy: the library's own
    /// choice while it's offered, else what the server recommends.
    async fn video_encoding(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<crate::PhotoVideoEncoding> {
        Ok(self.video_choice(ctx).await?.0)
    }

    /// How hard the processor's encoders work on its video copies, within
    /// the administrator's most.
    async fn video_effort(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<crate::PhotoVideoEffort> {
        Ok(self.video_choice(ctx).await?.1)
    }

    /// Whether it chose `videoEncoding` itself, rather than taking what the
    /// server recommends.
    async fn video_encoding_chosen(&self) -> bool {
        self.video_encoding.is_some()
    }

    /// What it may choose for its video copies.
    async fn video_choices(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<crate::PhotoVideoChoices> {
        let policy = crate::domain::complex_storage(ctx)?
            .photo_video_policy()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(video_encoders(ctx).choices(&policy))
    }

    /// The most days `originalGraceDays` may be, and what applies while it's
    /// null, as the administrator set.
    async fn max_original_grace_days(&self, ctx: &async_graphql::Context<'_>) -> u32 {
        ctx.data_opt::<PhotoServerSettings>()
            .copied()
            .unwrap_or_default()
            .original_grace_days
    }

    /// What the library takes up.
    async fn usage(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<PhotoUsage> {
        crate::domain::complex_storage(ctx)?
            .photo_usage(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// The most it may take up, as its owner's photo policy says; null is no
    /// limit.
    async fn quota_bytes(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<u64>> {
        Ok(crate::domain::complex_storage(ctx)?
            .get_photo_policy(self.owner_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .and_then(|policy| policy.quota_bytes))
    }

    /// How far its files are from being kept as `encrypted` says, while
    /// some still aren't: they're converted in the background, a photo at a
    /// time. Null once every one is.
    async fn conversion(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::photo_encryption::PhotoConversion>> {
        let conversion = crate::domain::complex_storage(ctx)?
            .photo_conversion(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok((conversion.remaining > 0).then_some(conversion))
    }

    /// The library itself: its name and the folders it's kept in.
    async fn library(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::Library>> {
        crate::domain::complex_storage(ctx)?
            .get_library(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

impl PhotoLibrary {
    /// Its video encoding and effort as they apply.
    async fn video_choice(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<(crate::PhotoVideoEncoding, crate::PhotoVideoEffort)> {
        let policy = crate::domain::complex_storage(ctx)?
            .photo_video_policy()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(video_encoders(ctx).resolve(&policy, self.video_encoding, self.video_effort))
    }
}

/// What this server encodes video copies with, as the schema was given it.
pub fn video_encoders(ctx: &async_graphql::Context<'_>) -> crate::PhotoVideoEncoders {
    ctx.data_opt::<crate::PhotoVideoEncoders>()
        .cloned()
        .unwrap_or_default()
}

/// Whether an asset is a still or a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoMedia {
    Still,
    Video,
}

/// A place on Earth, in degrees and metres above sea level.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

/// A photo or video in a Photos library, with what the timeline orders
/// and filters by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoAsset {
    pub work_id: noflex_core::WorkId,
    pub library_id: LibraryId,
    /// Whose library it's in. Derived from the library on read; whoever
    /// else sees it, through an album or a partner, can't change it.
    pub owner_id: UserId,
    pub media: PhotoMedia,
    /// When it was taken, in UTC.
    pub taken_at: OffsetDateTime,
    /// The offset from UTC the camera recorded, in minutes; null when it
    /// recorded none and `takenAt` assumed one.
    pub taken_offset_minutes: Option<i32>,
    /// Where it was taken. Read as `location`, which shows it only to its
    /// owner and to whomever it's shared with location.
    #[graphql(skip)]
    pub location: Option<PhotoLocation>,
    /// Pixels as stored, before `orientation`.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF orientation, 1 to 8.
    pub orientation: u8,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    /// Whether it carries a clip: a motion photo or a Live Photo.
    pub has_motion: bool,
    /// Whether it carries an HDR gain map.
    pub has_gain_map: bool,
    pub is_panorama: bool,
    /// How it's kept: the first of its own fidelity, its albums' rule, its
    /// device folder's rule and its library's default, and optimized
    /// whatever they say when its owner may not keep originals.
    pub fidelity: PhotoFidelity,
    /// How it was asked to be kept on its own; null leaves it to the rules
    /// above it.
    pub fidelity_override: Option<PhotoFidelity>,
    /// How the device folder it was uploaded from asked for it to be kept.
    #[graphql(skip)]
    pub fidelity_hint: Option<PhotoFidelity>,
    /// When the original goes, leaving the optimized copy; null while it's
    /// kept.
    pub original_discard_at: Option<OffsetDateTime>,
    /// Whether the original as uploaded is still kept. Once it's discarded,
    /// uploading it again brings it back.
    pub has_original: bool,
    /// SHA-256 of the original as uploaded, hex.
    pub checksum: String,
    /// The uploading device's id for it, for telling what's backed up.
    pub device_asset_id: Option<String>,
    pub favorite: bool,
    pub archived: bool,
    pub trashed_at: Option<OffsetDateTime>,
    /// In the Locked Folder: sealed under its key, and shown nowhere else.
    pub locked: bool,
    /// `YYYY-MM` where it was taken, which the timeline groups by.
    pub taken_month: String,
    /// A ThumbHash of the picture, once it's been made.
    #[graphql(skip)]
    pub thumbhash: Option<Vec<u8>>,
    /// The Apple ContentIdentifier pairing a Live Photo's still and clip.
    #[graphql(skip)]
    pub content_id: Option<String>,
    /// The burst it's a frame of, and whether the camera picked it as the
    /// burst's cover.
    #[graphql(skip)]
    pub burst_id: Option<String>,
    #[graphql(skip)]
    pub burst_pick: bool,
    /// Its file name without the extension, lowercased, which a RAW and the
    /// JPEG shot with it share.
    #[graphql(skip)]
    pub file_stem: Option<String>,
    /// How many frames the burst it's the cover of has, itself included; 0
    /// when it isn't a burst's cover. Only the cover is on the timeline.
    pub burst_count: u32,
    /// Whether it's an animated GIF, WebP or AVIF, which plays from its
    /// original.
    pub is_animated: bool,
    /// Whether it says it carries a part after its picture (a motion
    /// photo's clip, a Top Shot frame) that couldn't be found or read. Its
    /// original is kept as uploaded: it's never optimized nor discarded.
    #[graphql(skip)]
    pub parts_unread: bool,
    /// Its edit, if it has one.
    pub edit: Option<crate::photo_edits::PhotoEdit>,
}

/// A picture made from a photo or video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoDerivativeKind {
    /// Small, for grids.
    Thumb,
    /// Screen-sized, for viewing.
    Preview,
    /// [`Thumb`](Self::Thumb) of the photo as edited, made from its Edited
    /// edition.
    EditedThumb,
    /// [`Preview`](Self::Preview) of the photo as edited.
    EditedPreview,
}

impl PhotoDerivativeKind {
    /// The size it's made at, edited or not.
    pub fn base(self) -> Self {
        match self {
            Self::Thumb | Self::EditedThumb => Self::Thumb,
            Self::Preview | Self::EditedPreview => Self::Preview,
        }
    }

    /// The same picture of the photo as edited.
    pub fn edited(self) -> Self {
        match self.base() {
            Self::Thumb => Self::EditedThumb,
            _ => Self::EditedPreview,
        }
    }
}

/// A sealed picture made from a photo or video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoDerivative {
    pub work_id: noflex_core::WorkId,
    pub kind: PhotoDerivativeKind,
    pub format: crate::photo_saver::PhotoImageFormat,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
}

/// What making an asset's pictures came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Derivation {
    Made {
        thumbhash: Vec<u8>,
        derivatives: Vec<PhotoDerivative>,
        /// Parts cut out of the original: a motion photo's clip, Top Shot's
        /// frames.
        extracted: Vec<crate::photo_saver::PhotoFile>,
        /// Its size as stored, for a video or a still whose upload didn't
        /// say; kept only where none is known.
        size: Option<(u32, u32)>,
    },
    /// Its file couldn't be read as a picture; it isn't tried again.
    Unreadable,
}

/// A month of a timeline: how many photos and videos were taken in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoMonth {
    /// `YYYY-MM`, where they were taken.
    pub month: String,
    pub count: u32,
}

/// An upload in flight. Its id is the media file it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoUpload {
    pub id: noflex_core::MediaFileId,
    pub library_id: LibraryId,
    pub file_name: String,
    pub size_bytes: u64,
    /// SHA-256 the uploader declared, hex.
    pub checksum: String,
    pub device_asset_id: Option<String>,
    /// What the uploader asked for; `None` is the library's default.
    pub fidelity: Option<PhotoFidelity>,
    /// When the uploader's device says it was taken, for a file that
    /// doesn't say itself.
    pub taken_at_hint: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    /// Bound for the Locked Folder, and sealed under its key as it arrives.
    pub locked: bool,
    /// Its bytes are sealed as they arrive: always for the Locked Folder,
    /// else as the library was when it began. It lands as it's kept.
    pub sealed: bool,
    /// The asset whose discarded original this upload brings back, set by
    /// [`Storage::begin_photo_upload`](crate::Storage::begin_photo_upload).
    pub restores: Option<noflex_core::WorkId>,
}

/// How [`Storage::begin_photo_upload`](crate::Storage::begin_photo_upload)
/// answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadStart {
    /// A new upload, to send from the start.
    New(PhotoUpload),
    /// The same content was already being uploaded: carry on with that one.
    Resume(PhotoUpload),
    /// The library already has it.
    Existing(noflex_core::WorkId),
    /// It would take the library past its quota.
    OverQuota { used_bytes: u64, quota_bytes: u64 },
}

/// What a Photos library takes up, in bytes.
///
/// What counts toward a quota is every original still kept, grace period
/// included, every optimized copy whose original is gone, and the trash.
/// Pictures made for viewing, and copies made while their original is
/// kept, don't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, SimpleObject)]
pub struct PhotoUsage {
    /// What counts: `originalBytes` and `optimizedBytes`.
    pub stored_bytes: u64,
    /// Uploads in flight, held against the quota until they land, and
    /// Takeout archives still arriving.
    pub reserved_bytes: u64,
    /// Files kept as they were uploaded.
    pub original_bytes: u64,
    /// Optimized copies and clips kept in place of a discarded original.
    pub optimized_bytes: u64,
    /// Of what counts, what's in the trash.
    pub trash_bytes: u64,
    /// What doesn't count: thumbnails, previews, edited pictures, and copies
    /// made while their original is kept.
    pub derived_bytes: u64,
}

impl PhotoUsage {
    pub fn total(self) -> u64 {
        self.stored_bytes.saturating_add(self.reserved_bytes)
    }
}

/// Everything a finished upload becomes, written together.
#[derive(Debug, Clone)]
pub struct NewPhotoAsset {
    pub work: crate::Work,
    pub edition: crate::Edition,
    pub media_file: crate::MediaFile,
    pub asset: PhotoAsset,
    /// The uploaded file's type.
    pub mime: String,
}
