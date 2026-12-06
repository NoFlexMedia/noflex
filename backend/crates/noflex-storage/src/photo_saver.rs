// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for the storage saver and multi-frame captures: the
//! files a photo is kept as, and how an upload lands among the others.

use async_graphql::{Enum, SimpleObject};
use noflex_core::{MediaFileId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::photos::PhotoFidelity;

/// What a file of a photo or video holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoFileRole {
    /// The picture or video itself, as uploaded or optimized.
    Primary,
    /// A motion photo's or Live Photo's clip.
    Motion,
    /// Another picture of the same moment, as Top Shot keeps.
    Frame,
    /// The RAW file a JPEG was shot alongside.
    Raw,
}

/// Where a file of a photo or video came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoFileOrigin {
    /// Uploaded as it is.
    Upload,
    /// An AVIF or AV1 copy of an upload, kept once the upload is discarded.
    Optimized,
    /// Cut out of an upload that carries it, as a motion photo carries its
    /// clip.
    Extracted,
}

/// One file of a photo or video.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoFile {
    #[graphql(name = "id")]
    pub media_file_id: MediaFileId,
    pub work_id: WorkId,
    pub role: PhotoFileRole,
    pub origin: PhotoFileOrigin,
    /// The file it was made from, while that's kept; null for an upload. A
    /// file with no source counts toward its owner's quota.
    #[graphql(skip)]
    pub source_id: Option<MediaFileId>,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size_bytes: u64,
    /// Where it's sealed on disk.
    #[graphql(skip)]
    pub path: String,
    /// An upload's SHA-256, hex.
    #[graphql(skip)]
    pub checksum: Option<String>,
    /// For an optimized copy: decoded and found to match its original.
    #[graphql(skip)]
    pub verified: bool,
}

impl PhotoFile {
    /// Whether it counts toward its owner's quota.
    pub fn counts(&self) -> bool {
        self.source_id.is_none()
    }
}

#[async_graphql::ComplexObject]
impl PhotoFile {
    /// Where to fetch it, signed for the caller. Honours byte ranges.
    async fn url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        crate::photos::signed_photo_url(
            ctx,
            self.work_id,
            &format!("files/{}", self.media_file_id),
            None,
        )
    }

    /// A video's codecs as RFC 6381 names them (`hvc1.2.4.L153.B0,mp4a.40.2`),
    /// for asking a browser whether it plays the file; null for a still, and
    /// for a video until it's been probed or when a codec has no such name.
    async fn codecs(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if !self.mime.starts_with("video/") {
            return Ok(None);
        }
        let media = crate::domain::complex_storage(ctx)?
            .media_file_by_id(self.media_file_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(media.and_then(|m| Some(m.probe.0.get("codecs")?.as_str()?.to_string())))
    }
}

/// The two encodings a made picture comes in: AVIF for whatever asks for it,
/// JPEG for the rest. Also what a library's storage saver makes a still's
/// copy as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Enum)]
pub enum PhotoImageFormat {
    #[default]
    Avif,
    Jpeg,
}

impl PhotoImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Avif => "image/avif",
            Self::Jpeg => "image/jpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Avif => "avif",
            Self::Jpeg => "jpeg",
        }
    }
}

/// Where a committed upload went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoCommit {
    /// It's a new asset. `absorbed` are assets it took in as its own parts,
    /// now gone: a Live Photo's clip or a RAW that arrived first. Their made
    /// pictures are left on disk for the caller to remove.
    Landed { work: WorkId, absorbed: Vec<WorkId> },
    /// It joined `work` as one of its parts: a Live Photo's clip, or a RAW
    /// beside its JPEG.
    Attached { work: WorkId, role: PhotoFileRole },
}

impl PhotoCommit {
    /// The asset the upload is now part of.
    pub fn work(&self) -> WorkId {
        match self {
            Self::Landed { work, .. } | Self::Attached { work, .. } => *work,
        }
    }
}

/// What making an asset's optimized copies came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Optimization {
    /// These copies were made, each naming the upload it's a copy of.
    Made(Vec<PhotoFile>),
    /// These copies were made (a clip's, say), and its still keeps its
    /// original for `why`.
    Kept {
        made: Vec<PhotoFile>,
        why: PhotoKeptReason,
    },
    /// They couldn't be made; the asset isn't tried again.
    Failed,
}

/// Why the storage saver keeps a still's original rather than a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoKeptReason {
    /// A camera's RAW file, which is never optimized.
    Raw,
    /// Already in the library's copy format, and within its cap.
    SameFormat,
    /// Already compressed as far as a copy would be.
    Compact,
    /// A copy saved too little to be worth what it loses, or, converting it,
    /// came out much larger.
    SmallSaving,
    /// It has transparency, which copies don't keep.
    Transparent,
    /// Too large to decode safely.
    TooLarge,
    /// An animation, whose copy would be its first frame.
    Animated,
    /// It carries parts that couldn't all be read, which a copy would lose.
    PartsUnread,
}

impl PhotoKeptReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::SameFormat => "same_format",
            Self::Compact => "compact",
            Self::SmallSaving => "small_saving",
            Self::Transparent => "transparent",
            Self::TooLarge => "too_large",
            Self::Animated => "animated",
            Self::PartsUnread => "parts_unread",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Raw,
            Self::SameFormat,
            Self::Compact,
            Self::SmallSaving,
            Self::Transparent,
            Self::TooLarge,
            Self::Animated,
            Self::PartsUnread,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == text)
    }
}

/// A file a library keeps exactly as it was uploaded, outside the Locked
/// Folder and the trash: what a device checks before deleting its own copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoHeldOriginal {
    /// Its SHA-256, hex.
    pub checksum: String,
    /// How the photo it's part of is kept: `OPTIMIZED` keeps only the
    /// storage saver's copy once `originalDiscardAt` passes.
    pub fidelity: PhotoFidelity,
    /// When the original goes; null while it's kept for good.
    pub original_discard_at: Option<OffsetDateTime>,
}
